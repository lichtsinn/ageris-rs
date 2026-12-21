// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Configs: typed values registered up front, JSON values for the rest, and the answers Java gives for the same file.
//! Values marked as measured were measured against Ageris for Java (Jackson 2.22.3).

use std::sync::Arc;

use ageris::testing::InMemory;
use ageris::{ConfigManager, Context, Error};
use serde::Deserialize;
use serde_json::{Value, json};

const NUMBER: &str = "io.github.lichtsinn.ageris.core.configs.NumberConfig";

#[derive(Debug, Deserialize, PartialEq)]
struct Number {
    number: i32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct StrictNumber {
    number: i32,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Limits {
    max: u32,
    hosts: Vec<String>,
}

fn ctx(pairs: &[(&str, &str)]) -> Context {
    pairs
        .iter()
        .fold(Context::new(), |c, (t, v)| c.with(*t, *v))
}

/// A manager with `Number` registered under Java's class name, loaded with `json`.
fn numbers(json: &str) -> Result<ConfigManager, Error> {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>(NUMBER)?;
    memory.load_configs(json)?;
    Ok(configs)
}

/// A manager with nothing registered, loaded with `json`.
fn unregistered(json: &str) -> Result<ConfigManager, Error> {
    let memory = InMemory::new();
    memory.load_configs(json)?;
    Ok(memory.configs())
}

/// A file with one entry `name`.
fn file(name: &str, entry: &str) -> String {
    format!(r#"{{ "configs": {{ "{name}": {entry} }} }}"#)
}

fn number(configs: &ConfigManager, context: &Context) -> i32 {
    configs.get::<Number>(NUMBER, context).unwrap().number
}

fn format_error(result: Result<ConfigManager, Error>) -> String {
    match result {
        Err(Error::Format(message)) => message,
        other => panic!("expected a format error, got {other:?}"),
    }
}

const TREE: &str = r#"{ "value": { "number": 1 }, "modifiers": { "type": "environment", "contexts": {
    "qa": { "value": { "number": 2 }, "modifiers": { "type": "cluster", "contexts": { "eu-1": { "value": { "number": 3 } } } } } } } }"#;

#[test]
fn registered_entry_answers_per_context() {
    let configs = numbers(&file(NUMBER, TREE)).unwrap();

    assert_eq!(number(&configs, &Context::new()), 1);
    assert_eq!(number(&configs, &ctx(&[("environment", "production")])), 1);
    assert_eq!(number(&configs, &ctx(&[("environment", "qa")])), 2);
    assert_eq!(
        number(
            &configs,
            &ctx(&[("environment", "qa"), ("cluster", "us-1")])
        ),
        2
    );
    assert_eq!(
        number(
            &configs,
            &ctx(&[("environment", "qa"), ("cluster", "eu-1")])
        ),
        3
    );
    assert_eq!(configs.names(), [NUMBER]);
}

#[test]
fn every_level_is_deserialized_at_load() {
    let broken = r#"{ "value": { "number": 1 }, "modifiers": { "type": "environment", "contexts": { "qa": { "value": { "number": "x" } } } } }"#;

    let message = format_error(numbers(&file(NUMBER, broken)));

    assert!(
        message.starts_with(&format!("cannot read {NUMBER}: ")),
        "{message}"
    );
}

#[test]
fn unregistered_entry_is_a_json_value() {
    let configs = unregistered(&file(
        "limits",
        r#"{ "value": { "max": 10, "hosts": ["a"] }, "modifiers": { "type": "plan", "contexts": { "pro": { "value": { "max": 100, "hosts": ["a", "b"] } } } } }"#,
    ))
    .unwrap();

    assert_eq!(
        *configs
            .get::<Value>("limits", &ctx(&[("plan", "pro")]))
            .unwrap(),
        json!({ "max": 100, "hosts": ["a", "b"] })
    );
    assert_eq!(
        *configs.get::<Value>("limits", &Context::new()).unwrap(),
        json!({ "max": 10, "hosts": ["a"] })
    );
}

#[test]
fn registered_struct_is_read_from_the_file() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Limits>("limits").unwrap();
    memory
        .load_configs(&file(
            "limits",
            r#"{ "value": { "max": 10, "hosts": ["a"] } }"#,
        ))
        .unwrap();

    assert_eq!(
        *configs.get::<Limits>("limits", &Context::new()).unwrap(),
        Limits {
            max: 10,
            hosts: vec!["a".to_owned()]
        }
    );
}

