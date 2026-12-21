//! Execute the admitted Windows plan from one native process.

use super::{
    Acceptance, Fixtures, Options, ReceiptContext, SOURCE_CHANGED, TARGET, WindowsOptions,
    lower_hex,
};
use crate::{
    Result, git_checkout,
    graph::CargoMetadata,
    inspection,
    installed_consumer::{ConsumerOptions, check_declared_consumer},
    is_link,
};
use sdk_windows_pe::msvc::{self, Architecture, Environment};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Run the declared Windows checks, external consumer and owned fixtures.
pub fn check_windows_rust(root: &Path, arguments: WindowsOptions) -> Result<()> {
    let root = dunce::canonicalize(root)?;
    let environment = unicode_environment(&env::vars_os().collect())?;
    let options = Options {
        plan: arguments.plan.clone(),
        desktop: arguments.desktop,
        workspace_only: arguments.workspace_only,
        fixture_args: arguments.fixture_args,
        hosted: environment
            .get("GITHUB_ACTIONS")
            .is_some_and(|value| value == "true"),
        captured_commit: environment.get("VM_JOB_RUNNER_SOURCE_COMMIT").cloned(),
        captured_fingerprint: environment.get("VM_JOB_RUNNER_SOURCE_FINGERPRINT").cloned(),
    };
    let directory = tempfile::Builder::new().prefix("sdk-x64-").tempdir()?;
    // External Windows tools need ordinary DOS paths whenever possible. In
    // particular Git's local fetch and MSVC's linker use these paths as inputs.
    let workspace = dunce::canonicalize(directory.path())?;
    if workspace.starts_with(&root) {
        return Err("Windows acceptance workspace must be outside the SDK checkout".into());
    }
    let mut acceptance = Acceptance::admit(
        root.clone(),
        workspace.clone(),
        env::current_exe()?.canonicalize()?,
        options,
    )?;
    let plan = &acceptance.admitted.plan;
    let (name, check, build, disabled_incremental, detached, consumer, static_crt, build_fixtures) = (
        plan.name.clone(),
        plan.check.clone(),
        plan.build.clone(),
        plan.disable_incremental,
        plan.detached_source,
        plan.run_consumer,
        plan.static_crt,
        !matches!(&plan.fixtures, Fixtures::Probes { run } if run.is_empty()),
    );
    let source_identity = identity(&root, &environment)?;
    let (commit, _) = &source_identity;
    let output_parent = output_parent(&root, &environment)?;
    let host = msvc::host_architecture()?;
    let mut selection = msvc::select_environment(
        host,
        Architecture::X64,
        env::vars_os().collect(),
        false,
        |step, command, _| {
            // The developer environment can contain credentials; never emit its output.
            command.stderr(Stdio::null());
            inspection::capture_command_limited(command, step, 2 * 1024 * 1024)
                .map_err(|error| error.to_string())
        },
    )?;
    msvc::configure_cargo_target(
        &mut selection,
        Architecture::X64,
        host != Architecture::X64,
        None,
    );
    let mut selected = selection.environment;
    selected.remove(OsStr::new("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER"));
    selected.insert("RUSTUP_AUTO_INSTALL".into(), "0".into());
    if disabled_incremental {
        selected.insert("CARGO_INCREMENTAL".into(), "0".into());
    }
    let cargo = find_tool(&selected, "cargo.exe")?;
    let git = find_tool(&selected, "git.exe")?;
    let source = if detached {
        let source = workspace.join("source");
        detach(&root, commit, &source, &git)?;
        source
    } else {
        root.clone()
    };
    let verify_original = || {
        verify_source(
            &root,
            detached.then_some(source.as_path()),
            &source_identity,
            &environment,
            &git,
        )
    };
    let needs_metadata = acceptance.capture_source(source.clone())?;
    run(cargo_command(&cargo, &source, &selected).args(["fetch", "--locked", "--target", TARGET]))?;
    if needs_metadata {
        let metadata_environment = metadata_environment(&selected)?;
        let metadata = CargoMetadata::with_environment(cargo.clone(), metadata_environment);
        acceptance.verify_git_sources(&metadata, &git)?;
    }
    let shared_target = build_fixtures && !static_crt && matching_build_inputs(&check, &build);
    let target_directory = workspace.join("target");
    for operation in ["clippy", "test"] {
        let mut command = cargo_command(&cargo, &source, &selected);
        command
            .arg(operation)
            .args(&check)
            .args(["--target", TARGET, "--locked", "--offline"]);
        if shared_target {
            command.arg("--target-dir").arg(&target_directory);
        }
        if operation == "clippy" {
            command.args(["--all-targets", "--", "-D", "warnings"]);
        } else {
            command.arg("--quiet");
        }
        run(&mut command)?;
    }
    if consumer {
        verify_original()?;
        acceptance.admitted.verify_support()?;
        let work = workspace.join("installed-consumer");
        fs::create_dir(&work)?;
        let options = ConsumerOptions {
            plan: arguments.plan,
            revision: Some(commit.clone()),
            evidence: Some(super::inputs::consumer_report(&workspace)),
            windows_architecture: Some(Architecture::X64),
            ..ConsumerOptions::default()
        };
        check_declared_consumer(&root, options, &unicode_environment(&selected)?, &work)?;
        acceptance.capture_consumer()?;
    }
    let mut output = None;
    if build_fixtures {
        if shared_target {
            verify_original()?;
            acceptance.verify_inputs()?;
            // Only the explicit build may supply the receipt's executables.
            super::inputs::remove_fixture_outputs(
                &target_directory.join(TARGET),
                &acceptance.admitted.plan.fixtures.names(),
            )?;
        }
        let mut command = cargo_command(&cargo, &source, &selected);
        command
            .arg("build")
            .args(&build)
            .args(["--target", TARGET, "--target-dir"])
            .arg(&target_directory)
            .args(["--locked", "--offline"]);
        if static_crt {
            let flags = static_flags(&selected)?;
            command.env("CARGO_ENCODED_RUSTFLAGS", flags);
        }
        run(&mut command)?;
        if let Some(needs_output) = acceptance.capture_fixtures()? {
            verify_original()?;
            if needs_output {
                output = Some(new_output(&output_parent, &name)?);
            }
            acceptance.run_fixtures(output.as_deref(), &selected, run)?;
        }
    }
    verify_original()?;
    let (commit, fingerprint) = source_identity;
    let output = output.map_or_else(|| new_output(&output_parent, &name), Ok)?;
    let context = ReceiptContext {
        source: commit,
        fingerprint,
        host: host.name().into(),
        os: windows_version()?,
        run: environment.get("GITHUB_RUN_ID").cloned(),
        attempt: environment.get("GITHUB_RUN_ATTEMPT").cloned(),
    };
    let receipt = acceptance.finish(&output, context)?;
    println!(
        "Windows x64 Rust acceptance passed for {name} on {}.",
        host.name()
    );
    println!("Accepted Windows evidence: {}", receipt.display());
    Ok(())
}

