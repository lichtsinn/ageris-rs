// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Whether a manager has loaded, and the listeners that hear of it.

use std::any::Any;
use std::fmt;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::SystemTime;

use crate::Error;

/// Whether a manager has loaded, and why its last refresh failed if it did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    /// No load has succeeded; lookups answer defaults.
    NotLoaded {
        /// Why the last attempt failed; `None` before the first one.
        error: Option<Error>,
    },
    /// The last refresh succeeded, with new or with unchanged content.
    Loaded,
    /// The last refresh failed, and the manager answers from what it loaded before.
    Stale {
        /// When the first refresh failed after the last one that succeeded.
        since: SystemTime,
        /// Why the last refresh failed.
        error: Error,
    },
}

/// A short text for logs and health checks: `not loaded`, `not loaded: {error}`, `loaded` or `stale: {error}`. When the
/// error is a failed load, the text names the file and then its cause, as in `stale: cannot load ff.json: gone`: each
/// [`source`](std::error::Error::source) of the error follows after a colon.
impl fmt::Display for Status {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Status::NotLoaded { error: None } => formatter.write_str("not loaded"),
            Status::NotLoaded { error: Some(error) } => {
                formatter.write_str("not loaded: ")?;
                write_chain(formatter, error)
            }
            Status::Loaded => formatter.write_str("loaded"),
            Status::Stale { error, .. } => {
                formatter.write_str("stale: ")?;
                write_chain(formatter, error)
            }
        }
    }
}

/// Writes `error`, and then each of its sources after a colon.
fn write_chain(formatter: &mut fmt::Formatter<'_>, error: &Error) -> fmt::Result {
    write!(formatter, "{error}")?;
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        write!(formatter, ": {cause}")?;
        source = cause.source();
    }
    Ok(())
}

impl Status {
    fn has_error(&self) -> bool {
        match self {
            Status::NotLoaded { error } => error.is_some(),
            Status::Loaded => false,
            Status::Stale { .. } => true,
        }
    }
}

/// An update a manager has applied, as passed to the listeners added with `on_update`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Update {
    names: Vec<String>,
}

impl Update {
    /// The names of the entries now loaded, sorted.
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// What loading content did to a manager.
#[derive(Debug)]
pub(crate) enum Loaded {
    /// The entries were replaced; these are the names of the new ones, sorted.
    Changed(Vec<String>),
    /// The content is the one loaded last, so nothing was replaced.
    Unchanged,
}

type Listener<T> = Arc<dyn Fn(&T) + Send + Sync>;

/// The listeners of one kind of event, each with the number its handle names.
struct ListenerList<T> {
    entries: Mutex<Entries<T>>,
}

struct Entries<T> {
    next: u64,
    listeners: Vec<(u64, Listener<T>)>,
}

impl<T> Default for ListenerList<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(Entries {
                next: 0,
                listeners: Vec::new(),
            }),
        }
    }
}

impl<T: 'static> ListenerList<T> {
    fn add(self: &Arc<Self>, listener: impl Fn(&T) + Send + Sync + 'static) -> ListenerHandle {
        let mut entries = lock(&self.entries);
        let id = entries.next;
        entries.next += 1;
        entries.listeners.push((id, Arc::new(listener)));
        let list = Arc::downgrade(self);
        ListenerHandle {
            registration: Some((list, id)),
        }
    }

    /// The listeners of the moment, so that none is called with a lock held.
    fn snapshot(&self) -> Vec<Listener<T>> {
        lock(&self.entries)
            .listeners
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect()
    }
}

/// What a [`ListenerHandle`] needs of the list it belongs to, whatever the event.
trait Remove: Send + Sync {
    fn remove(&self, id: u64);
}

impl<T: 'static> Remove for ListenerList<T> {
    fn remove(&self, id: u64) {
        let removed = {
            let mut entries = lock(&self.entries);
            let position = entries.listeners.iter().position(|(held, _)| *held == id);
            position.map(|position| entries.listeners.remove(position))
        };
        // Dropped with no lock held: dropping a listener may drop other handles of this list.
        drop(removed);
    }
}

