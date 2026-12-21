# Rust SDK Tooling command reference

[Install SDK Tooling](../README.md#use-a-pinned-revision). When the SDK provides a pinned task,
replace the `sdk-tooling` prefix with `mise run sdk-tooling --`.

- [Shared source workflow](#shared-source-workflow)
- [Local distribution](#distribution-cli) and [hosted distribution](#hosted-distribution)
- [Installed Rust consumers](#installed-rust-consumers) and [Windows acceptance](#windows-builds-and-inspection)
- [Registry notices](#registry-notices)
- [Native integration libraries and standalone tools](NATIVE.md)

Run `sdk-tooling --help` to list commands, `sdk-tooling COMMAND --help` for options and
`sdk-tooling --version` to print the CLI version. The version output is a package version. To
reproduce a check, retain the Git commit used to install the CLI.

## Select a workspace

Workspace commands use the current directory by default. To select a different checkout, pass
`--root PATH` to `distribution plan`, `distribution check`, `rust-consumers`,
`windows-rust`, `registry-notices` or the workflow command `sdk-distribution hosted`. Relative roots are
resolved from the invocation directory. Put the selected SDK's pinned tools on `PATH`.

```sh
sdk-tooling distribution plan --root ../configuration-storage
sdk-tooling rust-consumers --root ../configuration-storage
```

## Shared source workflow

In an SDK's GitHub Actions workflow, call [check-sdk.yml](../.github/workflows/check-sdk.yml) at a full
Tooling commit. Define the workflow's triggers in the SDK. Commit the SDK's `Cargo.lock` and
`rust-toolchain.toml`. For macOS, also define `check-source` in `mise.toml` with your source checks.
The Windows job runs the locked x64 Cargo workspace tests.

```yaml
jobs:
  source:
    uses: naviapps/rust-sdk-tooling/.github/workflows/check-sdk.yml@FULL_TOOLING_COMMIT_SHA
```

| Input                   | Options                                                                                                                                                    |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `platform`              | `all` (default), `macos` or `windows`. Windows runs x64 workspace tests.                                                                                   |
| `macos-versions`        | JSON array containing `"26"`, `"27"` or both. Defaults to `'["27"]'`.                                                                                      |
| `macos-rust-only`       | Defaults to `false` (install the SDK's mise tools). Set `true` to install only the Rust toolchain and components from the SDK's `rust-toolchain.toml`.     |
| `macos-fetch-host-only` | Defaults to `false` (fetch dependencies for all targets). Set `true` when `check-source` builds for the host target and uses only its dependency metadata. |

Pushes and pull requests also check documentation links. To reuse that check, call
[check-docs.yml](../.github/workflows/check-docs.yml) at a full Tooling commit. Configure any
formatting checks in the SDK's own checkout.

## Distribution CLI

```sh
sdk-tooling distribution plan [--root PATH]
sdk-tooling distribution check [--root PATH] [--platform macos|windows|linux]
```

`plan` validates and prints all declared commands as JSON. `check` runs the current host's commands
in order from the SDK root and stops on the first failure. `--platform` asserts the current host
matches the requested platform.

Adapt the [first-run Cargo plan](../README.md#try-the-installed-cli) to your SDK's workspace.
Add a nonempty array of literal argument arrays for each platform you support. The executable
`sdk-tooling` resolves to the CLI running the plan. Other commands use the caller's `PATH`. Tooling
replaces `{temp}` in arguments with a scratch directory outside the checkout and removes it after the
check. Fetch dependencies before running offline commands. To add `["sdk-tooling", "rust-consumers"]`,
first declare a [consumer plan](#installed-rust-consumers) and provide its fixture.
The [hosted dispatcher](#hosted-distribution) builds the CLI from `[tooling].revision`. See a
[complete SDK plan](https://github.com/naviapps/configuration-storage/blob/main/sdk-tooling.toml).

### Distribution in your CI

To run the macOS plan in your SDK's own GitHub Actions workflow, use a job with `runs-on: macos-26`.
Set `fetch-depth: 0` on the SDK checkout step if the plan runs
[`rust-consumers`](#installed-rust-consumers). Select the SDK's Rust toolchain and install any
tools the plan uses. Set up the CLI with the [pinned installation command](../README.md#use-a-pinned-revision),
then run this step from the SDK checkout.

```yaml
- name: Check SDK distribution
  run: sdk-tooling distribution check --platform macos
```

## Consumer verification

### Installed Rust consumers

Put Git and the SDK's installed Rust toolchain on `PATH`. Use a clean Git checkout with a committed
`Cargo.lock`, consumer declaration, fixture and `rust-toolchain.toml`. Pin the channel to a full Rust
release number. The default Git source is the SDK checkout and requires complete history. For a
shallow checkout, run `sdk-tooling rust-consumers --git-source PATH` with a full local Git source
containing the same commit.

Tooling creates an independent Cargo client for the SDK packages, resolves the SDK from an exact
local Git mirror and runs the SDK-owned fixture with an absolute, empty data directory as its first
argument. Relative paths for `--git-source`, `--git-dependency-source` and `--evidence` start at the
selected SDK root.

For a single `[checks.rust_consumers]` declaration, run:

```sh
sdk-tooling rust-consumers
```

For `[checks.rust_consumers.applications]`, select that plan by name:

```sh
sdk-tooling rust-consumers --plan applications --evidence ../evidence/applications.json
```

| Option                                   | Use                                                                                                                                                                                                                                                                           |
| ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--plan NAME`                            | Select the matching named declaration and fixture.                                                                                                                                                                                                                            |
| `--revision SHA`                         | Require the full 40-character commit at clean `HEAD`. Defaults to `HEAD`.                                                                                                                                                                                                     |
| `--git-source PATH`                      | Supply a local Git source for the producer. Defaults to the SDK checkout.                                                                                                                                                                                                     |
| `--git-dependency-source HTTPS_URL=PATH` | Repeat to supply local mirrors for the complete set of additional locked Git sources.                                                                                                                                                                                         |
| `--git-dependencies-from-lock`           | Discover additional Git mirrors from the locked producer workspace. Fetch with `cargo fetch --locked` first. Omit a target filter if the fixture's lock graph includes sources for other targets or features. A VM Job Runner source manifest can supply the mirrors instead. |
| `--windows-architecture arm64\|x64`      | On Windows, verify the native Rust compiler, target standard library, MSVC tools and fixture PE architecture before execution. Use x64 on ARM64 for x64 emulation.                                                                                                            |
| `--evidence PATH`                        | Write a new JSON report at a path outside the SDK. See [retained evidence](#retained-evidence).                                                                                                                                                                               |

For one plan, declare `[checks.rust_consumers]` and put the fixture under
`fixtures/consumers/rust/src/`. For several plans, use `[checks.rust_consumers.NAME]` and
`fixtures/consumers/rust/NAME/src/` and select one with `--plan NAME`. A plan name starts with a
lowercase ASCII letter and uses lowercase letters, digits and hyphens. This named plan checks the
Desktop Automation applications packages.

```toml
[checks.rust_consumers.applications]
git_url = "https://github.com/naviapps/desktop-automation.git"
rust_packages = [
  "desktop-applications",
  "desktop-applications-macos",
  "desktop-applications-windows",
]
```

Use `src/main.rs` for a single binary. An optional `Cargo.toml.in` defines the fixture's package,
workspace, features and targets. Set `default-run` to select the fixture binary if there is more than
one. Tooling generates the dependency table. See the
[Desktop Automation plans](https://github.com/naviapps/desktop-automation/blob/main/sdk-tooling.toml).

#### Add a consumer to the example

In the [sample SDK](../README.md#try-the-installed-cli), append this declaration to
`sdk-tooling.toml`.

```toml
[checks.rust_consumers]
git_url = "https://example.org/team/example-sdk.git"
rust_packages = ["example-sdk"]
```

For your own SDK, set `git_url` to the HTTPS Git URL clients use. In the sample, Tooling uses that
URL as the package source identity and fetches the commit from the local checkout.

Save the fixture at `fixtures/consumers/rust/src/main.rs`. It calls the library template's public API.

```rust
fn main() {
    assert_eq!(example_sdk::add(2, 3), 5);
}
```

Commit the sample SDK from the newly initialized repository. Stage the example files explicitly so
the fixture and lockfile are included when global Git ignore rules match them. The example commit
uses its local hook path and an example identity. On success, the CLI prints the exact SDK commit
and tree.

```text
git add --force .gitignore Cargo.toml Cargo.lock rust-toolchain.toml sdk-tooling.toml src/lib.rs fixtures/consumers/rust/src/main.rs
git -c core.hooksPath=.git/hooks -c "user.name=SDK Example" -c user.email=sdk-example@example.invalid -c commit.gpgSign=false commit -m "Add SDK consumer fixture"
sdk-tooling rust-consumers
```

#### Git and registry Rust packages

Use canonical HTTPS URLs and full immutable revisions for Git dependencies reachable from the selected
packages in `Cargo.lock`. Tooling checks each source's exact revision, tree and manifest identity from
the isolated client. Select local delivery with the Git options above when the SDK uses additional
Git dependencies. The client's lock covers all targets. Cargo fetches registry archives into the
client's fresh Cargo home for the platform being verified.

| Declaration                                                                     | Purpose                                                                                                             |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `rust_git_dependencies = ["support-crate"]`                                     | Add a direct Git dependency to the fixture. Its pin must match the SDK's `workspace.dependencies` and `Cargo.lock`. |
| `rust_registry_dependencies = { serde = ["derive"] }`                           | Add direct crates.io dependencies with their exact version from the SDK's lockfile and the given features.          |
| `rust_excluded_package_affixes = [{prefix = "example-", suffix = "-internal"}]` | Assert that the normal dependency graph contains no package matching both the prefix and suffix.                    |

Use `[checks.rust_consumers.rust_modes.MODE]` for feature matrices, or
`[checks.rust_consumers.PLAN.rust_modes.MODE]` in a named plan. Each mode declares the expected SDK
`packages`, optional `features`, `required_packages`, `excluded_packages`, `required_features` and
`excluded_features`. List package names in arrays and map package names to arrays for the feature
assertions. Tooling checks the normal dependency graph and runs each mode using the same mirror and
lock with `--no-default-features`. See the
[Pointer Gestures mode declarations](https://github.com/naviapps/pointer-gestures/blob/main/sdk-tooling.toml).

#### Retained evidence

Use a new `--evidence` filename on every attempt. The report, Cargo lock and metadata sidecars refuse
existing paths or links. The report preserves completed modes and failure details if a later mode
fails. The disposable client is removed. Use a native worker for results on that platform.

## Windows builds and inspection

Run on native Windows x64 or Windows 11 ARM64 with Git, the SDK's pinned native Rust toolchain and
Clippy on `PATH`, Visual Studio Build Tools with the C++ tools and Windows SDK, and the
`x86_64-pc-windows-msvc` Rust target installed. On ARM64 install both ARM64 and x64 C++ tools and use
an ARM64 Rust compiler. Select the SDK's toolchain before installing its x64 target or running
acceptance.

```powershell
rustup target add x86_64-pc-windows-msvc
```

For a single `[checks.windows_rust]` declaration, run:

```powershell
sdk-tooling windows-rust
```

For `[checks.windows_rust.window-management]`, select that plan by name. Add `--desktop` when the plan
declares a desktop fixture and the worker supports it:

```powershell
sdk-tooling windows-rust --plan window-management --desktop
```

The check runs a locked Cargo fetch, offline Clippy and tests for x64, and the declared fixture build
and execution when selected. It uses a clean commit or a runner-captured source and verifies x64 fixture binaries.

| Option             | When to use it                                                                                                                                                 |
| ------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--plan NAME`      | Select `[checks.windows_rust.NAME]`. Use the same naming rules as for the Rust consumer.                                                                       |
| `--desktop`        | Execute a declared desktop report fixture or desktop probes. Use an owned interactive Windows worker for probes or a plan with `allow_hosted_desktop = false`. |
| `-- ARGS…`         | Pass literal arguments to a declared single executable. That fixture owns its argument and execution policy.                                                   |
| `--workspace-only` | Skip a declared independent Git consumer, only outside GitHub Actions with an owned source capture that provides its commit and workspace fingerprint.         |

Use `[checks.windows_rust]` for a single plan or a table per named plan. `name` is the receipt name
and uses the same lowercase ASCII naming rules as the plan. `check` and `build` are nonempty Cargo
argument arrays for Clippy and tests, and for the explicit fixture build. Declare one fixture type.

- `executable` for a single `.exe`. To opt into a fixture mode, pass its arguments after
  `--`, as in `sdk-tooling windows-rust -- --verify`.
- `controller` and `target` for two `.exe` files in one build directory. Set `desktop_report = true`
  to run the controller only with `--desktop`. The controller receives the target executable path
  and the desktop output directory and must write `result.json` with `status = "passed"` there.
  Without the report option the controller always runs and receives only the target path.
- `desktop_probes` mapping `.exe` paths in one build directory to literal argument arrays. These
  probes build with `--desktop` and run in declaration order on an owned non-hosted worker.

Choose executable paths relative to the x64 target directory, such as `release/my-fixture.exe`.
The Desktop Automation checkout configures its window management fixtures this way.

```toml
[checks.windows_rust.window-management]
name = "window-management-windows"
check = ["--package=window-management", "--package=window-management-windows"]
build = ["--package=window-management-windows", "--examples"]
controller = "debug/examples/window-acceptance-controller.exe"
target = "debug/examples/window-acceptance-target.exe"
desktop_report = true
rust_consumer = true
```

| Optional setting       | Behavior                                                                                                              |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `rust_consumer`        | Runs the independent x64 Rust fixture. A named Windows plan selects the Rust consumer plan of the same name.          |
| `static_crt`           | Builds the fixture with a static C runtime.                                                                           |
| `disable_incremental`  | Disables incremental Cargo builds for the acceptance.                                                                 |
| `detached_source`      | Runs Cargo from a shallow detached checkout of the exact committed SDK. Requires a clean Git checkout.                |
| `input_packages`       | Records hashes of Rust inputs under the listed SDK-relative package paths.                                            |
| `git_dependencies`     | Verifies selected workspace Git dependency pins against locked Cargo metadata.                                        |
| `acceptance`           | Adds SDK-owned acceptance descriptions to the receipt.                                                                |
| `allow_hosted_desktop` | Set `false` to require an owned worker for the desktop report fixture. Desktop probes always require an owned worker. |

Each attempt gets its own receipt directory. The SDK should ignore `.native-build/` if it uses the
default receipt directory in the checkout. `RUNNER_TEMP` selects `RUNNER_TEMP/sdk-acceptance`.
When it is unset, an absolute `VM_JOB_RUNNER_ARTIFACTS_DIR` takes precedence over `.native-build`.
The command prints the accepted receipt path. To inspect an existing DLL, use the
[PE helper](NATIVE.md#windows-dlls-and-capture).

## Registry notices

From a Cargo workspace, fetch the locked dependencies before selecting workspace packages and Rust
targets to check.

```sh
cargo fetch --locked
sdk-tooling registry-notices --package example-sdk --target aarch64-apple-darwin --target x86_64-pc-windows-msvc
```

Repeat `--package` and `--target` to check the combined default-feature normal and build dependency
graph. The command checks the original notices, lockfile checksums and corresponding archives with
locked offline Cargo metadata. See [upstream notice inputs](NATIVE.md#upstream-notices) for crates
whose archives lack the original notice. The
[`verify_git_package_notices` library API](../crates/cargo/src/git_build.rs) captures original
notices from locked Git checkouts.

## Hosted distribution

Maintainers with write access to SDK Tooling can dispatch
[check-sdk-distribution.yml](../.github/workflows/check-sdk-distribution.yml) for SDK repositories
with the same GitHub owner as SDK Tooling. Use a full lowercase commit SHA on the SDK's `main`
branch. Each declared platform runs independently using the producer pin in the SDK's committed
`sdk-tooling.toml`. SDKs hosted under other owners can run the same plans in
[their own CI](#distribution-in-your-ci).

```sh
gh workflow run check-sdk-distribution.yml --repo naviapps/rust-sdk-tooling \
  --field sdk=configuration-storage --field revision=CONFIGURATION_STORAGE_FULL_SHA
```

To run a batch of up to 64 unique SDK revisions, supply only `requests` as a JSON array of `sdk` and
`revision` pairs. The example runs two SDKs in one batch.

```sh
gh workflow run check-sdk-distribution.yml --repo naviapps/rust-sdk-tooling \
  --field 'requests=[{"sdk":"configuration-storage","revision":"CONFIGURATION_STORAGE_FULL_SHA"},{"sdk":"pointer-gestures","revision":"POINTER_GESTURES_FULL_SHA"}]'
```

Find the run with `gh run list --repo naviapps/rust-sdk-tooling --workflow check-sdk-distribution.yml`.
Use `gh run view RUN_ID --repo naviapps/rust-sdk-tooling` for jobs and results. Windows jobs upload
`RUNNER_TEMP/sdk-acceptance` when present. Use `gh run download RUN_ID --repo naviapps/rust-sdk-tooling`
for available artifacts. See [Windows acceptance](#windows-builds-and-inspection) for desktop fixtures
that require an owned interactive worker.

### Workflow command entry points

Hosted workflows invoke these commands through `sdk-distribution`. The dispatcher builds the
`sdk-tooling` CLI from the SDK's declared producer revision.

```text
hosted-plan --sdk SDK --revision SHA [--tooling-repository OWNER/REPO]
hosted-plan --requests JSON [--tooling-repository OWNER/REPO]
hosted PLATFORM SDK SHA --tooling PATH [--root PATH] [--tooling-repository OWNER/REPO]
```

`hosted-plan` checks the requested commits against repository `main` and writes the platform matrix
to the file named by `GITHUB_OUTPUT`. `hosted` runs a matrix entry on its matching host. It needs the
exact SDK checkout (`--root`) and its pinned SDK Tooling checkout (`--tooling`). Relative `--tooling`
paths start at the invocation directory. `--tooling-repository` defaults to `GITHUB_REPOSITORY` and
determines the SDK's GitHub organization. Use `sdk-tooling distribution plan` and
`sdk-tooling distribution check` for an existing local SDK checkout.
