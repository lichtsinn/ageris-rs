// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The one error type: what its text says, and what `source()` returns.

use std::error::Error as _;

use ageris::Error;

#[test]
fn a_failed_load_names_its_cause_as_the_source() {
    let cause = Error::Fetch("gone".to_owned());
    let error = Error::Load {
        file: "ff.json".to_owned(),
        cause: Box::new(cause.clone()),
    };
    let source = error.source().expect("a source");
    assert_eq!(source.to_string(), "gone");
    assert_eq!(
        source.downcast_ref::<Box<Error>>().map(|found| &**found),
        Some(&cause)
    );
    assert!(cause.source().is_none());
}

#[test]
fn messages_start_in_lowercase() {
    let text = |error: Error| error.to_string();
    assert_eq!(text(Error::Json("x".to_owned())), "not valid JSON: x");
    assert_eq!(text(Error::NotFound("k".to_owned())), "no config named k");
    assert_eq!(
        text(Error::Load {
            file: "f".to_owned(),
            cause: Box::new(Error::Fetch("gone".to_owned()))
        }),
        "cannot load f"
    );
    assert_eq!(
        text(Error::WrongType {
            key: "k".to_owned(),
            requested: "A",
            held: "B"
        }),
        "config k holds B, not A"
    );
    assert_eq!(
        text(Error::AlreadyRegistered {
            key: "k".to_owned(),
            registered: "A",
            requested: "B"
        }),
        "config k is registered as A, not B"
    );
}

#[test]
fn the_text_of_a_failed_load_leaves_the_cause_to_source() {
    let error = Error::Load {
        file: "ff.json".to_owned(),
        cause: Box::new(Error::Fetch("gone".to_owned())),
    };
    assert!(!error.to_string().contains("gone"), "{error}");
    assert!(error.to_string().contains("ff.json"), "{error}");
    assert_eq!(
        error.source().map(ToString::to_string),
        Some("gone".to_owned())
    );
}
