// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! Whether a manager has loaded, and the listeners that hear of it.

use std::any::Any;
use std::fmt;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
/// error is a failed load, it names the file; its cause is the [`source`](std::error::Error::source) of the error.
impl fmt::Display for Status {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Status::NotLoaded { error: None } => formatter.write_str("not loaded"),
            Status::NotLoaded { error: Some(error) } => write!(formatter, "not loaded: {error}"),
            Status::Loaded => formatter.write_str("loaded"),
            Status::Stale { error, .. } => write!(formatter, "stale: {error}"),
        }
    }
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

type Listeners<T> = Mutex<Vec<Arc<dyn Fn(&T) + Send + Sync>>>;

/// The status of a manager and its listeners.
///
/// Only one thread at a time changes the status of a manager: the loader's. Listeners are called without a lock held,
/// so one of them may look up entries, ask for the status or add listeners.
pub(crate) struct Watch {
    status: Mutex<Status>,
    update_listeners: Listeners<Update>,
    status_listeners: Listeners<Status>,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            status: Mutex::new(Status::NotLoaded { error: None }),
            update_listeners: Mutex::default(),
            status_listeners: Mutex::default(),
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

    pub(crate) fn on_update(&self, listener: impl Fn(&Update) + Send + Sync + 'static) {
        lock(&self.update_listeners).push(Arc::new(listener));
    }

    pub(crate) fn on_status_change(&self, listener: impl Fn(&Status) + Send + Sync + 'static) {
        lock(&self.status_listeners).push(Arc::new(listener));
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
fn call<T>(listeners: &Listeners<T>, event: &T) {
    let listeners = lock(listeners).clone();
    for listener in listeners {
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

    use super::{Status, Update, Watch, reportable};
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
        watch.on_update(|_| panic!("boom"));
        watch.on_status_change(|_| panic!("boom"));
        let counted = Arc::clone(&calls);
        watch.on_update(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let counted = Arc::clone(&calls);
        watch.on_status_change(move |_| {
            counted.fetch_add(10, Ordering::SeqCst);
        });

        watch.loaded();
        watch.updated(vec!["a".to_owned()]);

        assert_eq!(calls.load(Ordering::SeqCst), 11);
    }

    #[test]
    fn listener_added_inside_a_listener_hears_the_next_event() {
        let watch = Arc::new(Watch::default());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (inner_watch, inner_heard) = (Arc::downgrade(&watch), Arc::clone(&heard));
        watch.on_update(move |_| {
            let heard = Arc::clone(&inner_heard);
            inner_watch
                .upgrade()
                .unwrap()
                .on_update(move |update| heard.lock().unwrap().push(update.names().join(",")));
        });

        watch.updated(vec!["a".to_owned()]);
        assert!(heard.lock().unwrap().is_empty());

        watch.updated(vec!["b".to_owned()]);
        assert_eq!(*heard.lock().unwrap(), ["b"]);
    }
}