fn unicode_environment(environment: &Environment) -> Result<BTreeMap<String, String>> {
    environment
        .iter()
        .map(|(name, value)| {
            Ok((
                name.to_str().ok_or("Invalid environment name")?.to_owned(),
                value
                    .to_str()
                    .ok_or("Invalid environment value")?
                    .to_owned(),
            ))
        })
        .collect()
}

fn metadata_environment(environment: &Environment) -> Result<BTreeMap<String, String>> {
    let mut selected = unicode_environment(environment)?;
    selected.retain(|key, _| {
        !key.starts_with("GIT_")
            && !["TOKEN", "PASSWORD", "SECRET"]
                .iter()
                .any(|word| key.contains(word))
            && !matches!(key.as_str(), "SSH_AUTH_SOCK" | "SSH_ASKPASS")
    });
    selected.extend([
        ("GIT_CONFIG_GLOBAL".into(), "nul".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
    ]);
    Ok(selected)
}

fn find_tool(environment: &Environment, name: &str) -> Result<PathBuf> {
    let path = environment
        .get(OsStr::new("PATH"))
        .ok_or("Select a developer PATH")?;
    env::split_paths(path)
        .map(|directory| directory.join(name))
        .find(|path| path.is_absolute() && path.is_file())
        .ok_or_else(|| {
            format!("The selected MSVC developer environment must provide {name}").into()
        })
}

fn cargo_command(cargo: &Path, source: &Path, environment: &Environment) -> Command {
    let mut command = Command::new(cargo);
    command
        .current_dir(source)
        .env_clear()
        .envs(environment)
        .stdin(Stdio::null());
    command
}

// Cargo can reuse compilation between package and target selections. Keep other
// options equal, and isolate invocations with unknown options or explicit
// manifest/configuration overrides.
fn matching_build_inputs(check: &[String], build: &[String]) -> bool {
    fn settings(arguments: &[String]) -> Option<Vec<&str>> {
        let mut settings = Vec::new();
        let mut arguments = arguments.iter().map(String::as_str);
        while let Some(argument) = arguments.next() {
            let (option, value) = argument
                .split_once('=')
                .map_or((argument, None), |(option, value)| (option, Some(value)));
            match option {
                "-p" | "--package" | "--exclude" | "--bin" | "--example" | "--test" | "--bench" => {
                    value.or_else(|| arguments.next())?;
                }
                "--workspace" | "--all" | "--lib" | "--bins" | "--examples" | "--tests"
                | "--benches" | "--all-targets"
                    if value.is_none() => {}
                "--profile" | "--features" | "-F" => {
                    settings.push(option);
                    settings.push(value.or_else(|| arguments.next())?);
                }
                "--release" | "--all-features" | "--no-default-features" if value.is_none() => {
                    settings.push(option);
                }
                _ => return None,
            }
        }
        Some(settings)
    }

    settings(check).is_some_and(|check| settings(build).as_ref() == Some(&check))
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!(
            "Windows acceptance command {} failed ({status})",
            command.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(())
}

fn identity(
    root: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<(String, Option<String>)> {
    let fingerprint = environment.get("VM_JOB_RUNNER_SOURCE_FINGERPRINT").cloned();
    let commit = match environment.get("VM_JOB_RUNNER_SOURCE_COMMIT") {
        Some(commit) => commit.clone(),
        None if fingerprint.is_none() => {
            git_checkout::strict_checkout_revision(root, Path::new("git"))?
        }
        None => return Err("Captured source requires the full source commit SHA".into()),
    };
    if !lower_hex(&commit, 40) && !lower_hex(&commit, 64) {
        return Err("Windows x64 acceptance requires the full source commit SHA".into());
    }
    if fingerprint
        .as_deref()
        .is_some_and(|value| !lower_hex(value, 64))
    {
        return Err("Captured source requires a valid workspace SHA-256".into());
    }
    if environment
        .get("GITHUB_SHA")
        .is_some_and(|value| value != &commit)
    {
        return Err("Windows x64 acceptance source differs from the Actions revision".into());
    }
    Ok((commit, fingerprint))
}

fn verify_source(
    root: &Path,
    detached: Option<&Path>,
    expected: &(String, Option<String>),
    environment: &BTreeMap<String, String>,
    git: &Path,
) -> Result<()> {
    if let Some(source) = detached {
        let (commit, _) = expected;
        git_checkout::verify_strict_checkout(root, commit, git)?;
        git_checkout::verify_strict_checkout(source, commit, git)?;
    } else if &identity(root, environment)? != expected {
        return Err(SOURCE_CHANGED.into());
    }
    Ok(())
}

fn detach(root: &Path, commit: &str, destination: &Path, git: &Path) -> Result<()> {
    git_checkout::verify_strict_checkout(root, commit, git)?;
    fs::create_dir(destination)?;
    let command = || {
        let mut command = git_checkout::isolated_command(git, destination);
        command.env("GIT_ALLOW_PROTOCOL", "file");
        command
    };
    let format = if commit.len() == 40 {
        "--object-format=sha1"
    } else {
        "--object-format=sha256"
    };
    run(command().args(["init", "--quiet", "--template=", format]))?;
    run(command().args(["config", "core.autocrlf", "false"]))?;
    run(command().args(["config", "core.longpaths", "true"]))?;
    run(command()
        .args([
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
        ])
        .arg(root)
        .arg(commit))?;
    run(command().args(["checkout", "--quiet", "--detach", commit]))?;
    git_checkout::verify_strict_checkout(destination, commit, git)
}

fn output_parent(root: &Path, environment: &BTreeMap<String, String>) -> Result<PathBuf> {
    let parent = if let Some(path) = environment.get("RUNNER_TEMP") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || !path.is_dir() {
            return Err("Set RUNNER_TEMP to an absolute runner temporary directory".into());
        }
        path.join("sdk-acceptance")
    } else if let Some(path) = environment
        .get("VM_JOB_RUNNER_ARTIFACTS_DIR")
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("VM_JOB_RUNNER_ARTIFACTS_DIR must be an absolute path".into());
        }
        path
    } else {
        root.join(".native-build")
    };
    require_ordinary_output(&parent)?;
    Ok(parent)
}

