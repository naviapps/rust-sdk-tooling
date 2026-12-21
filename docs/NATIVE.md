# Native artifacts and provenance

[SDK command reference](REFERENCE.md)

Pin the library you need as a Cargo Git dependency at a reviewed full commit, as shown here for
macOS inspection. Use this guide at the revision you pin.

```toml
[dependencies]
sdk-macos-artifacts = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

The application defines the product, ABI, supported targets, receipts and publication. When a product
receipt needs to replay verification with exact source bytes, retain the relevant entries from the
[native source catalog](../resources/native-sources.json) at the same pin. Use an ordinary Cargo
Git dependency for linked code.

| Task                                                          | Crate or command                                                                     |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Generate a C header and module map from Rust                  | [sdk-c-declarations](#generated-c-declarations)                                      |
| Assemble or verify a universal macOS framework                | [sdk-macos-artifacts](#macos-assembly-and-inspection)                                |
| Verify a saved XCTest result bundle                           | [sdk-macos-artifacts with the `xcresult` feature](#xctest-results)                   |
| Inspect a DLL, select MSVC tools or capture a Windows fixture | [sdk-windows-pe and sdk-windows-capture](#windows-dlls-and-capture)                  |
| Verify and collect original dependency or compiler notices    | [sdk-cargo](#upstream-notices) and [sdk-rust-runtime-notices](#rust-runtime-notices) |

To install a standalone helper, substitute its Cargo package name in the
[pinned install command](../README.md#use-a-pinned-revision). The Cargo package and binary share a
name for `sdk-c-declarations`, `sdk-macos-artifacts`,
`sdk-windows-pe`, `sdk-cargo` and `sdk-rust-runtime-notices`.

Run the installed helper from the directory required by its command. From a Tooling checkout,
use `cargo run --locked -p PACKAGE --bin BINARY -- ARGS` to run the same helper, or
`cargo doc --locked --no-deps -p PACKAGE --open` to browse library types and signatures. Enable any
optional library features used by the caller.

## Generated C declarations

Set `default-features = false` in the Cargo dependency to use the Rust library on its own.
The default `cli` feature enables the standalone command and its JSON format.

[`sdk-c-declarations`](../crates/c-declarations/src/lib.rs) takes a `Product` with its FFI crate path,
Cargo package, module name, C symbol prefix and umbrella-header setting. Call
`render_declarations(root, cbindgen, product, &environment)` from Rust. Pass the generator path as
`Some(path)` with a `PathBuf`, or pass `None` to look up `cbindgen` on the child environment's `PATH`
and verify its version against the `"cargo:cbindgen"` entry in `[tools]` in the workspace's
`mise.toml`. The child environment is a `BTreeMap<OsString, OsString>`.

For the CLI, save a product object in `product.json` for `render` and an array of such objects in
`products.json` for `stage`.

```json
{
  "ffi": "crates/example-ffi",
  "package": "example-ffi",
  "module": "ExampleFFI",
  "prefix": "example_",
  "umbrella": true
}
```

```sh
sdk-c-declarations render --root /path/to/sdk --cbindgen /path/to/cbindgen < product.json
sdk-c-declarations stage --root /path/to/sdk --cbindgen /path/to/cbindgen < products.json
```

`render` produces JSON with `header` and `module_map` from `cbindgen.toml` and `src/lib.rs` in the FFI
crate. `stage` writes the generated files in each FFI crate. It also handles `cbindgen-windows.toml`
and `src/windows.rs` when the Windows config is present. Omit `--cbindgen` to use the workspace's
mise pin and a matching executable on `PATH`. If the cbindgen configuration enables dependency
parsing, put Cargo on `PATH` and generate or update `Cargo.lock` first. `stage --verify` compares the
generated portable declarations with the bundled ones under `Artifacts/MODULE.xcframework` before
it writes staged files.

## macOS assembly and inspection

On macOS with Xcode, call [`assemble_xcframework`](../crates/macos-artifacts/src/lib.rs) with the
verified arm64 and x86_64 dylibs, a module name, `FrameworkMembers`, and the selected child process
environment. The members contain named header bytes, the module map, plist and notices. Supply a new
output path and absolute ordinary staging and output parent directories. The helper combines and
strips the slices, signs the versioned framework ad hoc and packages it as an XCFramework.

Call `inspect_signed_framework` with the framework, its library and C header, a `FrameworkContract`
and the expected ABI. It verifies the universal slices' minimum OS, install name and C exports, then
verifies the bundle signature. For an app binary, pass an open file to `verify_universal_executable`
to check its arm64 and x86_64 Mach-O executable slices. Use the platform's code signature verifier
for signature and trust checks. `dylib_dependencies` reads declared Mach-O dylib dependencies. Enable
`source-bytes` to compare linked inspector inputs with sources kept in a product receipt.

The standalone `sdk-macos-artifacts` helper can assemble a framework or verify its ABI.

```text
--assemble-xcframework OUTPUT WORK MODULE ARM64 X86_64 [HEADER ...]
--inspect-c-header LIBRARY MINIMUM_MACOS INSTALL_NAME PREFIX ABI_MACRO
--inspect-signed-framework LIBRARY MINIMUM_MACOS INSTALL_NAME PREFIX ABI_MACRO FRAMEWORK EXPECTED_ABI
```

The inspector modes read the UTF-8 C header from stdin and return the ABI version on stdout. Pass an
empty string as `EXPECTED_ABI` to derive the version from the header. For assembly, `HEADER` entries
are canonical relative names. Stdin contains each header in order, then the module map, plist and
notices, with each member's bytes preceded by an unsigned 64-bit little-endian length. Keep the
product's own input and artifact inventory and verify the staged and published bytes agree.

### XCTest results

Enable `xcresult` on `sdk-macos-artifacts` and call `xcresult::verify_bundle` to read a saved bundle
with Xcode's `xcresulttool`. The run must contain a passing test and zero failures. Supply literal
`TARGET`, `TARGET/SUITE` or `TARGET/SUITE/METHOD` selectors to check that they appear and set
`require_passed_methods` to check that each selected method passed. Let Xcode expand wildcard and
parameterized selections when it runs the tests. Use `xcresult::verify` with a custom result reader.

## Windows DLLs and capture

[`sdk-windows-pe`](../crates/windows-pe/src/lib.rs) checks PE files without loading them. From Rust,
call `verify_dll(path, machine, expected_exports, require_static_crt)` to verify a DLL's target and
exact exports and read its imports. Use `executable_header` or `executable_machine` to read the
COFF header when you only need the machine or optional header offset.

The CLI takes a list of NUL-terminated UTF-8 export names or a C header from stdin.

```sh
sdk-windows-pe example.dll 8664 < expected-exports.bin
sdk-windows-pe --inspect-c-header example.dll 8664 example_ --require-static-crt < example.h
```

Use `8664` for x64 and `aa64` for ARM64. The first form prints NUL-terminated imports. The header form
prints the portable and optional Windows ABI fields, exports and imports as NUL-delimited fields.
The trailing `--require-static-crt` is available for both forms and rejects imports requiring a
separately installed VC/UCRT runtime.

Enable the `msvc` feature to discover the native host and validate Visual Studio tools and libraries.
Use [`msvc::select_environment` and `msvc::configure_cargo_target`](../crates/windows-pe/src/msvc.rs)
with the intended host, target and child environment before invoking Cargo. See
[Windows acceptance](REFERENCE.md#windows-builds-and-inspection) for host requirements.

Add [`sdk-windows-capture`](../crates/windows-capture/src/lib.rs) directly to the Cargo project
that owns the Windows fixture.

```toml
[target.'cfg(windows)'.dependencies]
sdk-windows-capture = { git = "https://github.com/naviapps/rust-sdk-tooling.git", rev = "FULL_TOOLING_COMMIT_SHA" }
```

Use the fixture's physical screen bounds to copy its pixels within an owned desktop session.
Keep the surface on its creating thread.

```rust
use sdk_windows_capture::CaptureSurface;

