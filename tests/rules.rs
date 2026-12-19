// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! How a rule matches a caller's value, with the answers of Ageris for Java's `RuleTest`, through a flag with that one
//! rule: off by default, on when the rule matches. For an entry named enable-checkout, user-9 is in bucket 293, user-15
//! in 1505, user-0 in 7962 and Zoë in 6525, of 10,000.

use ageris::testing::InMemory;
use ageris::{Context, FeatureFlagManager};

fn with_rule(rule: &str) -> FeatureFlagManager {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&format!(
            r#"{{ "feature-flags": {{ "enable-checkout": {{ "value": false, "modifiers": {{ "type": "user", "rules": [ {rule} ] }} }} }} }}"#
        ))
        .unwrap();
    memory.feature_flags()
}

fn matches(flags: &FeatureFlagManager, user: &str) -> bool {
    flags.is_active("enable-checkout", &Context::new().with("user", user))
}

#[test]
fn in_matches_listed_values_only() {
    let rule = with_rule(r#"{ "in": ["anna", "ben"], "value": true }"#);

    assert!(matches(&rule, "anna"));
    assert!(matches(&rule, "ben"));
    assert!(!matches(&rule, "Anna"));
    assert!(!matches(&rule, "carla"));
    assert!(!matches(&rule, ""));
}

#[test]
fn percent_uses_the_bucket_of_the_value() {
    assert!(matches(
        &with_rule(r#"{ "percent": 10, "value": true }"#),
        "user-9"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 10, "value": true }"#),
        "user-15"
    ));
    assert!(matches(
        &with_rule(r#"{ "percent": 30, "value": true }"#),
        "user-15"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 30, "value": true }"#),
        "user-0"
    ));
}

#[test]
fn percent_with_two_decimals_is_exact() {
    // user-9 is in bucket 293: inside 2.94 percent, outside 2.93 percent.
    assert!(matches(
        &with_rule(r#"{ "percent": 2.94, "value": true }"#),
        "user-9"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 2.93, "value": true }"#),
        "user-9"
    ));
    // Other ways of writing ten.
    assert!(matches(
        &with_rule(r#"{ "percent": 10.00, "value": true }"#),
        "user-9"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 10.00, "value": true }"#),
        "user-15"
    ));
    assert!(matches(
        &with_rule(r#"{ "percent": 1e1, "value": true }"#),
        "user-9"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 1e1, "value": true }"#),
        "user-15"
    ));
}

#[test]
fn percent_zero_matches_nobody_and_hundred_everybody() {
    let nobody = with_rule(r#"{ "percent": 0, "value": true }"#);
    let everybody = with_rule(r#"{ "percent": 100, "value": true }"#);
    for user in 0..1000 {
        let user = format!("user-{user}");
        assert!(!matches(&nobody, &user));
        assert!(matches(&everybody, &user));
    }
}

#[test]
fn smallest_and_largest_shares_are_buckets() {
    // 0.01 percent is bucket 0 only, 99.99 percent all but bucket 9999.
    let smallest = with_rule(r#"{ "percent": 0.01, "value": true }"#);
    let largest = with_rule(r#"{ "percent": 99.99, "value": true }"#);
    let mut in_smallest = 0;
    let mut out_of_largest = 0;
    for user in 0..100_000 {
        let user = format!("user-{user}");
        in_smallest += usize::from(matches(&smallest, &user));
        out_of_largest += usize::from(!matches(&largest, &user));
    }
    assert!(in_smallest < 50, "{in_smallest}");
    assert!(out_of_largest < 50, "{out_of_largest}");
}

#[test]
fn raising_a_percentage_never_removes_a_caller() {
    let rising: Vec<FeatureFlagManager> = [1, 5, 10, 25, 50, 99]
        .iter()
        .map(|percentage| with_rule(&format!(r#"{{ "percent": {percentage}, "value": true }}"#)))
        .collect();
    for user in 0..5000 {
        let user = format!("user-{user}");
        let mut matched = false;
        for rule in &rising {
            let now = matches(rule, &user);
            assert!(!(matched && !now), "{user} dropped out");
            matched = now;
        }
    }
}

#[test]
fn in_and_percent_together_must_both_hold() {
    let narrow = with_rule(r#"{ "in": ["user-15"], "percent": 10, "value": true }"#);
    let wide = with_rule(r#"{ "in": ["user-15"], "percent": 30, "value": true }"#);

    // user-15 is listed but outside 10 percent; user-9 is inside 10 percent but not listed.
    assert!(!matches(&narrow, "user-15"));
    assert!(!matches(&narrow, "user-9"));
    assert!(matches(&wide, "user-15"));
    assert!(!matches(&wide, "user-9"));
}

#[test]
fn values_outside_ascii_are_hashed_as_utf8() {
    // Zoë is in bucket 6525.
    assert!(matches(
        &with_rule(r#"{ "percent": 66, "value": true }"#),
        "Zoë"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": 65, "value": true }"#),
        "Zoë"
    ));
}

#[test]
fn rule_holds_a_node_that_can_branch_further() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(
            r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "cluster", "rules": [ { "in": ["eu-1"], "value": false, "modifiers": { "type": "user", "contexts": { "joe": { "value": true } } } } ] } } } }"#,
        )
        .unwrap();
    let flags = memory.feature_flags();
    let eu = Context::new().with("cluster", "eu-1");

    assert!(flags.is_active("enable-checkout", &eu.clone().with("user", "joe")));
    assert!(!flags.is_active("enable-checkout", &eu));
}

#[test]
fn comment_is_ignored() {
    assert!(matches(
        &with_rule(r#"{ "comment": "first customers", "in": ["anna"], "value": true }"#),
        "anna"
    ));
    assert!(matches(
        &with_rule(r#"{ "comment": { "why": [1, 2] }, "in": ["anna"], "value": true }"#),
        "anna"
    ));
}

/// Left out, as measured against Ageris for Java.
#[test]
fn null_list_and_null_percentage_are_left_out() {
    assert!(matches(
        &with_rule(r#"{ "in": null, "percent": 100, "value": true }"#),
        "anna"
    ));
    assert!(matches(
        &with_rule(r#"{ "percent": null, "in": ["anna"], "value": true }"#),
        "anna"
    ));
    assert!(!matches(
        &with_rule(r#"{ "percent": null, "in": ["anna"], "value": true }"#),
        "ben"
    ));
    assert!(matches(
        &with_rule(r#"{ "in": ["anna"], "value": true, "modifiers": null }"#),
        "anna"
    ));
}
