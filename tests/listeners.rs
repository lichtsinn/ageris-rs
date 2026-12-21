// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The status of managers built for tests, and the listeners they call.

use std::sync::{Arc, Mutex};

use ageris::testing::InMemory;
use ageris::{ConfigManager, Context, Error, FeatureFlagManager, Status, Update};

const A_AND_B: &str = r#"{"feature-flags":{"b":{"value":true},"a":{"value":true}}}"#;

/// A record of the names of each update, and a listener that writes it.
fn recorder() -> (Arc<Mutex<Vec<String>>>, impl Fn(&Update) + Send + Sync) {
    let record = Arc::new(Mutex::new(Vec::new()));
    let written = Arc::clone(&record);
    let listener = move |update: &Update| written.lock().unwrap().push(update.names().join(","));
    (record, listener)
}

#[test]
fn in_memory_managers_start_loaded() {
    assert_eq!(InMemory::new().feature_flags().status(), Status::Loaded);
    assert_eq!(InMemory::new().configs().status(), Status::Loaded);
    assert_eq!(InMemory::default().configs().status(), Status::Loaded);
}

#[test]
fn manager_outside_ageris_is_not_loaded() {
    let not_loaded = Status::NotLoaded { error: None };
    assert_eq!(FeatureFlagManager::default().status(), not_loaded);
    assert_eq!(ConfigManager::default().status(), not_loaded);
}

#[test]
fn in_memory_calls_flag_listeners_on_each_change() {
    let memory = InMemory::new();
    let (record, listener) = recorder();
    memory.feature_flags().on_update(listener).keep();

    memory.set_flag("x", true).set_flag("x", true);
    memory.load_feature_flags(A_AND_B).unwrap();
    memory.load_feature_flags(A_AND_B).unwrap();
    memory.remove_flag("a");

    assert_eq!(*record.lock().unwrap(), ["x", "x", "a,b", "a,b", "b"]);
}

#[test]
fn in_memory_calls_config_listeners_on_each_change() {
    let json = r#"{"configs":{"b":{"value":1},"a":{"value":2}}}"#;
    let memory = InMemory::new();
    let (record, listener) = recorder();
    memory.configs().on_update(listener).keep();

    memory.set_config("x", 1u32).unwrap();
    memory.set_config("x", 1u32).unwrap();
    memory.load_configs(json).unwrap();
    memory.load_configs(json).unwrap();
    memory.remove_config("a");

    assert_eq!(*record.lock().unwrap(), ["x", "x", "a,b", "a,b", "b"]);
}

#[test]
fn dropped_handles_remove_listeners_of_both_managers() {
    let memory = InMemory::new();
    let (flag_record, flag_listener) = recorder();
    let (config_record, config_listener) = recorder();
    let flag_handle = memory.feature_flags().on_update(flag_listener);
    let config_handle = memory.configs().on_update(config_listener);

    memory.set_flag("x", true);
    memory.set_config("x", 1u32).unwrap();
    drop(flag_handle);
    drop(config_handle);
    memory.set_flag("y", true);
    memory.set_config("y", 1u32).unwrap();

    assert_eq!(*flag_record.lock().unwrap(), ["x"]);
    assert_eq!(*config_record.lock().unwrap(), ["x"]);
}

#[test]
fn failed_in_memory_load_calls_no_listener_and_keeps_the_status() {
    let memory = InMemory::new();
    let (flag_record, flag_listener) = recorder();
    let (config_record, config_listener) = recorder();
    memory.feature_flags().on_update(flag_listener).keep();
    memory.configs().on_update(config_listener).keep();

    let flags_refused = memory.load_feature_flags("not json");
    let configs_refused = memory.load_configs("not json");

    assert!(matches!(flags_refused, Err(Error::Json(_))));
    assert!(matches!(configs_refused, Err(Error::Json(_))));
    assert!(flag_record.lock().unwrap().is_empty());
    assert!(config_record.lock().unwrap().is_empty());
    assert_eq!(memory.feature_flags().status(), Status::Loaded);
    assert_eq!(memory.configs().status(), Status::Loaded);
}

#[test]
fn loading_again_after_a_change_in_code_restores_the_file() {
    let memory = InMemory::new();
    memory.load_feature_flags(A_AND_B).unwrap();
    memory.set_flag("a", false);

    memory.load_feature_flags(A_AND_B).unwrap();

    assert!(memory.feature_flags().is_active("a", &Context::new()));
}

#[test]
fn lookup_inside_a_listener_sees_the_new_value() {
    let memory = InMemory::new();
    let flags = memory.feature_flags();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (looked_up, written) = (flags.clone(), Arc::clone(&seen));
    flags
        .on_update(move |_| {
            let active = looked_up.is_active("a", &Context::new());
            written.lock().unwrap().push(active);
        })
        .keep();

    memory.set_flag("a", true).set_flag("a", false);

    assert_eq!(*seen.lock().unwrap(), [true, false]);
}
