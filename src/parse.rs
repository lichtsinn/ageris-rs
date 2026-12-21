// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Reads the structure of an Ageris file: the root field, its entries, and in each entry the values, modifiers, named
//! contexts and rules, checked as Ageris for Java checks them when it loads a file.
//!
//! The visitors are written by hand, not derived, so that a key written twice, an unknown key and the literal text of a
//! `percent` stay visible. Values are kept as raw JSON; [`crate::feature_flags`] decides what they mean.

use std::collections::HashSet;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::error::Category;
use serde_json::value::RawValue;

use crate::{Error, coerce, limits, percent};

/// An entry, a named context or the node of a rule, as written.
#[derive(Debug)]
pub(crate) struct RawNode {
    pub(crate) value: Box<RawValue>,
    pub(crate) modifiers: Option<Box<RawModifiers>>,
}

/// Modifiers as written; `kind` is already the text of `type`.
#[derive(Debug)]
pub(crate) struct RawModifiers {
    pub(crate) kind: String,
    /// The `type` as written, when it was not a text and Jackson's coercion made `kind` of it.
    pub(crate) kind_coerced_from: Option<String>,
    /// `None` when left out or `null`. A named context written as `null` is kept as `None`.
    pub(crate) contexts: Option<Vec<(String, Option<RawNode>)>>,
    pub(crate) rules: Vec<RawRule>,
}

/// A rule as written, after its list and percentage were checked.
#[derive(Debug)]
pub(crate) struct RawRule {
    pub(crate) one_of: HashSet<String>,
    pub(crate) threshold: Option<u32>,
    /// The `percent` as written, when Java reads it as 0 because its exponent is out of reach (see [`percent`]).
    pub(crate) percent_coerced_from: Option<String>,
    pub(crate) node: RawNode,
}

/// The entries under the root field `root` of `content`, in file order; `None` for an entry written as `null`.
pub(crate) fn entries(content: &str, root: &str) -> Result<Vec<(String, Option<RawNode>)>, Error> {
    let missing_root = || Error::Format(format!("missing root field {root}"));
    if content.trim_matches(is_json_whitespace).is_empty() {
        return Err(missing_root());
    }
    // Like Jackson, only the first JSON value is read; whatever follows it is not looked at. The depth of what is read
    // was checked against Jackson's limit before.
    let mut deserializer = serde_json::Deserializer::from_str(content);
    deserializer.disable_recursion_limit();
    if !content
        .trim_start_matches(is_json_whitespace)
        .starts_with('{')
    {
        // A scalar or a list has no root field. It is only checked, never converted: Java takes even a number too large
        // for a double, such as 1e400, as a scalar.
        IgnoredAny::deserialize(&mut deserializer).map_err(|error| file_error(&error))?;
        return Err(missing_root());
    }
    let found = RootVisitor { root }
        .read(&mut deserializer)
        .map_err(|error| file_error(&error))?;
    let Some(found) = found else {
        return Err(missing_root());
    };
    if !found.get().starts_with('{') {
        // Java finds no entries in a root field that is not an object, and loads none.
        log::warn!(target: "ageris", "Root field {root} is not an object; nothing loaded");
        return Ok(Vec::new());
    }
    let Entries(named) = from_str::<Entries>(found.get()).map_err(|error| file_error(&error))?;
    named
        .into_iter()
        .map(|(name, raw)| {
            if raw.get() == "null" {
                return Ok((name, None));
            }
            match from_str::<RawNode>(raw.get()) {
                Ok(node) => Ok((name, Some(node))),
                Err(error) => Err(entry_error(&name, &error)),
            }
        })
        .collect()
}

/// Runs `read`, which reads `json`, after checking `json` against Jackson's limits. Reading recurses once per level: a
/// file deeper than serde_json's own default is read on a thread with a stack of its own, whatever the stack of the
/// calling thread.
pub(crate) fn read<T: Send>(
    json: &str,
    read: impl FnOnce() -> Result<T, Error> + Send,
) -> Result<T, Error> {
    if limits::check(json)? <= SHALLOW {
        return read();
    }
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new()
            .name("ageris-read".to_owned())
            .stack_size(DEEP_STACK)
            .spawn_scoped(scope, read)
            .map_err(|error| {
                Error::Format(format!(
                    "cannot start a thread to read a deeply nested file: {error}"
                ))
            })?;
        reader.join().unwrap_or_else(|_| {
            Err(Error::Format(
                "reading a deeply nested file failed".to_owned(),
            ))
        })
    })
}

/// Nesting that serde_json reads on any thread: its own default limit.
const SHALLOW: usize = 128;

