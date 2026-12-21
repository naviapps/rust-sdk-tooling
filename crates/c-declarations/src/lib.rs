//! Generate native C declarations from a repository's FFI crates.

#[cfg(feature = "cli")]
mod cli;
#[cfg(feature = "cli")]
mod output;
mod paths;
#[path = "../../pinned_tools.rs"]
mod pinned_tools;
mod render;

#[cfg(feature = "cli")]
pub use cli::run;
use render::{Renderer, module_map};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

type Error = Box<dyn std::error::Error>;

#[cfg_attr(
    feature = "cli",
    derive(serde::Deserialize),
    serde(deny_unknown_fields)
)]
/// A native declaration product rooted in a caller's Cargo checkout.
pub struct Product {
    pub ffi: String,
    pub package: String,
    pub module: String,
    pub prefix: String,
    pub umbrella: bool,
}

impl Product {
    fn validate(&self) -> Result<(), Error> {
        if self.ffi.split('/').any(|part| {
            matches!(part, "" | "." | "..")
                || part.contains(['\\', ':'])
                || part.chars().any(char::is_control)
        }) {
            return Err(format!("FFI crate must use an SDK-relative path: {}", self.ffi).into());
        }
        if !identifier(&self.module) || !identifier(&self.prefix) || self.prefix == "_" {
            return Err("A C module name and C symbol prefix are required".into());
        }
        if !self
            .package
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            || !self
                .package
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(format!("Invalid Cargo package name: {}", self.package).into());
        }
        Ok(())
    }

    fn header_name(&self) -> String {
        format!(
            "{}.h",
            self.prefix.strip_suffix('_').unwrap_or(&self.prefix)
        )
    }

    fn portable(&self, root: &Path, renderer: &mut Renderer<'_>) -> Result<Declarations, Error> {
        let ffi = root.join(&self.ffi);
        let header = renderer.header(
            &ffi.join("cbindgen.toml"),
            &ffi.join("src/lib.rs"),
            &self.package,
        )?;
        Ok(Declarations {
            header: String::from_utf8(header)?,
            module_map: String::from_utf8(module_map(
                &self.module,
                &self.header_name(),
                self.umbrella,
            ))?,
        })
    }
}

#[cfg_attr(feature = "cli", derive(serde::Serialize))]
/// Portable C header and Clang module map generated for one product.
pub struct Declarations {
    pub header: String,
    pub module_map: String,
}

/// Render a project's native declarations with its pinned generator.
pub fn render_declarations(
    root: &Path,
    cbindgen: Option<PathBuf>,
    product: Product,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<Declarations, Error> {
    product.validate()?;
    let root = root.canonicalize()?;
    let executable = resolve_cbindgen(&root, cbindgen, environment)?;
    product.portable(&root, &mut Renderer::new(&root, &executable, environment))
}

fn resolve_cbindgen(
    root: &Path,
    cbindgen: Option<PathBuf>,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<PathBuf, Error> {
    if let Some(executable) = cbindgen {
        return Ok(std::path::absolute(executable)?);
    }
    let pins = pinned_tools::read_pins(root)?;
    pinned_tools::resolve(root, &pins, "cbindgen", "cargo:cbindgen", environment)
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
