# Rust SDK Tooling

Rust libraries for native binary inspection, Windows build-tool selection and
owned-desktop capture. SDKs and applications own their build, acceptance and
distribution policy.

| Crate                 | Purpose                                                       |
| --------------------- | ------------------------------------------------------------- |
| `sdk-macos-artifacts` | Inspect universal Mach-O executables, dylibs and dependencies |
| `sdk-windows-pe`      | Read PE headers and optionally select and verify MSVC tools   |
| `sdk-windows-capture` | Capture pixels from an owned Windows desktop or window        |

Use Rust 1.99.1 or later. Add only the library you use and replace
`FULL_TOOLING_COMMIT_SHA` with a reviewed full Git revision.

```toml
[dependencies]
sdk-windows-pe = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

Read a Windows executable's machine type on any host with the default features.

```rust
fn main() -> std::io::Result<()> {
    let image = std::fs::File::open("app.exe")?;
    println!("{:#06x}", sdk_windows_pe::executable_machine(image)?);
    Ok(())
}
```

Enable `msvc` for build-tool selection. See [Native libraries](https://github.com/naviapps/rust-sdk-tooling/blob/main/docs/NATIVE.md)
for Mach-O inspection and Windows-only capture. Commit the application's `Cargo.lock` with its manifest.

## Upgrading an existing checkout

If your build installs the `sdk-tooling` CLI or uses its shared workflows,
keep the revision in your SDK's `sdk-tooling.toml` and follow the README at
that commit. The library-only workspace drops the CLI and distribution plan.
Move build and consumer checks into the SDK before updating that pin.
See [Migration from the CLI and framework APIs](https://github.com/naviapps/rust-sdk-tooling/blob/main/docs/NATIVE.md#migration-from-the-cli-and-framework-apis)
for the changes to binary verification.

See [Development](https://github.com/naviapps/rust-sdk-tooling/blob/main/docs/DEVELOPMENT.md)
for contributor checks. The libraries are available under the [MIT License](LICENSE).
