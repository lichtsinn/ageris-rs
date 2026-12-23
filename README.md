<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-light.svg">
    <img alt="Ageris: feature flags, configuration, policies for Rust" src="https://raw.githubusercontent.com/lichtsinn/ageris-rs/main/logo/ageris-logo-tagline-light.svg" width="520">
  </picture>
</p>

Ageris for Rust is a library for feature flags, runtime configuration and policies, evaluated inside your application
from the JSON files of [Ageris](https://github.com/lichtsinn/ageris), with the same answers as Ageris for Java.

[![CI](https://github.com/lichtsinn/ageris-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/lichtsinn/ageris-rs/actions/workflows/ci.yml)
[![MSRV 1.85](https://img.shields.io/badge/MSRV-1.85-blue)](#requirements)
[![License Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](https://github.com/lichtsinn/ageris-rs/blob/main/LICENSE)

It is a Rust port of Ageris, which continues Merci, originally developed at Medallia, Inc. and released under the Apache
License 2.0. It is not affiliated with or endorsed by Medallia. See [NOTICE](https://github.com/lichtsinn/ageris-rs/blob/main/NOTICE).

## Features

Ageris runs inside your application. It needs no server: it reads configuration files that you keep wherever you like,
[on disk](#quick-start), [behind a web server](#reading-the-files-over-http) or
[in a Kubernetes ConfigMap](#reading-the-files-from-a-kubernetes-configmap), and refreshes them in the background.

- **[Feature flags](#quick-start)** that turn code paths on and off without a deployment.
- **[Runtime configuration](#configs)** as your own Rust types, called configs, or as plain JSON.
- **[Policies](#policies)**: configs that have methods and work with live objects of your application.
- **[Immutable by design](#configs).** Ageris never changes a config after loading. When a file changes, Ageris creates
  new objects and replaces the old ones, so your code never sees a half-updated config.
- **Values that depend on context.** Any feature flag, config or policy can differ by environment, cluster, user or any
  other context you define.
- **[Targeting](https://github.com/lichtsinn/ageris#targeting)** by a list of values and by a percentage of callers, for
  feature flags, configs and policies alike. A user in 10 percent of a rollout is in it in Java and in Rust.
- **[Safe updates](#how-ageris-loads-and-updates).** A file that cannot be loaded changes nothing: what was loaded before
  keeps being served.
- **[A wait for the first load](#waiting-for-the-first-load) and a [status](#status-and-listeners)** that tells whether
  a manager has loaded or is serving an older version, and why.
- **[Listeners](#status-and-listeners)** that are called when content or status changes.
- **[Reasons](#finding-out-why).** A lookup can say why it returned its value, and which context or rule matched.
- **[Test support](#flags-in-tests)** that sets feature flags, configs and policies from Rust, with no files.
- **[OpenFeature](https://github.com/lichtsinn/ageris-rs/blob/main/openfeature/README.md).** The crate
  `ageris-openfeature` is a provider for the OpenFeature SDK.

## Add it to your project

Ageris for Rust is on [crates.io](https://crates.io/crates/ageris):

```toml
[dependencies]
ageris = "0.1"
```

To [read the files over HTTP](#reading-the-files-over-http) with `HttpFetcher`, turn on the feature `http`:

```toml
[dependencies]
ageris = { version = "0.1", features = ["http"] }
```

## Quick start

[`examples/quickstart.rs`](https://github.com/lichtsinn/ageris-rs/blob/main/examples/quickstart.rs) is a whole program with a flag file and a config file. Run it with
`cargo run --example quickstart`. This is its core:

```rust,no_run
use std::time::Duration;
use ageris::{Ageris, Context, FileFetcher};

let ageris = Ageris::builder()
    .fetcher(FileFetcher::new("config/"))
    .refresh_every(Duration::from_secs(180))
    .build()?;

// Take a manager for each file, then start the loader.
let flags = ageris.feature_flags("feature-flags.json");
let loader = ageris.start()?;
loader.await_first_load(Duration::from_secs(10))?;

let context = Context::new().with("environment", "qa").with("user", "joe");
if flags.is_active("enable-international-welcome", &context) {
    println!("Welcome!");
}
# Ok::<(), ageris::Error>(())
```

Keep the `loader` for as long as the files should be refreshed: dropping it ends the refresh. Managers are cheap to
clone and can be used from any thread.

## Flags in tests

In tests, `ageris::testing::InMemory` builds the flags from a JSON string or from values, without files or a thread:

```rust
use ageris::Context;
use ageris::testing::InMemory;

let memory = InMemory::new();
memory.load_feature_flags(r#"{
  "feature-flags": {
    "enable-international-welcome": {
      "value": false,
      "modifiers": {
        "type": "environment",
        "contexts": {
          "qa": {
            "value": false,
            "modifiers": {
              "type": "user",
              "contexts": { "joe": { "value": true } },
              "rules": [ { "percent": 10, "value": true } ]
            }
          }
        }
      }
    }
  }
}"#)?;
let flags = memory.feature_flags();

let joe_in_qa = Context::new().with("environment", "qa").with("user", "joe");
assert!(flags.is_active("enable-international-welcome", &joe_in_qa));
assert!(!flags.is_active("enable-international-welcome", &Context::new()));

// An unknown flag is off, unless the caller says otherwise.
assert!(!flags.is_active("not-defined", &joe_in_qa));
assert!(flags.is_active_or("not-defined", &joe_in_qa, true));

memory.set_flag("spring-rollout", true);
assert!(flags.is_active("spring-rollout", &Context::new()));
# Ok::<(), ageris::Error>(())
```

A lookup never blocks, allocates or fails. A file that cannot be loaded is refused as a whole with an `ageris::Error`
naming the entry and the problem, and the flags loaded before stay in place.

## Configs

A config file holds its entries under `configs`, in the same format as feature flags, with any JSON as values. Register
the type of each entry before loading: Ageris reads every value of the entry, at every level, into that type once, when
the file loads, and hands out `Arc`s of it. An entry with no registered type is read as a `serde_json::Value`.

```rust
use std::sync::Arc;
use ageris::Context;
use ageris::testing::InMemory;
use serde::Deserialize;

#[derive(Deserialize)]
struct RateLimits {
    per_second: u32,
}

let memory = InMemory::new();
let configs = memory.configs();
configs.register::<RateLimits>("com.example.RateLimits")?;
memory.load_configs(r#"{
  "configs": {
    "com.example.RateLimits": {
      "value": { "per_second": 10 },
      "modifiers": { "type": "plan", "contexts": { "pro": { "value": { "per_second": 100 } } } }
    },
    "dashboard": { "value": { "title": "Team Tiger" } }
  }
}"#)?;

let pro = Context::new().with("plan", "pro");
let limits: Arc<RateLimits> = configs.get("com.example.RateLimits", &pro)?;
assert_eq!(limits.per_second, 100);

let dashboard = configs.get::<serde_json::Value>("dashboard", &Context::new())?;
assert_eq!(dashboard["title"], "Team Tiger");
# Ok::<(), ageris::Error>(())
```

The entry names are the names in the file. Java uses class names (`com.example.RateLimits`); Rust code passes the same
text, so one file serves both languages. Registering a name again with the same type changes nothing; with another type
it fails with `Error::AlreadyRegistered`.

`get` fails with `Error::WrongType` when the entry holds another type, and with `Error::NotFound` when the file does not
define it. Java answers a new object from the class's no-argument constructor instead. A JSON entry the file does not
define answers an empty object, as in Java. An entry written as `null` answers `Error::NotFound`, typed or JSON (not an
empty object); Java fails on it with a `NullPointerException`.

To read a config without knowing its type, ask for a `serde_json::Value`: `configs.evaluate::<serde_json::Value>(name,
&context)` answers any entry that has no registered type, with its [reason](#finding-out-why), as a text, a number or an
object that the caller reads. This is the lookup for code such as an OpenFeature provider. A name registered with a type
answers `Error::WrongType` there, so such code takes a manager of its own from `Ageris::configs`, which registers
nothing.

`.unwrap_or_default()` gives `T::default()` instead, but it swallows every error: `Error::WrongType` too, which hides a
mistake in the code. It also allocates a new object on each call. To replace only a missing entry, match on
`Error::NotFound`:

```rust
use std::sync::Arc;
use ageris::testing::InMemory;
use ageris::{Context, Error};
use serde::Deserialize;

#[derive(Default, Deserialize)]
struct RateLimits {
    per_second: u32,
}

let configs = InMemory::new().configs();
let limits = match configs.get::<RateLimits>("com.example.RateLimits", &Context::new()) {
    Err(Error::NotFound(_)) => Arc::new(RateLimits::default()),
    other => other?,
};
assert_eq!(limits.per_second, 0);
# Ok::<(), ageris::Error>(())
```

What Ageris hands out never changes. A new load builds new objects, and a caller holding an `Arc` keeps the version it
got until it drops it; loading the same content again keeps the objects as they are. Keep config types free of interior
mutability (`Cell`, `Mutex`, atomics), so that this holds for your types too.

## Finding out why

`is_active` and `get` return only the answer. `evaluate` returns the answer together with the reason and the steps that
matched:

```rust
use ageris::testing::InMemory;
use ageris::{Context, MatchedBy, Reason};

let memory = InMemory::new();
memory.load_feature_flags(r#"{ "feature-flags": { "enable-checkout": { "value": false,
    "modifiers": { "type": "environment", "contexts": { "qa": { "value": false,
        "modifiers": { "type": "user", "contexts": { "joe": { "value": true } },
            "rules": [ { "in": ["anna", "ben"], "value": true }, { "percent": 10, "value": true } ] } } } } } } }"#)?;
let flags = memory.feature_flags();

let evaluation = flags.evaluate("enable-checkout", &Context::new().with("environment", "qa").with("user", "user-9"));
assert!(*evaluation.value());
assert_eq!(evaluation.reason(), Reason::Match);
assert_eq!(evaluation.matches().collect::<Vec<_>>(), [("environment", "qa"), ("user", "user-9")]);
// user-9 is in bucket 293 of 10,000, inside the 10 percent of the second rule.
assert_eq!(
    evaluation.steps().last().map(|step| step.matched_by()),
    Some(MatchedBy::Rule { index: 1, bucket: Some(293) })
);
assert_eq!(evaluation.to_string(), "true (MATCH {environment=qa, user=user-9})");
# Ok::<(), ageris::Error>(())
```

- `NotFound`: no feature flag with that name is defined, or the file writes it as `null`. The value is `false`, or the
  default the caller passed to `evaluate_or`.
- `Static`: the feature flag has no modifiers, so it has the same value for every context.
- `Default`: the feature flag has modifiers, and none matched the context. The value is its base value.
- `Match`: at least one modifier matched. `matches()` lists the context types and values that matched, outermost first,
  as Java's `getMatches()` does.

`steps()` is Rust only: each step says whether a named context or a rule matched (`MatchedBy::Rule { index, bucket }`,
the rule's position from 0, and the caller's bucket when the rule has a `percent`). A context type that the tree nests
inside itself is one entry in `matches()` and a step for each level in `steps()`.

`ConfigManager::evaluate` answers what `get` answers, with the reason. Where Java answers `NOT_FOUND` with a new object
from the no-argument constructor, Rust fails as `get` does, with `Error::NotFound` or `Error::WrongType`. On an entry
written as `null` Java throws a `NullPointerException`; Rust's flag answers `NotFound` with the default, and its config
fails with `Error::NotFound`. `evaluate` allocates for its
steps; `is_active` and `get` keep their own walk and do not.

## Policies

A policy is a config with methods. The file supplies its values; the live objects it works with are parameters of its
methods, passed in by the caller:

```rust
use ageris::Context;
use ageris::testing::InMemory;
use serde::Deserialize;

trait PricingService {
    fn base_price(&self, order: &str) -> u32;
}

#[derive(Deserialize)]
struct DiscountPolicy {
    percent: u32,
}

impl DiscountPolicy {
    fn discounted_price(&self, order: &str, pricing: &impl PricingService) -> u32 {
        let base = pricing.base_price(order);
        base - base * self.percent / 100
    }
}

struct FixedPrices;

impl PricingService for FixedPrices {
    fn base_price(&self, _: &str) -> u32 {
        200
    }
}

let memory = InMemory::new();
let configs = memory.configs();
configs.register::<DiscountPolicy>("com.example.DiscountPolicy")?;
memory.load_configs(r#"{ "configs": { "com.example.DiscountPolicy": { "value": { "percent": 25 } } } }"#)?;

let policy = configs.get::<DiscountPolicy>("com.example.DiscountPolicy", &Context::new())?;
assert_eq!(policy.discounted_price("order-1", &FixedPrices), 150);
# Ok::<(), ageris::Error>(())
```

Ageris for Java hands live objects to a config class through `@JacksonInject` bindings, and guards against a file that
tries to supply one. Rust needs neither: there is no registry of objects, a missing service is a compile error, and a
file cannot reach a method parameter.

## How Ageris loads and updates

`start` launches one background thread. It loads the file of every manager at once, and then each of them again when the
refresh interval (180 seconds by default) has passed since its last refresh ended. Files are fetched one after another,
so a slow one delays the others.

- **A manager updates as a whole.** A lookup sees the old content or the new, never a mix.
- **A failure keeps the last good content.** If a file cannot be fetched or read, its manager goes on answering from what
  it loaded before, and the next refresh tries again. Other managers are not affected.
- **Unchanged content is not loaded again.** The objects handed out stay the same, and no update listener is called.

### Waiting for the first load

`await_first_load` waits until every manager has loaded. A failed attempt does not end the wait, since a later refresh
may succeed; at the timeout, `Error::Timeout` names the files that are missing and why. `await_first_attempt` returns
once every manager has loaded or failed to, so an application that must not start without its files can check their
status at once.

### Status and listeners

`status()` of a manager answers one of:

| Status | Meaning |
|---|---|
| `NotLoaded { error }` | nothing was loaded yet and lookups answer defaults; `error` says why the last attempt failed |
| `Loaded` | the last refresh succeeded, with new or with unchanged content |
| `Stale { since, error }` | the last refresh failed, and the manager answers from what it loaded before |

`on_update` calls a listener after new content was loaded, with the names of its entries. `on_status_change` calls one
when the first attempt fails, on the first load, when a manager becomes stale, and when it recovers; further failures in
a row are not reported again. When a file becomes good again with the content loaded last, only the status changes.

```rust,no_run
# use std::error::Error as _;
# use ageris::{Ageris, FileFetcher, Status};
# let ageris = Ageris::builder().fetcher(FileFetcher::new("config/")).build()?;
let flags = ageris.feature_flags("feature-flags.json");
flags.on_update(|update| println!("Loaded {:?}", update.names())).keep();
flags
    .on_status_change(|status| {
        if let Status::Stale { since, error } = status {
            eprintln!("Flags are stale since {since:?}: {error}");
            if let Some(cause) = error.source() {
                eprintln!("Caused by: {cause}");
            }
        }
    })
    .keep();
# Ok::<(), ageris::Error>(())
```

Both methods return a `ListenerHandle`. Dropping it removes the listener, so a component that shuts down drops its
handles; `keep()` leaves the listener registered for good, as the example above does. Once the drop has returned, no
event that starts later calls the listener. An event already under way may still call it once, also when the listener
drops its own handle.

Listeners run on the loader's thread, and every refresh waits for them, so keep them quick. A panic in one is logged; the
update stays applied.

### Shutting down

`loader.shutdown()` ends the refresh and waits for the thread. A refresh in progress is finished first, so it waits for
as long as the fetcher and the listeners take. Called from a listener, it returns without waiting, and the thread ends
after the listener.

Dropping the loader ends the refresh too, but does not wait: a refresh in progress is finished, and may still update
the managers and call their listeners after the drop has returned, but no other one starts. In async code, drop the
loader, or call `shutdown()` where blocking is allowed, for example in `spawn_blocking`. Managers answer from their last
content afterwards.

### Reading the files over HTTP

With the feature `http`, `HttpFetcher` reads the files from a web server or an object store:

```rust,no_run
# #[cfg(feature = "http")] {
use std::time::Duration;
use ageris::{Ageris, HttpFetcher};

let fetcher = HttpFetcher::for_base_url("https://config.example.com/shop")
    .headers(|| Ok(vec![("X-Team".to_owned(), "checkout".to_owned())]))
    .connect_timeout(Duration::from_secs(5))
    .request_timeout(Duration::from_secs(10))
    .build()?;
let ageris = Ageris::builder().fetcher(fetcher).build()?;
let flags = ageris.feature_flags("feature-flags.json"); // https://config.example.com/shop/feature-flags.json
# }
# Ok::<(), ageris::Error>(())
```

- **URLs.** `for_url_template` takes a URL with `{file}` in the place of the file's name, for example to add a query
  string.
- **Headers.** `headers` takes a function that is called before each fetch, so it can return a token that changes. The
  headers are not sent along when a redirect leads to another scheme, host or port.
- **Timeouts.** Connecting may take 5 seconds and a whole fetch, with redirects, 10 seconds, unless set otherwise.
- **Size.** A file may have up to 16 MiB; `max_body_bytes` sets another limit.
- **Unchanged files.** The `ETag` and `Last-Modified` of a file are sent back, so the server can answer 304 Not Modified.
- **Redirects.** Up to ten are followed, but none from HTTPS to HTTP.
- **Certificates.** Ageris trusts the certificates the operating system trusts, so a company's own authority works once
  it is installed there.
- **Proxies.** `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` are used if set.
- **Secrets.** The errors and logs of Ageris name a URL without its user name, password and query string, so the signature
  of a presigned link stays out of them. The log of `ureq` shows whole URLs at the level `trace`.

### Reading the files from a Kubernetes ConfigMap

Mount the ConfigMap as a directory and give that directory to `FileFetcher`. Kubernetes replaces the files when the
ConfigMap changes, and the next refresh picks them up. Do not mount single files with `subPath`: Kubernetes never updates
those.

### Reading the files from elsewhere

Implement `Fetcher`, a trait with one method that answers the content of a file. It runs on the loader's thread, so give
up after a time of your own. A `Box<dyn Fetcher>` or an `Arc<dyn Fetcher>` is a `Fetcher` too, so a program can choose
between `FileFetcher` and `HttpFetcher` at run time.

## Parity with Ageris for Java

| Format | Java | Rust |
|---|---|---|
| 0.2.0 feature flags (`value`, `modifiers`, `type`, `contexts`) | ✓ | ✓ |
| Rules (`in`, `percent`) | ✓ | ✓ |
| Configs and policies | ✓ | ✓ |
| Loader: refresh, status, listeners | ✓ | ✓ |
| HTTP fetcher | design only | ✓ |
| `evaluate` with reasons | ✓ | ✓ |
| Rule and bucket of a match (`steps()`) | — | ✓ |

Percentages hash the caller's value with murmur3 (x86, 32 bit) over its UTF-8 bytes, seeded with the hash of the
flag's name, into 10,000 buckets, exactly as Java does. The tests pin the hash and bucket values of the Java tests
and load Java's frozen files from `tests/fixtures`.

### Loading parity

A file that Java loads, Rust loads with the same answers; a file that Java refuses, Rust refuses. That includes what
Java's JSON library, Jackson, does on its own:

- A flag's `value` written as a text (`"true"`, `"True"`, `"TRUE"`, `"false"`, …, with spaces around it) or as an
  integer (`0` is false, any other is true) is read as Jackson reads it.
- A `type` written as a number or a boolean is read as the text Jackson makes of it: `5` is `"5"`, `1e2` is `"100.0"`.
- A `percent` whose exponent Java's `BigDecimal` cannot hold, such as `1e-2147483648`, is read as 0, as Java does.
- A root field `feature-flags` that is not an object holds no flags. A named context written as `null` is left out.
- An entry written as `null` loads in both and is listed by `names()`. Java's `isActive` then throws a
  `NullPointerException` for it; Rust answers the caller's default instead, since a lookup never fails.
- Text after the first JSON value of a file is not read.
- Jackson's limits apply: nesting up to 1000 levels, numbers up to 1000 digits, texts up to 20,000,000 and keys up to
  50,000 UTF-16 units.

Each coercion and each skipped `null` is logged as a warning through the [`log`](https://docs.rs/log) crate, target
`ageris`, so a file can be cleaned up. A rule that can never be reached is logged too, as in Java.

### Configs: what serde decides and what differs

Configs are read as Java reads them: the structure is checked as for flags, a `null` value loads only in a JSON entry
(Java refuses it for every other type), a key written twice inside a value keeps the last, `-0` is `0`, and the seed of a
percentage comes from the entry's name. Where Java and Rust differ:

- An entry with no registered type loads as a `serde_json::Value`. Java's typed `ConfigManager` refuses the whole file
  when it finds no class for a name; its `JsonConfigManager` reads it as Rust does.
- A number beyond the range of a double (`1e400`, which Java reads as `Infinity`) or an integer beyond 64 bits (which Java
  keeps exactly) is refused, naming the entry. `serde_json::Value` cannot hold either as Java does.
- Decimals in config values are parsed exactly, as Java parses them: `9007199254740993.0` is `9007199254740992.0` in both
  languages. For this the crate turns on serde_json's `float_roundtrip` feature. Through Cargo's feature unification it
  then applies to every crate in your build that uses serde_json. Parsing is slightly slower; Ageris parses only when a
  file loads, never on a lookup.
- The keys of a JSON object come back sorted, not in file order.
- The fields of a config type follow serde, not Jackson. Jackson reads `"5"` and `1.5` into an `int` (as 5 and 1), a
  missing or `null` `int` as 0, and a number into a `String`; serde refuses these, unless the type says otherwise, for
  example with `#[serde(default)]`.
- **Unknown fields.** Java refuses a field the class does not know (measured: `Unrecognized field "extra" … not marked
  as ignorable`). serde ignores it by default. To refuse a file as Java does, mark config types
  `#[serde(deny_unknown_fields)]`; we recommend it.
- A value nested about 1000 levels deep, as deep as Jackson allows, needs about 256 KB of stack on the thread that drops
  the last `Arc` of it (measured in a debug build).

### The one difference in reading JSON

Java reads an unpaired surrogate escape, such as `"\ud83d"`, as `?`. Rust strings cannot hold one, so Rust refuses the
file with `Error::Json` when such an escape stands in a text Rust reads: the name of an entry or a named context, a
key, a `type`, a value in `in`, a `percent` written as text, or a config value. Content Rust skips is not decoded, so an unpaired
surrogate there loads as in Java: in a `comment`, in the value of another top-level field, or in text after the first
JSON value.

## Requirements

Rust 1.85 or later. No `unsafe` code. Dependencies: `serde`, `serde_json`, `arc-swap`, `thiserror` and `log`.

The feature `http`, off by default, adds `ureq` and `rustls`, with AWS-LC for the cryptography and the trust store of the
operating system. Building it needs a C compiler, since AWS-LC is written in C. CMake is not needed, unless your build
turns on the FIPS variant of `aws-lc-rs`, which needs CMake and Go.

## License

Apache License 2.0. See `LICENSE` and `NOTICE`.
