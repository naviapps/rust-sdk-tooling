use super::super::{Mode, Pins, Result, fixture_dependencies, verify_lock, verify_metadata};
use crate::git_consumer::Delivery;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsStr,
    fs,
    path::{self, Path},
    process::Command,
};

const ORIGIN: &str = "https://github.com/naviapps/consumer-test.git";

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn isolated_git(program: impl AsRef<OsStr>, config: &Path) -> Command {
    let mut command = Command::new(program);
    for (name, _) in env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file");
    command
}

fn rejected_identity<T>(result: Result<T>, label: &str) {
    let error = result
        .err()
        .expect("Expected Git identity admission to fail");
    assert_eq!(
        error.to_string(),
        format!("The client {label} must retain the exact public SDK Git identities")
    );
}

#[test]
fn installs_named_consumers_with_independent_git_locks() {
    use super::super::{ConsumerOptions, check_declared_consumer};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let sdk = root.join("sdk");
    write(
        &sdk,
        "Cargo.toml",
        "[workspace]\nresolver = '3'\nmembers = ['actions', 'applications', 'windows']\n",
    );
    let mut manifest = String::new();
    for (name, value, dependencies) in [
        (
            "actions",
            "windows::VALUE + 3",
            "windows = { path = '../windows' }",
        ),
        ("applications", "4", ""),
        ("windows", "1", ""),
    ] {
        write(
            &sdk,
            &format!("{name}/Cargo.toml"),
            &format!(
                "[package]\nname = '{name}'\nversion = '1.0.0'\nedition = '2024'\n[dependencies]\n{dependencies}\n"
            ),
        );
        write(
            &sdk,
            &format!("{name}/src/lib.rs"),
            &format!("pub const VALUE: u8 = {value};\n"),
        );
        if name != "windows" {
            manifest.push_str(&format!(
                "[checks.rust_consumers.{name}]\ngit_url = '{ORIGIN}'\nrust_packages = ['{name}']\n"
            ));
            write(
                &sdk,
                &format!("fixtures/consumers/rust/{name}/src/main.rs"),
                &format!("fn main() {{ assert_eq!({name}::VALUE, 4); }}\n"),
            );
        }
    }
    write(&sdk, "sdk-tooling.toml", &manifest);
    let rustc = run(Command::new("rustc").arg("-vV"));
    let channel = rustc
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .unwrap();
    write(
        &sdk,
        "rust-toolchain.toml",
        &format!("[toolchain]\nchannel = {channel:?}\n"),
    );
    run(Command::new(env!("CARGO"))
        .current_dir(&sdk)
        .args(["generate-lockfile", "--offline"]));
    let git = |arguments: &[&str]| {
        run(isolated_git("git", &root.join("gitconfig"))
            .current_dir(&sdk)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(arguments))
    };
    git(&["init", "--quiet", "--object-format=sha1", "--template="]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "SDK fixture"]);
    let revision = git(&["rev-parse", "HEAD"]);
    let source = format!("git+{ORIGIN}?rev={}#{}", revision.trim(), revision.trim());
    for (name, required, excluded) in [
        (
            "actions",
            ["actions", "windows"].as_slice(),
            ["applications"].as_slice(),
        ),
        (
            "applications",
            ["applications"].as_slice(),
            ["actions", "windows"].as_slice(),
        ),
    ] {
        let work = root.join(name);
        fs::create_dir(&work).unwrap();
        check_declared_consumer(
            &sdk,
            ConsumerOptions {
                plan: Some(name.into()),
                ..ConsumerOptions::default()
            },
            &env::vars().collect(),
            &work,
        )
        .unwrap();
        let lock = crate::Lock::parse(&fs::read(work.join("client/Cargo.lock")).unwrap()).unwrap();
        for name in required {
            assert!(
                lock.package.iter().any(
                    |package| &package.name == name && package.source.as_ref() == Some(&source)
                )
            );
        }
        for name in excluded {
            assert!(!lock.package.iter().any(|package| &package.name == name));
        }
    }
}

