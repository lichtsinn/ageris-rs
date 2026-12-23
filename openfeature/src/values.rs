// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The JSON of a config as the value an OpenFeature caller receives.

use open_feature::{StructValue, Value};
use serde_json::Value as Json;

/// Why a config has no structure value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unfit {
    /// The SDK's object lookup answers only a JSON object.
    NotAnObject,
    /// The SDK has no null value, and leaving one out of a list would move the elements after it.
    NullInList,
}

/// The JSON type of `json`, as Java's provider names it.
pub(crate) fn json_type(json: &Json) -> &'static str {
    match json {
        Json::Object(_) => "object",
        Json::Array(_) => "array",
        Json::String(_) => "string",
        Json::Number(_) => "number",
        Json::Bool(_) => "boolean",
        Json::Null => "null",
    }
}

/// An object as a structure, all the way down. A member that is null is left out.
pub(crate) fn to_struct(json: &Json) -> Result<StructValue, Unfit> {
    let Json::Object(members) = json else {
        return Err(Unfit::NotAnObject);
    };
    structure(members)
}

fn structure(members: &serde_json::Map<String, Json>) -> Result<StructValue, Unfit> {
    let mut structure = StructValue::default();
    for (name, member) in members {
        if let Some(value) = value(member)? {
            structure.fields.insert(name.clone(), value);
        }
    }
    Ok(structure)
}

/// `None` for null. A whole number that fits `i64` stays whole; every other number is a float.
fn value(json: &Json) -> Result<Option<Value>, Unfit> {
    Ok(Some(match json {
        Json::Object(members) => Value::Struct(structure(members)?),
        Json::Array(elements) => Value::Array(
            elements
                .iter()
                .map(|element| value(element)?.ok_or(Unfit::NullInList))
                .collect::<Result<_, _>>()?,
        ),
        Json::String(text) => Value::String(text.clone()),
        Json::Bool(value) => Value::Bool(*value),
        Json::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(whole), _) => Value::Int(whole),
            (None, Some(decimal)) => Value::Float(decimal),
            // Ageris refuses a config with a number that is neither.
            (None, None) => return Ok(None),
        },
        Json::Null => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use std::thread;

    use ageris::Context;
    use ageris::testing::InMemory;
    use open_feature::{StructValue, Value};
    use serde_json::json;

    use super::{Unfit, json_type, to_struct};

    fn parsed(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap()
    }

    /// The value `json` converts to, as the member `v` of an object.
    fn value(json: &str) -> Value {
        let mut converted = to_struct(&parsed(&format!(r#"{{"v":{json}}}"#))).unwrap();
        converted.fields.remove("v").unwrap()
    }

    fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
        let Value::Struct(members) = value else {
            panic!("not a structure: {value:?}");
        };
        &members.fields[name]
    }

    #[test]
    fn single_values() {
        assert_eq!(value(r#""hello""#), Value::String("hello".to_owned()));
        assert_eq!(value("true"), Value::Bool(true));
        assert_eq!(value("10"), Value::Int(10));
        // Java: a double. Rust's integers have 64 bits.
        assert_eq!(value("12345678901"), Value::Int(12_345_678_901));
        assert_eq!(value("0.25"), Value::Float(0.25));
        assert_eq!(value("1000000000000000000000000000000"), Value::Float(1e30));
    }

    #[test]
    fn whole_numbers_at_the_edges() {
        assert_eq!(value("2147483648"), Value::Int(2_147_483_648));
        assert_eq!(value("9223372036854775807"), Value::Int(i64::MAX));
        assert_eq!(value("-9223372036854775808"), Value::Int(i64::MIN));
        assert_eq!(
            value("9223372036854775808"),
            Value::Float(9_223_372_036_854_775_808.0)
        );
        assert_eq!(value("3.0"), Value::Float(3.0));
    }

    #[test]
    fn objects_and_lists_are_converted_all_the_way_down() {
        let converted = value(
            r#"{ "max": 10, "hosts": ["a", "b"], "nested": { "on": true, "none": null, "list": [ { "deep": 1.5 } ] } }"#,
        );

        assert_eq!(member(&converted, "max"), &Value::Int(10));
        assert_eq!(
            member(&converted, "hosts"),
            &Value::Array(vec![
                Value::String("a".to_owned()),
                Value::String("b".to_owned())
            ])
        );
        let nested = member(&converted, "nested");
        assert_eq!(member(nested, "on"), &Value::Bool(true));
        let Value::Struct(members) = nested else {
            panic!("not a structure: {nested:?}");
        };
        assert!(!members.fields.contains_key("none"));
        let Value::Array(list) = member(nested, "list") else {
            panic!("not a list");
        };
        assert_eq!(member(&list[0], "deep"), &Value::Float(1.5));
    }

    #[test]
    fn empty_object_and_empty_list() {
        assert_eq!(to_struct(&json!({})), Ok(StructValue::default()));
        assert_eq!(value("[]"), Value::Array(vec![]));
    }

    #[test]
    fn only_an_object_is_a_struct() {
        for json in [json!("a"), json!(1), json!(true), json!([]), json!(null)] {
            assert_eq!(to_struct(&json), Err(Unfit::NotAnObject), "{json}");
        }
    }

    #[test]
    fn nulls_are_left_out_of_objects_and_refused_in_lists() {
        let object = to_struct(&json!({"a": null, "b": 1})).unwrap();
        assert_eq!(object, StructValue::default().with_field("b", 1i64));

        assert_eq!(
            to_struct(&json!({"a": [1, null, 2]})),
            Err(Unfit::NullInList)
        );
        assert_eq!(
            to_struct(&json!({"a": [{"b": [null]}]})),
            Err(Unfit::NullInList)
        );
    }

    #[test]
    fn json_types_are_named_as_in_java() {
        for (json, name) in [
            (json!({}), "object"),
            (json!([]), "array"),
            (json!(""), "string"),
            (json!(1.5), "number"),
            (json!(false), "boolean"),
            (json!(null), "null"),
        ] {
            assert_eq!(json_type(&json), name);
        }
    }

    #[test]
    fn the_deepest_config_converts_on_a_worker_stack() {
        let levels = 990;
        let json = format!(
            r#"{{"configs":{{"deep":{{"value":{}1{}}}}}}}"#,
            r#"{"a":"#.repeat(levels),
            "}".repeat(levels)
        );
        let memory = InMemory::new();
        memory.load_configs(&json).unwrap();
        let config = memory
            .configs()
            .get::<serde_json::Value>("deep", &Context::new())
            .unwrap();

        // The stack of a Tokio worker thread.
        thread::scope(|scope| {
            thread::Builder::new()
                .stack_size(2 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    let converted = to_struct(&config).unwrap();
                    let copy = converted.clone();
                    drop(converted);
                    drop(copy);
                })
                .unwrap()
                .join()
                .unwrap();
        });
    }
}
