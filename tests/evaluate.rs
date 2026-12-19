// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! `evaluate`: the value of the lookup, with the reason and the steps that matched, and the answers of Ageris for Java's
//! `ManagerEvaluateTest` and `ContextEvaluateTest`. Values marked as measured were measured against Ageris for Java
//! (Jackson 2.22.3).

use std::sync::Arc;

use ageris::testing::InMemory;
use ageris::{ConfigManager, Context, Error, Evaluation, FeatureFlagManager, MatchedBy, Reason};
use serde_json::{Value, json};

/// Each "ruled" entry has a base value, one for environment qa, and one for environment qa on cluster eu1.
const FLAGS: &str = r#"{ "feature-flags": {
    "plain": { "value": true },
    "ruled": { "value": false, "modifiers": { "type": "environment", "contexts": {
        "qa": { "value": true, "modifiers": { "type": "cluster", "contexts": {
            "eu1": { "value": false } } } } } } } } }"#;

fn ctx(pairs: &[(&str, &str)]) -> Context {
    pairs
        .iter()
        .fold(Context::new(), |c, (t, v)| c.with(*t, *v))
}

fn qa() -> Context {
    ctx(&[("environment", "qa")])
}

fn prod() -> Context {
    ctx(&[("environment", "prod")])
}

fn qa_eu1() -> Context {
    ctx(&[("environment", "qa"), ("cluster", "eu1")])
}

fn qa_us2() -> Context {
    ctx(&[("environment", "qa"), ("cluster", "us2")])
}

/// The contexts of Java's `ManagerEvaluateTest`.
fn contexts() -> Vec<Context> {
    vec![
        Context::new(),
        prod(),
        qa(),
        qa_eu1(),
        qa_us2(),
        ctx(&[("cluster", "eu1")]),
        ctx(&[("user", "joe")]),
    ]
}

fn flags(json: &str) -> FeatureFlagManager {
    let memory = InMemory::new();
    memory.load_feature_flags(json).unwrap();
    memory.feature_flags()
}

fn one_flag(entry: &str) -> FeatureFlagManager {
    flags(&format!(r#"{{ "feature-flags": {{ "f": {entry} }} }}"#))
}

fn pairs<T>(evaluation: &Evaluation<T>) -> Vec<(&str, &str)> {
    evaluation.matches().collect()
}

fn summary(evaluation: &Evaluation<bool>) -> (bool, Reason, Vec<(&str, &str)>) {
    (*evaluation.value(), evaluation.reason(), pairs(evaluation))
}

#[test]
fn flag_reasons() {
    let flags = flags(FLAGS);
    assert_eq!(
        summary(&flags.evaluate("missing", &qa())),
        (false, Reason::NotFound, vec![])
    );
    assert_eq!(
        summary(&flags.evaluate_or("missing", &qa(), true)),
        (true, Reason::NotFound, vec![])
    );
    assert_eq!(
        summary(&flags.evaluate("plain", &qa())),
        (true, Reason::Static, vec![])
    );
    assert_eq!(
        summary(&flags.evaluate("ruled", &prod())),
        (false, Reason::Default, vec![])
    );
    assert_eq!(
        summary(&flags.evaluate("ruled", &qa())),
        (true, Reason::Match, vec![("environment", "qa")])
    );
    assert_eq!(
        summary(&flags.evaluate("ruled", &qa_us2())),
        (true, Reason::Match, vec![("environment", "qa")])
    );
    assert_eq!(
        summary(&flags.evaluate("ruled", &qa_eu1())),
        (
            false,
            Reason::Match,
            vec![("environment", "qa"), ("cluster", "eu1")]
        )
    );
}

#[test]
fn found_flag_ignores_the_callers_default() {
    assert_eq!(
        summary(&flags(FLAGS).evaluate_or("ruled", &prod(), true)),
        (false, Reason::Default, vec![])
    );
}

#[test]
fn empty_and_unrelated_contexts_are_default() {
    let flags = flags(FLAGS);
    for context in [Context::new(), ctx(&[("cluster", "eu1")])] {
        assert_eq!(
            summary(&flags.evaluate("ruled", &context)),
            (false, Reason::Default, vec![])
        );
    }
}

#[test]
fn named_context_steps_have_no_bucket() {
    let evaluation = flags(FLAGS).evaluate("ruled", &qa_eu1());
    let steps: Vec<_> = evaluation
        .steps()
        .iter()
        .map(|step| (step.kind(), step.value(), step.matched_by()))
        .collect();
    assert_eq!(
        steps,
        [
            ("environment", "qa", MatchedBy::Context),
            ("cluster", "eu1", MatchedBy::Context)
        ]
    );
}

#[test]
fn null_flag_is_not_found_with_the_default() {
    // Java's isActive and evaluate throw a NullPointerException here (measured); Rust answers the caller's default.
    let flags = one_flag("null");
    assert_eq!(
        summary(&flags.evaluate_or("f", &qa(), true)),
        (true, Reason::NotFound, vec![])
    );
    assert!(flags.is_active_or("f", &qa(), true));
    assert_eq!(
        summary(&flags.evaluate("f", &qa())),
        (false, Reason::NotFound, vec![])
    );
}

#[test]
fn same_type_nested_is_matched_once() {
    // Measured: true (MATCH {environment=qa}).
    let flags = one_flag(
        r#"{ "value": false, "modifiers": { "type": "environment", "contexts": { "qa": { "value": false,
            "modifiers": { "type": "environment", "contexts": { "qa": { "value": true } } } } } } }"#,
    );
    let evaluation = flags.evaluate("f", &qa());
    assert_eq!(
        summary(&evaluation),
        (true, Reason::Match, vec![("environment", "qa")])
    );
    assert_eq!(evaluation.steps().len(), 2);
    assert_eq!(evaluation.to_string(), "true (MATCH {environment=qa})");
}

