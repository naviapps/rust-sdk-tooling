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

The default PE reader works on any host. Enable the `msvc` feature to select
build tools. Place `sdk-windows-capture` under `[target.'cfg(windows)'.dependencies]`.
Keep the application's `Cargo.lock` alongside its manifest.

See [Native libraries](docs/NATIVE.md) for interfaces and [Development](docs/DEVELOPMENT.md)
for contributor checks. The libraries are available under the [MIT License](LICENSE).
