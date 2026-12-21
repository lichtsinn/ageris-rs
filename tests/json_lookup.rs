// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The untyped lookup of a JSON config, `evaluate::<serde_json::Value>`, for the shapes an OpenFeature provider reads: a
//! text, a whole number that fits in `i32`, any number as `f64`, and any value as an object. The reasons are those of
//! `json_config_reasons` in `tests/evaluate.rs`.

use ageris::testing::InMemory;
use ageris::{ConfigManager, Context, Error, Reason};
use serde_json::{Value, json};

const FILE: &str = r#"{ "configs": {
    "text": { "value": "blue", "modifiers": { "type": "environment", "contexts": { "qa": { "value": "green" } } } },
    "count": { "value": 42 },
    "largest": { "value": 2147483647 },
    "beyond": { "value": 2147483648 },
    "ratio": { "value": 1.5 },
    "object": { "value": { "a": 1, "b": [true, null, "x"] } }
} }"#;

fn manager() -> ConfigManager {
    let memory = InMemory::new();
    memory.load_configs(FILE).unwrap();
    memory.configs()
}

fn environment(name: &str) -> Context {
    Context::new().with("environment", name)
}

/// The value as a provider reads a whole number: only one that fits in `i32`.
fn as_i32(value: &Value) -> Option<i32> {
    value.as_i64().and_then(|n| i32::try_from(n).ok())
}

#[test]
fn a_text_is_a_json_string() {
    let configs = manager();

    let qa = configs
        .evaluate::<Value>("text", &environment("qa"))
        .unwrap();
    assert_eq!(**qa.value(), json!("green"));
    assert_eq!(qa.value().as_str(), Some("green"));
    assert_eq!(qa.reason(), Reason::Match);
    assert_eq!(qa.matches().collect::<Vec<_>>(), [("environment", "qa")]);

    let prod = configs
        .evaluate::<Value>("text", &environment("prod"))
        .unwrap();
    assert_eq!(prod.value().as_str(), Some("blue"));
    assert_eq!(prod.reason(), Reason::Default);
}

#[test]
fn a_whole_number_that_fits_in_i32() {
    let configs = manager();
    let answer = |name: &str| configs.evaluate::<Value>(name, &Context::new()).unwrap();

    let count = answer("count");
    assert_eq!(**count.value(), json!(42));
    assert_eq!(count.reason(), Reason::Static);
    assert_eq!(as_i32(count.value()), Some(42));

    assert_eq!(as_i32(answer("largest").value()), Some(i32::MAX));

    // One more than i32 holds stays an exact integer, so that a caller can tell it does not fit.
    let beyond = answer("beyond");
    assert_eq!(beyond.value().as_i64(), Some(2_147_483_648));
    assert_eq!(as_i32(beyond.value()), None);

    // A fraction is no whole number.
    assert_eq!(as_i32(answer("ratio").value()), None);
}

#[test]
fn any_number_as_f64() {
    let configs = manager();
    let float = |name: &str| {
        configs
            .evaluate::<Value>(name, &Context::new())
            .unwrap()
            .value()
            .as_f64()
    };

    assert_eq!(float("ratio"), Some(1.5));
    assert_eq!(float("count"), Some(42.0));
    assert_eq!(float("beyond"), Some(2_147_483_648.0));
    assert_eq!(float("text"), None);
}

#[test]
fn any_value_as_an_object() {
    let configs = manager();

    let object = configs
        .evaluate::<Value>("object", &Context::new())
        .unwrap();
    assert_eq!(**object.value(), json!({ "a": 1, "b": [true, null, "x"] }));
    assert_eq!(object.reason(), Reason::Static);

    // Every name of the file answers, whatever kind of value it holds, so that any of them can be handed on.
    for name in configs.names() {
        assert!(
            configs.evaluate::<Value>(&name, &Context::new()).is_ok(),
            "{name}"
        );
    }
}

#[test]
fn a_missing_name_is_an_empty_object() {
    let configs = manager();

    let missing = configs
        .evaluate::<Value>("missing", &Context::new())
        .unwrap();

    assert_eq!(**missing.value(), json!({}));
    assert_eq!(missing.reason(), Reason::NotFound);
    assert_eq!(missing.to_string(), "{} (NOT_FOUND)");
}

#[test]
fn a_registered_name_is_wrong_type() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<u32>("count").unwrap();
    memory.load_configs(FILE).unwrap();

    assert!(matches!(
        configs.evaluate::<Value>("count", &Context::new()),
        Err(Error::WrongType { .. })
    ));
    // The names registered with no type are still read as JSON.
    assert_eq!(
        **configs
            .evaluate::<Value>("ratio", &Context::new())
            .unwrap()
            .value(),
        json!(1.5)
    );
}