#[test]
fn steps_follow_the_tree_not_the_context() {
    // Measured: true (MATCH {environment=qa, cluster=eu1}).
    let flags = one_flag(
        r#"{ "value": false, "modifiers": { "type": "environment", "contexts": { "qa": { "value": false,
            "modifiers": { "type": "cluster", "contexts": { "eu1": { "value": true } } } } } } }"#,
    );
    let evaluation = flags.evaluate("f", &ctx(&[("cluster", "eu1"), ("environment", "qa")]));
    assert_eq!(
        evaluation.to_string(),
        "true (MATCH {environment=qa, cluster=eu1})"
    );
    let kinds: Vec<_> = evaluation.steps().iter().map(|step| step.kind()).collect();
    assert_eq!(kinds, ["environment", "cluster"]);
    // Measured: false (DEFAULT).
    assert_eq!(
        flags.evaluate("f", &ctx(&[("user", "x")])).to_string(),
        "false (DEFAULT)"
    );
}

#[test]
fn match_back_to_the_base_value_is_a_match() {
    // Measured: true (MATCH {environment=qa}) and true (DEFAULT).
    let same = one_flag(
        r#"{ "value": true, "modifiers": { "type": "environment", "contexts": { "qa": { "value": true } } } }"#,
    );
    assert_eq!(
        summary(&same.evaluate("f", &qa())),
        (true, Reason::Match, vec![("environment", "qa")])
    );
    let empty =
        one_flag(r#"{ "value": true, "modifiers": { "type": "environment", "contexts": {} } }"#);
    assert_eq!(
        summary(&empty.evaluate("f", &qa())),
        (true, Reason::Default, vec![])
    );
}

#[test]
fn empty_caller_value_matches_an_empty_name() {
    // Measured: true (MATCH {user=}).
    let flags = one_flag(
        r#"{ "value": false, "modifiers": { "type": "user", "contexts": { "": { "value": true } } } }"#,
    );
    let evaluation = flags.evaluate("f", &ctx(&[("user", "")]));
    assert_eq!(
        summary(&evaluation),
        (true, Reason::Match, vec![("user", "")])
    );
    assert_eq!(evaluation.to_string(), "true (MATCH {user=})");
}

#[test]
fn evaluation_outlives_a_reload() {
    let memory = InMemory::new();
    memory.load_feature_flags(FLAGS).unwrap();
    let evaluation = memory.feature_flags().evaluate("ruled", &qa());
    memory
        .load_feature_flags(r#"{ "feature-flags": { "other": { "value": true } } }"#)
        .unwrap();
    assert_eq!(
        summary(&evaluation),
        (true, Reason::Match, vec![("environment", "qa")])
    );
    assert_eq!(
        memory.feature_flags().evaluate("ruled", &qa()).reason(),
        Reason::NotFound
    );
}

#[test]
fn evaluate_agrees_with_is_active() {
    let flags = flags(FLAGS);
    for context in contexts() {
        for name in ["plain", "ruled", "missing"] {
            assert_eq!(
                *flags.evaluate(name, &context).value(),
                flags.is_active(name, &context),
                "{name} {context:?}"
            );
            assert_eq!(
                *flags.evaluate_or(name, &context, true).value(),
                flags.is_active_or(name, &context, true),
                "{name} {context:?}"
            );
        }
    }
}

const NUMBER: &str = "io.github.lichtsinn.ageris.core.configs.NumberConfig";

#[derive(Debug, serde::Deserialize, PartialEq)]
struct Number {
    number: i32,
}

/// Java's `CONFIGS`: 1 by default, 2 in qa, 3 in qa on eu1.
const CONFIGS: &str = r#"{ "configs": {
    "io.github.lichtsinn.ageris.core.configs.NumberConfig": { "value": { "number": 1 }, "modifiers": { "type": "environment", "contexts": {
        "qa": { "value": { "number": 2 }, "modifiers": { "type": "cluster", "contexts": {
            "eu1": { "value": { "number": 3 } } } } } } } } } }"#;

