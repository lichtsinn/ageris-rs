// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Feature flags: the parsed flags of one load, and the manager that answers lookups from them.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde_json::value::RawValue;

use crate::coerce::{self, Coerced, ValueProblem};
use crate::parse;
use crate::status::{ListenerHandle, Loaded, Status, Update, Watch};
use crate::tree::{self, Node, Position};
use crate::{Context, Error, Evaluation, Reason, murmur3};

/// Name of the root field that holds the feature flags of a file.
const ROOT: &str = "feature-flags";

/// How warnings name a flag.
const LABEL: &str = "Feature flag";

/// One flag: its tree, and the seed its name gives the percentages of its rules.
#[derive(Debug)]
pub(crate) struct Flag {
    seed: u32,
    root: Node<bool>,
}

impl Flag {
    /// A flag with no modifiers.
    pub(crate) fn fixed(name: &str, active: bool) -> Self {
        Self {
            seed: murmur3::seed(name),
            root: Node {
                value: active,
                modifiers: None,
            },
        }
    }
}

/// The flags of one load. Never changed once built: a new load builds a new snapshot. Each flag is behind its own
/// `Arc`, so that a changed copy of the snapshot shares the trees instead of walking them.
#[derive(Debug, Clone, Default)]
pub(crate) struct FlagSnapshot {
    /// `None` for a flag the file lists without a definition.
    pub(crate) flags: HashMap<String, Option<Arc<Flag>>>,
    /// The content this snapshot was loaded from; `None` once changed in code.
    source: Option<String>,
}

impl FlagSnapshot {
    /// The flags of `json`, the content of a feature flag file.
    pub(crate) fn parse(json: &str) -> Result<Self, Error> {
        parse::read(json, || Self::parse_checked(json))
    }

    fn parse_checked(json: &str) -> Result<Self, Error> {
        let mut flags = HashMap::new();
        for (name, node) in parse::entries(json, ROOT)? {
            let flag = match node {
                Some(node) => Some(Arc::new(Flag {
                    seed: murmur3::seed(&name),
                    root: tree::build(LABEL, &name, node, Position::Entry, &mut |raw, position| {
                        flag_value(&name, raw, position)
                    })
                    .map_err(|problem| Error::Format(format!("cannot read {name}: {problem}")))?,
                })),
                None => {
                    log::warn!(target: "ageris", "Feature flag {name} is null; it answers the caller's default");
                    None
                }
            };
            flags.insert(name, flag);
        }
        Ok(Self {
            flags,
            source: Some(json.to_owned()),
        })
    }

    /// The names of the flags, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.flags.keys().cloned().collect();
        names.sort();
        names
    }
}

/// The value of a node of the flag `name` as written, coerced as Jackson does.
fn flag_value(name: &str, raw: &RawValue, position: Position) -> Result<bool, String> {
    match coerce::flag_value(raw) {
        Ok(Coerced { value, coerced }) => {
            if coerced {
                log::warn!(target: "ageris", "Feature flag {name}: value {} read as {value}, as Java does", raw.get());
            }
            Ok(value)
        }
        Err(ValueProblem::Missing) => Err(match position {
            Position::Entry => "an entry needs a \"value\"".to_owned(),
            Position::Rule => "a rule needs a \"value\"".to_owned(),
        }),
        Err(ValueProblem::Refused(message)) => Err(message),
    }
}

/// Answers whether feature flags are active for a context, from the flags loaded last.
///
/// Clones share the same flags: a new load is seen by every clone. A lookup never blocks, allocates or fails.
///
/// A manager made with `default()` is detached and empty: no loader refreshes it, so its status stays
/// `NotLoaded { error: None }` and every flag is unknown.
///
/// ```
/// use ageris::Context;
/// use ageris::testing::InMemory;
///
/// let memory = InMemory::new();
/// memory.load_feature_flags(r#"{ "feature-flags": { "enable-checkout": { "value": false,
///     "modifiers": { "type": "environment", "contexts": { "qa": { "value": true } } } } } }"#)?;
/// let flags = memory.feature_flags();
///
/// assert!(flags.is_active("enable-checkout", &Context::new().with("environment", "qa")));
/// assert!(!flags.is_active("enable-checkout", &Context::new()));
/// // An unknown flag is off, unless the caller says otherwise.
/// assert!(!flags.is_active("not-defined", &Context::new()));
/// assert!(flags.is_active_or("not-defined", &Context::new(), true));
/// # Ok::<(), ageris::Error>(())
/// ```
#[derive(Clone, Default)]
pub struct FeatureFlagManager {
    shared: Arc<Shared>,
}