fn require_ordinary_output(path: &Path) -> Result<()> {
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| is_link(&metadata) || !metadata.is_dir())
    {
        return Err("Windows acceptance output requires its own directory".into());
    }
    Ok(())
}

fn new_output(parent: &Path, name: &str) -> Result<PathBuf> {
    require_ordinary_output(parent)?;
    fs::create_dir_all(parent)?;
    Ok(dunce::canonicalize(
        tempfile::Builder::new()
            .prefix(&format!("{name}-"))
            .tempdir_in(parent)?
            .keep(),
    )?)
}

fn static_flags(environment: &Environment) -> Result<String> {
    let mut flags = if let Some(encoded) = environment.get(OsStr::new("CARGO_ENCODED_RUSTFLAGS")) {
        let encoded = encoded.to_str().ok_or("Invalid Cargo rustflags")?;
        if encoded.is_empty() {
            Vec::new()
        } else {
            encoded.split('\x1f').collect()
        }
    } else {
        environment
            .get(OsStr::new("RUSTFLAGS"))
            .and_then(|flags| flags.to_str())
            .unwrap_or("")
            .split_whitespace()
            .collect()
    };
    flags.push("-Ctarget-feature=+crt-static");
    Ok(flags.join("\x1f"))
}

#[cfg(windows)]
fn windows_version() -> Result<String> {
    use windows_sys::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // The initialized buffer is valid for the duration of the native call.
    let status = unsafe { RtlGetVersion(&mut version) };
    if status != 0 {
        return Err(format!("Cannot read Windows version: NTSTATUS {status:#x}").into());
    }
    Ok(format!(
        "Windows {}.{}.{}",
        version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
    ))
}