/// Java's `JSON_CONFIGS`, read as JSON values since nothing is registered.
const JSON_CONFIGS: &str = r#"{ "configs": {
    "plain": { "value": { "number": 1 } },
    "ruled": { "value": { "number": 1 }, "modifiers": { "type": "environment", "contexts": {
        "qa": { "value": { "number": 2 }, "modifiers": { "type": "cluster", "contexts": {
            "eu1": { "value": { "number": 3 } } } } } } } } } }"#;

fn numbers() -> ConfigManager {
    let memory = InMemory::new();
    let configs = memory.configs().register::<Number>(NUMBER).unwrap();
    memory.load_configs(CONFIGS).unwrap();
    configs
}

fn json_configs(json: &str) -> ConfigManager {
    let memory = InMemory::new();
    memory.load_configs(json).unwrap();
    memory.configs()
}

fn number(evaluation: &Evaluation<Arc<Number>>) -> (i32, Reason, Vec<(&str, &str)>) {
    (
        evaluation.value().number,
        evaluation.reason(),
        pairs(evaluation),
    )
}

#[test]
fn config_reasons() {
    let configs = numbers();
    assert_eq!(
        number(&configs.evaluate::<Number>(NUMBER, &prod()).unwrap()),
        (1, Reason::Default, vec![])
    );
    assert_eq!(
        number(&configs.evaluate::<Number>(NUMBER, &qa_eu1()).unwrap()),
        (
            3,
            Reason::Match,
            vec![("environment", "qa"), ("cluster", "eu1")]
        )
    );
}

#[test]
fn config_without_modifiers_is_static() {
    let memory = InMemory::new();
    memory.set_config(NUMBER, Number { number: 9 }).unwrap();
    let evaluation = memory.configs().evaluate::<Number>(NUMBER, &qa()).unwrap();
    assert_eq!(number(&evaluation), (9, Reason::Static, vec![]));
}

#[test]
fn evaluated_config_is_the_stored_arc() {
    let configs = numbers();
    for context in contexts() {
        let evaluation = configs.evaluate::<Number>(NUMBER, &context).unwrap();
        assert!(Arc::ptr_eq(
            &configs.get::<Number>(NUMBER, &context).unwrap(),
            evaluation.value()
        ));
    }
}

#[test]
fn missing_typed_config_fails_as_get() {
    // Java answers NOT_FOUND with a new instance from the no-argument constructor; Rust has none, and fails as get does.
    let configs = numbers();
    assert_eq!(
        configs.evaluate::<Number>("missing", &qa()).unwrap_err(),
        Error::NotFound("missing".to_owned())
    );
}

