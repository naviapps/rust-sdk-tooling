use super::{AdmittedPlan, Fixtures, inputs::FixtureInventory};
use sdk_windows_pe::msvc::Environment;
use std::{path::Path, process::Command};

pub(super) fn fixture(
    admitted: &AdmittedPlan,
    inventory: &FixtureInventory,
    index: usize,
    output: Option<&Path>,
    environment: &Environment,
) -> Option<Command> {
    let command = |program: &Path, cwd: &Path| {
        let mut command = Command::new(program);
        command.current_dir(cwd).env_clear().envs(environment);
        command
    };
    let command = match (&admitted.plan.fixtures, index) {
        (Fixtures::Single { arguments, .. }, 0) => {
            let mut command = command(&inventory.paths[0], &inventory.directory);
            command.args(arguments);
            command
        }
        (Fixtures::Pair { execute: true, .. }, 0) => {
            let cwd = if output.is_some() {
                &inventory.directory
            } else {
                &admitted.root
            };
            let mut command = command(&inventory.paths[0], cwd);
            command.arg(&inventory.paths[1]);
            if let Some(output) = output {
                command
                    .arg(output.join("desktop"))
                    .env("VM_JOB_RUNNER_ARTIFACTS_DIR", output);
            }
            command
        }
        (Fixtures::Probes { run }, index) => {
            let probe = run.get(index)?;
            let mut command = command(&inventory.paths[index], &admitted.root);
            command.args(&probe.arguments);
            command
        }
        _ => return None,
    };
    Some(command)
}
