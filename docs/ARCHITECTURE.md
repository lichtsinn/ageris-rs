# Architecture — ageris-rs

## Purpose

The crate `ageris` reads Ageris configuration files and answers lookups inside the application, with the same answers
as Ageris for Java for the same file and context. This version covers feature flags, configs, policies and the loader
that refreshes them.

## Modules and dependency direction

| Module | Responsibility |
|---|---|
| `limits` | Jackson's limits (depth, number, text and key length), checked on the raw text before parsing |
| `coerce` | Jackson's coercions of a flag value and a modifiers `type` |
| `numbers` | numbers in config values that serde_json cannot hold as Java does: refused, and `-0` read as 0 |
| `percent` | a rule's `percent`, from its JSON text to buckets, without a double |
| `murmur3` | the hash, seed and bucket of a caller's value |
| `parse` | hand-written serde visitors: the file's structure, checked as Java checks it, values kept raw; `read` runs a load on a big stack for deep files |
| `tree` | the parsed tree (`Node`, `Modifiers`, `Rule`), `build` from a parsed entry, the lookup walk, and the walk of `evaluate` |
| `evaluation` | `Evaluation`, `Reason`, `Step`, `MatchedBy`: the result of `evaluate` |
| `feature_flags` | builds a snapshot of flags from `parse`, and `FeatureFlagManager` |
| `configs` | the registry of config types, builds a snapshot of configs, and `ConfigManager` |
| `context` | `Context`, the caller's values |
| `status` | `Status`, `Update`, `ListenerHandle` (removes its listener when dropped), and `Watch`: the status of a manager and its listeners |
| `fetch` | the trait `Fetcher` and `FileFetcher` |
| `http` | `HttpFetcher` and its builder, behind the feature `http` |
| `loader` | `Ageris`, its builder, and `Loader`: the background thread that refreshes the managers |
| `testing` | `InMemory` |

`parse` uses `limits`, `coerce` and `percent`; `tree` uses `evaluation` and `murmur3`; `feature_flags` uses `parse`, `tree`, `coerce`, `murmur3` and `status`;
`configs` uses `parse`, `tree`, `numbers`, `murmur3` and `status`; `loader` uses `fetch`, `status` and both managers;
`testing` uses `feature_flags` and `configs`. Nothing depends on `testing` or `loader`.

## The crate `ageris-openfeature`

The folder `openfeature/` is a second crate of the workspace: a provider for the OpenFeature Rust SDK, ported from the
provider of Ageris for Java. It uses only the public API of `ageris`, and nothing in `ageris` depends on it.

| Module | Responsibility |
|---|---|
| `context` | the SDK's `EvaluationContext` as an `ageris::Context` (Java's `ContextMapping`) |
| `values` | the JSON of a config as the SDK's `StructValue` (Java's `JsonValues`) |
| `provider` | `AgerisProvider` and its builder: lookups, start, status (Java's `AgerisProvider`) |

`provider` uses `context` and `values`, which use neither each other nor `provider`.

- Lookups call `ageris` directly, since they do not block. `initialize` waits for the first attempt on a thread of its
  own and awaits a `tokio::sync::oneshot`: unlike `spawn_blocking`, this works on any runtime, and on none.
- The provider adds no listeners and sends no events, since the SDK has none. `status()` is read from the two managers on
  each call.
- A lookup copies the caller's attributes into an `ageris::Context`, which owns its texts. Java copies nothing; avoiding
  the copy needs a new lookup in `ageris`, so there is no allocation test.

## External systems

- The file system, through `FileFetcher`.
- HTTP servers, through `HttpFetcher`, with the trust store of the operating system.

## Decisions

- The visitors are written by hand rather than derived, so that a key written twice, an unknown key and the literal
  text of a `percent` stay visible, as Java checks them.
- `percent` is read from its JSON text (`serde_json` `raw_value`), so decimals are counted as written.
- Loading parity with Java was measured against Ageris for Java and Jackson 2.22.3, and each case is pinned by a test.
  The one difference, unpaired surrogates, is documented in the README.
- Files deeper than 128 levels are read on a scoped thread with a 16 MB stack, since reading recurses once per level
  and Jackson allows 1000.
- A manager holds its snapshot in an `ArcSwap`: a lookup loads it without a lock or an allocation, and a load swaps in a
  new snapshot whole. A failed load leaves the last good snapshot in place.
- A config value is read into a `serde_json::Value` first and then into its registered type, as Java reads a tree and
  then converts it: a key written twice inside a value keeps the last, as in Java.
- Config values are stored as `Arc<dyn Any + Send + Sync>` with their `TypeId`; a lookup compares the type id and
  downcasts the `Arc`, with no lock and no allocation. The registry is consulted only while loading.
- A config snapshot remembers the content and the registrations it was built from; loading the same again keeps the
  objects handed out.
- One thread refreshes every manager, with a due time for each: the interval counts from the end of its last refresh, as
  in Java. It waits on a `Condvar`, so shutting down does not wait for an interval.
- Managers own their status and listeners; the loader only fetches content and hands it over. Listeners are called with
  no lock held. Panics in fetchers, config types and listeners are caught, so the thread keeps going.
- Each entry of a snapshot is behind its own `Arc`, so changing one in code copies pointers and does not walk the trees of
  the others.
- `HttpFetcher` follows redirects itself, to refuse those from HTTPS to HTTP and to keep the headers of the application
  from other servers. Its `request_timeout` covers the whole fetch, since one thread refreshes every manager.
- TLS uses rustls with the aws-lc provider: rustls deprecated its ring provider. `webpki-root-certs` is in `Cargo.lock` for
  WebAssembly only, hence the exception in `deny.toml`.
- `evaluate` walks the tree a second time and records each step, so the lookups keep their own walk and cost, as in Java.
  Both walks run on the same `snapshot.load()` as their manager's answer.
