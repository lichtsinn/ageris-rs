// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The frozen files of Ageris for Java's release 0.2.0 keep their meaning, with the answers Java's
//! `FileFormatCompatibilityTest` checks. The files under `tests/fixtures/compatibility` are never edited.

use ageris::testing::InMemory;
use ageris::{Context, FeatureFlagManager, Reason};

const FEATURE_FLAGS_020: &str = include_str!("fixtures/compatibility/0.2.0/feature-flags.json");

fn flags(json: &str) -> FeatureFlagManager {
    let memory = InMemory::new();
    memory.load_feature_flags(json).unwrap();
    memory.feature_flags()
}

fn ctx(pairs: &[(&str, &str)]) -> Context {
    pairs
        .iter()
        .fold(Context::new(), |c, (t, v)| c.with(*t, *v))
}

#[test]
fn feature_flags_of_release_020() {
    let flags = flags(FEATURE_FLAGS_020);

    assert_eq!(
        flags.names(),
        [
            "enable-by-cluster",
            "enable-everywhere",
            "enable-international-welcome",
            "enable-with-empty-contexts"
        ]
    );

    let welcome = "enable-international-welcome";
    assert!(flags.is_active(welcome, &ctx(&[("environment", "qa"), ("user", "joe")])));
    assert!(!flags.is_active(welcome, &ctx(&[("environment", "qa"), ("user", "anna")])));
    assert!(!flags.is_active(
        welcome,
        &ctx(&[("environment", "production"), ("user", "joe")])
    ));
    assert!(!flags.is_active(welcome, &ctx(&[("user", "joe")])));
    assert!(!flags.is_active(welcome, &Context::new()));

    assert!(flags.is_active("enable-everywhere", &ctx(&[("environment", "qa")])));
    assert!(flags.is_active("enable-everywhere", &Context::new()));

    let cluster = "enable-by-cluster";
    assert!(flags.is_active(
        cluster,
        &ctx(&[("environment", "production"), ("cluster", "us-1")])
    ));
    assert!(!flags.is_active(
        cluster,
        &ctx(&[
            ("environment", "production"),
            ("cluster", "eu-1"),
            ("user", "ben")
        ])
    ));
    assert!(flags.is_active(
        cluster,
        &ctx(&[
            ("environment", "production"),
            ("cluster", "eu-1"),
            ("user", "anna")
        ])
    ));
    assert!(!flags.is_active(cluster, &ctx(&[("environment", "qa"), ("cluster", "us-1")])));

    assert!(flags.is_active("enable-with-empty-contexts", &ctx(&[("environment", "qa")])));

    assert!(!flags.is_active("not-defined", &ctx(&[("environment", "qa")])));
    assert!(flags.is_active_or("not-defined", &ctx(&[("environment", "qa")]), true));

    let matched = flags.evaluate(
        cluster,
        &ctx(&[
            ("user", "anna"),
            ("cluster", "eu-1"),
            ("environment", "production"),
        ]),
    );
    assert!(*matched.value());
    assert_eq!(matched.reason(), Reason::Match);
    let kinds: Vec<_> = matched.matches().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, ["environment", "cluster", "user"]);
    let qa = ctx(&[("environment", "qa")]);
    assert_eq!(
        flags.evaluate("enable-everywhere", &qa).reason(),
        Reason::Static
    );
    assert_eq!(
        flags.evaluate("enable-with-empty-contexts", &qa).reason(),
        Reason::Default
    );
    assert_eq!(
        flags.evaluate("not-defined", &qa).reason(),
        Reason::NotFound
    );
}

const CONFIGS_020: &str = include_str!("fixtures/compatibility/0.2.0/configs.json");
const JSON_CONFIGS_020: &str = include_str!("fixtures/compatibility/0.2.0/json-configs.json");
const NUMBER_CONFIG: &str = "io.github.lichtsinn.ageris.core.configs.NumberConfig";

#[derive(serde::Deserialize)]
struct NumberConfig {
    number: i32,
}

#[test]
fn typed_configs_of_release_020() {
    let memory = InMemory::new();
    let configs = memory
        .configs()
        .register::<NumberConfig>(NUMBER_CONFIG)
        .unwrap();
    memory.load_configs(CONFIGS_020).unwrap();
    let number = |pairs: &[(&str, &str)]| {
        configs
            .get::<NumberConfig>(NUMBER_CONFIG, &ctx(pairs))
            .unwrap()
            .number
    };

    assert_eq!(number(&[]), 1);
    assert_eq!(number(&[("environment", "production")]), 1);
    assert_eq!(number(&[("environment", "qa")]), 2);
    assert_eq!(number(&[("environment", "qa"), ("cluster", "us-1")]), 2);
    assert_eq!(number(&[("environment", "qa"), ("cluster", "eu-1")]), 3);

    let evaluation = configs
        .evaluate::<NumberConfig>(
            NUMBER_CONFIG,
            &ctx(&[("cluster", "eu-1"), ("environment", "qa")]),
        )
        .unwrap();
    assert_eq!(
        evaluation.matches().collect::<Vec<_>>(),
        [("environment", "qa"), ("cluster", "eu-1")]
    );
}

#[test]
fn json_configs_of_release_020() {
    let memory = InMemory::new();
    memory.load_configs(JSON_CONFIGS_020).unwrap();
    let configs = memory.configs();
    let limits = |pairs: &[(&str, &str)]| {
        configs
            .get::<serde_json::Value>("limits", &ctx(pairs))
            .unwrap()
    };

    assert_eq!(limits(&[])["max"], 10);
    assert_eq!(limits(&[("plan", "free")])["max"], 10);
    assert_eq!(limits(&[("plan", "pro")])["max"], 100);
    assert_eq!(
        limits(&[("plan", "pro")])["hosts"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        *configs
            .get::<serde_json::Value>("not-defined", &ctx(&[("plan", "pro")]))
            .unwrap(),
        serde_json::json!({})
    );
    assert_eq!(configs.names(), ["limits"]);

    // Rust's addition: Java's test checks only getConfig here.
    let pro = configs
        .evaluate::<serde_json::Value>("limits", &ctx(&[("plan", "pro")]))
        .unwrap();
    assert_eq!(pro.reason(), Reason::Match);
    assert_eq!(pro.matches().collect::<Vec<_>>(), [("plan", "pro")]);
}
