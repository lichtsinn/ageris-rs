// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Each coercion Java applies silently, and each shape it skips, is logged as a warning with target `ageris`.

use std::sync::{Mutex, Once};
use std::thread::{self, ThreadId};
use std::time::Duration;

use ageris::testing::InMemory;
use ageris::{Ageris, Error, Fetcher};
use log::{Level, LevelFilter, Log, Metadata, Record};

/// Keeps the warnings of every thread, so each test can read its own.
struct Captured {
    records: Mutex<Vec<(ThreadId, String, String)>>,
}

impl Log for Captured {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Warn
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            self.records.lock().unwrap().push((
                thread::current().id(),
                record.target().to_owned(),
                record.args().to_string(),
            ));
        }
    }

    fn flush(&self) {}
}

static CAPTURED: Captured = Captured {
    records: Mutex::new(Vec::new()),
};
static INSTALL: Once = Once::new();

fn install() {
    INSTALL.call_once(|| {
        log::set_logger(&CAPTURED).unwrap();
        log::set_max_level(LevelFilter::Warn);
    });
}

/// The warnings logged on this thread while `json` was loaded.
fn warnings(json: &str) -> Vec<String> {
    install();
    let me = thread::current().id();
    CAPTURED
        .records
        .lock()
        .unwrap()
        .retain(|(id, _, _)| *id != me);
    let result = InMemory::new().load_feature_flags(json);
    assert!(result.is_ok(), "{result:?}");
    CAPTURED
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, _, _)| *id == me)
        .map(|(_, target, message)| {
            assert_eq!(target, "ageris");
            message.clone()
        })
        .collect()
}

struct Gone;

impl Fetcher for Gone {
    fn fetch(&self, _: &str) -> Result<String, Error> {
        Err(Error::Fetch("gone".to_owned()))
    }
}

#[test]
fn a_failed_refresh_is_logged_on_one_line_with_its_cause() {
    install();
    let ageris = Ageris::builder().fetcher(Gone).build().unwrap();
    ageris.feature_flags("logged.json");
    let loader = ageris.start().unwrap();
    loader.await_first_attempt(Duration::from_secs(10)).unwrap();

    let records = CAPTURED.records.lock().unwrap();
    let logged: Vec<_> = records
        .iter()
        .filter(|(_, _, message)| message.contains("logged.json"))
        .map(|(_, target, message)| (target.as_str(), message.as_str()))
        .collect();
    assert_eq!(logged, [("ageris", "cannot load logged.json: gone")]);
}

#[test]
fn coerced_value_is_logged() {
    assert_eq!(
        warnings(r#"{ "feature-flags": { "f": { "value": "TRUE" } } }"#),
        [r#"Feature flag f: value "TRUE" read as true, as Java does"#]
    );
    assert_eq!(
        warnings(r#"{ "feature-flags": { "f": { "value": 0 } } }"#),
        ["Feature flag f: value 0 read as false, as Java does"]
    );
}

#[test]
fn coerced_type_is_logged() {
    assert_eq!(
        warnings(
            r#"{ "feature-flags": { "f": { "value": true, "modifiers": { "type": 1e2, "contexts": {} } } } }"#
        ),
        [r#"Feature flag f: type 1e2 read as "100.0", as Java does"#]
    );
}

#[test]
fn root_that_is_no_object_is_logged() {
    assert_eq!(
        warnings(r#"{ "feature-flags": [] }"#),
        ["Root field feature-flags is not an object; nothing loaded"]
    );
}

#[test]
fn null_entry_is_logged() {
    assert_eq!(
        warnings(r#"{ "feature-flags": { "f": null } }"#),
        ["Feature flag f is null; it answers the caller's default"]
    );
}

#[test]
fn null_named_context_is_logged() {
    assert_eq!(
        warnings(
            r#"{ "feature-flags": { "f": { "value": true, "modifiers": { "type": "user", "contexts": { "anna": null } } } } }"#
        ),
        [r#"Feature flag f: context "anna" of user is null and left out"#]
    );
}

#[test]
fn unreachable_rule_is_logged() {
    assert_eq!(
        warnings(
            r#"{ "feature-flags": { "f": { "value": false, "modifiers": { "type": "user", "rules": [ { "percent": 100, "value": true }, { "in": ["anna"], "value": false } ] } } } }"#
        ),
        [
            "Feature flag f: rule 2 for user can never be reached: an earlier rule matches every value"
        ]
    );
}

#[test]
fn file_without_coercions_logs_nothing() {
    assert!(
        warnings(include_str!(
            "fixtures/compatibility/0.2.0/feature-flags.json"
        ))
        .is_empty()
    );
}

#[test]
fn percent_read_as_zero_is_logged() {
    assert_eq!(
        warnings(
            r#"{ "feature-flags": { "f": { "value": false, "modifiers": { "type": "user", "rules": [ { "percent": 1e-2147483648, "value": true } ] } } } }"#
        ),
        ["Feature flag f: percent 1e-2147483648 read as 0, as Java does"]
    );
}