/// A listener added with `on_update` or `on_status_change` of a manager. Dropping the handle removes the listener;
/// [`keep`](Self::keep) leaves it in place for as long as the manager lives.
///
/// Once the drop has returned, no event that starts afterward calls the listener. An event already under way has the
/// listeners of its moment, so it may still call this one, once. A listener may drop its own handle. Dropping the
/// handle after the manager is gone does nothing.
///
/// ```
/// use ageris::testing::InMemory;
///
/// let memory = InMemory::new();
/// let flags = memory.feature_flags();
///
/// let handle = flags.on_update(|update| println!("Loaded {:?}", update.names()));
/// drop(handle); // the listener is gone
///
/// flags.on_update(|update| println!("Loaded {:?}", update.names())).keep(); // the listener stays
/// ```
#[must_use = "dropping the handle removes the listener; call .keep() to keep it"]
pub struct ListenerHandle {
    /// The list of the listener and its number; `None` once the listener was kept.
    registration: Option<(Weak<dyn Remove>, u64)>,
}

impl ListenerHandle {
    /// Keeps the listener registered for as long as the manager lives, and ends the handle.
    pub fn keep(mut self) {
        self.registration = None;
    }
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        let Some((list, id)) = self.registration.take() else {
            return;
        };
        if let Some(list) = list.upgrade() {
            list.remove(id);
        }
    }
}

impl fmt::Debug for ListenerHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ListenerHandle")
            .finish_non_exhaustive()
    }
}

/// The status of a manager and its listeners.
///
/// Only one thread at a time changes the status of a manager: the loader's. Listeners are called without a lock held,
/// so one of them may look up entries, ask for the status, add listeners or drop the handle of a listener.
pub(crate) struct Watch {
    status: Mutex<Status>,
    update_listeners: Arc<ListenerList<Update>>,
    status_listeners: Arc<ListenerList<Status>>,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            status: Mutex::new(Status::NotLoaded { error: None }),
            update_listeners: Arc::default(),
            status_listeners: Arc::default(),
        }
    }
}

impl Watch {
    pub(crate) fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Records a refresh that succeeded.
    pub(crate) fn loaded(&self) {
        self.change(Status::Loaded);
    }

    /// Records a refresh that failed. The entries loaded before are still served.
    pub(crate) fn failed(&self, error: Error) {
        let next = match self.status() {
            Status::NotLoaded { .. } => Status::NotLoaded { error: Some(error) },
            Status::Loaded => Status::Stale {
                since: SystemTime::now(),
                error,
            },
            Status::Stale { since, .. } => Status::Stale { since, error },
        };
        self.change(next);
    }

    /// Tells the listeners that the entries were replaced by those called `names`.
    pub(crate) fn updated(&self, names: Vec<String>) {
        call(&self.update_listeners, &Update { names });
    }

    pub(crate) fn on_update(
        &self,
        listener: impl Fn(&Update) + Send + Sync + 'static,
    ) -> ListenerHandle {
        self.update_listeners.add(listener)
    }

    pub(crate) fn on_status_change(
        &self,
        listener: impl Fn(&Status) + Send + Sync + 'static,
    ) -> ListenerHandle {
        self.status_listeners.add(listener)
    }

    fn change(&self, next: Status) {
        let previous = mem::replace(&mut *lock(&self.status), next.clone());
        if reportable(&previous, &next) {
            call(&self.status_listeners, &next);
        }
    }
}

/// Whether listeners hear of this change, as in Java: the state is another one, or an error appeared or disappeared. A
/// manager that stays stale, or keeps failing its first load, is reported once.
pub(crate) fn reportable(previous: &Status, next: &Status) -> bool {
    mem::discriminant(previous) != mem::discriminant(next)
        || previous.has_error() != next.has_error()
}

/// Calls the listeners of the moment. One that panics keeps neither the update nor the other listeners back.
fn call<T: 'static>(listeners: &ListenerList<T>, event: &T) {
    for listener in listeners.snapshot() {
        if let Err(panic) = panic::catch_unwind(AssertUnwindSafe(|| listener(event))) {
            log::error!(target: "ageris", "A listener panicked: {}", panic_message(&*panic));
        }
    }
}

