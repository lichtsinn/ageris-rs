// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Answers Ageris for Java gives for configs: its test fixture `configs/configs.json` (copied byte for byte, never
//! edited) and the values of `ContextEvaluateTest`, all measured or asserted in Java.

use ageris::testing::InMemory;
use ageris::{ConfigManager, Context};
use serde::Deserialize;
use serde_json::{Value, json};

const CONFIGS: &str = include_str!("fixtures/configs/configs.json");
const PACKAGE: &str = "io.github.lichtsinn.ageris.core.configs.";

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct XjConfig {
    hosts: Vec<String>,
    port: i32,
    timeout_seconds: i64,
    description: String,
}

fn ctx(pairs: &[(&str, &str)]) -> Context {
    pairs
        .iter()
        .fold(Context::new(), |c, (t, v)| c.with(*t, *v))
}

fn xj(hosts: &[&str], port: i32, timeout_seconds: i64, description: &str) -> XjConfig {
    XjConfig {
        hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        port,
        timeout_seconds,
        description: description.to_owned(),
    }
}

#[test]
fn xj_config_fixture() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs
        .register::<XjConfig>(format!("{PACKAGE}XJConfig"))
        .unwrap();
    memory.load_configs(CONFIGS).unwrap();
    let get = |pairs: &[(&str, &str)]| {
        configs
            .get::<XjConfig>(&format!("{PACKAGE}XJConfig"), &ctx(pairs))
            .unwrap()
    };

    let default = xj(&["invalid-host"], -1, -1, "Invalid default config.");
    let qa = xj(&["xj2001"], 4554, 60, "Environment is QA");
    assert_eq!(*get(&[]), default);
    assert_eq!(*get(&[("environment", "qa")]), qa);
    assert_eq!(
        *get(&[("environment", "qa"), ("cluster", "cem341")]),
        xj(
            &["xj9012"],
            4554,
            10,
            "Environment is QA and cluster is cem341."
        )
    );
    assert_eq!(*get(&[("environment", "qa"), ("cluster", "x")]), qa);
    assert_eq!(
        *get(&[("environment", "prod")]),
        xj(
            &["xj1001", "xj1002"],
            4554,
            60,
            "Environment is Production."
        )
    );
    assert_eq!(*get(&[("cluster", "cem341")]), default);

    // Java's typed manager refuses these two names, which have no class; Rust reads them as JSON, as Java's JSON
    // manager does.
    let none = Context::new();
    assert_eq!(
        *configs
            .get::<Value>(&format!("{PACKAGE}JsonOnlyTeamConfig"), &none)
            .unwrap(),
        json!({ "zip": 94402, "dashboard": "Team Tiger" })
    );
    assert_eq!(
        *configs
            .get::<Value>(&format!("{PACKAGE}BadConfig"), &none)
            .unwrap(),
        json!({ "timeoutSeconds": 60 })
    );
}

/// `ContextEvaluateTest`'s trees, written as files with text values.
fn texts(entry: &str) -> ConfigManager {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<String>("c").unwrap();
    memory
        .load_configs(&format!(r#"{{ "configs": {{ "c": {entry} }} }}"#))
        .unwrap();
    configs
}

fn text(configs: &ConfigManager, pairs: &[(&str, &str)]) -> String {
    String::clone(&configs.get::<String>("c", &ctx(pairs)).unwrap())
}

#[test]
fn context_values_as_java_context_evaluate_test() {
    let ruled = texts(
        r#"{ "value": "base", "modifiers": { "type": "environment", "contexts": {
            "qa": { "value": "qa", "modifiers": { "type": "cluster", "contexts": { "eu1": { "value": "qa-eu1" } } } } } } }"#,
    );
    let plain = texts(r#"{ "value": "base" }"#);
    let with_null = texts(
        r#"{ "value": "base", "modifiers": { "type": "environment", "contexts": { "qa": null } } }"#,
    );
    let nested = texts(
        r#"{ "value": "base", "modifiers": { "type": "environment", "contexts": {
            "qa": { "value": "outer", "modifiers": { "type": "environment", "contexts": { "qa": { "value": "inner" } } } } } } }"#,
    );

    let contexts: [&[(&str, &str)]; 7] = [
        &[],
        &[("environment", "prod")],
        &[("environment", "qa")],
        &[("environment", "qa"), ("cluster", "eu1")],
        &[("environment", "qa"), ("cluster", "us2")],
        &[("cluster", "eu1")],
        &[("user", "joe")],
    ];
    let ruled_values = ["base", "base", "qa", "qa-eu1", "qa", "base", "base"];
    for (context, expected) in contexts.iter().zip(ruled_values) {
        assert_eq!(text(&ruled, context), expected, "{context:?}");
        assert_eq!(text(&plain, context), "base", "{context:?}");
        assert_eq!(text(&with_null, context), "base", "{context:?}");
    }
    assert_eq!(text(&nested, &[("environment", "qa")]), "inner");
}
