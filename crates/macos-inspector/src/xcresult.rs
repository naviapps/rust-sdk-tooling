//! Verify aggregate and selected XCTest results reported by xcresulttool.

use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
};

use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSummary {
    result: String,
    passed_tests: u64,
    failed_tests: u64,
    skipped_tests: u64,
    expected_failures: u64,
    total_test_count: u64,
    test_failures: Option<Vec<Value>>,
}

impl TestSummary {
    pub fn parse(bundle: &Path, value: Value) -> Result<Self> {
        serde_json::from_value(value).map_err(|error| {
            format!("Invalid XCTest summary in {}: {error}", bundle.display()).into()
        })
    }

    pub fn passed(&self) -> bool {
        self.result == "Passed" && self.passed_tests > 0 && self.failed_tests == 0
    }

    pub fn print(&self) -> Result<()> {
        println!(
            "XCTest {}: {} passed, {} failed, {} skipped, {} expected failures ({} total)",
            self.result,
            self.passed_tests,
            self.failed_tests,
            self.skipped_tests,
            self.expected_failures,
            self.total_test_count,
        );
        if let Some(failures) = self
            .test_failures
            .as_ref()
            .filter(|items| !items.is_empty())
        {
            eprintln!("{}", serde_json::to_string_pretty(failures)?);
        }
        Ok(())
    }
}

/// Read a result bundle with the current Xcode installation and verify the run.
pub fn verify_bundle(
    bundle: &Path,
    selectors: &[String],
    require_passed_methods: bool,
) -> Result<()> {
    verify(bundle, selectors, require_passed_methods, |kind| {
        let output = Command::new("/usr/bin/xcrun")
            .args(["xcresulttool", "get", "test-results", kind, "--path"])
            .arg(bundle)
            .stderr(Stdio::inherit())
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "xcresulttool could not read {kind} in {}: {}",
                bundle.display(),
                output.status
            )
            .into());
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    })
}

/// Verify a passing summary and that any literal Xcode selectors appear in the result.
/// The reader supplies the `summary` report and, when needed, the `tests` report.
pub fn verify(
    bundle: &Path,
    selectors: &[String],
    require_passed_methods: bool,
    mut read: impl FnMut(&str) -> Result<Value>,
) -> Result<()> {
    let summary = TestSummary::parse(bundle, read("summary")?)?;
    let mut expected = selectors
        .iter()
        .filter_map(|selector| literal_path(selector))
        .collect::<BTreeSet<_>>();
    let mut required = expected
        .iter()
        .filter(|path| require_passed_methods && path.len() == 3)
        .cloned()
        .collect::<BTreeSet<_>>();
    let successful = summary.passed();
    let no_pass = || format!("No successful XCTest run in {}", bundle.display());
    if !successful && required.is_empty() {
        return Err(no_pass().into());
    }
    if !expected.is_empty() {
        let error = format!(
            "Requested XCTest cases are missing from results in {}",
            bundle.display()
        );
        let tree = read("tests")?;
        for case in test_cases(&tree, &error)? {
            let Some(path) = case_path(case) else {
                continue;
            };
            let path = path.map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned());
            for length in 1..=path.len() {
                expected.remove(&path[..length]);
            }
            if case["result"] == "Passed" {
                required.remove(&path[..]);
            }
            if expected.is_empty() && required.is_empty() {
                break;
            }
        }
        let names = |missing: BTreeSet<Vec<String>>| {
            missing
                .into_iter()
                .map(|path| path.join("/"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !required.is_empty() {
            return Err(format!(
                "Requested XCTest cases did not pass in {}: {}",
                bundle.display(),
                names(required)
            )
            .into());
        }
        if !expected.is_empty() {
            return Err(format!("{error}: {}", names(expected)).into());
        }
    }
    if !successful {
        return Err(no_pass().into());
    }
    Ok(())
}

/// Verify one passing test with the caller's exact raw Xcode path and identifier.
pub fn verify_single_test(
    bundle: &Path,
    path: [&str; 3],
    identifier: &str,
    mut read: impl FnMut(&str) -> Result<Value>,
) -> Result<()> {
    let summary = TestSummary::parse(bundle, read("summary")?)?;
    let error = format!(
        "Expected exactly one passed XCTest case {} in {}",
        path.join("/"),
        bundle.display()
    );
    if !summary.passed()
        || summary.passed_tests != 1
        || summary.skipped_tests != 0
        || summary.total_test_count != 1
    {
        return Err(error.into());
    }
    let tree = read("tests")?;
    let cases = test_cases(&tree, &error)?;
    if let [case] = cases.as_slice()
        && case["nodeIdentifier"] == identifier
        && case_path(case) == Some(path)
        && case["result"] == "Passed"
        && case
            .get("children")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        return Ok(());
    }
    Err(error.into())
}

fn test_cases<'a>(tree: &'a Value, error: &str) -> Result<Vec<&'a Value>> {
    fn visit<'a>(nodes: &'a Value, cases: &mut Vec<&'a Value>) -> Option<()> {
        for node in nodes.as_array()? {
            if node.as_object()?.get("nodeType").and_then(Value::as_str) == Some("Test Case") {
                cases.push(node);
            }
            if let Some(children) = node.get("children") {
                visit(children, cases)?;
            }
        }
        Some(())
    }

    let mut cases = Vec::new();
    if let Some(nodes) = tree.get("testNodes") {
        visit(nodes, &mut cases).ok_or_else(|| error.to_owned())?;
    }
    Ok(cases)
}

fn case_path(case: &Value) -> Option<[&str; 3]> {
    let identity = case.get("nodeIdentifierURL")?.as_str()?;
    let (scheme, remainder) = identity.split_once("://")?;
    let (host, path) = remainder.split_once('/')?;
    if !scheme.eq_ignore_ascii_case("test")
        || host != "com.apple.xcode"
        || path.contains(['?', '#'])
    {
        return None;
    }
    let mut segments = path.rsplit('/');
    let method = segments.next()?;
    let class = segments.next()?;
    let target = segments.next()?;
    Some([target, class, method])
}

fn literal_path(selector: &str) -> Option<Vec<String>> {
    if selector.starts_with('@') || selector.contains(['*', '?', '[', ']', '(', ')', '{', '}']) {
        return None;
    }
    let path = selector.split('/').collect::<Vec<_>>();
    if path.len() > 3 || path.contains(&"") {
        return None;
    }
    if let [_, _, method] = path.as_slice() {
        let mut chars = method.chars();
        let first = chars.next()?;
        if !(first == '_' || unicode_ident::is_xid_start(first))
            || !chars.all(unicode_ident::is_xid_continue)
        {
            return None;
        }
    }
    Some(path.into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests;
