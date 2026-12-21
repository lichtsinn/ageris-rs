// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Configs: the entries of a config file, each read into a type registered for its name before loading, or into a
//! [`serde_json::Value`] when none is.

use std::any::{Any, TypeId, type_name};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use arc_swap::ArcSwap;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::status::{self, ListenerHandle, Loaded, Status, Update, Watch};
use crate::tree::{self, Node, Position};
use crate::{Context, Error, Evaluation, Reason, murmur3, numbers, parse};

/// Name of the root field that holds the configs of a file.
const ROOT: &str = "configs";

/// How warnings name a config.
const LABEL: &str = "Config";

/// A value of a config, of the type registered for it.
pub(crate) type Stored = Arc<dyn Any + Send + Sync>;

/// Reads a value into the registered type.
type Build = fn(Value) -> Result<Stored, String>;

fn build<T: DeserializeOwned + Send + Sync + 'static>(value: Value) -> Result<Stored, String> {
    T::deserialize(value)
        .map(|read| Arc::new(read) as Stored)
        .map_err(|error| parse::message(&error))
}

/// The type a name is read into.
#[derive(Clone, Copy)]
struct Registration {
    type_id: TypeId,
    type_name: &'static str,
    build: Build,
}

impl Registration {
    fn of<T: DeserializeOwned + Send + Sync + 'static>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            build: build::<T>,
        }
    }
}

/// The types registered for names, consulted only while loading.
#[derive(Default)]
struct Registry {
    types: HashMap<String, Registration>,
    /// Counts the registrations, so that a load can tell whether they changed.
    generation: u64,
}

/// One config: its tree, the type of its values, and the seed its name gives the percentages of its rules.
pub(crate) struct Entry {
    seed: u32,
    type_id: TypeId,
    type_name: &'static str,
    root: Node<Stored>,
}

/// The configs of one load. Never changed once built: a new load builds a new snapshot. Each config is behind its own
/// `Arc`, so that a changed copy of the snapshot shares the trees instead of walking them.
#[derive(Clone, Default)]
pub(crate) struct ConfigSnapshot {
    /// `None` for a config the file writes as `null`.
    entries: HashMap<String, Option<Arc<Entry>>>,
    /// The type of each name registered when this snapshot was built, for names the file does not define.
    registered: HashMap<String, (TypeId, &'static str)>,
    /// The content and the registry generation this snapshot was loaded from; `None` once changed in code.
    source: Option<(String, u64)>,
}

impl ConfigSnapshot {
    fn parse(json: &str, registry: &Registry) -> Result<Self, Error> {
        parse::read(json, || Self::parse_checked(json, registry))
    }

    fn parse_checked(json: &str, registry: &Registry) -> Result<Self, Error> {
        let mut entries = HashMap::new();
        for (name, node) in parse::entries(json, ROOT)? {
            let registration = registry
                .types
                .get(&name)
                .copied()
                .unwrap_or_else(Registration::of::<Value>);
            let entry = match node {
                Some(node) => Some(Arc::new(Entry {
                    seed: murmur3::seed(&name),
                    type_id: registration.type_id,
                    type_name: registration.type_name,
                    root: tree::build(LABEL, &name, node, Position::Entry, &mut |raw, position| {
                        read_value(raw, position, registration)
                    })
                    .map_err(|problem| parse::problem_in(&name, &problem))?,
                })),
                None => {
                    log::warn!(target: "ageris", "Config {name} is null; looking it up answers that there is no such config");
                    None
                }
            };
            entries.insert(name, entry);
        }
        let registered = registry
            .types
            .iter()
            .map(|(name, registration)| {
                (name.clone(), (registration.type_id, registration.type_name))
            })
            .collect();
        Ok(Self {
            entries,
            registered,
            source: Some((json.to_owned(), registry.generation)),
        })
    }

    /// The names of the configs, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.entries.keys().cloned().collect();
        names.sort();
        names
    }
}

