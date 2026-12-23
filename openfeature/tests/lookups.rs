// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Lookups through the SDK's client, with the files and values of `AgerisProviderLookupTest.java`. Where Java expects
//! the caller's default with the reason `ERROR`, the Rust SDK answers an `Err` with the same code. The two Java tests of
//! null arguments are ruled out by the types.

use ageris::testing::InMemory;
use ageris_openfeature::AgerisProvider;
use open_feature::provider::FeatureProvider;
use open_feature::{
    Client, EvaluationContext, EvaluationDetails, EvaluationError, EvaluationErrorCode,
    EvaluationReason, OpenFeature, StructValue, Value,
};
use serde_json::json;

use EvaluationErrorCode::{FlagNotFound, TypeMismatch};
use EvaluationReason::{Default as ByDefault, Static, TargetingMatch};

const FLAGS: &str = r#"{ "feature-flags": {
    "always-on": { "value": true },
    "enable-checkout": { "value": false, "modifiers": { "type": "environment", "contexts": { "qa": { "value": false,
        "modifiers": { "type": "user", "contexts": { "joe": { "value": true } },
        "rules": [ { "in": ["anna"], "value": true }, { "percent": 10, "value": true } ] } } } } },
    "for-customers": { "value": false, "modifiers": { "type": "customer", "contexts": { "acme": { "value": true } } } },
    "by-tier": { "value": false, "modifiers": { "type": "tier", "contexts": { "3": { "value": true } } } },
    "shared-name": { "value": true } } }"#;

const CONFIGS: &str = r#"{ "configs": {
    "greeting": { "value": "hello", "modifiers": { "type": "user", "rules": [ { "in": ["anna"], "value": "hallo" } ] } },
    "max-items": { "value": 10, "modifiers": { "type": "environment", "contexts": { "qa": { "value": 99 } } } },
    "ratio": { "value": 0.25 },
    "too-big": { "value": 12345678901 },
    "largest": { "value": 2147483647 },
    "just-too-big": { "value": 2147483648 },
    "written-as-decimal": { "value": 3.0 },
    "limits": { "value": { "max": 10, "hosts": ["a", "b"] } },
    "nothing": { "value": null },
    "enabled": { "value": true },
    "shared-name": { "value": "a text" } } }"#;

fn memory(flags: &str, configs: &str) -> InMemory {
    let memory = InMemory::new();
    memory.load_feature_flags(flags).unwrap();
    memory.load_configs(configs).unwrap();
    memory
}

fn provider_of(memory: &InMemory) -> AgerisProvider {
    AgerisProvider::new(memory.feature_flags(), memory.configs())
}

/// A client of an API of its own, so that the tests share no state.
async fn client_of(provider: AgerisProvider) -> (OpenFeature, Client) {
    let mut api = OpenFeature::default();
    api.set_provider(provider).await;
    let client = api.create_client();
    (api, client)
}

async fn client() -> (OpenFeature, Client) {
    client_of(provider_of(&memory(FLAGS, CONFIGS))).await
}

fn context(targeting_key: Option<&str>, attributes: &[(&str, &str)]) -> EvaluationContext {
    let mut context = EvaluationContext::default();
    if let Some(key) = targeting_key {
        context = context.with_targeting_key(key);
    }
    for (name, value) in attributes {
        context = context.with_custom_field(*name, *value);
    }
    context
}

fn in_qa(targeting_key: &str) -> EvaluationContext {
    context(Some(targeting_key), &[("environment", "qa")])
}

fn found<T: PartialEq + std::fmt::Debug>(
    details: Result<EvaluationDetails<T>, EvaluationError>,
    value: T,
    reason: EvaluationReason,
) {
    let details = details.unwrap();
    assert_eq!(details.value, value);
    assert_eq!(details.reason, Some(reason));
}

/// The message of the error `details` must be.
fn failed<T: std::fmt::Debug>(
    details: Result<EvaluationDetails<T>, EvaluationError>,
    code: EvaluationErrorCode,
) -> String {
    let error = details.unwrap_err();
    assert_eq!(error.code, code, "{error:?}");
    error.message.unwrap()
}

#[test]
fn provider_is_named_ageris() {
    assert_eq!(provider_of(&InMemory::new()).metadata().name, "Ageris");
}

#[tokio::test]
async fn boolean_reasons() {
    let (_api, client) = client().await;

    found(
        client.get_bool_details("always-on", None, None).await,
        true,
        Static,
    );
    found(
        client.get_bool_details("enable-checkout", None, None).await,
        false,
        ByDefault,
    );
    found(
        client
            .get_bool_details("enable-checkout", Some(&in_qa("joe")), None)
            .await,
        true,
        TargetingMatch,
    );
    let qa = context(None, &[("environment", "qa")]);
    found(
        client
            .get_bool_details("enable-checkout", Some(&qa), None)
            .await,
        false,
        TargetingMatch,
    );
}

