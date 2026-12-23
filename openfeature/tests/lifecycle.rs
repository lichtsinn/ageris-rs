// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Start, status and end, after `AgerisProviderLifecycleTest.java`. A scripted fetcher steps the loader from refresh to
//! refresh. Not ported: the two tests of initialization after shutdown, since a dropped provider cannot be used; and the
//! two tests of events that are not sent, since the SDK has no events.

#[allow(dead_code)]
#[path = "../../tests/common/mod.rs"]
mod common;

use std::sync::Arc;
use std::task::{Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Duration;

use ageris::testing::InMemory;
use ageris::{Ageris, ConfigManager, Error, FeatureFlagManager};
use ageris_openfeature::{AgerisProvider, AgerisProviderBuilder};
use common::{Script, scripted};
use open_feature::provider::{FeatureProvider, ProviderStatus};
use open_feature::{EvaluationContext, OpenFeature};

const FLAGS: &str = r#"{ "feature-flags": { "one": { "value": true } } }"#;
const MORE_FLAGS: &str =
    r#"{ "feature-flags": { "one": { "value": false }, "two": { "value": true } } }"#;
const BAD_FLAGS: &str = r#"{ "feature-flags": { "one": { "value": "neither true nor false" } } }"#;
const CONFIGS: &str = r#"{ "configs": { "color": { "value": "blue" } } }"#;
const OTHER_CONFIGS: &str = r#"{ "configs": { "color": { "value": "green" } } }"#;
const BAD_CONFIGS: &str = "this is not JSON";

/// A provider with a loader that fetches from the script, not started yet.
struct Setup {
    builder: AgerisProviderBuilder,
    script: Script,
    flags: FeatureFlagManager,
}

fn parts() -> (Ageris, Script, FeatureFlagManager, ConfigManager) {
    let (fetcher, script) = scripted();
    let ageris = Ageris::builder()
        .fetcher(fetcher)
        .refresh_every(Duration::from_millis(1))
        .build()
        .unwrap();
    let flags = ageris.feature_flags("flags.json");
    let configs = ageris.configs("configs.json");
    (ageris, script, flags, configs)
}

fn setup() -> Setup {
    let (ageris, script, flags, configs) = parts();
    Setup {
        builder: AgerisProvider::builder(flags.clone(), configs).loader(ageris),
        script,
        flags,
    }
}

/// Answers the loader's next refresh of both files.
fn refresh(script: &Script, flags: &str, configs: &str) {
    script.answer("flags.json", Ok(flags));
    script.answer("configs.json", Ok(configs));
}

/// Initializes the provider, answering the first fetch of each file while it waits.
async fn start(provider: &mut AgerisProvider, script: &Script, flags: &str, configs: &str) {
    let context = EvaluationContext::default();
    tokio::join!(biased; provider.initialize(&context), async {
        script.reply("flags.json", Ok(flags));
        script.reply("configs.json", Ok(configs));
    });
}

/// Sets the provider, answering the first fetch of each file while the SDK initializes it.
async fn set(api: &mut OpenFeature, provider: AgerisProvider, script: &Script) {
    tokio::join!(biased; api.set_provider(provider), async {
        script.reply("flags.json", Ok(FLAGS));
        script.reply("configs.json", Ok(CONFIGS));
    });
}

async fn one(provider: &AgerisProvider) -> Option<bool> {
    let context = EvaluationContext::default();
    let details = provider.resolve_bool_value("one", &context).await;
    details.ok().map(|details| details.value)
}

async fn color(provider: &AgerisProvider) -> Option<String> {
    let context = EvaluationContext::default();
    let details = provider.resolve_string_value("color", &context).await;
    details.ok().map(|details| details.value)
}

/// `ProviderStatus` has no `Debug`.
fn status(provider: &AgerisProvider) -> &'static str {
    match provider.status() {
        ProviderStatus::Ready => "ready",
        ProviderStatus::NotReady => "not ready",
        ProviderStatus::Error => "error",
        ProviderStatus::STALE => "stale",
    }
}

