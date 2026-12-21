use super::{Mode, PUBLIC_REGISTRY, Pins, RegistryPin, ascii_name, run::Selection};
use crate::{
    Lock, LockedPackage, Result, check_declaration,
    git_consumer::{Pin, git_pins},
    remote::require_canonical_git_url,
    sdk_manifest, workspace,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    git_url: String,
    rust_packages: Vec<String>,
    #[serde(default)]
    rust_git_dependencies: Vec<String>,
    #[serde(default)]
    rust_registry_dependencies: BTreeMap<String, Vec<String>>,
    rust_inherited_notice: Option<InheritedNotice>,
    rust_modes: Option<toml::Table>,
    #[serde(default)]
    rust_excluded_package_affixes: Vec<Affix>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InheritedNotice {
    package: String,
    directory: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Affix {
    prefix: String,
    suffix: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeDeclaration {
    packages: Vec<String>,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    required_packages: Vec<String>,
    #[serde(default)]
    excluded_packages: Vec<String>,
    #[serde(default)]
    required_features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    excluded_features: BTreeMap<String, Vec<String>>,
}

pub(super) struct DeclaredPlan {
    pub(super) url: String,
    pub(super) dependencies: BTreeMap<String, Pin>,
    pub(super) repositories: BTreeMap<String, String>,
    pub(super) inherited_notice: Option<(String, String)>,
    pub(super) modes: Vec<Selection>,
    pub(super) pins: Pins,
    pub(super) fixture_dependencies: String,
}

pub(super) fn read_plan(
    root: &Path,
    revision: &str,
    lock: &Lock,
    name: Option<&str>,
) -> Result<DeclaredPlan> {
    let input = workspace::read_input(root, Path::new(sdk_manifest::MANIFEST))?
        .ok_or("Expected an ordinary sdk-tooling.toml")?;
    let document = sdk_manifest::parse(std::str::from_utf8(&input)?)?;
    let declaration = check_declaration(&document, "rust_consumers", name)?;
    let declaration: Declaration = declaration.clone().try_into()?;
    require_canonical_git_url(&declaration.git_url)?;
    let public = names(&declaration.rust_packages)?;
    if public.is_empty() {
        return Err("Select public Rust SDK packages".into());
    }
    let packages = names(&declaration.rust_git_dependencies)?;
    if !public.is_disjoint(&packages) {
        return Err(
            "The additional SDK Git dependency needs a unique package and full revision".into(),
        );
    }
    let direct = git_pins(root, &declaration.rust_git_dependencies)?;
    let dependencies = locked_git_dependencies(lock, &public, &direct)?;
    let mut repositories = BTreeMap::new();
    for pin in dependencies.values() {
        if pin.git == declaration.git_url {
            return Err(
                "The additional SDK Git dependency duplicates the producer repository".into(),
            );
        }
        if repositories
            .insert(pin.git.clone(), pin.rev.clone())
            .is_some_and(|previous| previous != pin.rev)
        {
            return Err("Each SDK Git URL needs one exact revision".into());
        }
    }
    let inherited_notice = declaration
        .rust_inherited_notice
        .map(|notice| -> Result<_> {
            if !dependencies.contains_key(&notice.package) {
                return Err(
                    "The inherited Git notice must select a locked Rust Git dependency".into(),
                );
            }
            let relative = Path::new(&notice.directory);
            if crate::git_build::tree_name(relative)? != notice.directory {
                return Err(
                    "rust_consumers.rust_inherited_notice.directory must be a canonical relative path"
                        .into(),
                );
            }
            Ok((notice.package, notice.directory))
        })
        .transpose()?;
    let registry = registry_pins(lock, declaration.rust_registry_dependencies)?;
    let modes = select_modes(
        declaration.rust_modes,
        declaration.rust_excluded_package_affixes,
        &public,
    )?;
    let optional = public
        .iter()
        .filter(|name| {
            modes
                .iter()
                .any(|mode| !mode.graph.packages.contains(*name))
        })
        .cloned()
        .collect();
    let mut git = BTreeMap::new();
    let identity = format!("git+{}?rev={revision}#{revision}", declaration.git_url);
    for name in &public {
        git.insert(name.clone(), identity.clone());
    }
    for (name, pin) in direct {
        git.insert(name, pin.identity());
    }
    let pins = Pins {
        git,
        registry,
        git_sources: dependencies.values().map(Pin::identity).collect(),
    };
    let fixture_dependencies = super::fixture_dependencies(&pins, &optional)?;
    Ok(DeclaredPlan {
        url: declaration.git_url,
        dependencies,
        repositories,
        inherited_notice,
        modes,
        pins,
        fixture_dependencies,
    })
}

fn locked_git_dependencies(
    lock: &Lock,
    public: &BTreeSet<String>,
    direct: &BTreeMap<String, Pin>,
) -> Result<BTreeMap<String, Pin>> {
    let mut by_name = BTreeMap::<&str, Vec<&LockedPackage>>::new();
    for package in &lock.package {
        by_name.entry(&package.name).or_default().push(package);
    }
    let mut pending = Vec::new();
    for name in public {
        pending.push(one_locked_package(&by_name, name, |entry| {
            entry.source.is_none()
        })?);
    }
    for (name, pin) in direct {
        let expected = pin.identity();
        pending.push(one_locked_package(&by_name, name, |entry| {
            entry.source.as_deref() == Some(expected.as_str())
        })?);
    }
    let mut visited = BTreeSet::new();
    let mut git = BTreeMap::new();
    while let Some(package) = pending.pop() {
        if !visited.insert((&package.name, &package.version, &package.source)) {
            continue;
        }
        if let Some(source) = package.source.as_deref().filter(|s| s.starts_with("git+")) {
            let (url, revision) = super::fixture_git(source)
                .ok_or("Cargo.lock Git dependencies require full immutable revisions")?;
            require_canonical_git_url(url)?;
            let pin = Pin {
                git: url.into(),
                rev: revision.into(),
            };
            if git.insert(package.name.clone(), pin).is_some() {
                return Err("Cargo.lock selects multiple Git pins for one package name".into());
            }
        }
        for dependency in &package.dependencies {
            let mut parts = dependency.splitn(3, ' ');
            let name = parts.next().unwrap_or_default();
            let version = parts.next();
            let source = parts
                .next()
                .map(|source| source.strip_prefix('(')?.strip_suffix(')'))
                .map(|source| source.ok_or("Invalid Cargo.lock dependency source"))
                .transpose()?;
            pending.push(one_locked_package(&by_name, name, |entry| {
                version.is_none_or(|version| entry.version == version)
                    && source.is_none_or(|source| {
                        entry.source.as_deref().is_some_and(|actual| {
                            actual == source
                                || actual.strip_prefix(source).is_some_and(|suffix| {
                                    actual.starts_with("git+") && suffix.starts_with('#')
                                })
                        })
                    })
            })?);
        }
    }
    Ok(git)
}

fn one_locked_package<'a>(
    by_name: &BTreeMap<&str, Vec<&'a LockedPackage>>,
    name: &str,
    predicate: impl Fn(&LockedPackage) -> bool,
) -> Result<&'a LockedPackage> {
    let mut matching = by_name
        .get(name)
        .into_iter()
        .flatten()
        .copied()
        .filter(|entry| predicate(entry));
    match (matching.next(), matching.next()) {
        (Some(entry), None) => Ok(entry),
        _ => Err(format!("Cargo.lock must select one identity for {name}").into()),
    }
}

fn names(values: &[String]) -> Result<BTreeSet<String>> {
    let names: BTreeSet<_> = values.iter().cloned().collect();
    if names.len() != values.len() || names.iter().any(|name| !ascii_name(name, b"_-")) {
        return Err("Select distinct nonempty Cargo package names".into());
    }
    Ok(names)
}

fn registry_pins(
    lock: &Lock,
    declared: BTreeMap<String, Vec<String>>,
) -> Result<BTreeMap<String, RegistryPin>> {
    declared
        .into_iter()
        .map(|(name, features)| {
            let mut matching = lock.package.iter().filter(|entry| {
                entry.name == name && entry.source.as_deref() == Some(PUBLIC_REGISTRY)
            });
            let (Some(entry), None) = (matching.next(), matching.next()) else {
                return Err(
                    format!("Cargo.lock must select one crates.io dependency {name}").into(),
                );
            };
            Ok((
                name,
                RegistryPin {
                    version: format!("={}", entry.version),
                    features,
                },
            ))
        })
        .collect()
}

fn feature_pairs(values: BTreeMap<String, Vec<String>>) -> Result<BTreeSet<(String, String)>> {
    let mut pairs = BTreeSet::new();
    for (name, features) in values {
        if !ascii_name(&name, b"_-") || features.iter().any(|feature| !ascii_name(feature, b"_+.-"))
        {
            return Err("Invalid Cargo package feature selection".into());
        }
        pairs.extend(features.into_iter().map(|feature| (name.clone(), feature)));
    }
    Ok(pairs)
}

fn select_modes(
    declared: Option<toml::Table>,
    affixes: Vec<Affix>,
    public: &BTreeSet<String>,
) -> Result<Vec<Selection>> {
    let Some(declared) = declared else {
        if !affixes.is_empty() {
            return Err("Rust modes must cover the public SDK packages".into());
        }
        return Ok(Vec::new());
    };
    let exclusions = affixes
        .into_iter()
        .map(|rule| {
            if !ascii_name(&rule.prefix, b"_-") || !ascii_name(&rule.suffix, b"_-") {
                return Err(
                    "rust_consumers.rust_excluded_package_affixes needs nonempty prefix/suffix tables"
                        .into(),
                );
            }
            Ok((rule.prefix, rule.suffix))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let mut modes = Vec::new();
    let mut covered = BTreeSet::new();
    for (name, declaration) in declared {
        let mode: ModeDeclaration = declaration.try_into()?;
        let packages = names(&mode.packages)?;
        let required = names(&mode.required_packages)?;
        if !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || packages.is_empty()
            || !packages.is_subset(public)
            || mode
                .features
                .iter()
                .any(|feature| !ascii_name(feature, b"_+.-"))
        {
            return Err(format!("[checks.rust_consumers.rust_modes.{name}] must name valid features and select public SDK packages").into());
        }
        if !public.is_disjoint(&required) {
            return Err(format!("Declare public SDK packages in {name}.packages").into());
        }
        covered.extend(packages.iter().cloned());
        modes.push(Selection {
            name,
            features: mode.features,
            graph: Mode {
                public_packages: public.clone(),
                packages,
                required_packages: required,
                excluded_packages: names(&mode.excluded_packages)?,
                required_features: feature_pairs(mode.required_features)?,
                excluded_features: feature_pairs(mode.excluded_features)?,
                excluded_package_affixes: exclusions.clone(),
            },
        });
    }
    if modes.is_empty() || &covered != public {
        return Err("Rust modes must cover the public SDK packages".into());
    }
    Ok(modes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn plan_selects_committed_package_pins_and_modes_from_the_declarations() {
        let temp = tempfile::tempdir().unwrap();
        let root = &temp.path().canonicalize().unwrap();
        let revision = "a".repeat(40);
        let upstream = "b".repeat(40);
        fs::write(
            root.join("Cargo.toml"),
            format!(
                r#"
[workspace.dependencies]
support = {{git = "https://example.org/team/support", rev = "{upstream}"}}
"#
            ),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            format!(
                r#"
version = 4
[[package]]
name = "example-sdk"
version = "0.1.0"
[[package]]
name = "example-codec"
version = "0.1.0"
[[package]]
name = "support"
version = "0.1.0"
source = "git+https://example.org/team/support?rev={upstream}#{upstream}"
dependencies = ["support-helpers"]
[[package]]
name = "support-helpers"
version = "0.1.0"
source = "git+https://example.org/team/support?rev={upstream}#{upstream}"
[[package]]
name = "tokio"
version = "1.49.0"
source = "{PUBLIC_REGISTRY}"
[[package]]
name = "tokio"
version = "0.1.0"
"#
            ),
        )
        .unwrap();
        let manifest = r#"
[checks.rust_consumers]
git_url = "https://example.org/team/sdk.git"
rust_packages = ["example-sdk", "example-codec"]
rust_git_dependencies = ["support"]
rust_registry_dependencies = {tokio = ["rt"]}
rust_inherited_notice = {package = "support", directory = "ThirdParty/Example"}
rust_excluded_package_affixes = [{prefix = "example-", suffix = "-ffi"}]
[checks.rust_consumers.rust_modes.base]
packages = ["example-sdk"]
excluded_packages = ["compression"]
excluded_features = {example-codec = ["compress"]}
[checks.rust_consumers.rust_modes.compressed]
features = ["compressed"]
packages = ["example-sdk", "example-codec"]
required_packages = ["compression"]
required_features = {example-codec = ["compress"]}
"#;
        let path = root.join("sdk-tooling.toml");
        let mut lock = Lock::parse(&crate::read_workspace_lock(root).unwrap()).unwrap();
        fs::write(&path, manifest).unwrap();
        let plan = read_plan(root, &revision, &lock, None).unwrap();
        assert_eq!(plan.dependencies["support"].rev, upstream);
        assert_eq!(plan.dependencies["support-helpers"].rev, upstream);
        assert_eq!(
            plan.repositories,
            BTreeMap::from([("https://example.org/team/support".into(), upstream)])
        );
        assert_eq!(plan.pins.registry["tokio"].version, "=1.49.0");
        assert_eq!(plan.pins.registry["tokio"].features, ["rt"]);
        assert_eq!(
            plan.inherited_notice,
            Some(("support".into(), "ThirdParty/Example".into()))
        );
        let fixture: toml::Table = toml::from_str(&plan.fixture_dependencies).unwrap();
        let dependencies = &fixture["dependencies"];
        assert_eq!(
            dependencies["example-codec"]["optional"].as_bool(),
            Some(true)
        );
        assert!(dependencies["example-sdk"].get("optional").is_none());
        assert_eq!(
            plan.modes
                .iter()
                .map(|mode| mode.name.as_str())
                .collect::<Vec<_>>(),
            ["base", "compressed"]
        );
        assert_eq!(plan.modes[1].features, ["compressed"]);
        assert!(
            plan.modes[0]
                .graph
                .excluded_features
                .contains(&("example-codec".into(), "compress".into()))
        );
        assert!(
            plan.modes[1]
                .graph
                .required_features
                .contains(&("example-codec".into(), "compress".into()))
        );
        assert!(
            plan.modes[0]
                .graph
                .excluded_package_affixes
                .contains(&("example-".into(), "-ffi".into()))
        );
        fs::write(
            &path,
            manifest.replace(
                "packages = [\"example-sdk\", \"example-codec\"]\nrequired",
                "packages = [\"example-sdk\"]\nrequired",
            ),
        )
        .unwrap();
        assert!(
            read_plan(root, &revision, &lock, None)
                .err()
                .unwrap()
                .to_string()
                .contains("must cover the public SDK packages")
        );
        fs::write(
            &path,
            manifest.replace("git_url =", "unknown = true\ngit_url ="),
        )
        .unwrap();
        assert!(
            read_plan(root, &revision, &lock, None)
                .err()
                .unwrap()
                .to_string()
                .contains("unknown field")
        );

        fs::write(&path, manifest).unwrap();
        let helper = lock
            .package
            .iter_mut()
            .find(|package| package.name == "support-helpers")
            .unwrap();
        helper.source = Some(format!(
            "git+https://example.org/team/support?rev={revision}#{revision}"
        ));
        assert_eq!(
            read_plan(root, &revision, &lock, None)
                .err()
                .unwrap()
                .to_string(),
            "Each SDK Git URL needs one exact revision"
        );
    }
}