#[test]
fn wrong_type_fails_as_get() {
    let configs = numbers();
    let error = configs.evaluate::<String>(NUMBER, &qa()).unwrap_err();
    assert!(matches!(error, Error::WrongType { .. }), "{error:?}");
    assert_eq!(error, configs.get::<String>(NUMBER, &qa()).unwrap_err());
    assert!(matches!(
        configs.evaluate::<Value>(NUMBER, &qa()),
        Err(Error::WrongType { .. })
    ));
}

#[test]
fn null_config_is_not_found() {
    // Java's getConfig and evaluate throw a NullPointerException here (measured); Rust fails as get does.
    let configs = json_configs(r#"{ "configs": { "c": null } }"#);
    assert_eq!(
        configs.evaluate::<Value>("c", &qa()).unwrap_err(),
        Error::NotFound("c".to_owned())
    );
}

#[test]
fn json_config_reasons() {
    let configs = json_configs(JSON_CONFIGS);
    let missing = configs.evaluate::<Value>("missing", &qa()).unwrap();
    assert_eq!(**missing.value(), json!({}));
    assert_eq!(missing.reason(), Reason::NotFound);
    assert_eq!(missing.to_string(), "{} (NOT_FOUND)");
    assert!(Arc::ptr_eq(
        missing.value(),
        &configs.get::<Value>("missing", &qa()).unwrap()
    ));

    assert_eq!(
        configs.evaluate::<Value>("plain", &qa()).unwrap().reason(),
        Reason::Static
    );
    assert_eq!(
        configs
            .evaluate::<Value>("ruled", &prod())
            .unwrap()
            .reason(),
        Reason::Default
    );
    let matched = configs.evaluate::<Value>("ruled", &qa_us2()).unwrap();
    assert_eq!(**matched.value(), json!({ "number": 2 }));
    assert_eq!(matched.reason(), Reason::Match);
    assert_eq!(pairs(&matched), [("environment", "qa")]);

    // Measured: null (STATIC) and {"a":1} (STATIC).
    let values = json_configs(
        r#"{ "configs": { "nullvalue": { "value": null }, "obj": { "value": { "a": 1 } } } }"#,
    );
    assert_eq!(
        values
            .evaluate::<Value>("nullvalue", &qa())
            .unwrap()
            .to_string(),
        "null (STATIC)"
    );
    assert_eq!(
        values.evaluate::<Value>("obj", &qa()).unwrap().to_string(),
        r#"{"a":1} (STATIC)"#
    );
}

#[test]
fn evaluate_agrees_with_get() {
    let typed = numbers();
    let json = json_configs(JSON_CONFIGS);
    for context in contexts() {
        for key in [NUMBER, "missing"] {
            match (
                typed.get::<Number>(key, &context),
                typed.evaluate::<Number>(key, &context),
            ) {
                (Ok(got), Ok(evaluated)) => assert!(Arc::ptr_eq(&got, evaluated.value())),
                (Err(got), Err(evaluated)) => assert_eq!(got, evaluated),
                other => panic!("{key} {context:?}: {other:?}"),
            }
        }
        for key in ["plain", "ruled", "missing"] {
            let got = json.get::<Value>(key, &context).unwrap();
            let evaluated = json.evaluate::<Value>(key, &context).unwrap();
            assert!(Arc::ptr_eq(&got, evaluated.value()), "{key} {context:?}");
        }
    }
}

#[test]
fn in_memory_values_are_static() {
    let memory = InMemory::new();
    memory.set_flag("enable-checkout", true);
    let flags = memory.feature_flags();
    assert_eq!(
        flags.evaluate("enable-checkout", &qa()).reason(),
        Reason::Static
    );
    assert_eq!(
        flags.evaluate("enable-search", &qa()).reason(),
        Reason::NotFound
    );
    memory.remove_flag("enable-checkout");
    assert_eq!(
        flags.evaluate("enable-checkout", &qa()).reason(),
        Reason::NotFound
    );

    memory.set_config(NUMBER, Number { number: 4 }).unwrap();
    let evaluation = memory.configs().evaluate::<Number>(NUMBER, &qa()).unwrap();
    assert_eq!(number(&evaluation), (4, Reason::Static, vec![]));
}
