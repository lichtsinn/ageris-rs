// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Each coercion Java applies silently, and each shape it skips, is logged as a warning with target `ageris`.

use std::sync::{Mutex, Once};
use std::thread::{self, ThreadId};

use ageris::testing::InMemory;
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

/// The warnings logged on this thread while `json` was loaded.
fn warnings(json: &str) -> Vec<String> {
    INSTALL.call_once(|| {
        log::set_logger(&CAPTURED).unwrap();
        log::set_max_level(LevelFilter::Warn);
    });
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