/// Stack for reading files nested deeper than [`SHALLOW`], up to Jackson's limit of 1000.
const DEEP_STACK: usize = 16 * 1024 * 1024;

/// Reads all of `json` as a `T`, as deep as it is nested: [`crate::limits`] checked the depth already.
pub(crate) fn from_str<'de, T: Deserialize<'de>>(json: &'de str) -> Result<T, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

fn is_json_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The message of a serde_json error without the position serde_json appends, on one line.
pub(crate) fn message(error: &serde_json::Error) -> String {
    let full = error.to_string();
    let suffix = format!(" at line {} column {}", error.line(), error.column());
    one_line(full.strip_suffix(&suffix).unwrap_or(&full))
}

fn one_line(message: &str) -> String {
    message.replace(['\n', '\r'], " ").trim().to_owned()
}

/// A problem with the file as a whole.
fn file_error(error: &serde_json::Error) -> Error {
    match error.classify() {
        Category::Data => Error::Format(message(error)),
        _ => Error::Json(error.to_string()),
    }
}

/// A problem with the entry `name`.
fn entry_error(name: &str, error: &serde_json::Error) -> Error {
    let message = message(error);
    if let Some(problem) = message.strip_prefix(UNDECODABLE) {
        return Error::Json(format!("cannot read {name}: {problem}"));
    }
    let text = format!("cannot read {name}: {message}");
    match error.classify() {
        Category::Data => Error::Format(text),
        _ => Error::Json(text),
    }
}

/// Marks a visitor's error for a text serde_json cannot decode, such as one with an unpaired surrogate escape, so that it
/// is reported as invalid JSON like the texts serde_json decodes itself. No other message starts with a NUL.
const UNDECODABLE: &str = "\u{0}undecodable: ";

/// The error for `problem`, found in the entry `name` while building its values: [`Error::Json`] for a text that could
/// not be decoded, as for the texts serde_json decodes itself, else [`Error::Format`].
pub(crate) fn problem_in(name: &str, problem: &str) -> Error {
    match problem.strip_prefix(UNDECODABLE) {
        Some(problem) => Error::Json(format!("cannot read {name}: {problem}")),
        None => Error::Format(format!("cannot read {name}: {problem}")),
    }
}

/// The message for a text that `error` could not decode, marked with [`UNDECODABLE`].
pub(crate) fn undecodable(error: &serde_json::Error) -> String {
    format!("{UNDECODABLE}{}", message(error))
}

/// Finds the root field among the top-level fields of the content's object; other fields are skipped. `None` if there
/// is no root field.
struct RootVisitor<'r> {
    root: &'r str,
}

impl<'r> RootVisitor<'r> {
    fn read<'de, D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Option<Box<RawValue>>, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for RootVisitor<'_> {
    type Value = Option<Box<RawValue>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == self.root {
                if found.is_some() {
                    return Err(de::Error::custom(format!(
                        "root field {} appears twice",
                        self.root
                    )));
                }
                found = Some(map.next_value::<Box<RawValue>>()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found)
    }
}

/// Refuses every JSON type but the one a visitor reads, with `$message`.
macro_rules! refuse_other_types {
    ($message:expr) => {
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Err(E::custom($message))
        }
    };
}

macro_rules! refuse_seq {
    ($message:expr) => {
        fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Self::Value, A::Error> {
            Err(de::Error::custom($message))
        }
    };
}

macro_rules! refuse_map {
    ($message:expr) => {
        fn visit_map<A: MapAccess<'de>>(self, _: A) -> Result<Self::Value, A::Error> {
            Err(de::Error::custom($message))
        }
    };
}

/// The entries under the root field, with their names checked for repeats.
struct Entries(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Entries {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor;
        impl<'de> Visitor<'de> for EntriesVisitor {
            type Value = Entries;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of entries")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Entries, A::Error> {
                let mut names = HashSet::new();
                let mut entries = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    let raw = map.next_value::<Box<RawValue>>()?;
                    if !names.insert(name.clone()) {
                        return Err(de::Error::custom(format!(
                            "cannot read {name}: name \"{name}\" appears twice"
                        )));
                    }
                    entries.push((name, raw));
                }
                Ok(Entries(entries))
            }
        }
        deserializer.deserialize_map(EntriesVisitor)
    }
}

