use super::{AdmittedPlan, Fixtures, inputs::FixtureInventory};
use crate::Result;
use std::path::{Path, PathBuf};

enum Argument {
    Literal(String),
    Path { path: PathBuf },
}

impl From<&str> for Argument {
    fn from(value: &str) -> Self {
        Self::Literal(value.into())
    }
}

impl From<&Path> for Argument {
    fn from(path: &Path) -> Self {
        Self::Path { path: path.into() }
    }
}

pub(super) struct Command {
    argv: Vec<Argument>,
    cwd: PathBuf,
    artifacts_dir: Option<PathBuf>,
}

impl Command {
    pub(super) fn run(self, environment: &sdk_windows_pe::msvc::Environment) -> Result<()> {
        let mut argv = self.argv.into_iter().map(|arg| match arg {
            Argument::Literal(value) => std::ffi::OsString::from(value),
            Argument::Path { path } => path.into_os_string(),
        });
        let program = argv.next().ok_or("Missing Windows fixture executable")?;
        let mut command = std::process::Command::new(program);
        command
            .args(argv)
            .current_dir(self.cwd)
            .env_clear()
            .envs(environment);
        if let Some(output) = self.artifacts_dir {
            command.env("VM_RUNNER_ARTIFACTS_DIR", output);
        }
        super::driver::run(&mut command)
    }

    fn new(program: &Path, cwd: &Path) -> Self {
        Self {
            argv: vec![program.into()],
            cwd: cwd.into(),
            artifacts_dir: None,
        }
    }
}

pub(super) fn fixture(
    admitted: &AdmittedPlan,
    inventory: &FixtureInventory,
    index: usize,
    output: Option<&Path>,
) -> Result<Option<Command>> {
    let fixtures = &admitted.plan.fixtures;
    let requires_output = matches!(
        fixtures,
        Fixtures::Pair {
            desktop_report: true,
            ..
        }
    );
    if requires_output != output.is_some() {
        return Err("Windows Rust fixture evidence must match the admitted plan".into());
    }
    let command = match (fixtures, index) {
        (Fixtures::Single { arguments, .. }, 0) => {
            let mut command = Command::new(&inventory.paths[0], &inventory.directory);
            command
                .argv
                .extend(arguments.iter().map(|argument| argument.as_str().into()));
            command
        }
        (Fixtures::Pair { execute: true, .. }, 0) => {
            let cwd = if output.is_some() {
                &inventory.directory
            } else {
                &admitted.root
            };
            let mut command = Command::new(&inventory.paths[0], cwd);
            command.argv.push(inventory.paths[1].as_path().into());
            if let Some(output) = output {
                command.argv.push(output.join("desktop").as_path().into());
                command.artifacts_dir = Some(output.into());
            }
            command
        }
        (Fixtures::Probes { run }, index) => {
            let Some(probe) = run.get(index) else {
                return Ok(None);
            };
            let mut command = Command::new(&inventory.paths[index], &admitted.root);
            command.argv.extend(
                probe
                    .arguments
                    .iter()
                    .map(|argument| argument.as_str().into()),
            );
            command
        }
        _ => return Ok(None),
    };
    Ok(Some(command))
}
