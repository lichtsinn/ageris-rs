// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! What a caller holds never changes: a load builds new objects, unchanged content keeps the old ones, a failed load
//! keeps the last good ones, and readers on other threads always see one complete version.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ageris::testing::InMemory;
use ageris::{Context, Error};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize, PartialEq)]
struct Number {
    number: i32,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Limits {
    max: u32,
}

fn content(number: i32) -> String {
    format!(r#"{{ "configs": {{ "n": {{ "value": {{ "number": {number} }} }} }} }}"#)
}

#[test]
fn same_content_keeps_the_same_objects() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>("n").unwrap();
    memory.load_configs(&content(1)).unwrap();
    let first = configs.get::<Number>("n", &Context::new()).unwrap();

    memory.load_configs(&content(1)).unwrap();

    let second = configs.get::<Number>("n", &Context::new()).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn new_content_builds_new_objects_and_held_ones_keep_their_values() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>("n").unwrap();
    memory.load_configs(&content(1)).unwrap();
    let held = configs.get::<Number>("n", &Context::new()).unwrap();

    memory.load_configs(&content(5)).unwrap();

    assert_eq!(
        configs.get::<Number>("n", &Context::new()).unwrap().number,
        5
    );
    assert_eq!(held.number, 1);
}

#[test]
fn registering_again_reloads_the_same_content() {
    let memory = InMemory::new();
    let configs = memory.configs();
    memory.load_configs(&content(1)).unwrap();
    assert!(configs.get::<Value>("n", &Context::new()).is_ok());

    let configs = configs.register::<Number>("n").unwrap();
    memory.load_configs(&content(1)).unwrap();

    assert_eq!(
        configs.get::<Number>("n", &Context::new()).unwrap().number,
        1
    );
}

#[test]
fn failed_load_keeps_the_last_good_configs() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>("n").unwrap();
    memory.load_configs(&content(1)).unwrap();

    let broken = r#"{ "configs": { "n": { "value": { "number": "x" } }, "m": { "value": 1 } } }"#;
    assert!(matches!(memory.load_configs(broken), Err(Error::Format(_))));

    assert_eq!(
        configs.get::<Number>("n", &Context::new()).unwrap().number,
        1
    );
    assert_eq!(configs.names(), ["n"]);
}

#[test]
fn set_and_remove_config() {
    let memory = InMemory::new();
    let configs = memory.configs();

    memory.set_config("k", Number { number: 7 }).unwrap();

    assert_eq!(
        configs.get::<Number>("k", &Context::new()).unwrap().number,
        7
    );
    assert_eq!(
        configs
            .get::<Number>("k", &Context::new().with("environment", "qa"))
            .unwrap()
            .number,
        7
    );
    assert!(matches!(
        configs.get::<Value>("k", &Context::new()),
        Err(Error::WrongType { .. })
    ));

    memory.remove_config("k");
    assert_eq!(
        configs.get::<Number>("k", &Context::new()).unwrap_err(),
        Error::NotFound("k".to_owned())
    );
}

#[test]
fn set_config_refuses_a_type_registered_otherwise() {
    let memory = InMemory::new();
    memory.configs().register::<Limits>("k").unwrap();

    assert!(matches!(
        memory.set_config("k", Number { number: 7 }),
        Err(Error::AlreadyRegistered { .. })
    ));
}

#[test]
fn set_config_then_the_same_content_loads_again() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs.register::<Number>("n").unwrap();
    memory.load_configs(&content(1)).unwrap();
    memory.set_config("n", Number { number: 9 }).unwrap();

    memory.load_configs(&content(1)).unwrap();

    assert_eq!(
        configs.get::<Number>("n", &Context::new()).unwrap().number,
        1
    );
}

#[derive(Debug, Deserialize)]
struct Version {
    a: u32,
    b: u32,
    items: Vec<u32>,
}

impl Version {
    /// The single version all fields agree on; panics on a mix.
    fn single(&self) -> u32 {
        assert!(
            self.a == self.b
                && self.items.iter().all(|item| *item == self.a)
                && self.items.len() == 3,
            "a mix of versions: {self:?}"
        );
        self.a
    }
}

fn version(v: u32) -> String {
    let qa = v + 10;
    format!(
        r#"{{ "configs": {{
            "version": {{ "value": {{ "a": {v}, "b": {v}, "items": [{v}, {v}, {v}] }},
                "modifiers": {{ "type": "environment", "contexts": {{ "qa": {{ "value": {{ "a": {qa}, "b": {qa}, "items": [{qa}, {qa}, {qa}] }} }} }} }} }},
            "other": {{ "value": {{ "a": {v}, "b": {v}, "items": [{v}, {v}, {v}] }} }} }} }}"#
    )
}

#[test]
fn readers_see_one_complete_version() {
    let memory = InMemory::new();
    let configs = memory.configs();
    configs
        .register::<Version>("version")
        .unwrap()
        .register::<Version>("other")
        .unwrap();
    let versions = [version(1), version(2)];
    memory.load_configs(&versions[0]).unwrap();
    let done = AtomicBool::new(false);
    let none = Context::new();
    let qa = Context::new().with("environment", "qa");

    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut reads = 0_u32;
                while !done.load(Ordering::Acquire) || reads == 0 {
                    let plain = configs.get::<Version>("version", &none).unwrap().single();
                    assert!(plain == 1 || plain == 2, "{plain}");
                    let in_qa = configs.get::<Version>("version", &qa).unwrap().single();
                    assert!(in_qa == 11 || in_qa == 12, "{in_qa}");
                    let other = configs.get::<Version>("other", &qa).unwrap().single();
                    assert!(other == 1 || other == 2, "{other}");
                    reads += 1;
                }
            });
        }
        scope.spawn(|| {
            for round in 0..2_000 {
                memory.load_configs(&versions[round % 2]).unwrap();
            }
            done.store(true, Ordering::Release);
        });
    });
}