impl<'de> Deserialize<'de> for RawNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = RawNode;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an entry")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawNode, A::Error> {
        let mut keys = Keys::new("an entry");
        let mut value = None;
        let mut modifiers = None;
        let mut unknown = None;
        while let Some(key) = map.next_key::<String>()? {
            keys.add(&key)?;
            match key.as_str() {
                "value" => value = Some(map.next_value::<Box<RawValue>>()?),
                "modifiers" => modifiers = map.next_value::<Option<RawModifiers>>()?,
                "comment" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    unknown.get_or_insert(key);
                }
            }
        }
        if let Some(key) = unknown {
            return Err(de::Error::custom(format!(
                "unknown key \"{key}\" in an entry; an entry may hold value, modifiers and comment"
            )));
        }
        let value = value.ok_or_else(|| de::Error::custom("an entry needs a \"value\""))?;
        Ok(RawNode {
            value,
            modifiers: modifiers.map(Box::new),
        })
    }

    refuse_other_types!("an entry must be an object");
    refuse_seq!("an entry must be an object");
}

/// The keys seen in one object, to refuse a key written twice.
struct Keys {
    seen: HashSet<String>,
    within: &'static str,
}

impl Keys {
    fn new(within: &'static str) -> Self {
        Self {
            seen: HashSet::new(),
            within,
        }
    }

    fn add<E: de::Error>(&mut self, key: &str) -> Result<(), E> {
        if self.seen.insert(key.to_owned()) {
            Ok(())
        } else {
            Err(E::custom(format!(
                "key \"{key}\" appears twice in {}",
                self.within
            )))
        }
    }
}

impl<'de> Deserialize<'de> for RawModifiers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ModifiersVisitor)
    }
}

struct ModifiersVisitor;

impl<'de> Visitor<'de> for ModifiersVisitor {
    type Value = RawModifiers;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("modifiers")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawModifiers, A::Error> {
        let mut keys = Keys::new("modifiers");
        let mut kind = None;
        let mut contexts = None;
        let mut rules = None;
        let mut unknown = None;
        while let Some(key) = map.next_key::<String>()? {
            keys.add(&key)?;
            match key.as_str() {
                "type" => kind = Some(map.next_value::<Box<RawValue>>()?),
                "contexts" => contexts = map.next_value::<Option<NamedContexts>>()?,
                "rules" => rules = map.next_value::<Option<Rules>>()?,
                "comment" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    unknown.get_or_insert(key);
                }
            }
        }
        let missing = || de::Error::custom("configuration modifiers require a \"type\"");
        let written = kind.ok_or_else(missing)?;
        let kind = coerce::type_text(&written).map_err(|problem| match problem {
            coerce::TypeProblem::Missing => missing(),
            coerce::TypeProblem::Undecodable(error) => de::Error::custom(undecodable(&error)),
        })?;
        let kind_coerced_from = kind.coerced.then(|| written.get().to_owned());
        let kind = kind.value;
        let rules = checked_rules(&kind, rules.map_or_else(Vec::new, |Rules(rules)| rules))
            .map_err(de::Error::custom)?;
        if contexts.is_none() && rules.is_empty() {
            return Err(de::Error::custom(format!(
                "configuration modifiers of type {kind} need \"contexts\" or at least one rule in \"rules\""
            )));
        }
        if let Some(key) = unknown {
            return Err(de::Error::custom(format!(
                "unknown key \"{key}\" in modifiers; modifiers may hold type, contexts, rules and comment"
            )));
        }
        Ok(RawModifiers {
            kind,
            kind_coerced_from,
            contexts: contexts.map(|NamedContexts(named)| named),
            rules,
        })
    }

    refuse_other_types!("\"modifiers\" must be an object");
    refuse_seq!("\"modifiers\" must be an object");
}

/// Checks that every rule is there and has a match, as `Modifiers.checked` does in Java.
fn checked_rules(kind: &str, rules: Vec<Option<RawRule>>) -> Result<Vec<RawRule>, String> {
    rules
        .into_iter()
        .enumerate()
        .map(|(index, rule)| {
            let number = index + 1;
            let rule = rule.ok_or_else(|| format!("rule {number} for {kind} is null"))?;
            if rule.one_of.is_empty() && rule.threshold.is_none() {
                return Err(format!(
                    "rule {number} for {kind} has no match: it needs \"in\" or \"percent\""
                ));
            }
            Ok(rule)
        })
        .collect()
}

/// The named contexts of modifiers, with their names checked for repeats.
struct NamedContexts(Vec<(String, Option<RawNode>)>);

impl<'de> Deserialize<'de> for NamedContexts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ContextsVisitor;
        impl<'de> Visitor<'de> for ContextsVisitor {
            type Value = NamedContexts;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("contexts")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NamedContexts, A::Error> {
                let mut names = HashSet::new();
                let mut named = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    if !names.insert(name.clone()) {
                        return Err(de::Error::custom(format!(
                            "name \"{name}\" appears twice in contexts"
                        )));
                    }
                    let node = map.next_value::<Option<RawNode>>()?;
                    named.push((name, node));
                }
                Ok(NamedContexts(named))
            }
            refuse_other_types!("\"contexts\" must be an object");
            refuse_seq!("\"contexts\" must be an object");
        }
        deserializer.deserialize_any(ContextsVisitor)
    }
}

