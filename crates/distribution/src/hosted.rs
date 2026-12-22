//! Admit the SDK checkout and execute its pinned producer on hosted runners.

use crate::{Error, MANIFEST, PLATFORMS, Plan, log_command, parse_plan, sdk_manifest};
use clap::Args;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use toml::{Table, Value};

#[cfg(windows)]
const NULL_DEVICE: &str = "nul";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

const REPOSITORY_VARIABLES: &str = include_str!("../../git-repository-variables.txt");
const TOOLING_TARGET_DIR: &str = "SDK_TOOLING_TARGET_DIR";
const EXCLUDED_VARIABLES: &[&str] = &[
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_URL",
    "ACTIONS_RUNTIME_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GH_TOKEN",
    "GIT_ASKPASS",
    "GITHUB_ENTERPRISE_TOKEN",
    "GITHUB_TOKEN",
    "MISE_GITHUB_TOKEN",
    "SDK_TOOLING",
    TOOLING_TARGET_DIR,
    "SSH_ASKPASS",
    "SSH_AUTH_SOCK",
];

type Environment = BTreeMap<OsString, OsString>;

#[derive(Args)]
pub struct HostedArguments {
    #[arg(value_parser = PLATFORMS)]
    platform: String,
    sdk: String,
    revision: String,
    #[arg(long)]
    tooling: PathBuf,
    #[arg(long)]
    tooling_repository: Option<String>,
}

#[derive(Args)]
pub struct HostedPlanArguments {
    #[arg(long, default_value = "")]
    sdk: String,
    #[arg(long, default_value = "")]
    revision: String,
    #[arg(long, default_value = "")]
    requests: String,
    #[arg(long)]
    tooling_repository: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SdkRequest {
    sdk: String,
    revision: String,
}

pub(crate) fn plan_batch(arguments: HostedPlanArguments) -> Result<(), Error> {
    let tooling_repository = arguments
        .tooling_repository
        .or_else(|| env::var("GITHUB_REPOSITORY").ok())
        .unwrap_or_default();
    let requests = batch_requests(
        &tooling_repository,
        &arguments.sdk,
        &arguments.revision,
        &arguments.requests,
    )?;
    let workspace = tempfile::Builder::new()
        .prefix("sdk-distribution-plan-")
        .tempdir()?;
    let root = workspace.path().canonicalize()?;
    let mut repositories = BTreeMap::new();
    let mut include = Vec::new();
    for (index, (request, repository)) in requests.iter().enumerate() {
        let environment = child_environment(env::vars_os(), &request.revision);
        let source = match repositories.entry(repository.to_ascii_lowercase()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let source = root.join(index.to_string());
                let url = format!("https://github.com/{repository}.git");
                fetch_main(&source, &url, &environment)?;
                entry.insert(source)
            }
        };
        let (plan, pin) = read_fetched_plan(source, &request.revision, &environment)?;
        include.extend(matrix_rows(request, repository, &plan, &pin));
    }
    workspace.close()?;
    write_output(&[("matrix", &json!({ "include": include }).to_string())])
}

fn batch_requests(
    tooling_repository: &str,
    sdk: &str,
    revision: &str,
    requests: &str,
) -> Result<Vec<(SdkRequest, String)>, Error> {
    let requests: Vec<SdkRequest> = if requests.is_empty() {
        vec![SdkRequest {
            sdk: sdk.into(),
            revision: revision.into(),
        }]
    } else {
        if !sdk.is_empty() || !revision.is_empty() {
            return Err("Specify one SDK and revision or a JSON request array".into());
        }
        serde_json::from_str(requests)?
    };
    if requests.is_empty() || requests.len() > 64 {
        return Err("Specify between 1 and 64 SDK requests".into());
    }
    let mut seen = BTreeSet::new();
    requests
        .into_iter()
        .map(|request| {
            let repository = sdk_repository(tooling_repository, &request.sdk, &request.revision)?;
            if !seen.insert((repository.to_ascii_lowercase(), request.revision.clone())) {
                return Err("Duplicate SDK distribution request".into());
            }
            Ok((request, repository))
        })
        .collect()
}

