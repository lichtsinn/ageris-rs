// Copyright 2018 Medallia, Inc.
// Modifications copyright 2026 Mario Lichtsinn; this file differs from the version
// released by Medallia, Inc. See NOTICE.
// SPDX-License-Identifier: Apache-2.0

//! The loader: one background thread that refreshes each manager from its file, on its own schedule.

use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::status::{Loaded, Status, Watch, lock, panic_message};
use crate::{ConfigManager, Error, FeatureFlagManager, Fetcher};

/// The refresh interval when none is set.
const DEFAULT_INTERVAL: Duration = Duration::from_secs(180);

/// The shortest refresh interval, as in Java.
const SHORTEST_INTERVAL: Duration = Duration::from_millis(1);

/// Where an application gets its managers, and the loader that keeps them up to date.
///
/// Take a manager for each file first, then [`start`](Self::start) the loader.
///
/// ```no_run
/// use std::time::Duration;
/// use ageris::{Ageris, Context, FileFetcher};
///
/// let ageris = Ageris::builder()
///     .fetcher(FileFetcher::new("config/"))
///     .refresh_every(Duration::from_secs(180))
///     .build()?;
/// let flags = ageris.feature_flags("feature-flags.json");
/// let loader = ageris.start()?;
/// loader.await_first_load(Duration::from_secs(10))?;
///
/// if flags.is_active("enable-international-welcome", &Context::new().with("user", "joe")) {
///     println!("Welcome!");
/// }
/// # Ok::<(), ageris::Error>(())
/// ```
#[must_use = "nothing is refreshed until it is started"]
pub struct Ageris {
    fetcher: Box<dyn Fetcher>,
    interval: Duration,
    readers: Mutex<Vec<Reader>>,
}

impl fmt::Debug for Ageris {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Ageris")
            .field("interval", &self.interval)
            .field("readers", &*lock(&self.readers))
            .finish_non_exhaustive()
    }
}

impl Ageris {
    /// Starts with the settings: a fetcher, and how often to refresh.
    pub fn builder() -> AgerisBuilder {
        AgerisBuilder::default()
    }

    /// A manager for the feature flags of `file`. It holds none until the loader has loaded the file.
    ///
    /// Each call gives a manager that refreshes on its own, also for a file another manager reads.
    pub fn feature_flags(&self, file: impl Into<String>) -> FeatureFlagManager {
        let manager = FeatureFlagManager::default();
        self.add(file.into(), Target::Flags(manager.clone()));
        manager
    }

    /// A manager for the configs of `file`. It holds none until the loader has loaded the file.
    ///
    /// Register the types of its configs before starting the loader; one registered later is used from the next
    /// refresh on. Each call gives a manager that refreshes on its own, also for a file another manager reads.
    pub fn configs(&self, file: impl Into<String>) -> ConfigManager {
        let manager = ConfigManager::default();
        self.add(file.into(), Target::Configs(manager.clone()));
        manager
    }

    fn add(&self, file: String, target: Target) {
        lock(&self.readers).push(Reader { file, target });
    }

    /// Starts the loader on a thread of its own. It refreshes every manager at once, and then each of them again when
    /// the refresh interval has passed since its last refresh ended.
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] if the operating system cannot start the thread.
    pub fn start(self) -> Result<Loader, Error> {
        let readers = self
            .readers
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                progress: vec![Progress::default(); readers.len()],
                stopped: false,
            }),
            changed: Condvar::new(),
            readers,
        });
        let running = Arc::clone(&shared);
        let (fetcher, interval) = (self.fetcher, self.interval);
        let thread = thread::Builder::new()
            .name("ageris-loader".to_owned())
            .spawn(move || running.run(&*fetcher, interval))
            .map_err(|error| Error::Thread(format!("cannot start the loader's thread: {error}")))?;
        Ok(Loader {
            shared,
            thread: Some(thread),
        })
    }
}

/// The settings of an [`Ageris`].
#[must_use = "a builder does nothing until it is built"]
pub struct AgerisBuilder {
    fetcher: Option<Box<dyn Fetcher>>,
    interval: Duration,
}

impl Default for AgerisBuilder {
    /// No fetcher, and a refresh interval of 180 seconds; the same as [`Ageris::builder`].
    fn default() -> Self {
        Self {
            fetcher: None,
            interval: DEFAULT_INTERVAL,
        }
    }
}

impl fmt::Debug for AgerisBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgerisBuilder")
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

impl AgerisBuilder {
    /// Where the files come from. Required.
    pub fn fetcher(mut self, fetcher: impl Fetcher) -> Self {
        self.fetcher = Some(Box::new(fetcher));
        self
    }

