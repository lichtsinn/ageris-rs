// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! `Context` as a collection: equality, in-place insertion, collecting, extending and iterating.

use std::collections::HashSet;

use ageris::Context;

#[test]
fn equality_and_hash_ignore_the_order_of_insertion() {
    let one = Context::new().with("environment", "qa").with("user", "joe");
    let other = Context::new().with("user", "joe").with("environment", "qa");
    assert_eq!(one, other);
    assert_eq!(HashSet::from([one.clone(), other]).len(), 1);
    assert_ne!(one, Context::new().with("environment", "qa"));
    assert_ne!(
        one,
        Context::new().with("environment", "joe").with("user", "qa")
    );
}

#[test]
fn insert_replaces_and_returns_the_old_value() {
    let mut context = Context::new();
    assert_eq!(context.insert("user", "joe"), None);
    assert_eq!(context.insert("user", "anna"), Some("joe".to_owned()));
    assert_eq!(context.get("user"), Some("anna"));
}

#[test]
fn collects_extends_and_iterates_with_the_last_value_of_a_type() {
    let mut context: Context = [("user", "joe"), ("cluster", "eu1"), ("user", "anna")]
        .into_iter()
        .collect();
    assert_eq!(
        context.iter().collect::<Vec<_>>(),
        [("cluster", "eu1"), ("user", "anna")]
    );
    context.extend([
        ("environment".to_owned(), "qa".to_owned()),
        ("user".to_owned(), "ben".to_owned()),
    ]);
    assert_eq!(
        context.iter().collect::<Vec<_>>(),
        [("cluster", "eu1"), ("environment", "qa"), ("user", "ben")]
    );
}