#[test]
fn admits_one_git_lock_and_the_actual_cargo_feature_modes() {
    let temp = tempfile::tempdir().unwrap();
    let root = path::absolute(temp.path())
        .unwrap()
        .join("consumer with # %");
    let sdk = root.join("sdk");
    write(
        &sdk,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"recognition\", \"rendering\", \"companion\", \"raster-support\"]\n",
    );
    for (package, manifest) in [
        (
            "recognition",
            "[dependencies]\ncompanion = { path = \"../companion\" }\n",
        ),
        (
            "rendering",
            "[features]\nraster = [\"dep:raster-support\"]\n\
             [dependencies]\nraster-support = { path = \"../raster-support\", optional = true }\n",
        ),
        ("companion", ""),
        ("raster-support", ""),
    ] {
        write(
            &sdk,
            &format!("{package}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{package}\"\nversion = \"1.0.0\"\nedition = \"2024\"\n{manifest}"
            ),
        );
        write(&sdk, &format!("{package}/src/lib.rs"), "");
    }
    let rustc = run(Command::new("rustc").arg("-vV"));
    let channel = rustc
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .unwrap();
    write(
        &sdk,
        "rust-toolchain.toml",
        &format!("[toolchain]\nchannel = {channel:?}\n"),
    );
    write(
        &sdk,
        "sdk-tooling.toml",
        &format!(
            r#"
[checks.rust_consumers]
git_url = "{ORIGIN}"
rust_packages = ["recognition", "rendering"]
[checks.rust_consumers.rust_modes.recognition]
packages = ["recognition"]
excluded_packages = ["raster-support"]
[checks.rust_consumers.rust_modes.geometry]
features = ["geometry"]
packages = ["recognition", "rendering"]
excluded_features = {{ rendering = ["raster"] }}
[checks.rust_consumers.rust_modes.raster]
features = ["raster"]
packages = ["recognition", "rendering"]
required_features = {{ rendering = ["raster"] }}
required_packages = ["raster-support"]
"#
        ),
    );
    write(
        &sdk,
        "fixtures/consumers/rust/Cargo.toml.in",
        r#"
[package]
name = "outside-client"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["geometry"]
geometry = ["dep:rendering"]
raster = ["geometry", "rendering/raster"]
"#,
    );
    write(
        &sdk,
        "fixtures/consumers/rust/src/main.rs",
        r#"
fn main() {
    let output = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    assert!(output.is_absolute() && output.read_dir().unwrap().next().is_none());
    println!("fixture passed");
}
"#,
    );
    let configuration = root.join("gitconfig");
    let git = |arguments: &[&str]| {
        run(isolated_git("git", &configuration)
            .current_dir(&sdk)
            .args([
                "-c",
                "core.hooksPath=.",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(arguments))
    };
    run(Command::new(env!("CARGO"))
        .current_dir(&sdk)
        .args(["generate-lockfile", "--offline"]));
    git(&["init", "--quiet", "--object-format=sha1", "--template="]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "Portable SDK fixture"]);
    let revision = git(&["rev-parse", "HEAD"]);
    let revision = revision.trim();
    let direct = root.join("direct");
    fs::create_dir(&direct).unwrap();
    let report = root.join("evidence.json");
    let environment = env::vars().collect();
    super::super::check_declared_consumer(
        &sdk,
        super::super::ConsumerOptions {
            revision: Some(revision.to_owned()),
            evidence: Some(report.clone()),
            ..Default::default()
        },
        &environment,
        &direct,
    )
    .unwrap();
    let evidence: serde_json::Value = serde_json::from_slice(&fs::read(&report).unwrap()).unwrap();
    assert_eq!(evidence["sdkRevision"], revision);
    assert_eq!(evidence["state"], "passed");
    assert_eq!(
        evidence["rust"]["runtimeOutput"],
        "fixture passed\n".repeat(3)
    );
    for mode in ["recognition", "geometry", "raster"] {
        assert_eq!(evidence["rust"]["modes"][mode]["state"], "passed");
        assert!(
            report
                .with_extension(format!("{mode}.cargo-metadata.json"))
                .is_file()
        );
    }
    let lock = fs::read(report.with_extension("Cargo.lock")).unwrap();
    assert_eq!(
        evidence["rust"]["cargoLockSHA256"],
        crate::sha256_hex(&lock)
    );
    let identity = format!("git+{ORIGIN}?rev={revision}#{revision}");
    let pins = Pins {
        git: BTreeMap::from([
            ("recognition".into(), identity.clone()),
            ("rendering".into(), identity),
        ]),
        registry: BTreeMap::new(),
        git_sources: BTreeSet::new(),
    };
    let mut work_uri = String::from(if cfg!(windows) { "file:///" } else { "file://" });
    for byte in root
        .to_str()
        .unwrap()
        .replace(path::MAIN_SEPARATOR, "/")
        .bytes()
    {
        if byte.is_ascii_alphanumeric() || b":/._~-".contains(&byte) {
            work_uri.push(char::from(byte));
        } else {
            work_uri.push_str(&format!("%{byte:02X}"));
        }
    }
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let mut delivery = Delivery {
        producer_root: sdk.clone(),
        source: sdk.clone(),
        url: ORIGIN.into(),
        revision: revision.into(),
        tree: Some(tree.trim().into()),
        dependencies: BTreeMap::new(),
        repositories: BTreeMap::new(),
        dependency_sources: None,
        require_dependency_head: false,
        locked: None,
        work_uri: format!("{work_uri}/occupied"),
        pins,
    };
    let occupied = root.join("occupied");
    let existing_config = "[core]\n\tlongpaths = true\n";
    write(&occupied, "gitconfig", existing_config);
    let error = delivery.prepare(&occupied).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("Cannot create private Rust consumer Git configuration:"),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(occupied.join("gitconfig")).unwrap(),
        existing_config
    );

    delivery.work_uri = work_uri.clone();
    let dependencies =
        fixture_dependencies(&delivery.pins, &BTreeSet::from(["rendering".into()])).unwrap();
    delivery.prepare(&root).unwrap();
    assert_eq!(
        git(&["ls-remote", "--get-url", ORIGIN]).trim(),
        format!("{work_uri}/sdk.git")
    );
    let client = root.join("client");
    write(
        &client,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"outside-client\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
             [workspace]\n[features]\ndefault = [\"geometry\"]\ngeometry = [\"dep:rendering\"]\n\
             raster = [\"geometry\", \"rendering/raster\"]\n{}",
            dependencies,
        ),
    );
    write(&client, "src/main.rs", "fn main() {}\n");
    let cargo_home = root.join("cargo-home");
    let cargo = |arguments: &[&str]| {
        run(isolated_git(env!("CARGO"), &configuration)
            .current_dir(&client)
            .env("CARGO_HOME", &cargo_home)
            .env("CARGO_TARGET_DIR", root.join("target"))
            .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
            .env(
                "CARGO_NET_OFFLINE",
                if arguments[0] == "generate-lockfile" {
                    "false"
                } else {
                    "true"
                },
            )
            .args(arguments))
    };
    cargo(&["generate-lockfile"]);
    let lock = fs::read_to_string(client.join("Cargo.lock")).unwrap();
    verify_lock(&lock, &delivery.pins).unwrap();
    let mut wrong_pins = Pins {
        git: delivery.pins.git.clone(),
        registry: Default::default(),
        git_sources: Default::default(),
    };
    let wrong_identity = format!("git+https://example.org/unrelated?rev={revision}#{revision}");
    wrong_pins.git.insert("recognition".into(), wrong_identity);
    rejected_identity(verify_lock(&lock, &wrong_pins), "Cargo.lock");

    let roots = [client.clone(), cargo_home.clone()];
    for (feature, packages, expected) in [
        (
            "",
            ["recognition"].as_slice(),
            ["companion", "recognition"].as_slice(),
        ),
        (
            "geometry",
            &["recognition", "rendering"],
            &["companion", "recognition", "rendering"],
        ),
        (
            "raster",
            &["recognition", "rendering"],
            &["companion", "raster-support", "recognition", "rendering"],
        ),
    ] {
        let mut arguments = vec![
            "metadata",
            "--locked",
            "--offline",
            "--format-version",
            "1",
            "--no-default-features",
        ];
        if !feature.is_empty() {
            arguments.extend(["--features", feature]);
        }
        let metadata = cargo(&arguments);
        let raster = feature == "raster";
        let mut mode = Mode {
            public_packages: ["recognition".into(), "rendering".into()].into(),
            packages: packages.iter().map(|name| (*name).to_owned()).collect(),
            required_packages: Default::default(),
            excluded_packages: Default::default(),
            required_features: Default::default(),
            excluded_features: Default::default(),
            excluded_package_affixes: Default::default(),
        };
        let raster_feature = ("rendering".into(), "raster".into());
        if raster {
            mode.required_packages.insert("raster-support".into());
            mode.required_features.insert(raster_feature);
        } else {
            mode.excluded_packages.insert("raster-support".into());
            mode.excluded_features.insert(raster_feature);
        }
        let verify =
            |pins: &Pins, mode: &Mode| verify_metadata(&metadata, &roots, pins, Some(mode), false);
        let resolution = verify(&delivery.pins, &mode).unwrap();
        assert_eq!(resolution.package_count, expected.len() + 1);
        assert_eq!(resolution.normal_dependencies.unwrap(), expected);
        assert!(resolution.graph_error.is_none());
        assert!(resolution.binary.is_none());
        if feature.is_empty() {
            mode.packages.insert("rendering".into());
            rejected_identity(verify(&delivery.pins, &mode), "Cargo metadata");
            mode.packages.remove("rendering");
        }
        rejected_identity(verify(&wrong_pins, &mode), "Cargo metadata");
    }
    // A failed client leaves its verified lock and metadata but cannot be
    // reported as a passing installation. Subsequent modes never run.
    write(
        &sdk,
        "fixtures/consumers/rust/src/main.rs",
        "fn main() { panic!(\"runtime failed\"); }\n",
    );
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "Failing fixture"]);
    let failure_work = root.join("failure-work");
    fs::create_dir(&failure_work).unwrap();
    let failure_report = root.join("failure.json");
    let failure = super::super::check_declared_consumer(
        &sdk,
        super::super::ConsumerOptions {
            evidence: Some(failure_report.clone()),
            ..Default::default()
        },
        &environment,
        &failure_work,
    )
    .unwrap_err();
    assert!(failure.to_string().contains("command failed"));
    let evidence: serde_json::Value =
        serde_json::from_slice(&fs::read(&failure_report).unwrap()).unwrap();
    assert_eq!(evidence["state"], "failed");
    assert_eq!(evidence["rust"]["modes"]["recognition"]["state"], "checked");
    assert!(evidence["rust"]["modes"].get("geometry").is_none());
    assert!(failure_report.with_extension("Cargo.lock").is_file());
    assert!(
        failure_report
            .with_extension("recognition.cargo-metadata.json")
            .is_file()
    );
    assert!(
        !failure_report
            .with_extension("geometry.cargo-metadata.json")
            .exists()
    );

    #[cfg(unix)]
    {
        let evidence_work = root.join("evidence-work");
        fs::create_dir(&evidence_work).unwrap();
        let blocked_report = root.join("blocked.json");
        let sentinel = sdk.join("Cargo.toml");
        let original = fs::read(&sentinel).unwrap();
        std::os::unix::fs::symlink(
            &sentinel,
            blocked_report.with_extension("recognition.cargo-metadata.json"),
        )
        .unwrap();
        let error = super::super::check_declared_consumer(
            &sdk,
            super::super::ConsumerOptions {
                evidence: Some(blocked_report.clone()),
                ..Default::default()
            },
            &environment,
            &evidence_work,
        )
        .unwrap_err();
        assert!(error.to_string().contains("evidence output already exists"));
        assert_eq!(fs::read(sentinel).unwrap(), original);
        assert!(!blocked_report.exists());
        assert!(!evidence_work.join("cargo-home").exists());
    }
}