/// Reads one value as written into the registered type. Like Java, it goes through a JSON tree first, so a key written
/// twice inside a value keeps the last.
fn read_value(
    raw: &RawValue,
    position: Position,
    registration: Registration,
) -> Result<Stored, String> {
    if raw.get() == "null" {
        // Java reads null into a JSON tree, and refuses it for every other type.
        if registration.type_id == TypeId::of::<Value>() {
            return Ok(Arc::new(Value::Null));
        }
        return Err(match position {
            Position::Entry => "an entry needs a \"value\"".to_owned(),
            Position::Rule => "a rule needs a \"value\"".to_owned(),
        });
    }
    let text = numbers::normalized(raw.get())?;
    let value = parse::from_str::<Value>(&text).map_err(|error| parse::undecodable(&error))?;
    (registration.build)(value)
}

/// What every clone of a manager shares.
struct Shared {
    snapshot: ArcSwap<ConfigSnapshot>,
    /// Also held for the whole of a load, so that loads follow one another.
    registry: Mutex<Registry>,
    /// The answer for a JSON config the file does not define, as in Java.
    empty: Arc<Value>,
    watch: Watch,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            snapshot: ArcSwap::default(),
            registry: Mutex::default(),
            empty: Arc::new(Value::Object(serde_json::Map::new())),
            watch: Watch::default(),
        }
    }
}

/// Answers configs for a context, from the configs loaded last.
///
/// Register the type of each config before the first load: [`register`](Self::register) tells Ageris which type to
/// read a name into. Every value of a registered config, at every level, is read once, at load time; a value that does
/// not fit its type fails the load, and the configs loaded before stay in place. A config with no registered type is
/// read as a [`serde_json::Value`].
///
/// Clones share the same configs and registrations. A lookup clones an [`Arc`]: it never blocks and never changes
/// what it hands out. A new load builds new objects; a caller holding an `Arc` keeps the version it got.
///
/// ```
/// use ageris::Context;
/// use ageris::testing::InMemory;
///
/// #[derive(serde::Deserialize)]
/// struct RateLimits {
///     per_second: u32,
/// }
///
/// let memory = InMemory::new();
/// let configs = memory.configs();
/// configs.register::<RateLimits>("com.example.RateLimits")?;
/// memory.load_configs(r#"{ "configs": { "com.example.RateLimits": { "value": { "per_second": 10 } } } }"#)?;
///
/// assert_eq!(configs.get::<RateLimits>("com.example.RateLimits", &Context::new())?.per_second, 10);
/// # Ok::<(), ageris::Error>(())
/// ```
#[derive(Clone, Default)]
pub struct ConfigManager {
    shared: Arc<Shared>,
}

impl fmt::Debug for ConfigManager {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConfigManager")
            .field("configs", &self.shared.snapshot.load().entries.len())
            .finish()
    }
}