/// The message of a caught panic.
pub(crate) fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// Locks `mutex`. Nothing guarded this way is left half changed by a panic, so a poisoned lock is still sound.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    use super::{ListenerHandle, Status, Update, Watch, reportable};
    use crate::Error;

    fn error(message: &str) -> Error {
        Error::Format(message.to_owned())
    }

    fn not_loaded(message: &str) -> Status {
        Status::NotLoaded {
            error: Some(error(message)),
        }
    }

    fn stale(message: &str) -> Status {
        Status::Stale {
            since: SystemTime::UNIX_EPOCH,
            error: error(message),
        }
    }

    #[test]
    fn status_changes_are_reported_as_java_does() {
        let initial = Status::NotLoaded { error: None };

        assert!(reportable(&initial, &not_loaded("a")));
        assert!(!reportable(&not_loaded("a"), &not_loaded("b")));
        assert!(reportable(&initial, &Status::Loaded));
        assert!(reportable(&not_loaded("a"), &Status::Loaded));
        assert!(!reportable(&Status::Loaded, &Status::Loaded));
        assert!(reportable(&Status::Loaded, &stale("a")));
        assert!(!reportable(&stale("a"), &stale("b")));
        assert!(reportable(&stale("a"), &Status::Loaded));
    }

    #[test]
    fn status_displays_its_state_and_error() {
        assert_eq!(Status::NotLoaded { error: None }.to_string(), "not loaded");
        assert_eq!(not_loaded("a").to_string(), "not loaded: a");
        assert_eq!(Status::Loaded.to_string(), "loaded");
        assert_eq!(stale("a").to_string(), "stale: a");
    }

    fn load_error(file: &str, cause: Error) -> Error {
        Error::Load {
            file: file.to_owned(),
            cause: Box::new(cause),
        }
    }

    #[test]
    fn status_displays_the_cause_of_a_failed_load() {
        let status = Status::Stale {
            since: SystemTime::UNIX_EPOCH,
            error: load_error("ff.json", Error::Fetch("gone".to_owned())),
        };

        assert_eq!(status.to_string(), "stale: cannot load ff.json: gone");
    }

    #[test]
    fn status_displays_the_cause_when_not_loaded() {
        let status = Status::NotLoaded {
            error: Some(load_error("ff.json", Error::Fetch("gone".to_owned()))),
        };

        assert_eq!(status.to_string(), "not loaded: cannot load ff.json: gone");
    }

    #[test]
    fn status_displays_the_whole_cause_chain() {
        let status = Status::Stale {
            since: SystemTime::UNIX_EPOCH,
            error: load_error(
                "a.json",
                load_error("b.json", Error::Fetch("gone".to_owned())),
            ),
        };

        let text = status.to_string();

        assert_eq!(text, "stale: cannot load a.json: cannot load b.json: gone");
        assert_eq!(text.matches("gone").count(), 1);
    }

    #[test]
    fn equal_updates_hash_alike() {
        let update = Update {
            names: vec!["a".to_owned()],
        };
        let same = update.clone();
        assert_eq!(HashSet::from([update, same]).len(), 1);
    }

    #[test]
    fn failed_keeps_since_while_stale() {
        let watch = Watch::default();
        *watch.status.lock().unwrap() = stale("first");

        watch.failed(error("second"));

        assert_eq!(watch.status(), stale("second"));
    }

    #[test]
    fn failure_is_not_loaded_before_a_load_and_stale_after_one() {
        let watch = Watch::default();

        watch.failed(error("a"));
        assert_eq!(watch.status(), not_loaded("a"));

        watch.loaded();
        assert_eq!(watch.status(), Status::Loaded);

        watch.failed(error("b"));
        assert!(matches!(watch.status(), Status::Stale { error: e, .. } if e == error("b")));
    }

    #[test]
    fn listener_panic_is_contained() {
        let watch = Watch::default();
        let calls = Arc::new(AtomicUsize::new(0));
        watch.on_update(|_| panic!("boom")).keep();
        watch.on_status_change(|_| panic!("boom")).keep();
        let counted = Arc::clone(&calls);
        watch
            .on_update(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            })
            .keep();
        let counted = Arc::clone(&calls);
        watch
            .on_status_change(move |_| {
                counted.fetch_add(10, Ordering::SeqCst);
            })
            .keep();

        watch.loaded();
        watch.updated(vec!["a".to_owned()]);

        assert_eq!(calls.load(Ordering::SeqCst), 11);
    }

    /// A counter, and a listener of updates that adds to it.
    fn counting() -> (Arc<AtomicUsize>, impl Fn(&Update) + Send + Sync + 'static) {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        (count, move |_: &Update| {
            counted.fetch_add(1, Ordering::SeqCst);
        })
    }

    #[test]
    fn dropping_the_handle_removes_the_update_listener() {
        let watch = Watch::default();
        let (count, listener) = counting();
        let handle = watch.on_update(listener);

        watch.updated(vec!["a".to_owned()]);
        drop(handle);
        watch.updated(vec!["a".to_owned()]);

        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_the_handle_removes_the_status_listener() {
        let watch = Watch::default();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        let handle = watch.on_status_change(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });

        watch.loaded();
        drop(handle);
        watch.failed(error("a"));

        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn kept_listeners_stay() {
        let watch = Watch::default();
        let (count, listener) = counting();
        watch.on_update(listener).keep();

        watch.updated(vec!["a".to_owned()]);
        watch.updated(vec!["b".to_owned()]);

        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn removing_one_listener_keeps_the_others() {
        let watch = Watch::default();
        let (first, first_listener) = counting();
        let (second, second_listener) = counting();
        let first_handle = watch.on_update(first_listener);
        let second_handle = watch.on_update(second_listener);

        drop(first_handle);
        watch.updated(vec!["a".to_owned()]);
        watch.updated(vec!["b".to_owned()]);

        assert_eq!(first.load(Ordering::SeqCst), 0);
        assert_eq!(second.load(Ordering::SeqCst), 2);
        drop(second_handle);
    }

    #[test]
    fn a_listener_can_drop_its_own_handle() {
        let watch = Watch::default();
        let (count, listener) = counting();
        let own: Arc<Mutex<Option<ListenerHandle>>> = Arc::new(Mutex::new(None));
        let held = Arc::clone(&own);
        let handle = watch.on_update(move |update| {
            listener(update);
            // Dropped inside the call: no lock is held, so this neither deadlocks nor panics.
            drop(held.lock().unwrap().take());
        });
        *own.lock().unwrap() = Some(handle);

        watch.updated(vec!["a".to_owned()]);
        watch.updated(vec!["b".to_owned()]);

        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_handle_outlives_its_manager() {
        let watch = Watch::default();
        let handle = watch.on_update(|_| {});

        drop(watch);
        drop(handle);
    }

    #[test]
    fn listener_handle_debug_shows_no_state() {
        let watch = Watch::default();
        let handle = watch.on_update(|_| {});

        // A live handle is never a kept one, so there is no state to show.
        assert_eq!(format!("{handle:?}"), "ListenerHandle { .. }");
    }

    #[test]
    fn listener_handle_is_send_and_sync() {
        fn owned<T: Send + Sync + 'static>() {}
        owned::<ListenerHandle>();
    }

    #[test]
    fn listener_added_inside_a_listener_hears_the_next_event() {
        let watch = Arc::new(Watch::default());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (inner_watch, inner_heard) = (Arc::downgrade(&watch), Arc::clone(&heard));
        watch
            .on_update(move |_| {
                let heard = Arc::clone(&inner_heard);
                inner_watch
                    .upgrade()
                    .unwrap()
                    .on_update(move |update| heard.lock().unwrap().push(update.names().join(",")))
                    .keep();
            })
            .keep();

        watch.updated(vec!["a".to_owned()]);
        assert!(heard.lock().unwrap().is_empty());

        watch.updated(vec!["b".to_owned()]);
        assert_eq!(*heard.lock().unwrap(), ["b"]);
    }
}