fn matrix_rows(request: &SdkRequest, repository: &str, plan: &Plan, pin: &str) -> Vec<Json> {
    PLATFORMS
        .iter()
        .filter(|platform| plan.contains_key(**platform))
        .map(|platform| {
            json!({
                "sdk": request.sdk,
                "repository": repository,
                "revision": request.revision,
                "tooling-revision": pin,
                "platform": platform,
            })
        })
        .collect()
}

fn fetch_main(root: &Path, url: &str, environment: &Environment) -> Result<(), Error> {
    fs::create_dir(root)?;
    invoke(
        root,
        environment,
        &strings(&["git", "init", "--bare", "--quiet", "--template="]),
    )?;
    invoke(
        root,
        environment,
        &strings(&[
            "git",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            url,
            "+refs/heads/main:refs/remotes/origin/main",
        ]),
    )
}

fn read_fetched_plan(
    root: &Path,
    revision: &str,
    environment: &Environment,
) -> Result<(Plan, String), Error> {
    // The merge base equals the requested object only if it is an exact commit on main.
    let ancestor = capture(
        root,
        environment,
        &strings(&["git", "merge-base", revision, "refs/remotes/origin/main"]),
    )?;
    if std::str::from_utf8(&ancestor)?.trim_end() != revision {
        return Err(format!("Distribution revision {revision} is not a commit on main").into());
    }
    plan_and_pin(&committed_manifest(root, revision, environment)?)
}

fn committed_manifest(
    root: &Path,
    revision: &str,
    environment: &Environment,
) -> Result<Vec<u8>, Error> {
    let entry = capture(
        root,
        environment,
        &strings(&[
            "git",
            "ls-tree",
            "-z",
            "--full-tree",
            revision,
            "--",
            MANIFEST,
        ]),
    )?;
    if !(entry.starts_with(b"100644 blob ") || entry.starts_with(b"100755 blob ")) {
        return Err(format!("Expected an ordinary {MANIFEST} in {revision}").into());
    }
    capture(
        root,
        environment,
        &strings(&["git", "cat-file", "blob", &format!("{revision}:{MANIFEST}")]),
    )
}

fn admit_plan(
    root: &Path,
    revision: &str,
    repository: &str,
    environment: &Environment,
) -> Result<(Plan, String), Error> {
    verify_checkout(root, revision, repository, environment, true)?;
    let contents = committed_manifest(root, revision, environment)?;
    // Index flags can hide a changed worktree manifest from Git status.
    if fs::read(regular_file(root, Path::new(MANIFEST))?)? != contents {
        return Err(format!("Checkout {MANIFEST} does not match {revision}").into());
    }
    plan_and_pin(&contents)
}

fn plan_and_pin(contents: &[u8]) -> Result<(Plan, String), Error> {
    let document = sdk_manifest::parse(std::str::from_utf8(contents)?)?;
    let plan = parse_plan(&document)?;
    let pin = tooling_revision(&document)?.to_owned();
    Ok((plan, pin))
}

pub(crate) fn run(arguments: HostedArguments, root: &Path) -> Result<(), Error> {
    let repository = arguments
        .tooling_repository
        .or_else(|| env::var("GITHUB_REPOSITORY").ok())
        .unwrap_or_default();
    let sdk_repository = sdk_repository(&repository, &arguments.sdk, &arguments.revision)?;
    let source = root.canonicalize()?;
    let mut environment = child_environment(env::vars_os(), &arguments.revision);
    let (plan, pin) = admit_plan(&source, &arguments.revision, &sdk_repository, &environment)?;
    if !plan.contains_key(&arguments.platform) {
        return Err("SDK distribution configuration does not declare this platform".into());
    }
    let tooling = arguments.tooling.canonicalize()?;
    verify_checkout(&tooling, &pin, &repository, &environment, false)?;
    if let Some(temp) = environment
        .get(OsStr::new("RUNNER_TEMP"))
        .filter(|value| !value.is_empty())
    {
        let temp = temp.clone();
        environment.insert("TMPDIR".into(), temp);
    }
    execute(&source, &arguments.platform, &plan, &environment, &tooling)
}

