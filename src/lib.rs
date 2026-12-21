// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs, clippy::missing_errors_doc)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod coerce;
mod configs;
mod context;
mod error;
mod evaluation;
mod feature_flags;
mod fetch;
#[cfg(feature = "http")]
mod http;
mod limits;
mod loader;
mod murmur3;
mod numbers;
mod parse;
mod percent;
mod status;
mod tree;

pub mod testing;

pub use configs::ConfigManager;
pub use context::Context;
pub use error::Error;
pub use evaluation::{Evaluation, MatchedBy, Reason, Step};
pub use feature_flags::FeatureFlagManager;
pub use fetch::{Fetcher, FileFetcher};
#[cfg(feature = "http")]
pub use http::{HttpFetcher, HttpFetcherBuilder};
pub use loader::{Ageris, AgerisBuilder, Loader};
pub use status::{ListenerHandle, Status, Update};
