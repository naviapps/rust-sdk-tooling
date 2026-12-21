use std::{fs, process::Command};

#[test]
fn installed_cli_runs_declared_commands_without_a_tooling_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("sdk");
    fs::create_dir(&root).unwrap();
    let cli = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sdk-tooling"));
        command.current_dir(&root);
        command
    };
    let manifest = root.join("sdk-tooling.toml");
    fs::write(
        &manifest,
        format!(
            "[distribution.{}]\ncommands = [['sdk-tooling', '--version'], ['sdk-tooling', 'distribution', 'plan']]\n",
            std::env::consts::OS
        ),
    )
    .unwrap();
    let plan = cli().args(["distribution", "plan"]).output().unwrap();
    assert!(plan.status.success(), "{plan:?}");
    assert!(String::from_utf8_lossy(&plan.stdout).contains("sdk-tooling"));
    let check = cli().args(["distribution", "check"]).output().unwrap();
    assert!(check.status.success(), "{check:?}");
    assert!(String::from_utf8_lossy(&check.stdout).contains("sdk-tooling 0.1.0"));
    for (operation, expected) in [("plan", &plan), ("check", &check)] {
        let outcome = cli()
            .args(["distribution", operation, "--root", "sdk"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(outcome.status.success(), "{outcome:?}");
        assert_eq!(outcome.stdout, expected.stdout);
    }
    let consumer_help = cli().args(["rust-consumers", "--help"]).output().unwrap();
    assert!(consumer_help.status.success(), "{consumer_help:?}");
    assert!(String::from_utf8_lossy(&consumer_help.stdout).contains("--root <PATH>"));
    fs::write(&manifest, format!("[distribution.{}]\ncommands = [['sdk-tooling', '--invalid'], ['sdk-tooling', '--version']]\n", std::env::consts::OS)).unwrap();
    let failed = cli().args(["distribution", "check"]).output().unwrap();
    assert!(!failed.status.success());
    assert!(!String::from_utf8_lossy(&failed.stdout).contains("sdk-tooling 0.1.0"));
}

#[cfg(unix)]
#[test]
fn distribution_resolves_a_checkout_alias_and_requires_an_ordinary_manifest() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("sdk");
    fs::create_dir(&root).unwrap();
    let alias = temp.path().join("alias");
    symlink(&root, &alias).unwrap();
    let manifest = root.join("sdk-tooling.toml");
    fs::write(
        &manifest,
        format!(
            "[distribution.{}]\ncommands = [['sdk-tooling', '--version']]\n",
            std::env::consts::OS
        ),
    )
    .unwrap();
    let run = |operation| {
        Command::new(env!("CARGO_BIN_EXE_sdk-tooling"))
            .args(["distribution", operation, "--root", "alias"])
            .current_dir(temp.path())
            .output()
            .unwrap()
    };
    for operation in ["plan", "check"] {
        let outcome = run(operation);
        assert!(outcome.status.success(), "{outcome:?}");
    }

    fs::rename(&manifest, root.join("plan.toml")).unwrap();
    symlink("plan.toml", manifest).unwrap();
    for operation in ["plan", "check"] {
        let outcome = run(operation);
        assert!(!outcome.status.success(), "{outcome:?}");
        assert!(
            String::from_utf8_lossy(&outcome.stderr)
                .contains("Expected an ordinary sdk-tooling.toml"),
            "{outcome:?}"
        );
    }
}

#[test]
fn installed_consumer_keeps_temporary_work_outside_the_selected_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("sdk");
    fs::create_dir(&root).unwrap();
    let outcome = Command::new(env!("CARGO_BIN_EXE_sdk-tooling"))
        .args(["rust-consumers", "--root", "sdk"])
        .current_dir(temp.path())
        .env("TMPDIR", &root)
        .env("TMP", &root)
        .env("TEMP", &root)
        .output()
        .unwrap();
    assert!(!outcome.status.success());
    assert!(
        String::from_utf8_lossy(&outcome.stderr)
            .contains("External clients must be outside the SDK workspace"),
        "{outcome:?}"
    );
    assert_eq!(root.read_dir().unwrap().count(), 0);
}