fn is_revision(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn repository_name(repository: &str) -> bool {
    let Some((owner, name)) = repository.split_once('/') else {
        return false;
    };
    owner
        .split('-')
        .all(|piece| !piece.is_empty() && piece.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        && name.len() <= 100
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn sdk_repository(repository: &str, sdk: &str, revision: &str) -> Result<String, Error> {
    let owner = repository.split('/').next().unwrap_or_default();
    let candidate = format!("{owner}/{sdk}");
    if !repository_name(repository)
        || !repository_name(&candidate)
        || candidate.contains("..")
        || candidate.ends_with(".git")
        || !is_revision(revision)
        || repository.eq_ignore_ascii_case(&candidate)
    {
        return Err(
            "Specify a repository in the tooling owner and its full lowercase Git SHA".into(),
        );
    }
    Ok(candidate)
}

fn child_environment(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    revision: &str,
) -> Environment {
    let repository_variables: BTreeSet<_> = REPOSITORY_VARIABLES.lines().collect();
    let mut environment: Environment = inherited
        .into_iter()
        .filter(|(key, _)| {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            !repository_variables.contains(upper.as_str())
                && !EXCLUDED_VARIABLES.contains(&upper.as_str())
                && !["TOKEN", "PASSWORD", "SECRET"]
                    .iter()
                    .any(|word| upper.contains(word))
                // Earlier pinned SDK tooling also reads the old runner prefix.
                && !["GIT_CONFIG_", "VM_JOB_RUNNER_", "VM_RUNNER_", "NAVI_CI_"]
                    .iter()
                    .any(|prefix| upper.starts_with(prefix))
                && !upper.eq_ignore_ascii_case("GITHUB_SHA")
                && ![
                    "GIT_NO_LAZY_FETCH",
                    "GIT_NO_REPLACE_OBJECTS",
                    "GIT_TERMINAL_PROMPT",
                ]
                .contains(&upper.as_str())
        })
        .collect();
    environment.extend(
        [
            ("GITHUB_SHA", revision),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "credential.helper"),
            ("GIT_CONFIG_VALUE_0", ""),
            ("GIT_CONFIG_GLOBAL", NULL_DEVICE),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ]
        .map(|(key, value)| (key.into(), value.into())),
    );
    environment
}

fn command(root: &Path, environment: &Environment, argv: &[OsString]) -> Command {
    let (program, arguments) = argv.split_first().expect("nonempty command");
    let mut command = Command::new(program);
    command
        .args(arguments)
        .current_dir(root)
        .env_clear()
        .envs(environment);
    command
}

fn strings(arguments: &[&str]) -> Vec<OsString> {
    arguments.iter().map(OsString::from).collect()
}

fn capture(root: &Path, environment: &Environment, argv: &[OsString]) -> Result<Vec<u8>, Error> {
    log_command(argv)?;
    let output = command(root, environment, argv)
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "Distribution command failed ({}): {}",
            output.status,
            argv[0].to_string_lossy()
        )
        .into());
    }
    Ok(output.stdout)
}

fn invoke(root: &Path, environment: &Environment, argv: &[OsString]) -> Result<(), Error> {
    log_command(argv)?;
    let status = command(root, environment, argv).status()?;
    if !status.success() {
        return Err(format!(
            "Distribution command failed ({status}): {}",
            argv[0].to_string_lossy()
        )
        .into());
    }
    Ok(())
}