/// What every clone of a manager shares.
#[derive(Default)]
struct Shared {
    snapshot: ArcSwap<FlagSnapshot>,
    watch: Watch,
}

impl fmt::Debug for FeatureFlagManager {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FeatureFlagManager")
            .field("flags", &self.shared.snapshot.load().flags.len())
            .finish()
    }
}

impl FeatureFlagManager {
    /// Whether the flag `name` is active for `context`; an unknown flag is not.
    pub fn is_active(&self, name: &str, context: &Context) -> bool {
        self.is_active_or(name, context, false)
    }

    /// Whether the flag `name` is active for `context`, or `default` if there is no such flag.
    pub fn is_active_or(&self, name: &str, context: &Context, default: bool) -> bool {
        match self.shared.snapshot.load().flags.get(name) {
            Some(Some(flag)) => *flag.root.value_for(context, flag.seed),
            _ => default,
        }
    }

    /// Whether the flag `name` is active for `context`, and why: the value is always the one
    /// [`is_active`](Self::is_active) returns. An unknown flag, or one the file writes as `null`, is off with
    /// [`Reason::NotFound`].
    ///
    /// Unlike `is_active`, it allocates: the steps that matched hold their context types and values.
    pub fn evaluate(&self, name: &str, context: &Context) -> Evaluation<bool> {
        self.evaluate_or(name, context, false)
    }

    /// Whether the flag `name` is active for `context`, or `default` if there is no such flag, and why: the value is
    /// always the one [`is_active_or`](Self::is_active_or) returns.
    pub fn evaluate_or(&self, name: &str, context: &Context, default: bool) -> Evaluation<bool> {
        match self.shared.snapshot.load().flags.get(name) {
            Some(Some(flag)) => flag.root.evaluate(context, flag.seed).map(|active| *active),
            _ => Evaluation::new(default, Reason::NotFound, Vec::new()),
        }
    }

    /// The names of the loaded flags, sorted.
    pub fn names(&self) -> Vec<String> {
        self.shared.snapshot.load().names()
    }

    /// Whether this manager has loaded, and why its last refresh failed if it did.
    pub fn status(&self) -> Status {
        self.shared.watch.status()
    }

    /// Calls `listener` after new content was loaded, with the new flags already in place. It is not called for
    /// unchanged content or for a refresh that failed.
    ///
    /// Listeners run on the loader's thread, and every refresh waits for them: keep them quick. A panic in one is
    /// logged; the update stays applied and the other listeners are still called.
    ///
    /// The listener is removed when the returned [`ListenerHandle`] is dropped; to keep it for good, call
    /// [`keep`](ListenerHandle::keep): `flags.on_update(listener).keep();`.
    pub fn on_update(&self, listener: impl Fn(&Update) + Send + Sync + 'static) -> ListenerHandle {
        self.shared.watch.on_update(listener)
    }

    /// Calls `listener` when the status changes: on the first load, when the first attempt fails, when a refresh fails
    /// and leaves the manager stale, and when it recovers. It is not called again while the manager stays stale or
    /// keeps failing its first load. On an update that also changes the status, it is called before the listeners of
    /// [`on_update`](Self::on_update), under the same rules as those.
    ///
    /// The listener is removed when the returned [`ListenerHandle`] is dropped; to keep it for good, call
    /// [`keep`](ListenerHandle::keep).
    pub fn on_status_change(
        &self,
        listener: impl Fn(&Status) + Send + Sync + 'static,
    ) -> ListenerHandle {
        self.shared.watch.on_status_change(listener)
    }

    pub(crate) fn watch(&self) -> &Watch {
        &self.shared.watch
    }

    /// Replaces the flags with those of `json`, the content of a feature flag file, unless it is the content loaded
    /// last. On an error they stay as they were. The caller tells the status and the listeners.
    pub(crate) fn load(&self, json: &str) -> Result<Loaded, Error> {
        if self.shared.snapshot.load().source.as_deref() == Some(json) {
            return Ok(Loaded::Unchanged);
        }
        let snapshot = FlagSnapshot::parse(json)?;
        let names = snapshot.names();
        self.shared.snapshot.store(Arc::new(snapshot));
        Ok(Loaded::Changed(names))
    }

    /// Stores a changed copy of the flags; the snapshot handed out before is not changed.
    pub(crate) fn change(&self, change: impl Fn(&mut FlagSnapshot)) {
        self.shared.snapshot.rcu(|current| {
            let mut next = FlagSnapshot::clone(current);
            change(&mut next);
            next.source = None;
            next
        });
    }
}
