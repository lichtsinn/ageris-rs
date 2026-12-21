// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Reads the files in `examples/config` and looks up a flag and a config. Run it with `cargo run --example quickstart`.

use std::time::Duration;

use ageris::{Ageris, Context, FileFetcher};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RateLimits {
    per_second: u32,
}

fn main() -> Result<(), ageris::Error> {
    let config = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/config");
    let ageris = Ageris::builder()
        .fetcher(FileFetcher::new(config))
        .refresh_every(Duration::from_secs(180))
        .build()?;

    // Take the managers and register the config types before starting the loader.
    let flags = ageris.feature_flags("feature-flags.json");
    let configs = ageris.configs("configs.json");
    configs.register::<RateLimits>("com.example.RateLimits")?;
    flags
        .on_update(|update| println!("Loaded the flags {:?}", update.names()))
        .keep();

    // Keep the loader for as long as the files should be refreshed.
    let loader = ageris.start()?;
    loader.await_first_load(Duration::from_secs(10))?;

    let flag = "enable-international-welcome";
    let joe_in_qa = Context::new().with("environment", "qa").with("user", "joe");
    let anyone = Context::new();
    println!(
        "{flag} for joe in qa: {}",
        flags.is_active(flag, &joe_in_qa)
    );
    println!("{flag} for anyone: {}", flags.is_active(flag, &anyone));

    let pro = Context::new().with("plan", "pro");
    for (who, context) in [("the plan pro", &pro), ("anyone", &anyone)] {
        let limits = configs.get::<RateLimits>("com.example.RateLimits", context)?;
        println!("Requests per second for {who}: {}", limits.per_second);
    }

    // Dropping the loader ends the refresh too, but does not wait for its thread.
    loader.shutdown();
    Ok(())
}