fn verify_checkout(
    root: &Path,
    revision: &str,
    repository: &str,
    environment: &Environment,
    require_main: bool,
) -> Result<(), Error> {
    if !is_revision(revision) {
        return Err("Specify the full lowercase Git commit SHA".into());
    }
    let top = capture(
        root,
        environment,
        &strings(&["git", "rev-parse", "--show-toplevel"]),
    )?;
    let remote = capture(
        root,
        environment,
        &strings(&["git", "remote", "get-url", "origin"]),
    )?;
    let status = command(
        root,
        environment,
        &strings(&[
            "git",
            "-c",
            &format!("core.hooksPath={NULL_DEVICE}"),
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "--untracked-files=all",
            "-z",
            "--",
        ]),
    )
    .stdin(Stdio::inherit())
    .stderr(Stdio::inherit())
    .output()?;
    if !status.status.success() {
        return Err("Git worktree status failed".into());
    }
    let mut head = None;
    let mut dirty = false;
    let output = status.stdout.strip_suffix(b"\0").unwrap_or(&status.stdout);
    for record in output.split(|byte| *byte == 0) {
        if !record.starts_with(b"# ") {
            dirty = true;
            break;
        }
        if let Some(value) = record.strip_prefix(b"# branch.oid ") {
            head = Some(value);
        }
    }
    let canonical = format!("https://github.com/{repository}");
    let remote = std::str::from_utf8(&remote)?.trim();
    let reported = Path::new(std::str::from_utf8(&top)?.trim());
    if reported.canonicalize().ok().as_deref() != Some(root)
        || head != Some(revision.as_bytes())
        || !(remote == canonical || remote == format!("{canonical}.git"))
    {
        return Err(format!("Checkout does not match {repository}@{revision}").into());
    }
    if dirty {
        return Err(format!("Distribution requires a clean checkout of {repository}").into());
    }
    if require_main {
        invoke(
            root,
            environment,
            &strings(&[
                "git",
                "merge-base",
                "--is-ancestor",
                revision,
                "refs/remotes/origin/main",
            ]),
        )?;
    }
    Ok(())
}

fn regular_file(root: &Path, relative: &Path) -> Result<PathBuf, Error> {
    let path = root.join(relative);
    if relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        && !relative.as_os_str().is_empty()
        && path.is_file()
        && path.symlink_metadata()?.is_file()
        && path.canonicalize()? == root.canonicalize()?.join(relative)
    {
        return Ok(path);
    }
    Err(format!(
        "Expected an ordinary file inside the checkout: {}",
        relative.display()
    )
    .into())
}

fn tooling_revision(manifest: &Table) -> Result<&str, Error> {
    let tooling = manifest
        .get("tooling")
        .and_then(Value::as_table)
        .ok_or_else(|| format!("Declare [tooling] in {MANIFEST}"))?;
    tooling
        .get("revision")
        .and_then(Value::as_str)
        .filter(|value| tooling.len() == 1 && is_revision(value))
        .ok_or_else(|| "Declare only a full lowercase Git SHA in [tooling].revision".into())
}

fn write_output(values: &[(&str, &str)]) -> Result<(), Error> {
    let path = env::var_os("GITHUB_OUTPUT").ok_or("GITHUB_OUTPUT is required")?;
    let mut output = OpenOptions::new().create(true).append(true).open(path)?;
    for (key, value) in values {
        writeln!(output, "{key}={value}")?;
    }
    Ok(())
}

fn pinned_cli(tooling: &Path, environment: &Environment) -> Result<OsString, Error> {
    let relative = Path::new("crates/sdk-tooling/Cargo.toml");
    let manifest = regular_file(tooling, relative)?;
    let mut arguments = strings(&[
        "cargo",
        "build",
        "--quiet",
        "--locked",
        "--target",
        "host-tuple",
        "--config",
        "profile.dev.debug=0",
        "--config",
        "profile.dev.incremental=false",
        "--message-format=json-render-diagnostics",
        "--bin",
        "sdk-tooling",
        "--manifest-path",
    ]);
    arguments.push(manifest.into_os_string());
    if let Some(target_dir) = env::var_os(TOOLING_TARGET_DIR) {
        if !Path::new(&target_dir).is_absolute() {
            return Err("SDK_TOOLING_TARGET_DIR must be absolute".into());
        }
        arguments.extend(["--target-dir".into(), target_dir]);
    }
    let output = capture(tooling, environment, &arguments)?;
    let mut executables = Vec::new();
    for line in std::str::from_utf8(&output)?.lines() {
        let message: serde_json::Value = serde_json::from_str(line)?;
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == "sdk-tooling"
            && let Some(executable) = message["executable"].as_str()
        {
            executables.push(PathBuf::from(executable));
        }
    }
    let [executable]: [PathBuf; 1] = executables
        .try_into()
        .map_err(|_| "Cargo did not produce one SDK Tooling executable")?;
    if !executable.is_absolute() || !executable.symlink_metadata()?.is_file() {
        return Err("Expected an ordinary SDK Tooling executable".into());
    }
    Ok(executable.into_os_string())
}

