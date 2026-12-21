// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The result of `evaluate`: a value, and why it is that value.

use std::fmt;

/// The result of evaluating a feature flag or a config for a context: the value, and why it is that value.
///
/// The value is always the one the plain lookup returns for the same arguments
/// ([`is_active`](crate::FeatureFlagManager::is_active), [`get`](crate::ConfigManager::get)).
///
/// ```
/// use ageris::testing::InMemory;
/// use ageris::{Context, Reason};
///
/// let memory = InMemory::new();
/// memory.load_feature_flags(r#"{ "feature-flags": { "enable-checkout": { "value": false,
///     "modifiers": { "type": "environment", "contexts": { "qa": { "value": true } } } } } }"#)?;
/// let evaluation = memory.feature_flags().evaluate("enable-checkout", &Context::new().with("environment", "qa"));
/// assert!(*evaluation.value());
/// assert_eq!(evaluation.reason(), Reason::Match);
/// assert_eq!(evaluation.to_string(), "true (MATCH {environment=qa})");
/// # Ok::<(), ageris::Error>(())
/// ```
///
/// # For an OpenFeature provider
///
/// | Ageris | OpenFeature |
/// |---|---|
/// | [`Reason::NotFound`] | error code `FLAG_NOT_FOUND`; the SDK returns the caller's default |
/// | [`Reason::Static`] | reason `STATIC` |
/// | [`Reason::Default`] | reason `DEFAULT` |
/// | [`Reason::Match`], last step a rule with a bucket | reason `SPLIT` |
/// | [`Reason::Match`], otherwise | reason `TARGETING_MATCH` |
/// | [`steps`](Self::steps) | variant: the path of `kind=value` (named context) or `kind#index` (rule) steps, which names the node uniquely; flag metadata: the bucket |
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Evaluation<T> {
    value: T,
    reason: Reason,
    steps: Vec<Step>,
}

impl<T> Evaluation<T> {
    pub(crate) fn new(value: T, reason: Reason, steps: Vec<Step>) -> Self {
        Self {
            value,
            reason,
            steps,
        }
    }

    /// This evaluation with `f` applied to its value, and the same reason and steps.
    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> Evaluation<U> {
        Evaluation {
            value: f(self.value),
            reason: self.reason,
            steps: self.steps,
        }
    }

    /// The value.
    pub fn value(&self) -> &T {
        &self.value
    }

    /// The value, taken out of the evaluation.
    pub fn into_value(self) -> T {
        self.value
    }

    /// Why the value is the value.
    pub fn reason(&self) -> Reason {
        self.reason
    }

    /// Each step of the tree that matched, outermost first; empty unless the reason is [`Reason::Match`]. A context type
    /// that the tree nests inside itself has a step for each level.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The context type and the caller's value of each step, outermost first, each type once: what Ageris for Java's
    /// `getMatches()` returns.
    pub fn matches(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.steps
            .iter()
            .enumerate()
            .filter(|(index, step)| {
                !self.steps[..*index]
                    .iter()
                    .any(|earlier| earlier.kind == step.kind)
            })
            .map(|(_, step)| (step.kind.as_str(), step.value.as_str()))
    }
}

/// As Ageris for Java writes an evaluation: `true (MATCH {environment=qa, cluster=eu1})`, `false (DEFAULT)`.
impl<T: fmt::Display> fmt::Display for Evaluation<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({}", self.value, self.reason)?;
        let mut matches = self.matches().peekable();
        if matches.peek().is_some() {
            formatter.write_str(" {")?;
            for (index, (kind, value)) in matches.enumerate() {
                if index > 0 {
                    formatter.write_str(", ")?;
                }
                write!(formatter, "{kind}={value}")?;
            }
            formatter.write_str("}")?;
        }
        formatter.write_str(")")
    }
}

/// Why an evaluation returned its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Reason {
    /// Nothing is defined under the name, or the file writes it as `null`. The value is the fallback: `false` or the
    /// caller's default for a flag, an empty object for a JSON config.
    NotFound,
    /// The entry has no modifiers, so it has the same value for every context.
    Static,
    /// The entry has modifiers, and none matched the context. The value is its base value.
    Default,
    /// At least one modifier matched. The value is the one at the deepest match.
    Match,
}

