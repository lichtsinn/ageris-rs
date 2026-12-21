// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The one error type of the crate.

/// Why content could not be loaded, or a config could not be answered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The content is not valid JSON.
    #[error("not valid JSON: {0}")]
    Json(String),
    /// The content is JSON, but not a valid Ageris file.
    #[error("{0}")]
    Format(String),
    /// The content of a file could not be fetched.
    #[error("{0}")]
    Fetch(String),
    /// A refresh failed; the manager keeps what it loaded before.
    ///
    /// The text names only the file. The cause is the [`source`](std::error::Error::source), which gives it as a
    /// `Box<Error>`; matching on this variant and reading `cause` is simpler. The loader's log line has both.
    #[error("cannot load {file}")]
    Load {
        /// The name of the file.
        file: String,
        /// Why it could not be fetched or read.
        #[source]
        cause: Box<Error>,
    },
    /// A builder refused its settings.
    #[error("{0}")]
    Settings(String),
    /// The loader's thread could not be started.
    #[error("{0}")]
    Thread(String),
    /// A wait for the loader ended before every manager was ready.
    #[error("{0}")]
    Timeout(String),
    /// No config of this name was loaded, or the file wrote it as `null`.
    #[error("no config named {0}")]
    NotFound(String),
    /// The config holds a value of another type than the one asked for.
    #[error("config {key} holds {held}, not {requested}")]
    WrongType {
        /// The name of the config.
        key: String,
        /// The type asked for.
        requested: &'static str,
        /// The type the config holds.
        held: &'static str,
    },
    /// The name is already registered with another type.
    #[error("config {key} is registered as {registered}, not {requested}")]
    AlreadyRegistered {
        /// The name of the config.
        key: String,
        /// The type registered before.
        registered: &'static str,
        /// The type asked for now.
        requested: &'static str,
    },
}
