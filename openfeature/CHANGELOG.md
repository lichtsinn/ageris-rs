# Changelog

All notable changes to this crate are listed here. The crate follows semantic versioning.

## 0.1.0 (2026-12-22)

- `AgerisProvider`, an OpenFeature provider for the Rust SDK `open-feature` 0.3, ported from the provider of Ageris for
  Java. Boolean lookups come from the feature flags, and text, number and object lookups from the JSON configs, with
  Java's reasons and error codes.
- The context: texts, booleans and finite numbers, and the targeting key under the context type `user` or the one set.
- With a loader, the provider starts it, waits for the first attempt, and ends it when it is dropped. `status()` says
  whether the files loaded, or are stale.
- The differences from Java are listed in the README.
