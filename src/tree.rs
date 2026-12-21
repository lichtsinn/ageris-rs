// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! The parsed tree of one entry: a value, and modifiers that override it for some callers.

use std::collections::{HashMap, HashSet};

use serde_json::value::RawValue;

use crate::Context;
use crate::evaluation::{Evaluation, MatchedBy, Reason, Step};
use crate::murmur3;
use crate::parse::{RawModifiers, RawNode};

/// A value with optional modifiers: an entry, a named context or the node of a rule.
#[derive(Debug)]
pub(crate) struct Node<T> {
    pub(crate) value: T,
    pub(crate) modifiers: Option<Box<Modifiers<T>>>,
}

/// Overrides of a node's value for callers with a value for the context type `kind`.
#[derive(Debug)]
pub(crate) struct Modifiers<T> {
    pub(crate) kind: String,
    pub(crate) contexts: HashMap<String, Node<T>>,
    /// Tried in order, for caller values that have no named context.
    pub(crate) rules: Vec<Rule<T>>,
}

/// A list of values, a percentage or both, and the node that applies when the caller's value matches.
#[derive(Debug)]
pub(crate) struct Rule<T> {
    /// Empty when the rule has no list.
    pub(crate) one_of: HashSet<String>,
    /// Buckets below this number match; `None` when the rule has no percentage.
    pub(crate) threshold: Option<u32>,
    pub(crate) node: Node<T>,
}

/// A loop, not recursion: a tree as deep as Jackson allows drops on a small stack. The drop glue of the fields would
/// recurse once per level, which overflows 256 KiB in a debug build on Rust 1.85.
impl<T> Drop for Node<T> {
    fn drop(&mut self) {
        let mut pending: Vec<Box<Modifiers<T>>> = self.modifiers.take().into_iter().collect();
        while let Some(mut modifiers) = pending.pop() {
            for (_, mut node) in modifiers.contexts.drain() {
                pending.extend(node.modifiers.take());
            }
            for mut rule in modifiers.rules.drain(..) {
                pending.extend(rule.node.modifiers.take());
            }
        }
    }
}

impl<T> Node<T> {
    /// The value for `context`: the value of the deepest node the caller's values lead to. `seed` is the seed of the
    /// entry this node belongs to. A loop, not recursion, and no allocation.
    pub(crate) fn value_for(&self, context: &Context, seed: u32) -> &T {
        let mut node = self;
        while let Some(modifiers) = &node.modifiers {
            let Some(next) = context
                .get(&modifiers.kind)
                .and_then(|value| modifiers.nested(value, seed))
            else {
                break;
            };
            node = next;
        }
        &node.value
    }

    /// The value for `context`, as [`value_for`](Self::value_for) finds it, with each step that led to it. A second
    /// walk, so that `value_for` stays as it is; a loop, not recursion.
    pub(crate) fn evaluate(&self, context: &Context, seed: u32) -> Evaluation<&T> {
        if self.modifiers.is_none() {
            return Evaluation::new(&self.value, Reason::Static, Vec::new());
        }
        let mut node = self;
        let mut steps = Vec::new();
        while let Some(modifiers) = &node.modifiers {
            let Some(value) = context.get(&modifiers.kind) else {
                break;
            };
            let Some((next, matched_by)) = modifiers.nested_step(value, seed) else {
                break;
            };
            steps.push(Step::new(
                modifiers.kind.clone(),
                value.to_owned(),
                matched_by,
            ));
            node = next;
        }
        let reason = if steps.is_empty() {
            Reason::Default
        } else {
            Reason::Match
        };
        Evaluation::new(&node.value, reason, steps)
    }
}

impl<T> Modifiers<T> {
    /// What [`nested`](Self::nested) finds for `value`, with what matched it.
    fn nested_step(&self, value: &str, seed: u32) -> Option<(&Node<T>, MatchedBy)> {
        if let Some(node) = self.contexts.get(value) {
            return Some((node, MatchedBy::Context));
        }
        self.rules
            .iter()
            .enumerate()
            .find(|(_, rule)| rule.matches(value, seed))
            .map(|(index, rule)| {
                let bucket = rule.threshold.map(|_| murmur3::bucket(value, seed));
                (&rule.node, MatchedBy::Rule { index, bucket })
            })
    }

    /// The node of the named context for `value`, else of the first rule that matches it.
    fn nested(&self, value: &str, seed: u32) -> Option<&Node<T>> {
        self.contexts.get(value).or_else(|| {
            self.rules
                .iter()
                .find(|rule| rule.matches(value, seed))
                .map(|rule| &rule.node)
        })
    }
}

impl<T> Rule<T> {
    /// True if `value` is listed, where there is a list, and inside the percentage, where there is one.
    pub(crate) fn matches(&self, value: &str, seed: u32) -> bool {
        (self.one_of.is_empty() || self.one_of.contains(value))
            && self
                .threshold
                .is_none_or(|threshold| murmur3::bucket(value, seed) < threshold)
    }

    /// True if this rule matches every value, which makes the rules after it unreachable.
    pub(crate) fn matches_everyone(&self) -> bool {
        self.one_of.is_empty() && self.threshold == Some(murmur3::BUCKETS)
    }
}

/// Where a value stands, for the wording of a missing value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    /// The value of an entry or of a named context.
    Entry,
    /// The value of a rule.
    Rule,
}

/// Turns a node of the entry `name` as written into a tree, `value` reading each value. Warnings name the entry as
/// `"{label} {name}"`.
pub(crate) fn build<T>(
    label: &str,
    name: &str,
    raw: RawNode,
    position: Position,
    value: &mut impl FnMut(&RawValue, Position) -> Result<T, String>,
) -> Result<Node<T>, String> {
    let node_value = value(&raw.value, position)?;
    let modifiers = match raw.modifiers {
        Some(modifiers) => {
            let RawModifiers {
                kind,
                kind_coerced_from,
                contexts: named,
                rules: raw_rules,
            } = *modifiers;
            if let Some(written) = kind_coerced_from {
                log::warn!(target: "ageris", "{label} {name}: type {written} read as \"{kind}\", as Java does");
            }
            let mut contexts = HashMap::new();
            for (context, node) in named.unwrap_or_default() {
                match node {
                    Some(node) => {
                        contexts.insert(context, build(label, name, node, Position::Entry, value)?);
                    }
                    None => {
                        log::warn!(target: "ageris", "{label} {name}: context \"{context}\" of {kind} is null and left out");
                    }
                }
            }
            let mut rules = Vec::with_capacity(raw_rules.len());
            for rule in raw_rules {
                if rules.iter().any(Rule::matches_everyone) {
                    log::warn!(
                        target: "ageris",
                        "{label} {name}: rule {} for {kind} can never be reached: an earlier rule matches every value",
                        rules.len() + 1
                    );
                }
                if let Some(written) = &rule.percent_coerced_from {
                    log::warn!(target: "ageris", "{label} {name}: percent {written} read as 0, as Java does");
                }
                rules.push(Rule {
                    one_of: rule.one_of,
                    threshold: rule.threshold,
                    node: build(label, name, rule.node, Position::Rule, value)?,
                });
            }
            Some(Box::new(Modifiers {
                kind,
                contexts,
                rules,
            }))
        }
        None => None,
    };
    Ok(Node {
        value: node_value,
        modifiers,
    })
}
