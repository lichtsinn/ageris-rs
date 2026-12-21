// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Flags set in code for tests, and the flags a manager keeps when a load fails.

use ageris::Context;
use ageris::testing::InMemory;

const SCENARIO: &str = r#"{ "feature-flags": { "enable-checkout": { "value": false, "modifiers": { "type": "environment", "contexts": { "qa": { "value": false, "modifiers": { "type": "user", "contexts": { "joe": { "value": true }, "mallory": { "value": false } }, "rules": [ { "in": ["anna", "ben"], "value": true }, { "percent": 10, "value": true } ] } } } } } } }"#;

fn qa_joe() -> Context {
    Context::new().with("environment", "qa").with("user", "joe")
}

#[test]
fn set_flag_is_active_for_every_context() {
    let memory = InMemory::new();
    memory.set_flag("enable-checkout", true);
    let flags = memory.feature_flags();

    assert!(flags.is_active("enable-checkout", &Context::new()));
    assert!(flags.is_active("enable-checkout", &qa_joe()));
    assert_eq!(flags.names(), ["enable-checkout"]);
}

#[test]
fn manager_taken_before_sees_later_changes() {
    let memory = InMemory::new();
    let flags = memory.feature_flags();

    memory
        .set_flag("enable-checkout", true)
        .set_flag("spring-rollout", false);

    assert!(flags.is_active("enable-checkout", &Context::new()));
    assert!(!flags.is_active_or("spring-rollout", &Context::new(), true));
}

#[test]
fn removed_flag_is_unknown_again() {
    let memory = InMemory::new();
    memory.set_flag("enable-checkout", true);

    memory.remove_flag("enable-checkout");

    let flags = memory.feature_flags();
    assert!(!flags.is_active("enable-checkout", &Context::new()));
    assert!(flags.is_active_or("enable-checkout", &Context::new(), true));
    assert!(flags.names().is_empty());
}

#[test]
fn set_flag_keeps_the_loaded_flags() {
    let memory = InMemory::new();
    memory.load_feature_flags(SCENARIO).unwrap();

    memory.set_flag("spring-rollout", true);

    let flags = memory.feature_flags();
    assert!(flags.is_active("enable-checkout", &qa_joe()));
    assert!(flags.is_active("spring-rollout", &Context::new()));
}

#[test]
fn set_flag_replaces_a_loaded_flag() {
    let memory = InMemory::new();
    memory.load_feature_flags(SCENARIO).unwrap();

    memory.set_flag("enable-checkout", false);

    assert!(
        !memory
            .feature_flags()
            .is_active("enable-checkout", &qa_joe())
    );
}

#[test]
fn clones_share_flags_and_configs() {
    let memory = InMemory::new();
    let clone = memory.clone();

    clone.set_flag("f", true);
    clone.set_config("n", 5_u32).unwrap();

    assert!(memory.feature_flags().is_active("f", &Context::new()));
    assert_eq!(
        *memory.configs().get::<u32>("n", &Context::new()).unwrap(),
        5
    );
}

#[test]
fn failed_load_keeps_the_last_good_flags() {
    let memory = InMemory::new();
    memory.load_feature_flags(SCENARIO).unwrap();
    let flags = memory.feature_flags();

    let refused = memory.load_feature_flags(
        r#"{ "feature-flags": { "enable-checkout": { "value": false, "value": true } } }"#,
    );

    assert!(refused.is_err());
    assert!(flags.is_active("enable-checkout", &qa_joe()));
    assert!(memory.load_feature_flags("not json").is_err());
    assert!(flags.is_active("enable-checkout", &qa_joe()));
}