#[tokio::test]
async fn boolean_through_rules() {
    let (_api, client) = client().await;
    let production = context(Some("anna"), &[("environment", "production")]);

    for (caller, active) in [
        (in_qa("anna"), true),
        (in_qa("user-9"), true),
        (in_qa("user-15"), false),
        (production, false),
    ] {
        let value = client
            .get_bool_value("enable-checkout", Some(&caller), None)
            .await;
        assert_eq!(value.unwrap(), active, "{caller:?}");
    }
}

#[tokio::test]
async fn unknown_flag_says_not_found() {
    let (_api, client) = client().await;

    let message = failed(
        client.get_bool_details("nope", None, None).await,
        FlagNotFound,
    );
    assert_eq!(message, "No feature flag named nope");
    let message = failed(
        client.get_string_details("nope", None, None).await,
        FlagNotFound,
    );
    assert_eq!(message, "No JSON config named nope");
}

#[tokio::test]
async fn boolean_stored_as_a_json_config_is_not_a_flag() {
    let (_api, client) = client().await;

    failed(
        client.get_bool_details("enabled", None, None).await,
        FlagNotFound,
    );
}

#[tokio::test]
async fn name_used_for_a_flag_and_a_config_answers_both() {
    let (_api, client) = client().await;

    let flag = client.get_bool_value("shared-name", None, None).await;
    assert!(flag.unwrap());
    let config = client.get_string_value("shared-name", None, None).await;
    assert_eq!(config.unwrap(), "a text");
}

#[tokio::test]
async fn text() {
    let (_api, client) = client().await;
    let anna = context(Some("anna"), &[]);

    found(
        client.get_string_details("greeting", None, None).await,
        "hello".to_owned(),
        ByDefault,
    );
    found(
        client
            .get_string_details("greeting", Some(&anna), None)
            .await,
        "hallo".to_owned(),
        TargetingMatch,
    );
    failed(
        client.get_string_details("nope", None, None).await,
        FlagNotFound,
    );
    for key in ["max-items", "limits", "nothing"] {
        failed(
            client.get_string_details(key, None, None).await,
            TypeMismatch,
        );
    }
}

#[tokio::test]
async fn whole_number() {
    let (_api, client) = client().await;
    let qa = context(None, &[("environment", "qa")]);

    found(
        client.get_int_details("max-items", None, None).await,
        10,
        ByDefault,
    );
    found(
        client.get_int_details("max-items", Some(&qa), None).await,
        99,
        TargetingMatch,
    );
    failed(
        client.get_int_details("nope", None, None).await,
        FlagNotFound,
    );
    for key in ["ratio", "greeting", "written-as-decimal"] {
        failed(client.get_int_details(key, None, None).await, TypeMismatch);
    }
    found(
        client.get_int_details("largest", None, None).await,
        i64::from(i32::MAX),
        Static,
    );
    // Java's integers have 32 bits and refuse these two; Rust's have 64.
    found(
        client.get_int_details("too-big", None, None).await,
        12_345_678_901,
        Static,
    );
    found(
        client.get_int_details("just-too-big", None, None).await,
        2_147_483_648,
        Static,
    );
    found(
        client
            .get_float_details("written-as-decimal", None, None)
            .await,
        3.0,
        Static,
    );
}

#[tokio::test]
async fn whole_number_beyond_64_bits_is_a_mismatch() {
    let configs = r#"{ "configs": { "huge": { "value": 9223372036854775808 } } }"#;
    let (_api, client) = client_of(provider_of(&memory(FLAGS, configs))).await;

    failed(
        client.get_int_details("huge", None, None).await,
        TypeMismatch,
    );
    found(
        client.get_float_details("huge", None, None).await,
        9_223_372_036_854_775_808.0,
        Static,
    );
}

#[tokio::test]
async fn decimal_number() {
    let (_api, client) = client().await;

    found(
        client.get_float_details("ratio", None, None).await,
        0.25,
        Static,
    );
    found(
        client.get_float_details("max-items", None, None).await,
        10.0,
        ByDefault,
    );
    found(
        client.get_float_details("too-big", None, None).await,
        12_345_678_901.0,
        Static,
    );
    failed(
        client.get_float_details("greeting", None, None).await,
        TypeMismatch,
    );
    failed(
        client.get_float_details("nope", None, None).await,
        FlagNotFound,
    );
}

#[tokio::test]
async fn object() {
    let (_api, client) = client().await;

    let limits = client
        .get_struct_details::<StructValue>("limits", None, None)
        .await
        .unwrap();
    assert_eq!(limits.reason, Some(Static));
    assert_eq!(limits.value.fields["max"], Value::Int(10));
    assert_eq!(
        limits.value.fields["hosts"],
        Value::Array(vec![
            Value::String("a".to_owned()),
            Value::String("b".to_owned())
        ])
    );
    // Java returns these as values; the SDK's object lookup answers only an object.
    for key in ["greeting", "max-items", "nothing"] {
        failed(
            client
                .get_struct_details::<StructValue>(key, None, None)
                .await,
            TypeMismatch,
        );
    }
    failed(
        client
            .get_struct_details::<StructValue>("nope", None, None)
            .await,
        FlagNotFound,
    );
}