    /// How long to wait after a refresh of a manager before the next one: at least one millisecond, and 180 seconds if
    /// not set.
    pub fn refresh_every(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// Checks the settings.
    ///
    /// # Errors
    ///
    /// [`Error::Settings`] if there is no fetcher or the interval is shorter than one millisecond.
    pub fn build(self) -> Result<Ageris, Error> {
        let Some(fetcher) = self.fetcher else {
            return Err(Error::Settings(
                "no fetcher: call fetcher() before build()".to_owned(),
            ));
        };
        if self.interval < SHORTEST_INTERVAL {
            return Err(Error::Settings(format!(
                "refresh interval must be at least one millisecond, but was {:?}",
                self.interval
            )));
        }
        Ok(Ageris {
            fetcher,
            interval: self.interval,
            readers: Mutex::default(),
        })
    }
}

/// Keeps the managers of an [`Ageris`] up to date from a background thread, until it is shut down or dropped.
///
/// Keep it for as long as the managers should refresh. They answer from what they loaded last after that.
///
/// Dropping it tells the thread to end and does not wait for it: a refresh in progress is finished first, so it may
/// still update the managers and call their listeners after the drop has returned, but no other refresh starts. Use
/// [`shutdown`](Self::shutdown) to wait for the thread.
#[must_use = "dropping the loader ends the refresh of its managers"]
pub struct Loader {
    shared: Arc<Shared>,
    /// `None` once it was joined.
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for Loader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Loader")
            .field("readers", &self.shared.readers)
            .finish_non_exhaustive()
    }
}

impl Loader {
    /// Waits until every manager has loaded once and its listeners have been called for that load.
    ///
    /// A first attempt that fails does not end the wait, since a later refresh may succeed; see
    /// [`await_first_attempt`](Self::await_first_attempt). Do not call it from a listener: it would wait for itself.
    ///
    /// # Errors
    ///
    /// [`Error::Timeout`], which names the managers that have not loaded and why, if `timeout` passes first.
    pub fn await_first_load(&self, timeout: Duration) -> Result<(), Error> {
        self.wait("loaded", timeout, |progress| progress.loaded)
    }

    /// Waits until every manager has loaded or has failed to once; the status of each manager then says which.
    ///
    /// An application that must not start without its files learns of a mistake in one at once this way. Do not call
    /// it from a listener: it would wait for itself.
    ///
    /// # Errors
    ///
    /// [`Error::Timeout`] if `timeout` passes first.
    pub fn await_first_attempt(&self, timeout: Duration) -> Result<(), Error> {
        self.wait("attempted", timeout, |progress| progress.attempted)
    }

    /// Ends the refresh of the managers and waits until the loader's thread has ended. Dropping the loader ends the
    /// refresh too, but does not wait.
    ///
    /// A refresh in progress is finished first, so this waits for as long as the fetcher and the listeners take. In
    /// async code, call it where blocking is allowed, such as `spawn_blocking`, or drop the loader instead. Called
    /// from a listener, on the loader's own thread, it does not wait: the thread ends once the listeners have returned.
    pub fn shutdown(mut self) {
        self.stop();
        let Some(thread) = self.thread.take() else {
            return;
        };
        // A listener that shuts the loader down runs on that thread, which cannot wait for itself.
        if thread.thread().id() != thread::current().id() && thread.join().is_err() {
            log::error!(target: "ageris", "The loader's thread panicked");
        }
    }

    /// Tells the thread to end before its next refresh.
    fn stop(&self) {
        lock(&self.shared.state).stopped = true;
        self.shared.changed.notify_all();
    }