#[tokio::test]
async fn initialization_starts_the_loader_and_waits_for_the_first_load() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder.build();
    assert_eq!(status(&provider), "not ready");

    start(&mut provider, &script, FLAGS, CONFIGS).await;

    assert_eq!(status(&provider), "ready");
    assert_eq!(one(&provider).await, Some(true));
    assert_eq!(color(&provider).await.as_deref(), Some("blue"));
}

#[tokio::test]
async fn a_failed_first_attempt_ends_the_wait_at_once() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder
        .first_load_timeout(Duration::from_secs(3600))
        .build();

    tokio::time::timeout(
        Duration::from_secs(20),
        start(&mut provider, &script, BAD_FLAGS, CONFIGS),
    )
    .await
    .unwrap();

    assert_eq!(status(&provider), "error");
}

#[tokio::test]
async fn provider_recovers_after_a_failed_first_load() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder.build();
    start(&mut provider, &script, BAD_FLAGS, CONFIGS).await;
    assert_eq!(status(&provider), "error");

    refresh(&script, BAD_FLAGS, CONFIGS);
    assert_eq!(status(&provider), "error");

    refresh(&script, FLAGS, CONFIGS);
    assert_eq!(status(&provider), "ready");
    assert_eq!(one(&provider).await, Some(true));

    script.answer("flags.json", Ok(BAD_FLAGS));
    assert_eq!(status(&provider), "stale");
}

#[tokio::test]
async fn a_load_after_the_timeout_counts() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder
        .first_load_timeout(Duration::from_millis(50))
        .build();

    provider.initialize(&EvaluationContext::default()).await;
    assert_eq!(status(&provider), "error");
    assert_eq!(one(&provider).await, None);

    refresh(&script, FLAGS, CONFIGS);
    assert_eq!(status(&provider), "ready");
    assert_eq!(one(&provider).await, Some(true));
}

#[tokio::test]
async fn second_initialization_changes_nothing() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder.build();
    start(&mut provider, &script, FLAGS, CONFIGS).await;

    provider.initialize(&EvaluationContext::default()).await;

    assert_eq!(status(&provider), "ready");
    assert_eq!(one(&provider).await, Some(true));
    assert!(!script.is_dropped(), "the first loader still runs");
}

#[tokio::test]
async fn dropping_the_provider_stops_the_loader() {
    for replaced in [false, true] {
        let Setup {
            builder, script, ..
        } = setup();
        let mut api = OpenFeature::default();
        set(&mut api, builder.build(), &script).await;

        if replaced {
            let memory = InMemory::new();
            let other = AgerisProvider::new(memory.feature_flags(), memory.configs());
            api.set_provider(other).await;
        } else {
            api.shutdown().await;
        }

        script.close();
        script.wait_for_drop();
    }
}

#[test]
fn a_provider_dropped_before_it_starts_fetches_nothing() {
    let Setup {
        builder, script, ..
    } = setup();

    drop(builder.build());

    assert!(script.is_dropped());
}

#[tokio::test]
async fn without_a_loader_the_application_keeps_it() {
    let (ageris, script, flags, configs) = parts();
    let loader = ageris.start().unwrap();
    refresh(&script, FLAGS, CONFIGS);
    let mut api = OpenFeature::default();
    api.set_provider(AgerisProvider::new(flags.clone(), configs))
        .await;

    api.shutdown().await;
    refresh(&script, MORE_FLAGS, CONFIGS);

    assert!(flags.is_active("two", &ageris::Context::new()));
    drop(script);
    loader.shutdown();
}

