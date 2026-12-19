// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Files Ageris for Java loads, loaded by Rust with the same answers: Jackson's coercions, Jackson's limits, and the
//! shapes Java accepts. Each case was measured against Ageris for Java with Jackson 2.22.3.

use ageris::testing::InMemory;
use ageris::{Context, Error, FeatureFlagManager};

fn load(json: &str) -> Result<FeatureFlagManager, Error> {
    let memory = InMemory::new();
    memory.load_feature_flags(json)?;
    Ok(memory.feature_flags())
}

fn with_value(value: &str) -> Result<FeatureFlagManager, Error> {
    load(&format!(
        r#"{{ "feature-flags": {{ "f": {{ "value": {value} }} }} }}"#
    ))
}

fn active(value: &str) -> bool {
    with_value(value).unwrap().is_active("f", &Context::new())
}

#[test]
fn flag_values_are_coerced_as_jackson_does() {
    for value in [
        r#""TRUE""#,
        r#"" true ""#,
        r#""True""#,
        "1",
        "-1",
        "123456789012345678901234567890",
    ] {
        assert!(active(value), "{value}");
    }
    for value in [r#""False""#, r#""false""#, "0", "-0"] {
        assert!(!active(value), "{value}");
    }
}

#[test]
fn flag_values_jackson_refuses_are_refused() {
    for value in [r#""tRUE""#, r#""1""#, "1.0", "[true]", "{}"] {
        assert!(
            matches!(with_value(value), Err(Error::Format(ref m)) if m.starts_with("Cannot read f: ") && m.contains("must be true or false")),
            "{value}: {:?}",
            with_value(value)
        );
    }
    for value in [r#""""#, r#""null""#] {
        assert!(
            matches!(with_value(value), Err(Error::Format(ref m)) if m.contains(r#"An entry needs a "value""#)),
            "{value}"
        );
    }
}

#[test]
fn rule_values_are_coerced_too() {
    let rule = |value: &str| {
        load(&format!(
            r#"{{ "feature-flags": {{ "f": {{ "value": false, "modifiers": {{ "type": "user", "rules": [ {{ "in": ["anna"], "value": {value} }} ] }} }} }} }}"#
        ))
    };
    let anna = Context::new().with("user", "anna");
    assert!(rule(r#""true""#).unwrap().is_active("f", &anna));
    assert!(rule("1").unwrap().is_active("f", &anna));
    assert!(!rule("0").unwrap().is_active("f", &anna));
    assert!(
        matches!(rule(r#""""#), Err(Error::Format(ref m)) if m.contains(r#"A rule needs a "value""#))
    );
    assert!(
        matches!(rule("1.0"), Err(Error::Format(ref m)) if m.contains("must be true or false"))
    );
}

#[test]
fn types_are_coerced_to_texts_as_jackson_does() {
    let typed = |kind: &str, caller: &str| {
        load(&format!(
            r#"{{ "feature-flags": {{ "f": {{ "value": false, "modifiers": {{ "type": {kind}, "contexts": {{ "X": {{ "value": true }} }} }} }} }} }}"#
        ))
        .unwrap()
        .is_active("f", &Context::new().with(caller, "X"))
    };
    assert!(typed("5", "5"));
    assert!(typed("-0", "0"));
    assert!(!typed("-0", "-0"));
    assert!(typed("1e2", "100.0"));
    assert!(!typed("1e2", "1e2"));
    assert!(typed("1.50", "1.5"));
    assert!(typed("123456789.123", "1.23456789123E8"));
    assert!(typed("1e400", "Infinity"));
    assert!(typed("true", "true"));
    assert!(typed("false", "false"));
    assert!(typed(r#""""#, ""));
}

#[test]
fn root_field_that_is_no_object_holds_no_flags() {
    for root in ["[1]", "null", "5", r#""x""#, "true"] {
        let flags = load(&format!(r#"{{ "feature-flags": {root} }}"#)).unwrap();
        assert!(flags.names().is_empty(), "{root}");
    }
}

#[test]
fn text_after_the_first_value_is_not_read() {
    let flags = load(r#"{ "feature-flags": { "f": { "value": true } } } x"#).unwrap();
    assert!(flags.is_active("f", &Context::new()));
    let flags = load(r#"{ "feature-flags": { "f": { "value": true } } } {}"#).unwrap();
    assert!(flags.is_active("f", &Context::new()));
}

#[test]
fn entry_written_as_null_is_listed_and_answers_the_default() {
    let flags = load(r#"{ "feature-flags": { "f": null, "g": { "value": true } } }"#).unwrap();

    assert_eq!(flags.names(), ["f", "g"]);
    assert!(!flags.is_active("f", &Context::new()));
    assert!(flags.is_active_or("f", &Context::new(), true));
}

#[test]
fn named_context_written_as_null_is_left_out() {
    let flags = load(
        r#"{ "feature-flags": { "f": { "value": true, "modifiers": { "type": "user", "contexts": { "anna": null, "ben": { "value": false } } } } } }"#,
    )
    .unwrap();

    assert!(flags.is_active("f", &Context::new().with("user", "anna")));
    assert!(!flags.is_active("f", &Context::new().with("user", "ben")));
}

/// A flag nested `levels` modifiers deep, true only for a caller with `x` for every type `t0`, `t1`, ….
fn nested(levels: usize) -> String {
    let mut open = String::new();
    let mut close = String::new();
    for level in 0..levels {
        open.push_str(&format!(
            r#"{{ "value": false, "modifiers": {{ "type": "t{level}", "contexts": {{ "x": "#
        ));
        close.push_str(" } } }");
    }
    format!(r#"{{ "feature-flags": {{ "f": {open}{{ "value": true }}{close} }} }}"#)
}

fn everywhere_x(levels: usize) -> Context {
    (0..levels).fold(Context::new(), |context, level| {
        context.with(format!("t{level}"), "x")
    })
}

#[test]
fn files_as_deep_as_jackson_allows_load() {
    let flags = load(&nested(332)).unwrap();

    assert!(flags.is_active("f", &everywhere_x(332)));
    assert!(!flags.is_active("f", &everywhere_x(331)));
}

#[test]
fn one_level_deeper_than_jackson_allows_is_refused() {
    assert_eq!(
        load(&nested(333)).map(|_| ()),
        Err(Error::Format(
            "Document nesting depth (1001) exceeds the maximum allowed (1000)".to_owned()
        ))
    );
}

#[test]
fn deep_files_load_on_a_thread_with_a_small_stack() {
    let json = nested(332);
    let answer = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let flags = load(&json).unwrap();
            let answer = flags.is_active("f", &everywhere_x(332));
            drop(flags);
            answer
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(answer);
}

/// The one difference from Java: serde_json refuses a text with an unpaired surrogate escape.
#[test]
fn unpaired_surrogate_is_refused() {
    let result = load(
        r#"{ "feature-flags": { "f": { "value": false, "modifiers": { "type": "user", "contexts": { "a\ud83db": { "value": true } } } } } }"#,
    );
    assert!(matches!(result, Err(Error::Json(_))), "{result:?}");
}

/// Java's BigDecimal cannot hold an exponent this far out; Java reads the double, 0, and the rule matches nobody.
#[test]
fn percent_with_an_exponent_java_cannot_hold_is_zero() {
    for percent in [
        "1e-2147483648",
        "5e-99999999999999999999",
        "-1.00e-2147483646",
    ] {
        let flags = load(&format!(
            r#"{{ "feature-flags": {{ "f": {{ "value": false, "modifiers": {{ "type": "user", "rules": [ {{ "percent": {percent}, "value": true }} ] }} }} }} }}"#
        ))
        .unwrap();
        for user in 0..300 {
            assert!(!flags.is_active("f", &Context::new().with("user", format!("user-{user}"))));
        }
    }
    assert!(load(
        r#"{ "feature-flags": { "f": { "value": false, "modifiers": { "type": "user", "rules": [ { "percent": 1e-2147483647, "value": true } ] } } } }"#
    )
    .is_err());
}

/// Numbers too large for a double load wherever Java skips or keeps them (measured against Java).
#[test]
fn overflowing_numbers_outside_the_flags_load() {
    let other = load(r#"{ "other": 1e400, "feature-flags": { "f": { "value": true } } }"#).unwrap();
    assert!(other.is_active("f", &Context::new()));
    let trailing = load(r#"{ "feature-flags": { "f": { "value": true } } } 1e400"#).unwrap();
    assert!(trailing.is_active("f", &Context::new()));
    assert!(
        load(r#"{ "feature-flags": 1e400 }"#)
            .unwrap()
            .names()
            .is_empty()
    );
}

/// An unpaired surrogate in a text Rust reads is refused as invalid JSON, wherever the text stands.
#[test]
fn unpaired_surrogate_is_refused_as_json_in_every_text_rust_reads() {
    let modifiers = |body: &str| {
        load(&format!(
            r#"{{ "feature-flags": {{ "f": {{ "value": false, "modifiers": {{ {body} }} }} }} }}"#
        ))
    };
    for result in [
        modifiers(r#""type": "\ud83d", "contexts": {}"#),
        modifiers(r#""type": "user", "rules": [ { "in": ["a\udc00"], "value": true } ]"#),
        modifiers(r#""type": "user", "rules": [ { "percent": "\ud83d", "value": true } ]"#),
        modifiers(r#""type": "user", "contexts": { "a\ud83db": { "value": true } }"#),
    ] {
        assert!(
            matches!(result, Err(Error::Json(ref message)) if message.starts_with("Cannot read f: ") && message.contains("escape")),
            "{result:?}"
        );
    }
}

/// Content Rust skips is not decoded, so an unpaired surrogate there loads, as in Java.
#[test]
fn unpaired_surrogate_in_skipped_content_loads() {
    for json in [
        r#"{ "feature-flags": { "f": { "comment": "a\ud83db", "value": true } } }"#,
        r#"{ "other": "\ud83d", "feature-flags": { "f": { "value": true } } }"#,
        r#"{ "feature-flags": { "f": { "value": true } } } "\ud83d""#,
    ] {
        assert!(
            load(json).unwrap().is_active("f", &Context::new()),
            "{json}"
        );
    }
}
