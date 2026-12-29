# Native libraries

Pin the library used by the consumer at a reviewed full Git revision.

```toml
[dependencies]
sdk-macos-artifacts = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

Use `cargo doc --locked --no-deps -p PACKAGE` in the tooling checkout for
types and signatures. The consuming project supplies product policy and owns
the actual build and acceptance. Use [Cargo License Notices](https://crates.io/crates/cargo-license-notices)
for dependency and compiler notices.

## macOS inspection

`verify_universal_executable` checks both ARM64 and x86_64 Mach-O executable
slices from an open reader. `verify_universal_dylib` checks a universal dylib
against the caller's minimum macOS release, install name and exact symbol set.
The expected exports are raw Mach-O names including leading underscores.
`dylib_dependencies` reads the declared dylib names. The reader starts at the
beginning of the image. Use platform signature tools and the consumer's own
product ABI checks for signature and product acceptance.

The optional `source-bytes` feature exposes the compiled inspector source
for consumers that include it in a source inventory.

## Windows inspection and capture

`sdk-windows-pe` reads PE executable headers without loading the image.
Enable `msvc` to select and verify tools and libraries for an explicit native
host and target. Use `msvc::select_environment` and
`msvc::configure_cargo_target` before invoking Cargo. For Windows ARM64 hosts
building x64 targets, install the native Rust toolchain, x64 Rust standard
library and Visual Studio ARM64-hosted x64 C++ tools.

Add `sdk-windows-capture` to the project owning the Windows fixture.

```toml
[target.'cfg(windows)'.dependencies]
sdk-windows-capture = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

```rust
use sdk_windows_capture::CaptureSurface;

fn capture_fixture(left: i32, top: i32, width: i32, height: i32) -> std::io::Result<Vec<u8>> {
    let mut surface = CaptureSurface::new(width, height)?;
    surface.copy_desktop(left, top, false)?;
    Ok(surface.pixels_bgrx()?.to_vec())
}
```

Keep the surface on its creating thread. `pixels_bgrx` synchronizes GDI and
returns tightly packed top-down rows. The fourth byte has no defined alpha.
Use `print_window` only for an owned window and follow its safety contract.
The caller owns DPI, window identity, bounds and output encoding.
