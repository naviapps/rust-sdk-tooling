use serde_json::json;

use super::*;

fn summary() -> Value {
    json!({
        "result": "Passed",
        "passedTests": 1,
        "failedTests": 0,
        "skippedTests": 0,
        "expectedFailures": 0,
        "totalTestCount": 1
    })
}

fn test_case(path: &str, result: &str) -> Value {
    json!({
        "nodeType": "Test Case",
        "nodeIdentifier": format!("{}()", path.split_once('/').unwrap().1),
        "nodeIdentifierURL": format!("test://com.apple.xcode/Example/{path}"),
        "result": result
    })
}

fn reports(summary: Value, cases: Option<&[Value]>) -> impl FnMut(&str) -> Result<Value> {
    move |kind| match kind {
        "summary" => Ok(summary.clone()),
        "tests" => Ok(json!({
            "testNodes": [{"nodeType": "Test Plan", "children": [
                {"nodeType": "Test Suite", "children": cases.expect("unexpected tests query")}
            ]}]
        })),
        _ => unreachable!(),
    }
}

fn run(selectors: &[&str], strict: bool, summary: Value, cases: Option<&[Value]>) -> Result<()> {
    verify(
        Path::new("fixture.xcresult"),
        &selectors
            .iter()
            .map(|value| (*value).into())
            .collect::<Vec<_>>(),
        strict,
        reports(summary, cases),
    )
}

#[test]
fn empty_skipped_and_failed_summaries_do_not_pass() {
    for (passed, failed, skipped, result) in [
        (0, 0, 0, "Passed"),
        (0, 0, 2, "Passed"),
        (1, 1, 0, "Failed"),
    ] {
        let value = json!({
            "result": result,
            "passedTests": passed,
            "failedTests": failed,
            "skippedTests": skipped,
            "expectedFailures": 0,
            "totalTestCount": passed + failed + skipped
        });
        for selectors in [&[][..], &["Example*"][..]] {
            assert!(
                run(selectors, false, value.clone(), None)
                    .unwrap_err()
                    .to_string()
                    .contains("No successful")
            );
        }
    }
    run(&[], false, summary(), None).unwrap();
}

#[test]
fn unsuccessful_summaries_report_missing_literal_selectors() {
    let missing = "ExampleUITests/Workflows/testMissing";
    let skipped = "ExampleUITests/Workflows/testSkipped";
    let mut empty = summary();
    empty["passedTests"] = json!(0);
    empty["totalTestCount"] = json!(0);
    let mut all_skipped = empty.clone();
    all_skipped["skippedTests"] = json!(1);
    all_skipped["totalTestCount"] = json!(1);
    let cases = [test_case(skipped, "Skipped")];

    for (summary, cases, names) in [
        (empty, &[][..], format!("{missing}, {skipped}")),
        (all_skipped.clone(), cases.as_slice(), missing.to_owned()),
    ] {
        let message = run(&[missing, skipped], false, summary, Some(cases))
            .unwrap_err()
            .to_string();
        assert_eq!(
            message,
            format!("Requested XCTest cases are missing from results in fixture.xcresult: {names}")
        );
    }

    let message = run(&[skipped], false, all_skipped.clone(), Some(&cases))
        .unwrap_err()
        .to_string();
    assert!(message.contains("No successful"));
    let message = run(&[skipped], true, all_skipped, Some(&cases))
        .unwrap_err()
        .to_string();
    assert!(message.contains("did not pass") && message.contains(skipped));
}

#[test]
fn selection_checks_literal_paths_and_leaves_expansion_to_xcode() {
    let one = "ExampleUITests/Workflows/testOne";
    let expected = test_case(one, "Passed");
    for absent in [
        "OtherUITests",
        "ExampleUITests/Missing",
        "ExampleUITests/Workflows/testMissing",
    ] {
        assert!(
            run(
                &[one, absent],
                false,
                summary(),
                Some(std::slice::from_ref(&expected))
            )
            .unwrap_err()
            .to_string()
            .contains("missing from results")
        );
    }
    let mut invalid = expected;
    invalid["nodeIdentifierURL"] = Value::Null;
    assert!(run(&[one], false, summary(), Some(&[invalid])).is_err());
    run(
        &[
            "Example*",
            "ExampleUITests/Workflows/test*",
            "ExampleUITests/Workflows/testParameterized(value:)",
            "ExampleUITests/Workflows/NestedSuite/testOne",
            "@selectors/subdirectory/file",
        ],
        false,
        summary(),
        None,
    )
    .unwrap();
    run(
        &["My UI Tests/Workflows/testCafé"],
        true,
        summary(),
        Some(&[test_case(
            "My%20UI%20Tests/Workflows/testCaf%C3%A9",
            "Passed",
        )]),
    )
    .unwrap();
}

#[test]
fn strict_mode_requires_each_literal_method_to_pass_but_allows_skipped_class_members() {
    let one = "ExampleUITests/Workflows/testOne";
    let two = "ExampleUITests/Workflows/testTwo";
    let class = "ExampleUITests/OwnedVMOnly";
    let selectors = [one, two, class, one, "ExampleUITests"];
    let mut cases = [
        test_case(one, "Passed"),
        test_case(two, "Skipped"),
        test_case(&format!("{class}/testRequiresVM"), "Skipped"),
    ];
    let message = run(&selectors, true, summary(), Some(&cases))
        .unwrap_err()
        .to_string();
    assert!(message.contains("did not pass") && message.contains(two));
    run(&selectors, false, summary(), Some(&cases)).unwrap();
    cases[1]["result"] = json!("Passed");
    run(&selectors, true, summary(), Some(&cases)).unwrap();
}

#[test]
fn single_test_requires_the_exact_unparameterized_case() {
    let path = ["ExampleUITests", "LaunchTests", "testStartup"];
    let identifier = "LaunchTests/testStartup()";
    let verify = |cases: &[Value]| {
        verify_single_test(
            Path::new("fixture.xcresult"),
            path,
            identifier,
            reports(summary(), Some(cases)),
        )
    };
    let expected = test_case(&path.join("/"), "Passed");
    let mut iteration = expected.clone();
    iteration["children"] = json!([{"nodeType": "Test Iteration", "result": "Passed"}]);
    assert!(verify(&[iteration]).is_err());
    assert!(verify(&[expected.clone(), expected.clone()]).is_err());
    verify(&[expected]).unwrap();
}
