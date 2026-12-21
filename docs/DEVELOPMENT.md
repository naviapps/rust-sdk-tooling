# Develop Rust SDK Tooling

[SDK Tooling usage](../README.md)

## Check a change

Clone this repository. Install mise and a Rust linker for your host, such as the Xcode command-line
tools on macOS or Visual Studio C++ tools and the Windows SDK. Review `mise.toml` before trusting
it and installing its tools from the clone root.

```sh
mise trust mise.toml
mise install
mise run check
```

`mise run check` runs dprint, Arbitre with ShellCheck on macOS and Linux, Rust formatting checks,
Clippy and workspace tests. `mise install` selects Rust, and mise loads the lint and formatting
tools for the tasks that use them. Use `mise run lint` for lint and formatting checks or
`mise run format` to apply dprint and Rust formatting. Run `cargo test --locked -p PACKAGE` for a
focused test. Use `mise run clean` to remove local Rust build outputs in this checkout.
The [repository workflow](../.github/workflows/check.yml) runs the workspace checks on macOS ARM64
and Windows x64. On Linux, it installs the CLI from the checked Git revision with the lockfile and
runs a separate sample SDK's distribution plan.

Use the [pinned Git installation](../README.md#use-a-pinned-revision) and
[sample SDK](../README.md#try-the-installed-cli) to verify the public installation and first run.

If a workflow's action dependencies change, regenerate their `actions.lock` with `gh actions-lock`,
review the resolved commits and run `gh actions-lock --verify`.

## SDK and runner integration

SDKs own their APIs, dependency declarations, fixtures and acceptance policy. Follow Cargo workspace
and package conventions. Keep installed consumer fixtures under `fixtures/consumers` and live checks
under `fixtures/acceptance`. SDKs typically ignore `.native-build` and `target` and retain original
notice inputs in `ThirdParty`. See the [command reference](REFERENCE.md) for configuration and
[native integration](NATIVE.md) for artifact and provenance helpers.

VM Job Runner owns host settings, credentials, source delivery, isolation and cleanup. Hosts own product
policy, provider calls and release authorization.
