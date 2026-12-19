// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! The caller's context: a value for each context type, such as environment, cluster or user.

/// The context of one lookup: for each context type, such as `environment` or `user`, the caller's value.
///
/// ```
/// let context = ageris::Context::new().with("environment", "qa").with("user", "joe");
/// assert_eq!(context.get("user"), Some("joe"));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Few pairs in practice, so a list searched in order is faster than a map and keeps the order they were set in.
    pairs: Vec<(String, String)>,
}

impl Context {
    /// An empty context.
    pub fn new() -> Self {
        Self::default()
    }

    /// This context with `value` for the context type `kind`; a value set before for the same type is replaced.
    #[must_use]
    pub fn with(mut self, kind: impl Into<String>, value: impl Into<String>) -> Self {
        let kind = kind.into();
        let value = value.into();
        match self
            .pairs
            .iter_mut()
            .find(|(existing, _)| *existing == kind)
        {
            Some(pair) => pair.1 = value,
            None => self.pairs.push((kind, value)),
        }
        self
    }

    /// The caller's value for the context type `kind`, if there is one.
    pub fn get(&self, kind: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(existing, _)| existing == kind)
            .map(|(_, value)| value.as_str())
    }
}