/// The rules of modifiers, in order; `None` for a rule written as `null`.
struct Rules(Vec<Option<RawRule>>);

impl<'de> Deserialize<'de> for Rules {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RulesVisitor;
        impl<'de> Visitor<'de> for RulesVisitor {
            type Value = Rules;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("rules")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Rules, A::Error> {
                let mut rules = Vec::new();
                while let Some(rule) = seq.next_element::<Option<RawRule>>()? {
                    rules.push(rule);
                }
                Ok(Rules(rules))
            }
            refuse_other_types!("\"rules\" must be a list");
            refuse_map!("\"rules\" must be a list");
        }
        deserializer.deserialize_any(RulesVisitor)
    }
}

impl<'de> Deserialize<'de> for RawRule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RuleVisitor)
    }
}

struct RuleVisitor;

impl<'de> Visitor<'de> for RuleVisitor {
    type Value = RawRule;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a rule")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawRule, A::Error> {
        let mut keys = Keys::new("a rule");
        let mut one_of = None;
        let mut threshold = None;
        let mut percent_coerced_from = None;
        let mut value = None;
        let mut modifiers = None;
        while let Some(key) = map.next_key::<String>()? {
            keys.add(&key)?;
            match key.as_str() {
                "in" => one_of = map.next_value::<Option<OneOf>>()?,
                "percent" => {
                    let raw = map.next_value::<Box<RawValue>>()?;
                    let read = percent_threshold(&raw).map_err(de::Error::custom)?;
                    threshold = read.as_ref().map(|percent| percent.value);
                    percent_coerced_from = read
                        .filter(|percent| percent.coerced)
                        .map(|_| raw.get().to_owned());
                }
                "value" => value = Some(map.next_value::<Box<RawValue>>()?),
                "modifiers" => modifiers = map.next_value::<Option<RawModifiers>>()?,
                "comment" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => {
                    return Err(de::Error::custom(format!(
                        "unknown key \"{key}\" in a rule; a rule may hold in, percent, value, modifiers and comment"
                    )));
                }
            }
        }
        let value = value.ok_or_else(|| de::Error::custom("a rule needs a \"value\""))?;
        Ok(RawRule {
            one_of: one_of.map_or_else(HashSet::new, |OneOf(values)| values),
            threshold,
            percent_coerced_from,
            node: RawNode {
                value,
                modifiers: modifiers.map(Box::new),
            },
        })
    }

    refuse_other_types!("a rule must be an object");
    refuse_seq!("a rule must be an object");
}

/// The threshold of a `percent` written as `raw`; `None` for `null`.
fn percent_threshold(raw: &RawValue) -> Result<Option<coerce::Coerced<u32>>, String> {
    let written = raw.get();
    match written.as_bytes().first() {
        Some(b'-' | b'0'..=b'9') => percent::threshold(written).map(Some),
        Some(b'n') => Ok(None),
        Some(b'"') => {
            let text =
                serde_json::from_str::<String>(written).map_err(|error| undecodable(&error))?;
            Err(format!(
                "\"percent\" must be a number in a rule, but was the text \"{text}\""
            ))
        }
        _ => Err(format!(
            "\"percent\" must be a number in a rule, but was {written}"
        )),
    }
}

/// The values of `in`, each a text.
struct OneOf(HashSet<String>);

impl<'de> Deserialize<'de> for OneOf {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OneOfVisitor;
        impl<'de> Visitor<'de> for OneOfVisitor {
            type Value = OneOf;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a list of texts")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<OneOf, A::Error> {
                let mut values = HashSet::new();
                let mut any = false;
                while let Some(raw) = seq.next_element::<Box<RawValue>>()? {
                    any = true;
                    if !raw.get().starts_with('"') {
                        return Err(de::Error::custom(format!(
                            "\"in\" may only hold texts in a rule, but holds {}",
                            raw.get()
                        )));
                    }
                    let text = serde_json::from_str::<String>(raw.get())
                        .map_err(|error| de::Error::custom(undecodable(&error)))?;
                    values.insert(text);
                }
                if !any {
                    return Err(de::Error::custom(
                        "\"in\" needs at least one value in a rule",
                    ));
                }
                Ok(OneOf(values))
            }
            refuse_other_types!("\"in\" must be a list of texts");
            refuse_map!("\"in\" must be a list of texts");
        }
        deserializer.deserialize_any(OneOfVisitor)
    }
}
