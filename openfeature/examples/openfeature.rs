// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Sets the provider and looks up a flag and a config of the files in `examples/config` of the repository. Run it with
//! `cargo run -p ageris-openfeature --example openfeature`.

use ageris::{Ageris, FileFetcher};
use ageris_openfeature::AgerisProvider;
use open_feature::{EvaluationContext, EvaluationError, OpenFeature, StructValue, Value};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/config");
    let ageris = Ageris::builder()
        .fetcher(FileFetcher::new(config))
        .build()?;
    let flags = ageris.feature_flags("feature-flags.json");
    let configs = ageris.configs("configs.json");
    let provider = AgerisProvider::builder(flags, configs)
        .loader(ageris)
        .build();

    // Starts the loader and waits for the first load. The guard is the write lock of the global API, so it is not kept.
    OpenFeature::singleton_mut()
        .await
        .set_provider(provider)
        .await;
    let client = OpenFeature::singleton().await.create_client();

    let joe_in_qa = EvaluationContext::default()
        .with_targeting_key("joe")
        .with_custom_field("environment", "qa");

    let flag = "enable-international-welcome";
    let active = client
        .get_bool_value(flag, Some(&joe_in_qa), None)
        .await
        .map_err(describe)?;
    println!("{flag} for joe in qa: {active}");

    let limits = client
        .get_struct_value::<StructValue>("com.example.RateLimits", Some(&joe_in_qa), None)
        .await
        .map_err(describe)?;
    if let Some(Value::Int(per_second)) = limits.fields.get("per_second") {
        println!("Requests per second for joe in qa: {per_second}");
    }

    // Drops the provider, which ends the refresh of the files.
    OpenFeature::singleton_mut().await.shutdown().await;
    Ok(())
}

/// The SDK's error is not a `std::error::Error`.
fn describe(error: EvaluationError) -> String {
    format!("{:?}: {}", error.code, error.message.unwrap_or_default())
}
