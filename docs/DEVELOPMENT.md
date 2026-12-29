# Development

Use the [pinned Rust toolchain](../rust-toolchain.toml), mise and a host linker.
Review `mise.toml` before trusting it.

```sh
mise trust mise.toml
mise exec -- cargo fetch --locked
mise run check
```

The check runs formatting, lint, workspace tests and optional feature checks.
Run `mise run check-package` to repeat just the archive builds. Cargo packages
the current working tree, including uncommitted changes, and verifies each
library with all features from the unpacked archive. Both native CI jobs run
the same check so the Windows-only capture code is compiled on Windows.
The [workflow](../.github/workflows/check.yml) verifies native macOS and
Windows x64 hosts. Use native Windows ARM64 with matching MSVC tools for
ARM64-hosted x64 tool selection. Keep any actual desktop capture in an owned
isolated session.

Use [native library examples](NATIVE.md) for the pinned Git consumer API.
If action dependencies change, update and verify their workflow lock.
