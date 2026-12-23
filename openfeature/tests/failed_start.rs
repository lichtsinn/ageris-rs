// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! A start that fails is logged, since the SDK gives a provider no way to report it. A test binary of its own, because
//! it installs a logger.

#[allow(dead_code)]
#[path = "../../tests/common/mod.rs"]
mod common;

use std::sync::Mutex;
use std::time::Duration;

use ageris::Ageris;
use ageris_openfeature::AgerisProvider;
use common::{Script, scripted};
use log::{Level, LevelFilter, Log, Metadata, Record};
use open_feature::provider::FeatureProvider;
use open_feature::{EvaluationContext, EvaluationErrorCode};

const PREFIX: &str = "OpenFeature provider: ";
const FLAGS: &str = r#"{ "feature-flags": { "one": { "value": true } } }"#;
const BAD_FLAGS: &str = r#"{ "feature-flags": { "one": { "value": "neither true nor false" } } }"#;
const CONFIGS: &str = r#"{ "configs": { "color": { "value": "blue" } } }"#;

/// Keeps the errors the provider logs, from every thread.
struct Captured(Mutex<Vec<String>>);

impl Log for Captured {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Error
    }

    fn log(&self, record: &Record<'_>) {
        let message = record.args().to_string();
        if self.enabled(record.metadata())
            && record.target() == "ageris"
            && message.starts_with(PREFIX)
        {
            self.0.lock().unwrap().push(message);
        }
    }

    fn flush(&self) {}
}

static CAPTURED: Captured = Captured(Mutex::new(Vec::new()));

/// Starts a provider whose first fetches get `replies`, and returns it with its script.
async fn start(timeout: Duration, replies: Option<(&str, &str)>) -> (AgerisProvider, Script) {
    let (fetcher, script) = scripted();
    let ageris = Ageris::builder()
        .fetcher(fetcher)
        .refresh_every(Duration::from_millis(1))
        .build()
        .unwrap();
    let mut provider = AgerisProvider::builder(
        ageris.feature_flags("flags.json"),
        ageris.configs("configs.json"),
    )
    .loader(ageris)
    .first_load_timeout(timeout)
    .build();
    let context = EvaluationContext::default();
    tokio::join!(biased; provider.initialize(&context), async {
        if let Some((flags, configs)) = replies {
            script.reply("flags.json", Ok(flags));
            script.reply("configs.json", Ok(configs));
        }
    });
    (provider, script)
}

/// The one error logged since the last call.
fn logged() -> String {
    let mut records = CAPTURED.0.lock().unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    records.pop().unwrap()
}

#[tokio::test]
async fn a_failed_start_is_logged_with_its_reason() {
    log::set_logger(&CAPTURED).unwrap();
    log::set_max_level(LevelFilter::Error);
    let long = Duration::from_secs(10);

    let (_provider, _script) = start(long, Some((FLAGS, CONFIGS))).await;
    assert!(CAPTURED.0.lock().unwrap().is_empty());

    let (provider, _script) = start(long, Some((BAD_FLAGS, CONFIGS))).await;
    let record = logged();
    assert!(record.contains("flags.json"), "{record}");
    assert!(record.contains("one"), "{record}");
    assert!(record.ends_with("; the loader keeps trying"), "{record}");
    let context = EvaluationContext::default();
    let error = provider.resolve_bool_value("one", &context).await;
    assert_eq!(error.unwrap_err().code, EvaluationErrorCode::FlagNotFound);

    let (_provider, _script) = start(long, Some((BAD_FLAGS, "this is not JSON"))).await;
    let record = logged();
    assert!(record.contains("flags.json"), "{record}");
    assert!(record.contains("; not loaded"), "{record}");
    assert!(record.contains("configs.json"), "{record}");

    let (_provider, _script) = start(Duration::from_millis(50), None).await;
    let record = logged();
    assert!(record.contains("within 50ms"), "{record}");
    assert!(record.contains("flags.json"), "{record}");
}
