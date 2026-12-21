# Changelog

All notable changes to this crate are listed here. The crate follows semantic versioning.

## 0.1.2 (2026-12-21)

Breaking changes:

- `on_update` and `on_status_change` of `FeatureFlagManager` and `ConfigManager` return a `ListenerHandle` (`#[must_use]`),
  which removes the listener when it is dropped, so that a component can remove its listeners when it shuts down. To keep
  a listener for good, as before, call `keep()`: `flags.on_update(listener).keep();`.

Other changes:

- Dropping a feature flag or a config nested deeply no longer recurses once per level. On Rust 1.85, a debug build
  overflowed a 256 KiB stack when it dropped a flag nested as deep as Jackson allows; the tests now pass on the MSRV.
- `Status` displays the cause of its error: `stale: cannot load ff.json: gone`. The text of `Error` itself is unchanged.
- The documentation shows the untyped lookup of a JSON config, `evaluate::<serde_json::Value>`, with its reasons, as an
  OpenFeature provider needs it, and tests pin it for texts, whole numbers, floats, objects and a missing name.
- First release on crates.io: `publish = false` is gone, the description names configuration and policies, and the
  package holds only the sources, `README.md`, `CHANGELOG.md`, `LICENSE` and `NOTICE`. CI checks it with
  `cargo publish --dry-run`. The README installs from crates.io.

## 0.1.1 (2026-12-20)

Breaking changes:

- `ConfigManager::register` borrows the manager and returns `Result<&Self, Error>`, so that helpers can take a
  `&ConfigManager` and an error no longer consumes it. Calls still chain, but `let configs =
  memory.configs().register::<T>("k")?;` no longer compiles. Write two statements:
  `let configs = memory.configs(); configs.register::<T>("k")?;`.
- `Context`: two contexts with the same values are equal, and hash alike, whatever order the values were set in.
- Dropping the `Loader` signals its thread and no longer waits for it. A refresh in progress is finished, so it may
  still update the managers and call their listeners after the drop returns. `Loader::shutdown` waits, as before.
- The text of `Error::Load` no longer contains the cause; `source()` returns it, as a `Box<Error>`. The loader's log
  line still has both.
- The texts of `Error` start in lowercase and end without a period, as the Rust API guidelines ask. Parity with Java
  covers answers, not message wording.

Other changes:

- `Fetcher` is implemented for `Box<F>` and `Arc<F>`, so a `Box<dyn Fetcher>` can be given to the builder.
- `#[must_use]` on `Ageris` and `AgerisBuilder`; `Default` for `AgerisBuilder`.
- `Context`: `insert`, `iter`, `FromIterator` and `Extend`; `Hash`.
- The common traits: `Display` for `Status`, `Hash` for `Update` and `Evaluation`, `PartialEq`, `Eq` and `Hash` for
  `FileFetcher`, and `Clone` for `testing::InMemory`.
- Documentation: `# Errors` sections on every fallible function, examples for `FeatureFlagManager` and `Fetcher`, what
  `.unwrap_or_default()` also swallows, and absolute links in the README so that rustdoc and crates.io show them.
  docs.rs builds with all features.
- `Cargo.toml` still has `publish = false`; publishing to crates.io is a separate step.

## 0.1.0 (2026-12-19)

- Feature flags from the Ageris file format, with rules (`in`, `percent`), answered by
  `FeatureFlagManager::is_active` from an immutable snapshot.
- `testing::InMemory` builds flags for tests from a JSON string or from values.
- Loading parity with Ageris for Java: Jackson's coercions and limits, with a warning for each coercion. The one
  difference: texts with unpaired surrogate escapes are refused.
- Configs: `ConfigManager` reads each entry into the type registered for its name (`register::<T>`), once per load and
  at every level, and answers `get::<T>` with an `Arc<T>`; unregistered entries are `serde_json::Value`. Loading the
  same content again keeps the objects; a failed load keeps the last good configs.
- Policies: configs with methods that take live objects as parameters, with no bindings.
- `Error::NotFound`, `Error::WrongType` and `Error::AlreadyRegistered`; `InMemory` loads, sets and removes configs.
- Config numbers serde_json cannot hold as Java does (`1e400`, integers beyond 64 bits) are refused.
- Decimals in config values are parsed exactly, as Java parses them, through serde_json's `float_roundtrip` feature. Cargo's
  feature unification turns it on for the whole build; parsing is slightly slower, and only at load time.
- The loader: `Ageris::builder()` takes a `Fetcher` and a refresh interval, and `start` refreshes every manager from one
  background thread. A failed refresh keeps the last good content, and unchanged content is not loaded again.
  `await_first_load` and `await_first_attempt` wait for it; `shutdown`, or dropping the loader, ends it.
- `FileFetcher` reads files below a directory, as a mounted Kubernetes ConfigMap.
- `status()`, `on_update` and `on_status_change` on both managers.
- `examples/quickstart.rs`.
- The feature `http`: `HttpFetcher` reads files over HTTP and HTTPS, with headers, timeouts, a size limit and `ETag`.
- `FeatureFlagManager::evaluate`, `evaluate_or` and `ConfigManager::evaluate` return the value with the reason and the
  steps that matched, including the rule and its bucket (`Evaluation`, `Reason`, `Step`, `MatchedBy`).
