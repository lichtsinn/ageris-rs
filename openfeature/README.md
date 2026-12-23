<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-light.svg">
    <img alt="Ageris: feature flags, configuration, policies for Rust" src="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-light.svg" width="520">
  </picture>
</p>

`ageris-openfeature` is the [OpenFeature](https://openfeature.dev/) provider for
[Ageris for Rust](https://github.com/lichtsinn/ageris-rs): feature flags and configs evaluated inside your application,
through the vendor-neutral OpenFeature API. It is a port of the provider of Ageris for Java, so that Java and Rust
services get the same answer for the same flag through the same API.

Boolean lookups are answered from the feature flags, and text, number and object lookups from the JSON configs.

## Add it to your project

```toml
[dependencies]
ageris = "0.1"
ageris-openfeature = "0.1"
open-feature = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

It needs Rust 1.85 or later.

`open-feature` brings in `time`: if your `rust-version`, or your toolchain when you set none, is 1.88 or later,
`cargo update -p time` picks up the patched release for
[RUSTSEC-2026-0009](https://rustsec.org/advisories/RUSTSEC-2026-0009).

## Start

Take a manager for each file, and hand the provider the managers and the loader that fills them, not started yet. The
provider starts the loader when you set it, and waits for the first attempt to load, up to 30 seconds
(`first_load_timeout` changes that). Dropping the provider ends the refresh.

```rust,no_run
use ageris::{Ageris, FileFetcher, Status};
use ageris_openfeature::AgerisProvider;
use open_feature::{EvaluationContext, OpenFeature};

# #[tokio::main]
# async fn main() -> Result<(), ageris::Error> {
let ageris = Ageris::builder().fetcher(FileFetcher::new("config/")).build()?;
let flags = ageris.feature_flags("feature-flags.json");
let configs = ageris.configs("configs.json");
let provider = AgerisProvider::builder(flags.clone(), configs.clone())
    .loader(ageris)
    .build();

// The guard is the write lock of the global API, so it is not kept.
OpenFeature::singleton_mut().await.set_provider(provider).await;

// The SDK cannot report a failed start. An application that must not run without its files checks for itself.
for status in [flags.status(), configs.status()] {
    if status != Status::Loaded {
        return Err(ageris::Error::Timeout(status.to_string()));
    }
}

let client = OpenFeature::singleton().await.create_client();
let joe = EvaluationContext::default()
    .with_targeting_key("joe")
    .with_custom_field("environment", "qa");
let active = client
    .get_bool_value("enable-international-welcome", Some(&joe), None)
    .await
    .unwrap_or(false);
# let _ = active;
# Ok(())
# }
```

A start that fails is also logged through the [`log`](https://docs.rs/log) crate, with target `ageris`, and the loader
keeps trying. Lookups answer as soon as a later attempt loads the files.

Give the provider a `ConfigManager` in which no type is registered. It reads the configs untyped; a name that is
registered answers `TYPE_MISMATCH`.

## Tests

`ageris::testing::InMemory` holds flags and configs without files or a thread. A provider with no loader starts and
stops nothing:

```rust
use ageris::testing::InMemory;
use ageris_openfeature::AgerisProvider;
use open_feature::OpenFeature;

# #[tokio::main]
# async fn main() {
let memory = InMemory::new();
memory.set_flag("spring-rollout", true);

let mut api = OpenFeature::default();
api.set_provider(AgerisProvider::new(memory.feature_flags(), memory.configs())).await;
let active = api.create_client().get_bool_value("spring-rollout", None, None).await;
assert_eq!(active.ok(), Some(true));
# }
```

## The context

Every attribute of the evaluation context that is a text, a boolean or a finite number is the caller's value for the
context type of its name. The targeting key is the value of the context type `user`, unless you set another with
`targeting_key_type`. An attribute of that name wins over the targeting key.

## Hearing of changes

The SDK has no provider events. An application that wants to hear of changes keeps its own clones of the managers and
listens to them:

```rust
use ageris::testing::InMemory;

# let memory = InMemory::new();
let flags = memory.feature_flags();
flags.on_update(|update| println!("Loaded {:?}", update.names())).keep();
flags.on_status_change(|status| println!("Flags: {status}")).keep();
```

## Differences from Java

- A whole number lookup answers any number that fits 64 bits. Java's answers only one that fits 32 bits. In an object,
  too, such a number stays whole, where Java makes it a decimal number.
- The SDK has no provider events, so none are sent. `status()` on the provider gives the same states, read from the
  managers as they are now. So after a failed start, once every file has loaded and one of them is stale, it says stale,
  where Java stays in error until both are loaded at once.
- A start that fails is logged and shown by `status()`, since the SDK cannot take an error from it.
- An object lookup answers only a JSON object. A text, number, boolean, list or `null` answers `TYPE_MISMATCH`. Inside
  an object, a member that is `null` is left out; a `null` inside a list answers `TYPE_MISMATCH`.
- A failed lookup is an `Err` with the error code. The SDK puts no default value and no reason in it, so apply your
  default yourself.
- Dropping the provider tells the loader to end, and does not wait for a refresh in progress.

A config nested hundreds of levels deep needs a thread with a stack of 2 MiB, which a Tokio worker thread has.

## License

Apache-2.0. See [LICENSE](https://github.com/lichtsinn/ageris-rs/blob/main/LICENSE).