/// As Ageris for Java names the reasons: `NOT_FOUND`, `STATIC`, `DEFAULT`, `MATCH`.
impl fmt::Display for Reason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotFound => "NOT_FOUND",
            Self::Static => "STATIC",
            Self::Default => "DEFAULT",
            Self::Match => "MATCH",
        })
    }
}

/// One level of the tree that matched: the context type of its modifiers, the caller's value for it, and what matched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Step {
    kind: String,
    value: String,
    matched_by: MatchedBy,
}

impl Step {
    pub(crate) fn new(kind: String, value: String, matched_by: MatchedBy) -> Self {
        Self {
            kind,
            value,
            matched_by,
        }
    }

    /// The context type of the modifiers, such as `environment` or `user`.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The caller's value for that context type.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Whether a named context or a rule matched the caller's value.
    pub fn matched_by(&self) -> MatchedBy {
        self.matched_by
    }
}

/// What matched the caller's value in one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MatchedBy {
    /// The context named by the caller's value, in `contexts`.
    Context,
    /// A rule of `rules`, tried because no context is named by the caller's value.
    Rule {
        /// The position of the rule in its `rules` list, counted from 0.
        index: usize,
        /// The caller's bucket, from 0 to 9999, if the rule has a `percent`: the rule matches when the bucket is below
        /// its percent times 100.
        bucket: Option<u32>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(kind: &str, value: &str) -> Step {
        Step::new(kind.to_owned(), value.to_owned(), MatchedBy::Context)
    }

    #[test]
    fn display_follows_java() {
        let nested = Evaluation::new(
            true,
            Reason::Match,
            vec![step("environment", "qa"), step("cluster", "eu1")],
        );
        assert_eq!(
            nested.to_string(),
            "true (MATCH {environment=qa, cluster=eu1})"
        );
        assert_eq!(
            Evaluation::new(false, Reason::Default, vec![]).to_string(),
            "false (DEFAULT)"
        );
        assert_eq!(
            Evaluation::new(true, Reason::Static, vec![]).to_string(),
            "true (STATIC)"
        );
        assert_eq!(
            Evaluation::new(serde_json::json!({}), Reason::NotFound, vec![]).to_string(),
            "{} (NOT_FOUND)"
        );
    }

    #[test]
    fn matches_list_each_type_once_outermost_first() {
        let evaluation = Evaluation::new(
            true,
            Reason::Match,
            vec![
                step("environment", "qa"),
                step("environment", "qa"),
                step("user", "joe"),
            ],
        );
        assert_eq!(
            evaluation.matches().collect::<Vec<_>>(),
            [("environment", "qa"), ("user", "joe")]
        );
        assert_eq!(evaluation.steps().len(), 3);
        assert_eq!(
            evaluation.to_string(),
            "true (MATCH {environment=qa, user=joe})"
        );
    }

    #[test]
    fn map_keeps_reason_and_steps() {
        let evaluation =
            Evaluation::new(&5, Reason::Match, vec![step("user", "joe")]).map(|value| *value + 1);
        assert_eq!(
            (*evaluation.value(), evaluation.reason()),
            (6, Reason::Match)
        );
        assert_eq!(evaluation.steps(), [step("user", "joe")]);
        assert_eq!(evaluation.into_value(), 6);
    }

    #[test]
    fn steps_tell_a_rule_from_a_context() {
        let rule = Step::new(
            "user".to_owned(),
            "user-9".to_owned(),
            MatchedBy::Rule {
                index: 1,
                bucket: Some(293),
            },
        );
        assert_eq!((rule.kind(), rule.value()), ("user", "user-9"));
        assert_eq!(
            rule.matched_by(),
            MatchedBy::Rule {
                index: 1,
                bucket: Some(293)
            }
        );
        assert_eq!(step("user", "joe").matched_by(), MatchedBy::Context);
    }

    #[test]
    fn equal_evaluations_hash_alike() {
        let evaluation = Evaluation::new(true, Reason::Match, vec![step("user", "joe")]);
        let same = evaluation.clone();
        assert_eq!(std::collections::HashSet::from([evaluation, same]).len(), 1);
    }

    #[test]
    fn is_send_sync_and_static() {
        fn owned<T: Send + Sync + 'static>() {}
        owned::<Evaluation<std::sync::Arc<serde_json::Value>>>();
    }
}
