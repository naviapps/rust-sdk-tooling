# Rust SDK Tooling

SDK Tooling builds, distributes and verifies Rust SDKs. It runs repository-defined distribution
plans, checks independent Cargo clients and provides shared workflows and artifact tools.
Each SDK owns its format, lint and test commands. To use an SDK in your application, add the Cargo
packages from its installation guide.

## Use a pinned revision

Install rustup and a linker for your host. Use the Xcode command-line tools on macOS, a C toolchain
on Linux, or the Visual Studio C++ tools and Windows SDK on Windows. For Windows installation steps,
see the [Rustup MSVC prerequisites](https://rust-lang.github.io/rustup/installation/windows-msvc.html).

Put rustup's Cargo bin directory first on `PATH` for the installation and examples below. On macOS
and Linux, set it in your shell.

```sh
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
```

In Windows PowerShell, this change applies to the current terminal session.

```powershell
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$cargoBin = Join-Path $cargoHome 'bin'
$env:PATH = "$cargoBin$([IO.Path]::PathSeparator)$env:PATH"
```

In the same terminal, install SDK Tooling at the reviewed full Git commit using its declared Rust
version.

```text
rustup toolchain install 1.100.1 --profile minimal
cargo +1.100.1 install --locked --git https://github.com/naviapps/rust-sdk-tooling.git --rev FULL_TOOLING_COMMIT_SHA sdk-tooling
sdk-tooling --version
```

If your SDK declares `[tooling].revision` in `sdk-tooling.toml`, use that full commit and the Rust
version in SDK Tooling's `rust-toolchain.toml` at that commit. Follow the command reference at the
revision you install.

## Try the installed CLI

With Git installed, create a fresh directory outside any existing Cargo workspace
and initialize its repository without templates.

```text
mkdir example-sdk
cd example-sdk
git init --initial-branch=main --template=
```

Set the Rust release you installed in `rust-toolchain.toml`. Cargo uses it to create the SDK and
run its distribution plan.

```toml
[toolchain]
channel = "1.100.1"
```

Save this plan as `sdk-tooling.toml` in `example-sdk`.

```toml
[distribution.macos]
commands = [["cargo", "test", "--workspace", "--locked"]]

[distribution.windows]
commands = [["cargo", "test", "--workspace", "--locked"]]

[distribution.linux]
commands = [["cargo", "test", "--workspace", "--locked"]]
```

Initialize the SDK, generate its lockfile and run the distribution commands.

```text
cargo init --lib --vcs git
cargo generate-lockfile
sdk-tooling distribution plan
sdk-tooling distribution check
```

`plan` prints the three platform entries as JSON. `check` runs Cargo and reports the sample
library's test result. Continue with an [independent Cargo client](docs/REFERENCE.md#add-a-consumer-to-the-example)
to verify that a separate project can build and call the SDK from Git.

## Check an SDK checkout

From an SDK checkout, follow its development setup to select its Rust toolchain and developer tools.
Use its pinned `sdk-tooling` mise task when available. `plan` shows the SDK's commands for each
platform. `check` runs the commands for the current platform.

```sh
mise run sdk-tooling -- distribution plan
mise run sdk-tooling -- distribution check
```

If the SDK uses a standalone CLI, [install the pinned revision](#use-a-pinned-revision) and run the
same commands starting with `sdk-tooling`. Use [`--root`](docs/REFERENCE.md#select-a-workspace) to
select another checkout.

| Task                                                                                                  | Where to start                                                        |
| ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| Verify a Git dependency from an independent Cargo project                                             | [Rust consumers](docs/REFERENCE.md#installed-rust-consumers)          |
| Build and test Windows x64 packages and fixtures                                                      | [Windows acceptance](docs/REFERENCE.md#windows-builds-and-inspection) |
| Check Cargo registry notices                                                                          | [Registry notices](docs/REFERENCE.md#registry-notices)                |
| Configure GitHub source checks                                                                        | [Shared source workflow](docs/REFERENCE.md#shared-source-workflow)    |
| Run distribution checks in your SDK's GitHub Actions                                                  | [Distribution in your CI](docs/REFERENCE.md#distribution-in-your-ci)  |
| Dispatch distribution checks for SDKs owned by the Tooling organization                               | [Hosted distribution](docs/REFERENCE.md#hosted-distribution)          |
| Generate C headers, build or inspect an XCFramework, inspect a DLL, or verify build or release inputs | [Native artifacts and provenance](docs/NATIVE.md)                     |
| Work on SDK Tooling itself                                                                            | [Contributor setup](docs/DEVELOPMENT.md)                              |

## Windows on Arm

Use a native ARM64 Rust toolchain, the x64 Rust standard library and Visual Studio ARM64 and x64 C++
tools. See [Windows setup and acceptance](docs/REFERENCE.md#windows-builds-and-inspection) for the
required target, plan selection and fixture options.

## License

SDK Tooling is available under the [MIT License](LICENSE).
