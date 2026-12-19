// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Changing one entry in code must not walk the trees of the others. A file of its own: a stack that overflows ends
//! the whole test process.

use std::thread;

use ageris::Context;
use ageris::testing::InMemory;

/// Small enough that a walk down the deep entry overflows it.
const SMALL_STACK: usize = 64 * 1024;

/// A file whose entry `deep` nests `levels` contexts; 332 of them make 999 levels of JSON, and Jackson allows 1000.
fn deep(root: &str, levels: usize, value: &str) -> String {
    let mut node = format!(r#"{{"value":{value}}}"#);
    for _ in 0..levels {
        node =
            format!(r#"{{"value":{value},"modifiers":{{"type":"t","contexts":{{"x":{node}}}}}}}"#);
    }
    format!(r#"{{"{root}":{{"deep":{node}}}}}"#)
}

/// Runs `change` on a thread with a small stack.
fn on_a_small_stack(change: impl FnOnce() + Send) {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(SMALL_STACK)
            .spawn_scoped(scope, change)
            .unwrap();
    });
}

#[test]
fn set_flag_does_not_walk_a_deep_flag() {
    let memory = InMemory::new();
    memory
        .load_feature_flags(&deep("feature-flags", 332, "true"))
        .unwrap();

    on_a_small_stack(|| {
        memory.set_flag("other", true);
        memory.remove_flag("other");
    });

    let flags = memory.feature_flags();
    assert!(flags.is_active("deep", &Context::new()));
    assert_eq!(flags.names(), ["deep"]);
}

#[test]
fn set_config_does_not_walk_a_deep_config() {
    let memory = InMemory::new();
    memory.load_configs(&deep("configs", 332, "1")).unwrap();

    on_a_small_stack(|| {
        memory.set_config("other", 1u32).unwrap();
        memory.remove_config("other");
    });

    let configs = memory.configs();
    let value = configs
        .get::<serde_json::Value>("deep", &Context::new())
        .unwrap();
    assert_eq!(*value, 1);
    assert_eq!(configs.names(), ["deep"]);
}