#[cfg(not(windows))]
fn windows_version() -> Result<String> {
    Err("Windows version requires a Windows host".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn native_windows_version_is_available() {
        let version = windows_version().unwrap();
        assert!(version.starts_with("Windows "));
        assert!(version["Windows ".len()..].split('.').count() == 3);
    }

    #[test]
    fn detached_sources_recheck_both_clean_checkouts_at_the_admitted_commit() {
        let temp = tempfile::Builder::new()
            .prefix("sdk source ")
            .tempdir()
            .unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let source = root.join("original");
        fs::create_dir(&source).unwrap();
        let git = Path::new("git");
        let command = || git_checkout::isolated_command(git, &source);
        let commit = |message| {
            run(command().args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                message,
            ]))
            .unwrap();
        };
        run(command().args(["init", "--quiet", "--template="])).unwrap();
        fs::create_dir(source.join("nested")).unwrap();
        fs::write(source.join("nested/input.txt"), "fixture").unwrap();
        run(command().args(["add", "nested/input.txt"])).unwrap();
        commit("fixture");
        let environment = BTreeMap::new();
        let expected = identity(&source, &environment).unwrap();
        let destination = root.join("detached source");
        detach(&source, &expected.0, &destination, git).unwrap();
        assert_eq!(
            fs::read(destination.join("nested/input.txt")).unwrap(),
            b"fixture"
        );
        let verify = || verify_source(&source, Some(&destination), &expected, &environment, git);
        verify().unwrap();
        assert!(
            verify_source(
                &source.join("nested"),
                Some(&destination),
                &expected,
                &environment,
                git,
            )
            .is_err()
        );

        for checkout in [&source, &destination] {
            let untracked = checkout.join("untracked.txt");
            fs::write(&untracked, "unexpected input").unwrap();
            assert!(verify().is_err());
            fs::remove_file(untracked).unwrap();
            verify().unwrap();
        }

        commit("another revision");
        assert!(verify().is_err());
    }

    #[test]
    fn source_identity_and_output_are_bound_to_the_controller_environment() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let commit = "a".repeat(40);
        let fingerprint = "b".repeat(64);
        let mut environment = BTreeMap::from([
            ("VM_JOB_RUNNER_SOURCE_COMMIT".into(), commit.clone()),
            (
                "VM_JOB_RUNNER_SOURCE_FINGERPRINT".into(),
                fingerprint.clone(),
            ),
            ("GITHUB_SHA".into(), commit.clone()),
        ]);
        assert_eq!(
            identity(&root, &environment).unwrap(),
            (commit, Some(fingerprint))
        );
        environment.insert("GITHUB_SHA".into(), "c".repeat(40));
        assert!(identity(&root, &environment).is_err());
        environment.remove("GITHUB_SHA");
        environment.insert("VM_JOB_RUNNER_SOURCE_FINGERPRINT".into(), "wrong".into());
        assert!(identity(&root, &environment).is_err());
        let artifacts = root.join("job-artifacts");
        environment.insert(
            "VM_JOB_RUNNER_ARTIFACTS_DIR".into(),
            artifacts.to_str().unwrap().into(),
        );
        assert_eq!(output_parent(&root, &environment).unwrap(), artifacts);
        environment.insert("RUNNER_TEMP".into(), "relative".into());
        assert!(output_parent(&root, &environment).is_err());
        environment.insert("RUNNER_TEMP".into(), root.to_str().unwrap().into());
        let output = output_parent(&root, &environment).unwrap();
        assert_eq!(output, root.join("sdk-acceptance"));
        fs::write(&output, "occupied").unwrap();
        assert!(new_output(&output, "fixture").is_err());
        fs::remove_file(&output).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, &output).unwrap();
            assert!(new_output(&output, "fixture").is_err());
        }
    }

    #[test]
    fn shared_target_requires_matching_build_settings() {
        let matches = |check: &[&str], build: &[&str]| {
            matching_build_inputs(
                &check
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
                &build
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        assert!(matches(
            &["-p", "core", "-p", "windows"],
            &["--package=windows", "--examples"],
        ));
        assert!(matches(
            &["--workspace", "--profile=fixture", "--features", "desktop"],
            &["--profile", "fixture", "--features=desktop", "--examples"],
        ));
        assert!(!matches(&["--workspace"], &["--release", "--examples"]));
        assert!(!matches(
            &["--release", "--no-default-features"],
            &["--release", "--examples"],
        ));
        for option in ["--manifest-path", "--target-dir", "--config"] {
            let arguments = ["--workspace", option, "different"];
            assert!(!matches(&arguments, &arguments));
            assert!(!matches(&arguments, &["--examples"]));
        }
    }

    #[test]
    fn static_crt_preserves_encoded_cargo_flags() {
        let mut environment = Environment::from([("RUSTFLAGS".into(), "-C debuginfo=1".into())]);
        assert_eq!(
            static_flags(&environment).unwrap(),
            "-C\x1fdebuginfo=1\x1f-Ctarget-feature=+crt-static"
        );
        environment.insert("CARGO_ENCODED_RUSTFLAGS".into(), "".into());
        assert_eq!(
            static_flags(&environment).unwrap(),
            "-Ctarget-feature=+crt-static"
        );
        environment.insert(
            "CARGO_ENCODED_RUSTFLAGS".into(),
            "--remap-path-prefix=a b=c".into(),
        );
        assert_eq!(
            static_flags(&environment).unwrap(),
            "--remap-path-prefix=a b=c\x1f-Ctarget-feature=+crt-static"
        );
    }
}