impl ConfigManager {
    /// Reads the config `key` into `T` from the next load on. Registering a name again with the same type changes
    /// nothing. It returns the manager, so that calls can be chained.
    ///
    /// # Errors
    ///
    /// [`Error::AlreadyRegistered`] if the name is registered with another type.
    pub fn register<T: DeserializeOwned + Send + Sync + 'static>(
        &self,
        key: impl Into<String>,
    ) -> Result<&Self, Error> {
        let key = key.into();
        {
            let mut registry = self.registry();
            match registry.types.get(&key) {
                Some(registered) if registered.type_id == TypeId::of::<T>() => {}
                Some(registered) => {
                    return Err(Error::AlreadyRegistered {
                        key,
                        registered: registered.type_name,
                        requested: type_name::<T>(),
                    });
                }
                None => {
                    registry.types.insert(key, Registration::of::<T>());
                    registry.generation += 1;
                }
            }
        }
        Ok(self)
    }

    /// The value of the config `key` for `context`.
    ///
    /// A JSON config ([`serde_json::Value`]) that was not loaded answers an empty object, as in Ageris for Java.
    ///
    /// # Errors
    ///
    /// - [`Error::WrongType`] if the config holds another type than `T`, or if it was not loaded and its name is
    ///   registered with another type.
    /// - [`Error::NotFound`] if no such config was loaded, or if the file writes it as `null`; that holds for a
    ///   [`serde_json::Value`] too, which answers an empty object only for a name the file does not define.
    ///
    /// `.unwrap_or_default()` on the result gives `T::default()` for these errors alike, `WrongType` included, which
    /// hides a mistake in the code, and it allocates a new object on each call. To replace only a missing config,
    /// match on `Err(Error::NotFound(_))`.
    pub fn get<T: Send + Sync + 'static>(
        &self,
        key: &str,
        context: &Context,
    ) -> Result<Arc<T>, Error> {
        let snapshot = self.shared.snapshot.load();
        let wanted = TypeId::of::<T>();
        if let Some(Some(entry)) = snapshot.entries.get(key) {
            if entry.type_id != wanted {
                return Err(wrong_type::<T>(key, entry.type_name));
            }
            return Arc::clone(entry.root.value_for(context, entry.seed))
                .downcast::<T>()
                .map_err(|_| wrong_type::<T>(key, entry.type_name));
        }
        self.missing(&snapshot, key)
    }

    /// The value of the config `key` for `context`, and why: the value, or the error, is always the one
    /// [`get`](Self::get) returns. A JSON config that was not loaded answers an empty object with
    /// [`Reason::NotFound`].
    ///
    /// Where Ageris for Java answers `NOT_FOUND` with a new instance from the no-argument constructor, for a typed
    /// config that is missing or holds another class, this fails as `get` does, with [`Error::NotFound`] or
    /// [`Error::WrongType`]. A config the file writes as `null`, on which Java throws, fails with `Error::NotFound`.
    ///
    /// # The untyped lookup
    ///
    /// A config with no registered type is read as a [`serde_json::Value`], and `evaluate::<serde_json::Value>` answers
    /// it with its reason. This is the lookup for code that does not know the types of the configs, such as an
    /// OpenFeature provider: the caller reads the value as a text, a number or an object. A name registered with a
    /// type answers [`Error::WrongType`] here, so such a caller takes a manager of its own from
    /// [`Ageris::configs`](crate::Ageris::configs), which registers nothing.
    ///
    /// ```
    /// use ageris::testing::InMemory;
    /// use ageris::{Context, Reason};
    /// use serde_json::Value;
    ///
    /// let memory = InMemory::new();
    /// memory.load_configs(r#"{ "configs": { "retries": { "value": 3 } } }"#)?;
    ///
    /// let retries = memory.configs().evaluate::<Value>("retries", &Context::new())?;
    /// assert_eq!(retries.value().as_i64(), Some(3));
    /// assert_eq!(retries.reason(), Reason::Static);
    /// # Ok::<(), ageris::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`get`](Self::get): [`Error::WrongType`] and [`Error::NotFound`].
    pub fn evaluate<T: Send + Sync + 'static>(
        &self,
        key: &str,
        context: &Context,
    ) -> Result<Evaluation<Arc<T>>, Error> {
        let snapshot = self.shared.snapshot.load();
        if let Some(Some(entry)) = snapshot.entries.get(key) {
            if entry.type_id != TypeId::of::<T>() {
                return Err(wrong_type::<T>(key, entry.type_name));
            }
            let evaluation = entry.root.evaluate(context, entry.seed);
            let value = Arc::clone(*evaluation.value())
                .downcast::<T>()
                .map_err(|_| wrong_type::<T>(key, entry.type_name))?;
            return Ok(evaluation.map(|_| value));
        }
        self.missing(&snapshot, key)
            .map(|value| Evaluation::new(value, Reason::NotFound, Vec::new()))
    }

    /// What [`get`](Self::get) answers for `key` when `snapshot` has no definition of it.
    fn missing<T: Send + Sync + 'static>(
        &self,
        snapshot: &ConfigSnapshot,
        key: &str,
    ) -> Result<Arc<T>, Error> {
        let wanted = TypeId::of::<T>();
        if let Some((type_id, held)) = snapshot.registered.get(key) {
            if *type_id != wanted {
                return Err(wrong_type::<T>(key, held));
            }
        }
        // An entry written as null is defined, as nothing: Java fails on it, Rust answers that there is no such config.
        let written_as_null = matches!(snapshot.entries.get(key), Some(None));
        if wanted == TypeId::of::<Value>() && !written_as_null {
            let empty: Stored = self.shared.empty.clone();
            return empty
                .downcast::<T>()
                .map_err(|_| Error::NotFound(key.to_owned()));
        }
        Err(Error::NotFound(key.to_owned()))
    }

    /// The names of the loaded configs, sorted, including those the file writes as `null`.
    pub fn names(&self) -> Vec<String> {
        self.shared.snapshot.load().names()
    }

    /// Whether this manager has loaded, and why its last refresh failed if it did.
    pub fn status(&self) -> Status {
        self.shared.watch.status()
    }

    /// Calls `listener` after new content was loaded, with the new configs already in place. It is not called for
    /// unchanged content or for a refresh that failed.
    ///
    /// Listeners run on the loader's thread, and every refresh waits for them: keep them quick. A panic in one is
    /// logged; the update stays applied and the other listeners are still called.
    ///
    /// The listener is removed when the returned [`ListenerHandle`] is dropped; to keep it for good, call
    /// [`keep`](ListenerHandle::keep): `configs.on_update(listener).keep();`.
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

    /// Replaces the configs with those of `json`, the content of a config file, unless it is the content loaded last,
    /// read into the same types. On an error they stay as they were. The caller tells the status and the listeners.
    pub(crate) fn load(&self, json: &str) -> Result<Loaded, Error> {
        let registry = self.registry();
        if let Some((content, generation)) = &self.shared.snapshot.load().source {
            if content == json && *generation == registry.generation {
                // Unchanged: the objects handed out stay the current ones.
                return Ok(Loaded::Unchanged);
            }
        }
        let snapshot = ConfigSnapshot::parse(json, &registry)?;
        let names = snapshot.names();
        self.shared.snapshot.store(Arc::new(snapshot));
        Ok(Loaded::Changed(names))
    }

    /// Sets the config `key` to `value` for every context. Fails if `key` is registered with another type.
    pub(crate) fn set<T: Send + Sync + 'static>(&self, key: String, value: T) -> Result<(), Error> {
        let registry = self.registry();
        if let Some(registered) = registry.types.get(&key) {
            if registered.type_id != TypeId::of::<T>() {
                return Err(Error::AlreadyRegistered {
                    key,
                    registered: registered.type_name,
                    requested: type_name::<T>(),
                });
            }
        }
        let entry = Arc::new(Entry {
            seed: murmur3::seed(&key),
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            root: Node {
                value: Arc::new(value) as Stored,
                modifiers: None,
            },
        });
        self.change(|snapshot| {
            snapshot
                .entries
                .insert(key.clone(), Some(Arc::clone(&entry)));
        });
        Ok(())
    }

    /// Removes the config `key`.
    pub(crate) fn remove(&self, key: &str) {
        let _registry = self.registry();
        self.change(|snapshot| {
            snapshot.entries.remove(key);
        });
    }

    /// Stores a changed copy of the configs; the snapshot handed out before is not changed. Called with the registry
    /// held, so that it does not race a load.
    fn change(&self, change: impl Fn(&mut ConfigSnapshot)) {
        self.shared.snapshot.rcu(|current| {
            let mut next = ConfigSnapshot::clone(current);
            change(&mut next);
            next.source = None;
            next
        });
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        status::lock(&self.shared.registry)
    }
}

fn wrong_type<T>(key: &str, held: &'static str) -> Error {
    Error::WrongType {
        key: key.to_owned(),
        requested: type_name::<T>(),
        held,
    }
}