#[tokio::test]
async fn a_null_inside_a_list_is_a_mismatch() {
    let configs = r#"{ "configs": { "holes": { "value": { "list": [1, null] } } } }"#;
    let (_api, client) = client_of(provider_of(&memory(FLAGS, configs))).await;

    let message = failed(
        client
            .get_struct_details::<StructValue>("holes", None, None)
            .await,
        TypeMismatch,
    );
    assert_eq!(
        message,
        "JSON config holes has a null inside a list, which an OpenFeature value cannot hold"
    );
}

#[tokio::test]
async fn mismatch_says_what_was_there() {
    let (_api, client) = client().await;

    let message = failed(
        client.get_string_details("max-items", None, None).await,
        TypeMismatch,
    );
    assert_eq!(
        message,
        "JSON config max-items is not a text but of the JSON type number"
    );
    let message = failed(
        client.get_string_details("limits", None, None).await,
        TypeMismatch,
    );
    assert!(!message.contains("hosts"), "{message}");
}

#[tokio::test]
async fn no_variant_and_no_metadata() {
    let (_api, client) = client().await;

    let details = client
        .get_bool_details("enable-checkout", Some(&in_qa("joe")), None)
        .await
        .unwrap();
    assert_eq!(details.variant, None);
    assert!(details.flag_metadata.values.is_empty());
}

#[tokio::test]
async fn targeting_key_type_can_be_changed() {
    let memory = memory(FLAGS, CONFIGS);
    let provider = AgerisProvider::builder(memory.feature_flags(), memory.configs())
        .targeting_key_type("customer")
        .build();
    let (_api, customers) = client_of(provider).await;
    let (_other, users) = client().await;
    let acme = context(Some("acme"), &[]);

    let value = customers
        .get_bool_value("for-customers", Some(&acme), None)
        .await;
    assert!(value.unwrap());
    let value = users
        .get_bool_value("for-customers", Some(&acme), None)
        .await;
    assert!(!value.unwrap());
}

#[tokio::test]
async fn number_attribute_matches_as_its_text() {
    let (_api, client) = client().await;
    let tier = |value: open_feature::EvaluationContextFieldValue| {
        EvaluationContext::default().with_custom_field("tier", value)
    };

    for (caller, active) in [
        (tier(3.into()), true),
        (tier(3.0.into()), true),
        (tier(4.into()), false),
    ] {
        let value = client.get_bool_value("by-tier", Some(&caller), None).await;
        assert_eq!(value.unwrap(), active, "{caller:?}");
    }
}

/// The whole way of a lookup, on a worker thread with Tokio's default stack of 2 MiB.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn the_deepest_config_is_looked_up_on_a_worker() {
    let levels = 990;
    let configs = format!(
        r#"{{"configs":{{"deep":{{"value":{}1{}}}}}}}"#,
        r#"{"a":"#.repeat(levels),
        "}".repeat(levels)
    );
    let (_api, client) = client_of(provider_of(&memory(FLAGS, &configs))).await;

    let found = tokio::spawn(async move {
        let value = client
            .get_struct_value::<StructValue>("deep", None, None)
            .await;
        value.is_ok()
    });

    assert!(found.await.unwrap());
}

#[tokio::test]
async fn in_memory_managers_work() {
    let memory = InMemory::new();
    memory.set_flag("x", true);
    memory.set_config("color", json!("red")).unwrap();
    let (_api, client) = client_of(provider_of(&memory)).await;

    assert!(client.get_bool_value("x", None, None).await.unwrap());
    let color = client.get_string_value("color", None, None).await;
    assert_eq!(color.unwrap(), "red");
    memory.set_flag("x", false);
    assert!(!client.get_bool_value("x", None, None).await.unwrap());
}

#[tokio::test]
async fn a_registered_config_says_so() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<u32>("limit").unwrap();
    memory
        .load_configs(r#"{ "configs": { "limit": { "value": 5 } } }"#)
        .unwrap();
    let (_api, client) = client_of(provider_of(&memory)).await;

    let message = failed(
        client.get_int_details("limit", None, None).await,
        TypeMismatch,
    );
    assert!(message.contains("registered"), "{message}");
}

#[tokio::test]
async fn an_entry_written_as_null_is_not_found() {
    let memory = memory(
        r#"{ "feature-flags": { "gone": null } }"#,
        r#"{ "configs": { "gone": null } }"#,
    );
    let (_api, client) = client_of(provider_of(&memory)).await;

    failed(
        client.get_bool_details("gone", None, None).await,
        FlagNotFound,
    );
    failed(
        client.get_string_details("gone", None, None).await,
        FlagNotFound,
    );
}