    fn wait(
        &self,
        what: &str,
        timeout: Duration,
        done: impl Fn(&Progress) -> bool,
    ) -> Result<(), Error> {
        // None is later than an `Instant` can hold: wait as long as it takes.
        let deadline = Instant::now().checked_add(timeout);
        let mut state = lock(&self.shared.state);
        while !state.progress.iter().all(&done) {
            state = match deadline {
                None => self
                    .shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        let missing: Vec<String> = state
                            .progress
                            .iter()
                            .zip(&self.shared.readers)
                            .filter(|(progress, _)| !done(progress))
                            .map(|(_, reader)| format!("{} ({})", reader.file, reader.holdup()))
                            .collect();
                        return Err(Error::Timeout(format!(
                            "not {what} within {timeout:?}: {}",
                            missing.join(", ")
                        )));
                    }
                    self.shared
                        .changed
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        Ok(())
    }
}

/// Dropping the loader only signals its thread, so that it does not block, in async code for one. A refresh in progress
/// is still finished; [`Loader::shutdown`] waits for it.
impl Drop for Loader {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the loader's thread and the [`Loader`] share.
struct Shared {
    readers: Vec<Reader>,
    state: Mutex<State>,
    /// Signaled when `state` changes.
    changed: Condvar,
}

struct State {
    /// How far each reader is, in the order of the readers.
    progress: Vec<Progress>,
    /// Set to end the thread before its next refresh.
    stopped: bool,
}

/// What a reader has done so far.
#[derive(Debug, Clone, Default)]
struct Progress {
    loaded: bool,
    attempted: bool,
}

impl Shared {
    /// Refreshes the reader that is due first, again and again, until the loader is stopped.
    fn run(&self, fetcher: &dyn Fetcher, interval: Duration) {
        let mut due = vec![Some(Instant::now()); self.readers.len()];
        while let Some(index) = self.next(&due) {
            let loaded = self.readers[index].refresh(fetcher);
            {
                let progress = &mut lock(&self.state).progress[index];
                progress.loaded |= loaded;
                progress.attempted = true;
            }
            self.changed.notify_all();
            // None is later than an `Instant` can hold: never again.
            due[index] = Instant::now().checked_add(interval);
        }
    }

    /// Waits until a reader is due and returns its index; `None` once the loader is stopped.
    fn next(&self, due: &[Option<Instant>]) -> Option<usize> {
        let first = due
            .iter()
            .enumerate()
            .filter_map(|(index, at)| Some((index, (*at)?)))
            .min_by_key(|(_, at)| *at);
        let mut state = lock(&self.state);
        while !state.stopped {
            state = match first {
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some((index, at)) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Some(index);
                    }
                    self.changed
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        None
    }
}

/// A file and the manager it is loaded into.
#[derive(Debug)]
struct Reader {
    file: String,
    target: Target,
}

#[derive(Debug)]
enum Target {
    Flags(FeatureFlagManager),
    Configs(ConfigManager),
}

impl Target {
    fn load(&self, json: &str) -> Result<Loaded, Error> {
        match self {
            Target::Flags(manager) => manager.load(json),
            Target::Configs(manager) => manager.load(json),
        }
    }

    fn watch(&self) -> &Watch {
        match self {
            Target::Flags(manager) => manager.watch(),
            Target::Configs(manager) => manager.watch(),
        }
    }
}

impl Reader {
    /// Fetches the file, loads it if it changed, and tells the listeners. Returns whether that worked; if not, the
    /// manager keeps what it has.
    fn refresh(&self, fetcher: &dyn Fetcher) -> bool {
        let watch = self.target.watch();
        match self.fetch_and_load(fetcher) {
            Ok(loaded) => {
                watch.loaded();
                if let Loaded::Changed(names) = loaded {
                    watch.updated(names);
                }
                true
            }
            Err(cause) => {
                log::error!(target: "ageris", "cannot load {}: {cause}", self.file);
                let error = Error::Load {
                    file: self.file.clone(),
                    cause: Box::new(cause),
                };
                watch.failed(error);
                false
            }
        }
    }

    fn fetch_and_load(&self, fetcher: &dyn Fetcher) -> Result<Loaded, Error> {
        // Fetching runs the application's code, and so does reading configs into its types.
        let json = panic::catch_unwind(AssertUnwindSafe(|| fetcher.fetch(&self.file)))
            .unwrap_or_else(|panic| {
                let message = panic_message(&*panic);
                Err(Error::Fetch(format!("the fetcher panicked: {message}")))
            })?;
        panic::catch_unwind(AssertUnwindSafe(|| self.target.load(&json))).unwrap_or_else(|panic| {
            let message = panic_message(&*panic);
            Err(Error::Format(format!(
                "reading the content panicked: {message}"
            )))
        })
    }

    /// Why this reader has not loaded yet.
    fn holdup(&self) -> String {
        match self.target.watch().status() {
            Status::NotLoaded { error: None } => "no attempt has ended yet".to_owned(),
            Status::NotLoaded {
                error: Some(Error::Load { cause, .. }),
            } => cause.to_string(),
            Status::NotLoaded { error: Some(error) } => error.to_string(),
            Status::Loaded | Status::Stale { .. } => "its listeners are still running".to_owned(),
        }
    }
}

/// Checks that a builder and an unstarted `Ageris` warn when dropped unused.
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// ageris::Ageris::builder();
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// # use ageris::{Ageris, FileFetcher};
/// Ageris::builder().fetcher(FileFetcher::new(".")).build()?;
/// # Ok::<(), ageris::Error>(())
/// ```
#[cfg(doctest)]
struct MustUse;