fn capture_fixture(left: i32, top: i32, width: i32, height: i32) -> std::io::Result<Vec<u8>> {
    let mut surface = CaptureSurface::new(width, height)?;
    surface.copy_desktop(left, top, false)?;
    Ok(surface.pixels_bgrx()?.to_vec())
}
```

`pixels_bgrx` synchronizes GDI and returns tightly packed top-down rows. The fourth byte has no
defined alpha. To ask an owned window to draw into the surface, use `print_window` and follow its
safety contract. The caller owns DPI, bounds, window identity and output encoding.

## Upstream notices

Use [`sdk-cargo`](../crates/cargo/src/lib.rs) to select a locked dependency graph
and verify the sources and notices that go into the distribution.

- `acquire_locked_graph` runs locked offline Cargo metadata for the selected workspace package names
  and targets with a caller-provided environment. `select_locked_graph_from_metadata` verifies an
  existing metadata snapshot against the same lockfile. Both select normal and build dependencies.
- `verify` compares locked registry archives and unpacked sources. `verify_with_notice_scope` with
  `NoticeScope::IncludeNested` includes nested vendor notices. `verify_with_retained_notices` checks
  separately retained originals. `capture_notices` returns the verified originals and notice index
  for distribution.
- `verify_git_build_sources_with_environment` checks corresponding Git build sources and returns
  inputs for compiler path remapping. Recheck them before publication.
- Enable `consumer-checks` to call `run_consumer(root, options)` or `check_windows_rust(root, options)`
  with the SDK root in Rust. The feature enables the same checks as
  [`rust-consumers`](REFERENCE.md#installed-rust-consumers) and
  [`windows-rust`](REFERENCE.md#windows-builds-and-inspection), including MSVC inspection support.

When an exact crate archive lacks the original notice, retain the original from the archive's Git
commit or a separately pinned authoritative source. Document its provenance. Put the file under
`ThirdParty/RegistryUpstream/`. Record its lock checksum, commit and file digest in
`ThirdParty/registry-upstream-notices.json`.

```json
{
  "example-1.2.3": {
    "source": "registry+https://github.com/rust-lang/crates.io-index",
    "checksum": "<Cargo.lock checksum>",
    "gitSha": "<archive git.sha1>",
    "files": {
      "example/LICENSE": "<SHA-256 of the original bytes>"
    }
  }
}
```

An archived notice takes precedence. Remove stale records and files when the graph changes. Run
[`sdk-tooling registry-notices`](REFERENCE.md#registry-notices) for the usual workspace check.

The standalone `sdk-cargo` helper supports applications that already have package identities
or Cargo metadata. Run it from the workspace root using the operation you need.

| Command                                            | Interface                                                                                                                                                                                                                      |
| -------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `sdk-cargo < packages.json`                        | Verify the locked notices including originals retained under `ThirdParty`. Input is an array of package objects with `name`, `version`, `source` and `manifest_path`.                                                          |
| `sdk-cargo capture NOTICE_DIR < packages.json`     | Verify the same selection with a workspace-relative notice directory and return JSON maps of generated and retained files with hex-encoded bytes.                                                                              |
| `sdk-cargo verify-selected-notices < request.json` | Verify a selected graph from a [graph request](../crates/cargo/src/graph.rs). Supply a `selections` array with one `roots` and `targets` entry, and either Cargo metadata by target or a `cargo_metadata` command environment. |

### Read exact Git source bytes

Use `committed_git::read` with the full commit ID for the input you want to preserve.
`head_revision` resolves the current commit once if a workflow starts from HEAD.
Paths are literal, repository-relative UTF-8. A selection can include a subtree
and name any permitted executable files. Reads use the local object database
and are limited to a 4 MiB file inventory and a 32 MiB blob batch.

```rust
use sdk_cargo::{Result, committed_git};
use std::{collections::BTreeSet, path::Path};