#[test]
fn installs_the_same_external_git_package_from_explicit_host_and_locked_sources() {
    use super::super::{ConsumerOptions, check_declared_consumer};
    const DEPENDENCY: &str = "https://git.example.org/team/support.git";
    const OTHER_TARGET: &str = "https://git.example.org/team/other-target.git";
    const UNRELATED: &str = "https://git.example.org/team/unrelated.git";
    let temp = tempfile::tempdir().unwrap();
    let root = super::super::prepare::canonical_local(temp.path()).unwrap();
    let sdk = root.join("sdk");
    let dependency = root.join("support");
    let other_target = root.join("other-target");
    let config = root.join("gitconfig");
    let git = |directory: &Path, args: &[&str]| {
        run(isolated_git("git", &config)
            .current_dir(directory)
            .args([
                "-c",
                "core.hooksPath=.",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args))
    };
    write(
        &other_target,
        "Cargo.toml",
        "[package]\nname = 'other-target'\nversion = '1.0.0'\nedition = '2024'\n",
    );
    write(&other_target, "src/lib.rs", "");
    git(
        &other_target,
        &["init", "--quiet", "--object-format=sha1", "--template="],
    );
    git(&other_target, &["add", "."]);
    git(
        &other_target,
        &["commit", "--quiet", "-m", "Other target fixture"],
    );
    let other_pin = git(&other_target, &["rev-parse", "HEAD"]);
    let other_pin = other_pin.trim();
    write(
        &dependency,
        "Cargo.toml",
        &format!(
            "[package]\nname = 'support'\nversion = '1.0.0'\nedition = '2024'\n[target.'cfg(any())'.dependencies]\nother-target = {{ git = '{OTHER_TARGET}', rev = '{other_pin}' }}\n"
        ),
    );
    write(&dependency, "src/lib.rs", "pub const SUPPORT: u8 = 7;\n");
    git(
        &dependency,
        &["init", "--quiet", "--object-format=sha1", "--template="],
    );
    git(&dependency, &["add", "."]);
    git(&dependency, &["commit", "--quiet", "-m", "Support fixture"]);
    let pinned = git(&dependency, &["rev-parse", "HEAD"]);
    let pinned = pinned.trim();
    write(
        &sdk,
        "Cargo.toml",
        &format!(
            r#"
[workspace]
resolver = "3"
members = ["example", "unrelated"]
[workspace.dependencies]
support = {{ git = "{DEPENDENCY}", rev = "{pinned}" }}
"#
        ),
    );
    write(
        &sdk,
        "example/Cargo.toml",
        "[package]\nname = \"example\"\nversion = \"1.0.0\"\nedition = \"2024\"\n[dependencies]\nsupport.workspace = true\n",
    );
    write(
        &sdk,
        "example/src/lib.rs",
        "pub fn value() -> u8 { support::SUPPORT }\n",
    );
    write(
        &sdk,
        "unrelated/Cargo.toml",
        &format!(
            "[package]\nname = 'unrelated'\nversion = '1.0.0'\nedition = '2024'\n[dependencies]\nsupport = {{ git = '{UNRELATED}', rev = '{pinned}' }}\n",
        ),
    );
    write(&sdk, "unrelated/src/lib.rs", "");
    let manifest = format!(
        r#"
[checks.rust_consumers]
git_url = "{ORIGIN}"
rust_packages = ["example"]
"#
    );
    write(&sdk, "sdk-tooling.toml", &manifest);
    write(
        &sdk,
        "fixtures/consumers/rust/src/main.rs",
        "fn main() { assert_eq!(example::value(), 7); println!(\"support passed\"); }\n",
    );
    let rustc = run(Command::new("rustc").arg("-vV"));
    let channel = rustc
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .unwrap();
    write(
        &sdk,
        "rust-toolchain.toml",
        &format!("[toolchain]\nchannel = {channel:?}\n"),
    );
    // Prepare the producer's cache using the exact same pin and local Git
    // delivery. The locked-source check subsequently resolves it offline.
    let uri = super::super::prepare::file_uri(&dependency).unwrap();
    let other_uri = super::super::prepare::file_uri(&other_target).unwrap();
    fs::write(
        &config,
        format!(
            "[url \"{uri}\"]\n  insteadOf = {DEPENDENCY}\n  insteadOf = {UNRELATED}\n[url \"{other_uri}\"]\n  insteadOf = {OTHER_TARGET}\n"
        ),
    )
    .unwrap();
    let home = root.join("producer-cargo");
    run(isolated_git(env!("CARGO"), &config)
        .current_dir(&sdk)
        .env("CARGO_HOME", &home)
        .env("CARGO_NET_OFFLINE", "false")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .arg("fetch"));
    git(
        &sdk,
        &["init", "--quiet", "--object-format=sha1", "--template="],
    );
    git(&sdk, &["add", "."]);
    git(&sdk, &["commit", "--quiet", "-m", "SDK fixture"]);
    let producer_lock = fs::read_to_string(sdk.join("Cargo.lock")).unwrap();
    assert!(producer_lock.contains(UNRELATED));
    let identity = format!("git+{DEPENDENCY}?rev={pinned}#{pinned}");
    let mut environment: std::collections::BTreeMap<String, String> = env::vars().collect();
    environment.insert("CARGO_HOME".into(), home.to_str().unwrap().to_owned());
    let relative_manifest_work = root.join("relative-manifest");
    fs::create_dir(&relative_manifest_work).unwrap();
    environment.insert(
        "VM_JOB_RUNNER_SOURCE_MANIFEST".into(),
        "sources/manifest.json".into(),
    );
    let error = check_declared_consumer(
        &sdk,
        ConsumerOptions {
            git_dependencies_from_lock: true,
            ..Default::default()
        },
        &environment,
        &relative_manifest_work,
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "VM_JOB_RUNNER_SOURCE_MANIFEST must be an absolute path"
    );
    environment.remove("VM_JOB_RUNNER_SOURCE_MANIFEST");
    // Use the selected file rewrite for the host case and no rewrite for the
    // other modes, proving their precedence and isolated dependency discovery.
    for mode in ["explicit", "host", "locked", "legacy-direct"] {
        if mode == "legacy-direct" {
            write(
                &sdk,
                "sdk-tooling.toml",
                &format!("{manifest}rust_git_dependencies = [\"support\"]\n"),
            );
            write(
                &sdk,
                "fixtures/consumers/rust/src/main.rs",
                "fn main() { assert_eq!(example::value(), support::SUPPORT); println!(\"support passed\"); }\n",
            );
            git(&sdk, &["add", "."]);
            git(
                &sdk,
                &["commit", "--quiet", "-m", "Explicit fixture dependency"],
            );
        }
        let work = root.join(mode);
        fs::create_dir(&work).unwrap();
        if mode == "host" {
            environment.insert(
                "GIT_CONFIG_GLOBAL".into(),
                config.to_str().unwrap().to_owned(),
            );
        } else {
            environment.remove("GIT_CONFIG_GLOBAL");
        }
        let evidence = root.join(format!("{mode}.json"));
        check_declared_consumer(
            &sdk,
            ConsumerOptions {
                git_dependency_sources: if matches!(mode, "explicit" | "legacy-direct") {
                    vec![
                        format!("{DEPENDENCY}={}", dependency.display()),
                        format!("{OTHER_TARGET}={}", other_target.display()),
                    ]
                } else {
                    Vec::new()
                },
                git_dependencies_from_lock: mode == "locked",
                evidence: Some(evidence.clone()),
                ..Default::default()
            },
            &environment,
            &work,
        )
        .unwrap();
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&evidence).unwrap()).unwrap();
        assert_eq!(report["state"], "passed");
        assert_eq!(report["rust"]["gitDependencies"]["support"], identity);
        assert_eq!(report["rust"]["runtimeOutput"], "support passed\n");
        let manifest: toml::Value =
            toml::from_slice(&fs::read(work.join("client/Cargo.toml")).unwrap()).unwrap();
        let dependencies = manifest["dependencies"].as_table().unwrap();
        assert_eq!(
            dependencies.contains_key("support"),
            mode == "legacy-direct"
        );
        assert!(dependencies.contains_key("example"));
        let lock = fs::read_to_string(evidence.with_extension("Cargo.lock")).unwrap();
        assert!(lock.contains(&identity));
        assert!(lock.contains(OTHER_TARGET));
        assert!(!lock.contains(UNRELATED));
        let metadata: serde_json::Value = serde_json::from_slice(
            &fs::read(evidence.with_extension("cargo-metadata.json")).unwrap(),
        )
        .unwrap();
        let packages = metadata["packages"].as_array().unwrap();
        assert!(
            packages
                .iter()
                .all(|package| package["name"] != "other-target")
        );
    }
}