const NULL_IN_ENTRY: &str = r#"{ "value": null }"#;
const NULL_IN_CONTEXT: &str = r#"{ "value": { "number": 1 }, "modifiers": { "type": "environment", "contexts": { "qa": { "value": null } } } }"#;
const NULL_IN_RULE: &str = r#"{ "value": { "number": 1 }, "modifiers": { "type": "user", "rules": [ { "in": ["joe"], "value": null } ] } }"#;

#[test]
fn null_values_are_refused_for_registered_types() {
    for (entry, problem) in [
        (NULL_IN_ENTRY, "an entry needs a \"value\""),
        (NULL_IN_CONTEXT, "an entry needs a \"value\""),
        (NULL_IN_RULE, "a rule needs a \"value\""),
    ] {
        assert_eq!(
            format_error(numbers(&file(NUMBER, entry))),
            format!("cannot read {NUMBER}: {problem}")
        );
    }
}

#[test]
fn null_values_load_as_json_null() {
    for (entry, context) in [
        (NULL_IN_ENTRY, ctx(&[])),
        (NULL_IN_CONTEXT, ctx(&[("environment", "qa")])),
        (NULL_IN_RULE, ctx(&[("user", "joe")])),
    ] {
        let configs = unregistered(&file("k", entry)).unwrap();
        assert_eq!(*configs.get::<Value>("k", &context).unwrap(), Value::Null);
    }
}

#[test]
fn null_entry_is_listed_and_not_found() {
    let configs = numbers(&file(NUMBER, "null")).unwrap();

    assert_eq!(configs.names(), [NUMBER]);
    assert_eq!(
        configs.get::<Number>(NUMBER, &Context::new()).unwrap_err(),
        Error::NotFound(NUMBER.to_owned())
    );
    let unregistered = unregistered(&file("k", "null")).unwrap();
    assert_eq!(
        unregistered.get::<Value>("k", &Context::new()).unwrap_err(),
        Error::NotFound("k".to_owned())
    );
}

#[test]
fn undefined_json_config_is_an_empty_object() {
    // Java's JsonConfigManager answers an empty object for a name the file does not define (measured: size 0).
    let configs = numbers(r#"{ "configs": {} }"#).unwrap();

    assert_eq!(
        *configs
            .get::<Value>("not-defined", &Context::new())
            .unwrap(),
        json!({})
    );
    assert_eq!(
        configs.get::<Number>(NUMBER, &Context::new()).unwrap_err(),
        Error::NotFound(NUMBER.to_owned())
    );
    assert!(matches!(
        configs.get::<Value>(NUMBER, &Context::new()),
        Err(Error::WrongType { .. })
    ));
    assert_eq!(
        configs
            .get::<Number>("not-defined", &Context::new())
            .unwrap_err(),
        Error::NotFound("not-defined".to_owned())
    );
}

/// The README says that `.unwrap_or_default()` also swallows `WrongType`.
#[test]
fn unwrap_or_default_swallows_the_wrong_type() {
    let memory = InMemory::new();
    memory.set_config("n", 5_u32).unwrap();
    let configs = memory.configs();

    let wrong = configs.get::<String>("n", &Context::new());

    assert!(matches!(wrong, Err(Error::WrongType { .. })));
    let swallowed = configs
        .get::<String>("n", &Context::new())
        .unwrap_or_default();
    assert!(swallowed.is_empty());
}

#[test]
fn register_borrows_the_manager_and_chains() {
    fn register_all(configs: &ConfigManager) -> Result<(), Error> {
        configs
            .register::<Number>(NUMBER)?
            .register::<Limits>("limits")?;
        Ok(())
    }
    let configs = InMemory::new().configs();
    register_all(&configs).unwrap();
    assert!(matches!(
        configs.register::<Limits>(NUMBER),
        Err(Error::AlreadyRegistered { .. })
    ));
    // The manager is still there after the error.
    assert!(configs.register::<Number>(NUMBER).is_ok());
}

#[test]
fn registering_twice() {
    let configs = ConfigManager::default();
    configs
        .register::<Number>(NUMBER)
        .unwrap()
        .register::<Number>(NUMBER)
        .unwrap();

    let error = configs.register::<Limits>(NUMBER).unwrap_err();

    assert_eq!(
        error,
        Error::AlreadyRegistered {
            key: NUMBER.to_owned(),
            registered: std::any::type_name::<Number>(),
            requested: std::any::type_name::<Limits>(),
        }
    );
    assert_eq!(
        error.to_string(),
        format!(
            "config {NUMBER} is registered as {}, not {}",
            std::any::type_name::<Number>(),
            std::any::type_name::<Limits>()
        )
    );
}

#[test]
fn lookup_errors() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>(NUMBER).unwrap();
    memory
        .load_configs(
            r#"{ "configs": {
            "io.github.lichtsinn.ageris.core.configs.NumberConfig": { "value": { "number": 1 } },
            "k": { "value": { "number": 1 } } } }"#,
        )
        .unwrap();
    let none = Context::new();

    assert_eq!(
        configs.get::<Limits>(NUMBER, &none).unwrap_err(),
        Error::WrongType {
            key: NUMBER.to_owned(),
            requested: std::any::type_name::<Limits>(),
            held: std::any::type_name::<Number>(),
        }
    );
    assert_eq!(
        configs.get::<Number>("k", &none).unwrap_err(),
        Error::WrongType {
            key: "k".to_owned(),
            requested: std::any::type_name::<Number>(),
            held: std::any::type_name::<Value>(),
        }
    );
    assert_eq!(
        configs.get::<Value>(NUMBER, &none).unwrap_err(),
        Error::WrongType {
            key: NUMBER.to_owned(),
            requested: std::any::type_name::<Value>(),
            held: std::any::type_name::<Number>(),
        }
    );
    assert_eq!(
        configs.get::<Number>("unknown", &none).unwrap_err(),
        Error::NotFound("unknown".to_owned())
    );
}

