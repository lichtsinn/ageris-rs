// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Rules in modifiers, through the manager, with the answers of Ageris for Java's `TargetingTest`. For an entry named
//! enable-checkout, user-9 is in bucket 293, user-15 in 1505, user-0 in 7962 and carla in 4414, of 10,000. For one named
//! spring-rollout, carla is in bucket 3411.

use ageris::testing::InMemory;
use ageris::{Context, Evaluation, FeatureFlagManager, MatchedBy, Reason};

/// Off by default; in qa on for joe, off for mallory, on for anna and ben, and on for 10 percent of the other users.
const SCENARIO: &str = r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "environment", "contexts": { "qa": { "value": false, "modifiers": { "type": "user", "contexts": { "joe": { "value": true }, "mallory": { "value": false } }, "rules": [ { "in": ["anna", "ben"], "value": true }, { "percent": 10, "value": true } ] } } } } } } }"#;

fn flag(modifiers: &str) -> String {
    format!(
        r#"{{ "feature-flags": {{ "enable-checkout": {{ "value": false, "modifiers": {{ {modifiers} }} }} }} }}"#
    )
}

fn flags(json: &str) -> FeatureFlagManager {
    let memory = InMemory::new();
    memory.load_feature_flags(json).unwrap();
    memory.feature_flags()
}

fn ctx(pairs: &[(&str, &str)]) -> Context {
    pairs
        .iter()
        .fold(Context::new(), |c, (t, v)| c.with(*t, *v))
}

fn qa_user(user: &str) -> Context {
    ctx(&[("environment", "qa"), ("user", user)])
}

#[test]
fn scenario() {
    let flags = flags(SCENARIO);

    assert!(flags.is_active("enable-checkout", &qa_user("joe")));
    assert!(!flags.is_active("enable-checkout", &qa_user("mallory")));
    assert!(flags.is_active("enable-checkout", &qa_user("anna")));
    assert!(flags.is_active("enable-checkout", &qa_user("user-9")));
    assert!(!flags.is_active("enable-checkout", &qa_user("user-15")));
    assert!(!flags.is_active("enable-checkout", &ctx(&[("environment", "qa")])));
    assert!(!flags.is_active(
        "enable-checkout",
        &ctx(&[("environment", "production"), ("user", "joe")])
    ));
    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "anna")])));
}

#[test]
fn named_entry_beats_a_rule() {
    let flags = flags(&flag(
        r#""type": "user", "contexts": { "user-9": { "value": false } }, "rules": [ { "percent": 100, "value": true } ]"#,
    ));

    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "user-9")])));
    assert!(flags.is_active("enable-checkout", &ctx(&[("user", "user-15")])));
}

#[test]
fn first_matching_rule_wins() {
    let flags = flags(&flag(
        r#""type": "user", "rules": [ { "in": ["user-9"], "value": false }, { "percent": 100, "value": true } ]"#,
    ));

    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "user-9")])));
    assert!(flags.is_active("enable-checkout", &ctx(&[("user", "carla")])));
}

#[test]
fn contexts_may_be_left_out_when_there_are_rules() {
    let flags = flags(&flag(
        r#""type": "user", "rules": [ { "in": ["anna"], "value": true } ]"#,
    ));

    assert!(flags.is_active("enable-checkout", &ctx(&[("user", "anna")])));
    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "ben")])));
}

#[test]
fn walk_does_not_return_to_the_level_above() {
    // anna matches the rule, whose node is false and only knows cluster eu-1; the base value true of the entry is not used.
    let flags = flags(
        r#"{ "feature-flags": { "enable-checkout": { "value": true, "modifiers": { "type": "user", "rules": [ { "in": ["anna"], "value": false, "modifiers": { "type": "cluster", "contexts": { "eu-1": { "value": false } } } } ] } } } }"#,
    );

    assert!(!flags.is_active(
        "enable-checkout",
        &ctx(&[("user", "anna"), ("cluster", "us-2")])
    ));
    assert!(flags.is_active(
        "enable-checkout",
        &ctx(&[("user", "ben"), ("cluster", "us-2")])
    ));
}

#[test]
fn two_percentages_in_one_list_are_cumulative() {
    let flags = flags(&flag(
        r#""type": "user", "rules": [ { "percent": 10, "value": false }, { "percent": 30, "value": true } ]"#,
    ));

    // user-9 (293) is taken by the first rule, although it is inside 30 percent too.
    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "user-9")])));
    assert!(flags.is_active("enable-checkout", &ctx(&[("user", "user-15")])));
    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "user-0")])));
    assert!(!flags.is_active("enable-checkout", &Context::new()));
}

