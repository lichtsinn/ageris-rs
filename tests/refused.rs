// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Files with a malformed entry are refused when they are loaded, with a message on one line that names the entry and the
//! problem, as Ageris for Java's `TargetingLoadTest` and `RuleTest` check.

use ageris::Error;
use ageris::testing::InMemory;

fn flag(modifiers: &str) -> String {
    format!(
        r#"{{ "feature-flags": {{ "enable-checkout": {{ "value": false, "modifiers": {{ "type": "user", {modifiers} }} }} }} }}"#
    )
}

fn load(json: &str) -> Result<usize, Error> {
    let memory = InMemory::new();
    memory.load_feature_flags(json)?;
    Ok(memory.feature_flags().names().len())
}

#[track_caller]
fn refused_file(json: &str, expected: &str) {
    match load(json) {
        Err(Error::Format(message)) => {
            let problem = message
                .strip_prefix("cannot read enable-checkout: ")
                .unwrap_or_else(|| panic!("{message}"));
            assert!(
                !problem.starts_with(char::is_uppercase) && !problem.ends_with('.'),
                "{message}"
            );
            assert!(!message.contains('\n'), "one line: {message}");
            assert!(!message.contains(" at line "), "no position: {message}");
            assert!(
                message.contains(expected),
                "{message}\nexpected: {expected}"
            );
        }
        other => panic!("expected the file to be refused with {expected:?}, got {other:?}: {json}"),
    }
}

#[track_caller]
fn refused(modifiers: &str, expected: &str) {
    refused_file(&flag(modifiers), expected);
}

#[track_caller]
fn refused_rule(rule: &str, expected: &str) {
    refused(&format!(r#""rules": [ {rule} ]"#), expected);
}

#[test]
fn malformed_rules_are_refused_with_the_name_of_the_entry() {
    refused(
        r#""rules": [ { "startsWith": "eu-", "value": true } ]"#,
        r#"unknown key "startsWith" in a rule"#,
    );
    refused(
        r#""rules": [ { "value": true } ]"#,
        "rule 1 for user has no match",
    );
    refused(
        r#""rules": [ { "percent": 10, "value": true }, { "value": true } ]"#,
        "rule 2 for user has no match",
    );
    refused(
        r#""rules": [ { "percent": 10 } ]"#,
        r#"a rule needs a "value""#,
    );
    refused(
        r#""rules": [ { "percent": 10, "value": null } ]"#,
        r#"a rule needs a "value""#,
    );
    refused(
        r#""rules": [ { "percent": 150, "value": true } ]"#,
        r#""percent" must be between 0 and 100"#,
    );
    refused(
        r#""rules": [ { "percent": 0.125, "value": true } ]"#,
        r#""percent" may have at most two decimals"#,
    );
    refused(
        r#""rules": [ { "in": [], "value": true } ]"#,
        r#""in" needs at least one value"#,
    );
    refused(
        r#""rules": [ { "in": ["anna", 5], "value": true } ]"#,
        r#""in" may only hold texts"#,
    );
    refused(
        r#""rules": [ { "percent": "10", "value": true } ]"#,
        r#""percent" must be a number"#,
    );
    refused(r#""rules": [ null ]"#, "rule 1 for user is null");
}

#[test]
fn decimals_are_counted_as_written() {
    refused(
        r#""rules": [ { "percent": 0.10000000000000001, "value": true } ]"#,
        r#""percent" may have at most two decimals"#,
    );
    refused(
        r#""rules": [ { "percent": 100.00000000000000001, "value": true } ]"#,
        r#""percent" may have at most two decimals"#,
    );
    refused(
        r#""contexts": { "joe": { "value": true, "modifiers": { "type": "plan", "rules": [ { "percent": 9.999999999999999999, "value": true } ] } } }"#,
        r#""percent" may have at most two decimals"#,
    );
    assert_eq!(
        load(&flag(
            r#""rules": [ { "percent": 10.000, "value": true }, { "percent": 1e1, "value": true } ]"#
        )),
        Ok(1)
    );
}

#[test]
fn modifiers_need_contexts_or_rules() {
    let expected =
        r#"configuration modifiers of type user need "contexts" or at least one rule in "rules""#;
    refused(r#""rules": []"#, expected);
    refused(r#""contexts": null"#, expected);
    refused(r#""contexts": null, "rules": null"#, expected);
}

#[test]
fn misspelled_rules_key_is_not_blamed_on_the_contexts_alone() {
    refused(
        r#""rule": [ { "percent": 10, "value": true } ]"#,
        r#"need "contexts" or at least one rule in "rules""#,
    );
}

#[test]
fn same_key_twice_in_a_rule_is_refused() {
    refused(
        r#""rules": [ { "percent": 0, "percent": 100, "value": true } ]"#,
        r#"key "percent" appears twice in a rule"#,
    );
    refused(
        r#""rules": [ { "in": ["anna"], "value": true, "value": false } ]"#,
        r#"key "value" appears twice in a rule"#,
    );
    refused(
        r#""rules": [ { "percent": 5, "value": true }, { "in": ["a"], "in": ["b"], "value": true } ]"#,
        r#"key "in" appears twice in a rule"#,
    );
    refused(
        r#""contexts": { "joe": { "value": true, "modifiers": { "type": "plan", "rules": [ { "percent": 1, "percent": 2, "value": true } ] } } }"#,
        r#"key "percent" appears twice in a rule"#,
    );
    refused(
        r#""rules": [ { "percent": 5, "value": true, "modifiers": { "type": "plan", "rules": [ { "in": ["pro"], "value": true, "comment": "one", "comment": "two" } ] } } ]"#,
        r#"key "comment" appears twice in a rule"#,
    );
}

#[test]
fn same_key_twice_in_an_entry_or_in_modifiers_is_refused() {
    refused_file(
        r#"{ "feature-flags": { "enable-checkout": { "value": false, "value": true } } }"#,
        r#"key "value" appears twice in an entry"#,
    );
    refused_file(
        r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "user", "type": "plan", "contexts": { } } } } }"#,
        r#"key "type" appears twice in modifiers"#,
    );
    refused_file(
        r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "user", "contexts": { "joe": { "value": true, "value": false } } } } } }"#,
        r#"key "value" appears twice in an entry"#,
    );
    refused(
        r#""rules": [ { "percent": 5, "value": true } ], "rules": [ ]"#,
        r#"key "rules" appears twice in modifiers"#,
    );
}