#[test]
fn key_written_twice_in_a_value_keeps_the_last() {
    // Measured: Java reads number 2 and {"a":2}.
    let configs = numbers(&file(
        NUMBER,
        r#"{ "value": { "number": 1, "number": 2 } }"#,
    ))
    .unwrap();
    assert_eq!(number(&configs, &Context::new()), 2);

    let json = unregistered(&file("k", r#"{ "value": { "a": 1, "a": 2 } }"#)).unwrap();
    assert_eq!(
        *json.get::<Value>("k", &Context::new()).unwrap(),
        json!({ "a": 2 })
    );
}

fn json_value(written: &str) -> Result<Value, Error> {
    let configs = unregistered(&file("k", &format!(r#"{{ "value": {written} }}"#)))?;
    Ok(Value::clone(&*configs.get::<Value>("k", &Context::new())?))
}

#[test]
fn numbers_as_java_reads_them() {
    assert_eq!(json_value("-0").unwrap(), json!(0));
    assert_eq!(json_value("1e-400").unwrap(), json!(0.0));
    assert_eq!(
        json_value("18446744073709551615").unwrap(),
        json!(18_446_744_073_709_551_615_u64)
    );
    assert_eq!(json_value("-9223372036854775808").unwrap(), json!(i64::MIN));
    for (written, problem) in [
        ("1e400", "is out of range of a double"),
        ("-1e400", "is out of range of a double"),
        ("18446744073709551616", "does not fit in 64 bits"),
        ("-9223372036854775809", "does not fit in 64 bits"),
    ] {
        assert_eq!(
            json_value(written).unwrap_err(),
            Error::Format(format!("cannot read k: number {written} {problem}"))
        );
    }

    let configs = numbers(&file(NUMBER, r#"{ "value": { "number": -0 } }"#)).unwrap();
    assert_eq!(number(&configs, &Context::new()), 0);
}

#[test]
fn structure_is_checked_as_for_flags() {
    // Measured: Java refuses these with the same problems as for flags.
    for entry in [
        r#"{ "value": { "number": 1 }, "extra": 1 }"#,
        r#"{ "value": { "number": 1 }, "value": { "number": 2 } }"#,
        r#"{ "value": { "number": 1 }, "modifiers": { "type": "user", "rules": [ { "percent": 101, "value": { "number": 2 } } ] } }"#,
        r#"{ "modifiers": { "type": "user", "contexts": {} } }"#,
    ] {
        assert!(numbers(&file(NUMBER, entry)).is_err(), "{entry}");
    }

    let typed_five = numbers(&file(
        NUMBER,
        r#"{ "value": { "number": 1 }, "modifiers": { "type": 5, "contexts": { "qa": { "value": { "number": 2 } } } }, "comment": [1, {}] }"#,
    ))
    .unwrap();
    assert_eq!(number(&typed_five, &ctx(&[("5", "qa")])), 2);

    assert!(numbers(r#"{ "configs": [1] }"#).unwrap().names().is_empty());
    assert_eq!(
        numbers(r#"{ "x": 1 }"#).unwrap_err(),
        Error::Format("missing root field configs".to_owned())
    );
    assert_eq!(
        numbers(r#"{ "configs": {}, "configs": {} }"#).unwrap_err(),
        Error::Format("root field configs appears twice".to_owned())
    );
}

#[test]
fn percent_rules_bucket_as_java() {
    // Measured: NumberConfig with one rule of the given percent answering 1, else 0.
    let users = [
        "joe", "anna", "ben", "Zoë", "山田", "", "user-1", "user-2", "user-3", "user-4", "user-5",
    ];
    for (percent, expected) in [
        ("50", [1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 0]),
        ("10", [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ("0.01", [0; 11]),
    ] {
        let configs = numbers(&file(
            NUMBER,
            &format!(
                r#"{{ "value": {{ "number": 0 }}, "modifiers": {{ "type": "user", "rules": [ {{ "percent": {percent}, "value": {{ "number": 1 }} }} ] }} }}"#
            ),
        ))
        .unwrap();
        let answers: Vec<i32> = users
            .iter()
            .map(|user| number(&configs, &ctx(&[("user", user)])))
            .collect();
        assert_eq!(answers, expected, "percent {percent}");
    }
}

#[test]
fn unknown_fields_follow_the_type() {
    let content = file(NUMBER, r#"{ "value": { "number": 1, "extra": 2 } }"#);

    // serde's default ignores the field.
    assert_eq!(number(&numbers(&content).unwrap(), &Context::new()), 1);

    // Java refuses it (measured: Unrecognized field "extra"), as a type with deny_unknown_fields does.
    let memory = InMemory::new();
    memory.configs().register::<StrictNumber>(NUMBER).unwrap();
    let message = match memory.load_configs(&content) {
        Err(Error::Format(message)) => message,
        other => panic!("expected a format error, got {other:?}"),
    };
    assert!(
        message.starts_with(&format!("cannot read {NUMBER}: ")),
        "{message}"
    );
    assert!(message.contains("extra"), "{message}");
}

#[test]
fn deep_value_loads_and_drops_on_a_small_stack() {
    // The root object, configs and the entry are levels 1 to 3: 997 arrays make the file 1000 deep, Jackson's limit.
    let value = format!("{}{}", "[".repeat(997), "]".repeat(997));
    let content = file("k", &format!(r#"{{ "value": {value} }}"#));

    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let configs = unregistered(&content).unwrap();
            let held: Arc<Value> = configs.get::<Value>("k", &Context::new()).unwrap();
            assert!(held.is_array());
            drop(configs);
            drop(held);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn unpaired_surrogate_in_a_value_is_refused_as_json() {
    // The one documented difference: Java reads it as '?'.
    assert!(
        matches!(json_value(r#""\ud83d""#), Err(Error::Json(message)) if message.starts_with("cannot read k: "))
    );
}

#[test]
fn decimals_round_as_java_reads_them() {
    // Measured: Jackson's DoubleNode holds the correctly rounded double.
    assert_eq!(
        json_value("9007199254740993.0").unwrap(),
        json!(9_007_199_254_740_992.0)
    );
    assert_eq!(
        json_value("2.874853415348535851e212").unwrap(),
        json!(2.874853415348536e212)
    );
    assert_eq!(
        json_value("2.2250738585072011e-308").unwrap(),
        json!(2.225073858507201e-308)
    );
}

#[test]
fn largest_double_loads_as_java_reads_it() {
    // Measured: Java reads 1.7976931348623158e308 as Double.MAX_VALUE.
    assert_eq!(
        json_value("1.7976931348623158e308").unwrap(),
        json!(f64::MAX)
    );
}