#[test]
fn each_entry_has_its_own_callers() {
    let rules = r#""type": "user", "rules": [ { "percent": 40, "value": true } ]"#;
    let flags = flags(&format!(
        r#"{{ "feature-flags": {{ "enable-checkout": {{ "value": false, "modifiers": {{ {rules} }} }}, "spring-rollout": {{ "value": false, "modifiers": {{ {rules} }} }} }} }}"#
    ));

    // carla is in bucket 4414 for enable-checkout and in bucket 3411 for spring-rollout.
    assert!(!flags.is_active("enable-checkout", &ctx(&[("user", "carla")])));
    assert!(flags.is_active("spring-rollout", &ctx(&[("user", "carla")])));
}

#[test]
fn same_callers_at_every_level_of_one_entry() {
    let ten_percent = r#"{ "value": false, "modifiers": { "type": "user", "rules": [ { "percent": 10, "value": true } ] } }"#;
    let flags = flags(&format!(
        r#"{{ "feature-flags": {{ "enable-checkout": {{ "value": false, "modifiers": {{ "type": "environment", "contexts": {{ "qa": {ten_percent}, "production": {ten_percent} }} }} }} }} }}"#
    ));

    let mut active = 0;
    for user in 0..500 {
        let user = format!("user-{user}");
        let qa = flags.is_active(
            "enable-checkout",
            &ctx(&[("environment", "qa"), ("user", &user)]),
        );
        let production = flags.is_active(
            "enable-checkout",
            &ctx(&[("environment", "production"), ("user", &user)]),
        );
        assert_eq!(qa, production, "{user}");
        active += usize::from(qa);
    }
    assert!(active > 0);
}

#[test]
fn evaluate_names_the_rule_and_the_bucket() {
    let flags = flags(SCENARIO);
    let evaluate = |user: &str| flags.evaluate("enable-checkout", &qa_user(user));
    let last =
        |evaluation: &Evaluation<bool>| evaluation.steps().last().map(|step| step.matched_by());

    let rolled_out = evaluate("user-9");
    assert!(*rolled_out.value());
    assert_eq!(rolled_out.reason(), Reason::Match);
    assert_eq!(
        rolled_out.matches().collect::<Vec<_>>(),
        [("environment", "qa"), ("user", "user-9")]
    );
    assert_eq!(
        last(&rolled_out),
        Some(MatchedBy::Rule {
            index: 1,
            bucket: Some(293)
        })
    );

    let listed = evaluate("anna");
    assert_eq!(
        listed.matches().collect::<Vec<_>>(),
        [("environment", "qa"), ("user", "anna")]
    );
    assert_eq!(
        last(&listed),
        Some(MatchedBy::Rule {
            index: 0,
            bucket: None
        })
    );

    assert_eq!(last(&evaluate("joe")), Some(MatchedBy::Context));

    let outside = evaluate("user-15");
    assert!(!*outside.value());
    assert_eq!(outside.reason(), Reason::Match);
    assert_eq!(
        outside.matches().collect::<Vec<_>>(),
        [("environment", "qa")]
    );
    assert_eq!(outside.steps().len(), 1);

    let elsewhere = flags.evaluate(
        "enable-checkout",
        &ctx(&[("environment", "production"), ("user", "joe")]),
    );
    assert_eq!(elsewhere.reason(), Reason::Default);
    assert!(elsewhere.steps().is_empty());
}

#[test]
fn evaluate_agrees_with_is_active_for_every_caller() {
    let flags = flags(SCENARIO);
    let mut users: Vec<String> = (0..300).map(|user| format!("user-{user}")).collect();
    users.extend(["joe", "mallory", "anna", "ben"].map(String::from));
    for environment in [Some("qa"), Some("production"), None] {
        for user in &users {
            let mut context = Context::new().with("user", user.as_str());
            if let Some(environment) = environment {
                context = context.with("environment", environment);
            }
            assert_eq!(
                *flags.evaluate("enable-checkout", &context).value(),
                flags.is_active("enable-checkout", &context),
                "{environment:?} {user}"
            );
        }
    }
}

#[test]
fn same_type_set_twice_keeps_the_last_value() {
    let context = Context::new().with("user", "anna").with("user", "joe");

    assert_eq!(context.get("user"), Some("joe"));
    assert_eq!(context.get("cluster"), None);
}

#[test]
fn empty_and_unknown_names_are_off() {
    let flags = flags(SCENARIO);

    assert!(!flags.is_active("", &qa_user("joe")));
    assert!(!flags.is_active("enable-checkout ", &qa_user("joe")));
}