#[test]
fn same_name_twice_is_refused() {
    refused_file(
        r#"{ "feature-flags": { "enable-checkout": { "value": false }, "enable-checkout": { "value": true } } }"#,
        r#"name "enable-checkout" appears twice"#,
    );
    refused_file(
        r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "user", "contexts": { "joe": { "value": true }, "joe": { "value": false } } } } } }"#,
        r#"name "joe" appears twice in contexts"#,
    );
}

#[test]
fn same_root_field_twice_is_refused() {
    assert_eq!(
        load(
            r#"{ "feature-flags": { "one": { "value": true } }, "feature-flags": { "two": { "value": true } } }"#
        ),
        Err(Error::Format(
            "root field feature-flags appears twice".to_owned()
        ))
    );
}

#[test]
fn comment_is_allowed_in_modifiers_as_everywhere_else() {
    assert_eq!(
        load(
            r#"{ "feature-flags": { "enable-checkout": { "comment": "entry", "value": false, "modifiers": { "comment": "by user", "type": "user", "contexts": { "joe": { "comment": "context", "value": true } } } } } }"#
        ),
        Ok(1)
    );
}

#[test]
fn null_counts_as_left_out() {
    assert_eq!(
        load(&flag(
            r#""contexts": null, "rules": [ { "in": ["anna"], "value": true } ]"#
        )),
        Ok(1)
    );
    assert_eq!(
        load(&flag(
            r#""contexts": { "joe": { "value": true } }, "rules": null"#
        )),
        Ok(1)
    );
}

