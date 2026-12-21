// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! A tree as deep as Jackson allows drops on a small stack. A file of its own: a stack that overflows ends the whole
//! test process.

use std::thread;

use ageris::testing::InMemory;
use ageris::{Context, Error};

/// Small enough that dropping a deep tree by recursion overflows it, on any toolchain.
const SMALL_STACK: usize = 64 * 1024;

/// The most levels Jackson's limit of 1000 allows: each level adds three levels of JSON.
const LEVELS: usize = 332;

/// A file whose entry `deep` nests `levels` times through named contexts.
fn by_contexts(root: &str, levels: usize, value: &str) -> String {
    let mut node = format!(r#"{{"value":{value}}}"#);
    for level in 0..levels {
        node = format!(
            r#"{{"value":{value},"modifiers":{{"type":"t{level}","contexts":{{"x":{node}}}}}}}"#
        );
    }
    format!(r#"{{"{root}":{{"deep":{node}}}}}"#)
}

/// A file whose entry `deep` nests `levels` times through rules: each level is a rule that matches `x`.
fn by_rules(root: &str, levels: usize, value: &str) -> String {
    let mut rule = format!(r#"{{"in":["x"],"value":{value}}}"#);
    for level in 0..levels - 1 {
        rule = format!(
            r#"{{"in":["x"],"value":{value},"modifiers":{{"type":"t{level}","rules":[{rule}]}}}}"#
        );
    }
    format!(
        r#"{{"{root}":{{"deep":{{"value":{value},"modifiers":{{"type":"top","rules":[{rule}]}}}}}}}}"#
    )
}

/// Runs `work` on a thread with a small stack and returns its result.
fn on_a_small_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(SMALL_STACK)
            .spawn_scoped(scope, work)
            .unwrap()
            .join()
            .unwrap()
    })
}

#[test]
fn the_deepest_file_is_the_one_at_jacksons_limit() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&by_contexts("feature-flags", LEVELS, "true"))
        .unwrap();
    assert_eq!(
        memory
            .load_feature_flags(&by_contexts("feature-flags", LEVELS + 1, "true"))
            .unwrap_err(),
        Error::Format(
            "document nesting depth (1001) exceeds the maximum allowed (1000)".to_owned()
        )
    );
}

#[test]
fn deep_flag_drops_on_a_small_stack() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&by_contexts("feature-flags", LEVELS, "true"))
        .unwrap();
    let flags = memory.feature_flags();

    on_a_small_stack(move || {
        drop(flags);
        drop(memory);
    });
}

#[test]
fn deep_rule_tree_drops_on_a_small_stack() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&by_rules("feature-flags", LEVELS, "true"))
        .unwrap();
    let flags = memory.feature_flags();

    on_a_small_stack(move || {
        drop(flags);
        drop(memory);
    });
}

#[test]
fn deep_config_tree_drops_on_a_small_stack() {
    let memory = InMemory::new();
    memory
        .load_configs(&by_contexts("configs", LEVELS, "1"))
        .unwrap();
    let configs = memory.configs();

    on_a_small_stack(move || {
        drop(configs);
        drop(memory);
    });
}

#[test]
fn replacing_a_deep_flag_drops_it_on_a_small_stack() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&by_contexts("feature-flags", LEVELS, "true"))
        .unwrap();

    on_a_small_stack(|| {
        memory
            .load_feature_flags(r#"{"feature-flags":{"f":{"value":true}}}"#)
            .unwrap();
    });

    let flags = memory.feature_flags();
    assert!(flags.is_active("f", &Context::new()));
    assert_eq!(flags.names(), ["f"]);
}

#[test]
fn deep_flag_still_answers_after_a_drop_elsewhere() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&by_contexts("feature-flags", LEVELS, "true"))
        .unwrap();
    let flags = memory.feature_flags();
    let clone = flags.clone();

    on_a_small_stack(move || drop(clone));

    let everywhere = (0..LEVELS).fold(Context::new(), |context, level| {
        context.with(format!("t{level}"), "x")
    });
    assert!(flags.is_active("deep", &everywhere));
}