#[tokio::test]
async fn without_a_loader_it_is_ready_and_stale_as_the_managers_are() {
    let (ageris, script, flags, configs) = parts();
    let mut provider = AgerisProvider::new(flags, configs);
    assert_eq!(status(&provider), "not ready");
    provider.initialize(&EvaluationContext::default()).await;
    // As in Java, also when nothing has loaded.
    assert_eq!(status(&provider), "ready");

    let loader = ageris.start().unwrap();
    refresh(&script, FLAGS, CONFIGS);
    script.answer("flags.json", Ok(BAD_FLAGS));
    assert_eq!(status(&provider), "stale");
    drop(script);
    loader.shutdown();
}

#[tokio::test]
async fn new_content_is_answered() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut api = OpenFeature::default();
    set(&mut api, builder.build(), &script).await;
    let client = api.create_client();

    script.answer("flags.json", Ok(MORE_FLAGS));
    let value = client.get_bool_value("one", None, None).await;
    assert!(!value.unwrap());

    script.answer("configs.json", Ok(OTHER_CONFIGS));
    let value = client.get_string_value("color", None, None).await;
    assert_eq!(value.unwrap(), "green");
}

#[tokio::test]
async fn stale_until_every_manager_has_recovered() {
    let Setup {
        builder,
        script,
        flags,
    } = setup();
    let mut provider = builder.build();
    start(&mut provider, &script, FLAGS, CONFIGS).await;

    script.answer("flags.json", Ok(BAD_FLAGS));
    assert_eq!(status(&provider), "stale");
    assert_eq!(one(&provider).await, Some(true), "a stale provider answers");

    script.answer("configs.json", Ok(BAD_CONFIGS));
    assert_eq!(status(&provider), "stale");
    refresh(&script, BAD_FLAGS, BAD_CONFIGS);
    script.answer("flags.json", Ok(FLAGS));
    assert_eq!(flags.status(), ageris::Status::Loaded);
    assert_eq!(status(&provider), "stale");

    script.answer("configs.json", Ok(CONFIGS));
    assert_eq!(status(&provider), "ready");

    script.answer("flags.json", Err(Error::Fetch("gone".to_owned())));
    assert_eq!(status(&provider), "stale");
}

/// As in Java, a provider with a loader is not stale while one of its files has never loaded.
#[tokio::test]
async fn a_stale_manager_does_not_hide_one_that_never_loaded() {
    let Setup {
        builder,
        script,
        flags,
    } = setup();
    let mut provider = builder.build();
    start(&mut provider, &script, FLAGS, BAD_CONFIGS).await;
    assert_eq!(status(&provider), "error");

    script.answer("flags.json", Ok(BAD_FLAGS));
    assert!(matches!(flags.status(), ageris::Status::Stale { .. }));
    assert_eq!(status(&provider), "error");

    // Every file has loaded now, and one of them is old.
    script.answer("configs.json", Ok(CONFIGS));
    assert_eq!(status(&provider), "stale");
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

#[test]
fn initialize_needs_no_runtime() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder.build();
    let context = EvaluationContext::default();
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut task = std::task::Context::from_waker(&waker);

    {
        let mut initialization = provider.initialize(&context);
        assert!(initialization.as_mut().poll(&mut task).is_pending());
        script.reply("flags.json", Ok(FLAGS));
        script.reply("configs.json", Ok(CONFIGS));
        while initialization.as_mut().poll(&mut task) == Poll::Pending {
            thread::park();
        }
    }

    assert_eq!(status(&provider), "ready");
}

/// The runtime of this test has one thread, so the task that answers can only run while `initialize` waits.
#[tokio::test]
async fn the_wait_does_not_block_the_runtime() {
    let Setup {
        builder, script, ..
    } = setup();
    let mut provider = builder.build();
    let answering = tokio::spawn(async move {
        script.reply("flags.json", Ok(FLAGS));
        script.reply("configs.json", Ok(CONFIGS));
        script
    });

    provider.initialize(&EvaluationContext::default()).await;

    assert_eq!(status(&provider), "ready");
    let _script = answering.await.unwrap();
}
