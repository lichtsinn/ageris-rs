// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! The caller's context: a value for each context type, such as environment, cluster or user.

/// The context of one lookup: for each context type, such as `environment` or `user`, the caller's value.
///
/// Two contexts with the same values are equal, whatever order the values were set in.
///
/// ```
/// let context = ageris::Context::new().with("environment", "qa").with("user", "joe");
/// assert_eq!(context.get("user"), Some("joe"));
/// ```
///
/// A context can be set in place, and collected from pairs:
///
/// ```
/// use ageris::Context;
///
/// let mut context: Context = [("environment", "qa"), ("user", "joe")].into_iter().collect();
/// context.insert("user", "anna");
/// assert_eq!(context.iter().collect::<Vec<_>>(), [("environment", "qa"), ("user", "anna")]);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Context {
    /// Few pairs in practice, so a list searched in order is faster than a map. Kept sorted by context type, so that
    /// the derived equality and hash do not depend on the order the values were set in.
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
        self.insert(kind, value);
        self
    }

    /// Sets `value` for the context type `kind` in place, and returns the value it replaced, if there was one.
    pub fn insert(&mut self, kind: impl Into<String>, value: impl Into<String>) -> Option<String> {
        let kind = kind.into();
        let value = value.into();
        match self
            .pairs
            .binary_search_by(|(existing, _)| existing.as_str().cmp(&kind))
        {
            Ok(at) => Some(std::mem::replace(&mut self.pairs[at].1, value)),
            Err(at) => {
                self.pairs.insert(at, (kind, value));
                None
            }
        }
    }

    /// The caller's value for the context type `kind`, if there is one.
    pub fn get(&self, kind: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(existing, _)| existing == kind)
            .map(|(_, value)| value.as_str())
    }

    /// The context types and the caller's values, sorted by context type.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.pairs
            .iter()
            .map(|(kind, value)| (kind.as_str(), value.as_str()))
    }
}

/// Collects pairs of a context type and a value; for a type that appears twice, the last value counts.
impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Context {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(pairs: I) -> Self {
        let mut context = Self::new();
        context.extend(pairs);
        context
    }
}

/// Adds pairs of a context type and a value; a value set before for the same type is replaced.
impl<K: Into<String>, V: Into<String>> Extend<(K, V)> for Context {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, pairs: I) {
        for (kind, value) in pairs {
            self.insert(kind, value);
        }
    }
}