#[test]
fn empty_contexts_stay_valid() {
    assert_eq!(load(&flag(r#""contexts": {}"#)), Ok(1));
}

#[test]
fn rule_after_everyone_is_still_loaded() {
    assert_eq!(
        load(&flag(
            r#""rules": [ { "percent": 100, "value": true }, { "in": ["anna"], "value": false } ]"#
        )),
        Ok(1)
    );
}

/// `RuleTest.testMalformedRulesAreRefused` and `testUnknownKeyIsNamed`.
#[test]
fn malformed_rules_of_rule_test_are_refused() {
    refused_rule(
        r#"{ "in": [], "value": true }"#,
        r#""in" needs at least one value"#,
    );
    refused_rule(
        r#"{ "in": ["anna", 5], "value": true }"#,
        r#""in" may only hold texts"#,
    );
    refused_rule(
        r#"{ "percent": 150, "value": true }"#,
        r#""percent" must be between 0 and 100"#,
    );
    refused_rule(
        r#"{ "percent": -1, "value": true }"#,
        r#""percent" must be between 0 and 100"#,
    );
    refused_rule(
        r#"{ "percent": 0.125, "value": true }"#,
        r#""percent" may have at most two decimals"#,
    );
    refused_rule(
        r#"{ "percent": "10", "value": true }"#,
        r#""percent" must be a number in a rule, but was the text "10""#,
    );
    refused_rule(
        r#"{ "in": ["anna"], "percent": "", "value": true }"#,
        r#""percent" must be a number"#,
    );
    refused_rule(
        r#"{ "percent": true, "value": true }"#,
        r#""percent" must be a number"#,
    );
    refused_rule(
        r#"{ "percent": 1e400, "value": true }"#,
        r#""percent" must be between 0 and 100"#,
    );
    refused_rule(r#"{ "in": ["anna"] }"#, "value");
    refused_rule(r#"{ "in": ["anna"], "value": null }"#, "value");
    refused_rule(
        r#"{ "startsWith": "eu-", "value": true }"#,
        r#"unknown key "startsWith" in a rule"#,
    );
    refused_rule(
        r#"{ "percnt": 10, "value": true }"#,
        r#"unknown key "percnt" in a rule"#,
    );
}

/// Shapes Java refuses too, measured against Ageris for Java; the wording is Rust's own.
#[test]
fn shapes_java_refuses_are_refused() {
    refused_rule(
        r#"{ "in": "anna", "value": true }"#,
        r#""in" must be a list of texts"#,
    );
    refused_rule(
        r#"{ "in": "", "value": true }"#,
        r#""in" must be a list of texts"#,
    );
    refused_rule(
        r#"{ "in": ["anna", null], "value": true }"#,
        r#""in" may only hold texts in a rule, but holds null"#,
    );
    refused(r#""rules": """#, r#""rules" must be a list"#);
    refused(r#""rules": {}"#, r#""rules" must be a list"#);
    refused(r#""contexts": """#, r#""contexts" must be an object"#);
    refused(
        r#""contexts": [], "x": 1"#,
        r#""contexts" must be an object"#,
    );
    refused(
        r#""contexts": {}, "x": 1"#,
        r#"unknown key "x" in modifiers"#,
    );
    let entry = |body: &str| format!(r#"{{ "feature-flags": {{ "enable-checkout": {body} }} }}"#);
    refused_file(&entry("true"), "an entry must be an object");
    refused_file(&entry(r#""""#), "an entry must be an object");
    refused_file(&entry("[]"), "an entry must be an object");
    refused_file(&entry("{ }"), r#"an entry needs a "value""#);
    refused_file(
        &entry(r#"{ "value": null }"#),
        r#"an entry needs a "value""#,
    );
    refused_file(
        &entry(r#"{ "value": true, "x": 1 }"#),
        r#"unknown key "x" in an entry"#,
    );
    refused_file(
        &entry(r#"{ "value": true, "modifiers": "" }"#),
        r#""modifiers" must be an object"#,
    );
    refused_file(
        &entry(r#"{ "value": true, "modifiers": { "contexts": {} } }"#),
        r#"configuration modifiers require a "type""#,
    );
    refused_file(
        &entry(r#"{ "value": true, "modifiers": { "type": null, "contexts": {} } }"#),
        r#"configuration modifiers require a "type""#,
    );
    refused_file(
        &entry(r#"{ "value": true, "modifiers": { "type": ["x"], "contexts": {} } }"#),
        r#"configuration modifiers require a "type""#,
    );
}

/// Content that is no Ageris file at all is refused as a whole, never with a panic.
#[test]
fn content_that_is_no_ageris_file_is_refused() {
    let missing = Err(Error::Format("missing root field feature-flags".to_owned()));
    assert_eq!(load(""), missing);
    assert_eq!(load("  \n "), missing);
    assert_eq!(load("5"), missing);
    assert_eq!(load("[1]"), missing);
    assert_eq!(load("{}"), missing);
    assert_eq!(load(r#"{ "other": 1 }"#), missing);
    // A scalar Java reads as a double, even one too large for it, has no root field either (measured against Java).
    for content in [
        "1e400",
        "-1e400",
        "1e-400",
        "[1e400]",
        "1e400 x",
        "123456789012345678901234567890",
    ] {
        assert_eq!(load(content), missing, "{content}");
    }
    assert!(matches!(load("nope"), Err(Error::Json(_))));
    assert!(matches!(
        load(r#"{ "feature-flags": { "#),
        Err(Error::Json(_))
    ));
}
