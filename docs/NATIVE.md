# Native libraries

Pin the library used by the consumer at a reviewed full Git revision.

```toml
[dependencies]
sdk-macos-artifacts = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

From the tooling checkout, build the API reference with optional features.
The capture library requires a Windows target. On a non-Windows host, install
the target for the pinned toolchain first.

```sh
rustup target add x86_64-pc-windows-msvc
cargo doc --workspace --all-features --locked --no-deps --target x86_64-pc-windows-msvc
```

Open `target/x86_64-pc-windows-msvc/doc/sdk_windows_capture/index.html` for
capture or `sdk_windows_pe/msvc/index.html` under the same documentation root
for MSVC selection. For just the Mach-O reader, run
`cargo doc --locked --no-deps --all-features -p sdk-macos-artifacts`.

The consuming project supplies product policy and owns
the actual build and acceptance. Use [Cargo License Notices](https://crates.io/crates/cargo-license-notices)
for dependency and compiler notices.

## Migration from the CLI and framework APIs

Compare the features and calls in your build scripts with the table before
changing a Git revision. A matching `0.1.0` version alone does not identify
the API. Keep the existing pin until the replacement checks pass on the
same release fixtures.

| Previous dependency                                   | Migration                                                                                                                           |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `sdk-tooling distribution check`                      | Run the SDK's own locked build, test and independent consumer commands on each supported host.                                      |
| `inspect_signed_framework`, `FrameworkContract`       | Supply the reviewed symbol set to `verify_universal_dylib`. Check the header ABI and bundle signature separately.                   |
| `assemble_xcframework`, `xcresult`, `C_HEADER_SOURCE` | The application owns framework assembly, test evidence and header inputs. Remove the `xcresult` feature after moving its callers.   |
| `verify_dll`                                          | Keep a DLL verifier for exports, imports and runtime policy. `executable_header` only reads the machine and optional-header offset. |

For projects using only `executable_machine`, `executable_header`,
`verify_universal_executable` or `dylib_dependencies`, keep the existing
calls. Update the full revision in the manifest, inspect the resulting
`Cargo.lock` diff and run the consumer's locked tests. If an SDK still uses
the older distribution workflow, keep its tooling revision separate from
the native library dependency.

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