fn execute(
    source: &Path,
    platform: &str,
    plan: &Plan,
    environment: &Environment,
    tooling: &Path,
) -> Result<(), Error> {
    let sdk_cli = pinned_cli(tooling, environment)?;
    let mut prefix = Vec::new();
    if platform != "windows" && source.join("mise.toml").is_file() {
        invoke(
            source,
            environment,
            &strings(&["mise", "trust", "mise.toml"]),
        )?;
        invoke(source, environment, &strings(&["mise", "install"]))?;
        prefix = strings(&["mise", "exec", "--"]);
    }
    let mut producer_plan = vec![sdk_cli.clone()];
    producer_plan.extend(strings(&["distribution", "plan"]));
    let response = capture(source, environment, &producer_plan)?;
    if serde_json::from_slice::<Plan>(&response)? != *plan {
        return Err("Pinned SDK Tooling read a different distribution plan".into());
    }
    prefix.push(sdk_cli);
    prefix.extend(strings(&["distribution", "check", "--platform", platform]));
    invoke(source, environment, &prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_batch_requests_use_the_same_exact_identity_validation() {
        let revision = "a".repeat(40);
        let historical = "b".repeat(40);
        let single = batch_requests("owner/tooling", "sdk", &revision, "").unwrap();
        let requests = json!([
            {"sdk": "sdk", "revision": revision},
            {"sdk": "other", "revision": historical}
        ])
        .to_string();
        let batch = batch_requests("owner/tooling", "", "", &requests).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].0.sdk, single[0].0.sdk);
        assert_eq!(batch[0].0.revision, single[0].0.revision);
        assert_eq!(batch[0].1, single[0].1);
        assert_eq!(batch[1].0.revision, historical);
        assert_eq!(batch[1].1, "owner/other");
        assert!(batch_requests("owner/tooling", "sdk", &revision, &requests).is_err());
        assert!(batch_requests("owner/tooling", "", "", "").is_err());
        for invalid in [
            json!([]),
            json!([{"sdk": "sdk", "revision": "main"}]),
            json!([{"sdk": "../sdk", "revision": revision}]),
            json!([{"sdk": "tooling", "revision": revision}]),
            json!([{"sdk": "sdk", "revision": revision, "platform": "windows"}]),
            json!([
                {"sdk": "sdk", "revision": revision},
                {"sdk": "SDK", "revision": revision}
            ]),
            json!(
                (0..65)
                    .map(|index| json!({"sdk": "sdk", "revision": format!("{index:040x}")}))
                    .collect::<Vec<_>>()
            ),
        ] {
            assert!(batch_requests("owner/tooling", "", "", &invalid.to_string()).is_err());
        }
    }

    #[test]
    fn hosted_request_and_environment_bind_the_exact_public_source() {
        let revision = "a".repeat(40);
        assert_eq!(
            sdk_repository("owner/tooling", "sdk", &revision).unwrap(),
            "owner/sdk"
        );
        for name in ["../sdk", "other/sdk", "tooling", "sdk.git"] {
            assert!(sdk_repository("owner/tooling", name, &revision).is_err());
        }
        assert!(sdk_repository("owner/tooling", "sdk", "main").is_err());
        let input = [
            ("PATH", "tool-path"),
            ("GITHUB_SHA", "wrong"),
            ("GIT_DIR", "wrong"),
            ("GIT_CONFIG_GLOBAL", "wrong"),
            ("GH_TOKEN", "fixture"),
            ("UNRELATED_SECRET", "fixture"),
            ("VM_JOB_RUNNER_SOURCE_COMMIT", "wrong"),
            ("VM_RUNNER_SOURCE_COMMIT", "wrong"),
            ("NAVI_CI_ARTIFACTS_DIR", "wrong"),
            (TOOLING_TARGET_DIR, "tooling-target"),
        ]
        .map(|(key, value)| (key.into(), value.into()));
        let environment = child_environment(input, &revision);
        assert_eq!(environment[OsStr::new("GITHUB_SHA")], revision.as_str());
        assert_eq!(environment[OsStr::new("PATH")], "tool-path");
        assert_eq!(environment[OsStr::new("GIT_CONFIG_GLOBAL")], NULL_DEVICE);
        for name in [
            "GIT_DIR",
            "GH_TOKEN",
            "UNRELATED_SECRET",
            "VM_JOB_RUNNER_SOURCE_COMMIT",
            "VM_RUNNER_SOURCE_COMMIT",
            "NAVI_CI_ARTIFACTS_DIR",
            TOOLING_TARGET_DIR,
        ] {
            assert!(!environment.contains_key(OsStr::new(name)));
        }
    }

    #[test]
    fn hosted_checkout_rejects_uncommitted_and_off_main_sources() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let environment = child_environment(env::vars_os(), &"a".repeat(40));
        let git = |args: &[&str]| {
            let mut command = command(&root, &environment, &strings(&["git"]));
            command.args(args);
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "--quiet", "-b", "main", "--template="]);
        git(&["config", "user.name", "Fixture"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/owner/sdk.git",
        ]);
        fs::write(root.join("source"), "initial").unwrap();
        let producer_pin = "b".repeat(40);
        fs::write(
            root.join(MANIFEST),
            format!(
                "[tooling]\nrevision = '{producer_pin}'\n[distribution.macos]\ncommands = [['cargo', 'test']]\n[distribution.windows]\ncommands = [['sdk-tooling', 'rust-consumers']]\n"
            ),
        )
        .unwrap();
        git(&["add", "source", MANIFEST]);
        git(&["commit", "--quiet", "-m", "initial"]);
        let revision = git(&["rev-parse", "HEAD"]);
        git(&["update-ref", "refs/remotes/origin/main", &revision]);
        let (plan, pin) = admit_plan(&root, &revision, "owner/sdk", &environment).unwrap();
        let request = SdkRequest {
            sdk: "sdk".into(),
            revision: revision.clone(),
        };
        let rows = matrix_rows(&request, "owner/sdk", &plan, &pin);
        assert_eq!(
            rows,
            vec![
                json!({"sdk": "sdk", "repository": "owner/sdk", "revision": revision, "tooling-revision": producer_pin, "platform": "macos"}),
                json!({"sdk": "sdk", "repository": "owner/sdk", "revision": revision, "tooling-revision": producer_pin, "platform": "windows"})
            ]
        );
        assert!(verify_checkout(&root, &revision, "owner/other", &environment, false).is_err());
        let manifest = fs::read(root.join(MANIFEST)).unwrap();
        for flag in ["assume-unchanged", "skip-worktree"] {
            git(&["update-index", &format!("--{flag}"), MANIFEST]);
            fs::write(
                root.join(MANIFEST),
                format!(
                    "[tooling]\nrevision = '{}'\n[distribution.linux]\ncommands = [['cargo', 'test']]\n",
                    "c".repeat(40)
                ),
            )
            .unwrap();
            verify_checkout(&root, &revision, "owner/sdk", &environment, true).unwrap();
            assert_eq!(
                admit_plan(&root, &revision, "owner/sdk", &environment)
                    .unwrap_err()
                    .to_string(),
                format!("Checkout {MANIFEST} does not match {revision}")
            );
            fs::write(root.join(MANIFEST), &manifest).unwrap();
            git(&["update-index", &format!("--no-{flag}"), MANIFEST]);
        }
        fs::write(root.join("untracked"), "changed").unwrap();
        assert!(admit_plan(&root, &revision, "owner/sdk", &environment).is_err());
        fs::remove_file(root.join("untracked")).unwrap();
        fs::write(root.join("source"), "next").unwrap();
        let next_pin = "c".repeat(40);
        fs::write(
            root.join(MANIFEST),
            format!(
                "[tooling]\nrevision = '{next_pin}'\n[distribution.linux]\ncommands = [['cargo', 'test']]\n"
            ),
        )
        .unwrap();
        git(&["add", "source", MANIFEST]);
        git(&["commit", "--quiet", "-m", "next"]);
        let next = git(&["rev-parse", "HEAD"]);
        assert!(admit_plan(&root, &next, "owner/sdk", &environment).is_err());
        assert!(read_fetched_plan(&root, &next, &environment).is_err());
        assert!(verify_checkout(&root, &revision, "owner/sdk", &environment, false).is_err());
        verify_checkout(&root, &next, "owner/sdk", &environment, false).unwrap();

        // The planner runs on Linux. Admit each requested revision from a single main fetch.
        #[cfg(unix)]
        {
            let workspace = tempfile::tempdir().unwrap();
            let mirror = workspace.path().canonicalize().unwrap().join("mirror");
            fetch_main(&mirror, root.to_str().unwrap(), &environment).unwrap();
            assert_eq!(
                read_fetched_plan(&mirror, &revision, &environment).unwrap(),
                (plan, pin)
            );
            assert_eq!(
                read_fetched_plan(&mirror, &next, &environment).unwrap(),
                plan_and_pin(&fs::read(root.join(MANIFEST)).unwrap()).unwrap()
            );
            assert!(!mirror.join(MANIFEST).exists());
        }
    }

    #[test]
    fn fetched_plan_rejects_tag_and_nonregular_manifest() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let environment = child_environment(env::vars_os(), &"a".repeat(40));
        let git = |args: &[&str]| {
            let output = command(&root, &environment, &strings(&["git"]))
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "--quiet", "-b", "main", "--template="]);
        git(&["config", "user.name", "Fixture"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        git(&["config", "commit.gpgsign", "false"]);
        fs::write(
            root.join(MANIFEST),
            format!(
                "[tooling]\nrevision = '{}'\n[distribution.linux]\ncommands = [['cargo', 'test']]\n",
                "a".repeat(40)
            ),
        )
        .unwrap();
        git(&["add", MANIFEST]);
        git(&["commit", "--quiet", "-m", "manifest"]);
        git(&["tag", "-a", "alias", "-m", "alias"]);
        let regular = git(&["rev-parse", "HEAD"]);
        let tag = git(&["rev-parse", "refs/tags/alias"]);
        let blob = git(&["rev-parse", &format!("HEAD:{MANIFEST}")]);
        git(&[
            "update-index",
            "--cacheinfo",
            &format!("120000,{blob},{MANIFEST}"),
        ]);
        git(&["commit", "--quiet", "-m", "symlink manifest"]);
        let linked = git(&["rev-parse", "HEAD"]);
        git(&["rm", "--cached", MANIFEST]);
        git(&["commit", "--quiet", "-m", "missing manifest"]);
        let missing = git(&["rev-parse", "HEAD"]);
        git(&["update-ref", "refs/remotes/origin/main", &missing]);

        read_fetched_plan(&root, &regular, &environment).unwrap();
        assert!(
            read_fetched_plan(&root, &tag, &environment)
                .unwrap_err()
                .to_string()
                .contains("is not a commit on main")
        );
        for invalid in [linked, missing] {
            assert!(
                read_fetched_plan(&root, &invalid, &environment)
                    .unwrap_err()
                    .to_string()
                    .contains("Expected an ordinary sdk-tooling.toml")
            );
        }
    }
}
