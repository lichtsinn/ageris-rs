# Changelog

All notable changes to this crate are listed here. The crate follows semantic versioning.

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
