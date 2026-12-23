// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The evaluation context of an OpenFeature caller as the context Ageris evaluates with.

use ageris::Context;
use open_feature::{EvaluationContext, EvaluationContextFieldValue};

/// The name under which Java's SDK lists the targeting key; it is never a context type.
const TARGETING_KEY: &str = "targetingKey";

/// Every attribute of `caller` that has a text, and the targeting key under `key_type`, unless an attribute of that name
/// is there.
pub(crate) fn to_ageris(caller: &EvaluationContext, key_type: &str) -> Context {
    let mut context: Context = caller
        .custom_fields
        .iter()
        .filter(|(kind, _)| *kind != TARGETING_KEY)
        .filter_map(|(kind, value)| Some((kind.as_str(), text(value)?)))
        .collect();
    if let Some(key) = &caller.targeting_key {
        if !key.is_empty() && key_type != TARGETING_KEY && context.get(key_type).is_none() {
            context.insert(key_type, key.as_str());
        }
    }
    context
}

/// The text of a text, a number or a boolean; `None` for everything else, which has no obvious text.
fn text(value: &EvaluationContextFieldValue) -> Option<String> {
    match value {
        EvaluationContextFieldValue::String(text) => Some(text.clone()),
        EvaluationContextFieldValue::Bool(value) => Some(value.to_string()),
        EvaluationContextFieldValue::Int(number) => Some(number.to_string()),
        EvaluationContextFieldValue::Float(number) => decimal(*number),
        EvaluationContextFieldValue::DateTime(_) | EvaluationContextFieldValue::Struct(_) => None,
    }
}

/// A number as a file would hold it: without an exponent, and without a decimal point where it is whole. Rust's `{}`
/// writes that, except for a negative zero, where Java writes `0`. On the two smallest subnormals Java writes other
/// digits (`4.9E-324` and `9.9E-324` for Rust's `5e-324` and `1e-323`); no context value is one of them.
fn decimal(number: f64) -> Option<String> {
    if !number.is_finite() {
        None
    } else if number == 0.0 {
        Some("0".to_owned())
    } else {
        Some(number.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ageris::Context;
    use open_feature::{EvaluationContext, EvaluationContextFieldValue};

    use super::to_ageris;

    // Not ported from ContextMappingTest.java: lists and nulls, which the SDK's context cannot hold;
    // testValuesAreReadWhenTheyAreAskedFor, since the attributes are copied for a lookup; and the tests of put and of
    // equality, since the mapped context is private to a lookup.

    fn empty() -> EvaluationContext {
        EvaluationContext::default()
    }

    fn joe() -> EvaluationContext {
        empty().with_targeting_key("joe")
    }

    #[test]
    fn no_context_is_an_empty_context() {
        assert_eq!(to_ageris(&empty(), "user"), Context::new());
    }

    #[test]
    fn targeting_key_goes_under_the_given_type() {
        assert_eq!(to_ageris(&joe(), "user").get("user"), Some("joe"));
        let customer = to_ageris(&joe(), "customer");
        assert_eq!(customer.get("customer"), Some("joe"));
        assert_eq!(customer.get("user"), None);
        assert_eq!(to_ageris(&joe(), "user").get("targetingKey"), None);
    }

    #[test]
    fn empty_targeting_key_is_left_out() {
        let context = to_ageris(&empty().with_targeting_key(""), "user");
        assert_eq!(context.get("user"), None);
    }

    #[test]
    fn texts_numbers_and_booleans_become_texts() {
        let caller = empty()
            .with_custom_field("environment", "qa")
            .with_custom_field("tier", 3)
            .with_custom_field("ratio", 2.5)
            .with_custom_field("whole", 3.0)
            .with_custom_field("account", 12_345_678_901.0)
            .with_custom_field("huge", 1e20)
            .with_custom_field("precise", 12_345_678.9)
            .with_custom_field("long", 1_234_567_890_123_456.0)
            .with_custom_field("small", 0.00001)
            .with_custom_field("zero", 0.0)
            .with_custom_field("negative", -3.0)
            .with_custom_field("beta", true)
            .with_custom_field("negative-zero", -0.0)
            .with_custom_field("largest", i64::MAX);

        let context = to_ageris(&caller, "user");

        for (kind, text) in [
            ("environment", "qa"),
            ("tier", "3"),
            ("ratio", "2.5"),
            ("whole", "3"),
            ("account", "12345678901"),
            ("huge", "100000000000000000000"),
            ("precise", "12345678.9"),
            ("long", "1234567890123456"),
            ("small", "0.00001"),
            ("zero", "0"),
            ("negative", "-3"),
            ("beta", "true"),
            ("negative-zero", "0"),
            ("largest", "9223372036854775807"),
        ] {
            assert_eq!(context.get(kind), Some(text), "{kind}");
        }
    }

    #[test]
    fn numbers_that_are_not_numbers_are_left_out() {
        let caller = empty()
            .with_custom_field("nan", f64::NAN)
            .with_custom_field("infinite", f64::INFINITY)
            .with_custom_field("negative-infinite", f64::NEG_INFINITY);

        assert_eq!(to_ageris(&caller, "user"), Context::new());
    }

    #[test]
    fn dates_and_structures_are_left_out() {
        let caller = empty()
            .with_custom_field(
                "since",
                EvaluationContextFieldValue::DateTime(time::OffsetDateTime::UNIX_EPOCH),
            )
            .with_custom_field(
                "address",
                EvaluationContextFieldValue::Struct(Arc::new("Berlin")),
            )
            .with_custom_field("environment", "qa");

        assert_eq!(
            to_ageris(&caller, "user"),
            Context::new().with("environment", "qa")
        );
    }

    #[test]
    fn attribute_with_the_name_of_the_type_wins_over_the_targeting_key() {
        let caller = empty()
            .with_targeting_key("key-1")
            .with_custom_field("user", "joe");

        assert_eq!(to_ageris(&caller, "user").get("user"), Some("joe"));
    }

    #[test]
    fn an_attribute_without_a_text_does_not_hide_the_targeting_key() {
        let caller = joe().with_custom_field("user", f64::NAN);

        assert_eq!(to_ageris(&caller, "user").get("user"), Some("joe"));
    }

    #[test]
    fn the_name_targeting_key_is_never_a_type() {
        let caller = empty().with_custom_field("targetingKey", "x");
        assert_eq!(to_ageris(&caller, "user"), Context::new());

        assert_eq!(to_ageris(&joe(), "targetingKey"), Context::new());
    }
}
