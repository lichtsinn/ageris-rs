// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The files of `examples/quickstart.rs`, with the values the example prints.

use std::time::Duration;

use ageris::{Ageris, Context, FileFetcher};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RateLimits {
    per_second: u32,
}

#[test]
fn example_files_load_with_the_values_the_example_prints() {
    let config = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/config");
    let ageris = Ageris::builder()
        .fetcher(FileFetcher::new(config))
        .build()
        .unwrap();
    let flags = ageris.feature_flags("feature-flags.json");
    let configs = ageris.configs("configs.json");
    configs
        .register::<RateLimits>("com.example.RateLimits")
        .unwrap();

    let loader = ageris.start().unwrap();
    loader.await_first_attempt(Duration::from_secs(10)).unwrap();
    loader
        .await_first_load(Duration::ZERO)
        .expect("both files load at the first attempt");

    let per_second = |context: &Context| {
        configs
            .get::<RateLimits>("com.example.RateLimits", context)
            .unwrap()
            .per_second
    };
    let joe_in_qa = Context::new().with("environment", "qa").with("user", "joe");
    let anyone = Context::new();
    assert!(flags.is_active("enable-international-welcome", &joe_in_qa));
    assert!(!flags.is_active("enable-international-welcome", &anyone));
    assert_eq!(per_second(&Context::new().with("plan", "pro")), 100);
    assert_eq!(per_second(&anyone), 10);
}