fn read_manifest(repository: &Path, revision: &str) -> Result<Vec<u8>> {
    let selection = committed_git::Selection {
        required: BTreeSet::from(["Cargo.toml"]),
        source_tree: None,
        executable: BTreeSet::new(),
        blob_sizes: 1..=64 * 1024,
    };
    let mut files = committed_git::read(Path::new("git"), repository, revision, selection)?;
    files
        .remove("Cargo.toml")
        .ok_or_else(|| "Missing manifest".into())
}
```

## Rust runtime notices

[`sdk-rust-runtime-notices`](../crates/rust-runtime-notices/src/lib.rs) verifies the compiler report, sysroot and
`COPYRIGHT-library.html` against a retained Rust release. If the product has a `ThirdParty/Rust`
snapshot, it must be complete. Otherwise a matching [bundled snapshot](../resources/rust-notices/)
is selected from `rust-toolchain.toml`. Use `read_retained_in`, `read_bundled_manifest`,
`read_compiler_with_environment` and `verify_library_notice` when reading compiler evidence in Rust.

For a compiler outside the bundled catalog, prepare a verified Rust release source with `version`,
`git-commit-hash`, `COPYRIGHT`, `LICENSE-APACHE` and `LICENSE-MIT`. Include `COPYRIGHT-library.html`
from the checksum-verified compiler archive's `rustc/share/doc/rust` directory. From the product
root, use the built helper on `PATH` to retain the snapshot, verify it or check a compiler.

```sh
sdk-rust-runtime-notices retain ThirdParty /absolute/path/to/verified-rust-source
sdk-rust-runtime-notices retain ThirdParty --verify
sdk-rust-runtime-notices ThirdParty /absolute/path/to/rustc
```

`retain` stores the originals and then their provenance, and accepts the same verified bytes on retry.
`retain ... --verify` checks the retained snapshot. The form taking `rustc` writes a JSON compiler
report and the notice bytes in hex.
