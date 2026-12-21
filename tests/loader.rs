// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The loader: refreshing managers, their status and listeners, and waiting for the first load. The expected statuses and
//! events were measured on Ageris for Java.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ageris::{
    Ageris, AgerisBuilder, Context, Error, FeatureFlagManager, FileFetcher, Loader, Status,
};
use common::{Script, Scripted, scripted};

const A: &str = r#"{"feature-flags":{"a":{"value":true}}}"#;
const B: &str = r#"{"feature-flags":{"b":{"value":true}}}"#;
const BROKEN_ENTRY: &str = r#"{"feature-flags":{"a":{"value":[]}}}"#;
const CONFIGS: &str = r#"{"configs":{"limits":{"value":{"max":1}}}}"#;

/// For waits that end long before, unless the test fails.
const LONG: Duration = Duration::from_secs(10);

/// A started loader and the script that feeds it. The script is dropped first, so that a fetch in progress fails and the
/// loader's thread can end, also when a test fails. Dropping the loader only signals the thread; `shutdown` waits for it.
struct Started {
    script: Script,
    loader: Loader,
}

fn ageris(fetcher: Scripted) -> Ageris {
    Ageris::builder()
        .fetcher(fetcher)
        .refresh_every(Duration::from_millis(1))
        .build()
        .unwrap()
}

fn start(ageris: Ageris, script: Script) -> Started {
    Started {
        script,
        loader: ageris.start().unwrap(),
    }
}

/// Records what the listeners of `flags` hear.
fn recorded(flags: &FeatureFlagManager) -> Arc<Mutex<Vec<String>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let written = Arc::clone(&events);
    flags
        .on_update(move |update| {
            written
                .lock()
                .unwrap()
                .push(format!("update {}", update.names().join(",")));
        })
        .keep();
    let written = Arc::clone(&events);
    flags
        .on_status_change(move |status| {
            let state = match status {
                Status::NotLoaded { error: Some(_) } => "not loaded",
                Status::Loaded => "loaded",
                Status::Stale { .. } => "stale",
                other => panic!("not a change: {other:?}"),
            };
            written.lock().unwrap().push(state.to_owned());
        })
        .keep();
    events
}

/// The reason of a failed refresh of `file`.
fn cause(status: &Status, file: &str) -> Error {
    let (Status::NotLoaded { error: Some(error) } | Status::Stale { error, .. }) = status else {
        panic!("no error in {status:?}");
    };
    let Error::Load {
        file: failed,
        cause,
    } = error
    else {
        panic!("not a failed load: {error:?}");
    };
    assert_eq!(failed, file);
    (**cause).clone()
}

#[test]
fn builder_refuses_a_missing_fetcher_and_a_short_interval() {
    let refused = Ageris::builder().build().unwrap_err();
    assert_eq!(
        refused,
        Error::Settings("no fetcher: call fetcher() before build()".to_owned())
    );

    let with_interval = |interval| {
        Ageris::builder()
            .fetcher(FileFetcher::new("."))
            .refresh_every(interval)
            .build()
    };
    assert_eq!(
        with_interval(Duration::ZERO).unwrap_err().to_string(),
        "refresh interval must be at least one millisecond, but was 0ns"
    );
    assert!(with_interval(Duration::from_micros(999)).is_err());
    assert!(with_interval(Duration::from_millis(1)).is_ok());
}

#[test]
fn status_and_events_follow_java() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let events = recorded(&flags);
    let heard = || std::mem::take(&mut *events.lock().unwrap());
    assert_eq!(flags.status(), Status::NotLoaded { error: None });
    let started = start(ageris, script);
    let script = &started.script;

    script.answer("ff.json", Ok("{"));
    assert!(matches!(cause(&flags.status(), "ff.json"), Error::Json(_)));
    assert!(matches!(flags.status(), Status::NotLoaded { .. }));
    assert_eq!(heard(), ["not loaded"]);

    script.answer("ff.json", Ok(r#"{"x":1}"#));
    assert!(matches!(flags.status(), Status::NotLoaded { .. }));
    assert_eq!(
        cause(&flags.status(), "ff.json"),
        Error::Format("missing root field feature-flags".to_owned())
    );
    assert!(heard().is_empty());

    script.answer("ff.json", Ok(A));
    assert_eq!(flags.status(), Status::Loaded);
    assert_eq!(heard(), ["loaded", "update a"]);

    script.answer("ff.json", Ok(A));
    assert_eq!(flags.status(), Status::Loaded);
    assert!(heard().is_empty());

    script.answer("ff.json", Ok("{"));
    let Status::Stale { since, .. } = flags.status() else {
        panic!("not stale: {:?}", flags.status());
    };
    assert_eq!(heard(), ["stale"]);

    script.answer("ff.json", Ok(BROKEN_ENTRY));
    let broken = flags.status();
    assert!(matches!(broken, Status::Stale { since: still, .. } if still == since));
    assert!(
        cause(&broken, "ff.json")
            .to_string()
            .starts_with("cannot read a: ")
    );
    assert!(heard().is_empty());

    script.answer("ff.json", Ok(A));
    assert_eq!(flags.status(), Status::Loaded);
    assert_eq!(heard(), ["loaded"]);

    script.answer("ff.json", Err(Error::Fetch("gone".to_owned())));
    assert!(matches!(flags.status(), Status::Stale { .. }));
    assert_eq!(
        cause(&flags.status(), "ff.json"),
        Error::Fetch("gone".to_owned())
    );
    assert_eq!(heard(), ["stale"]);

    script.answer("ff.json", Ok(B));
    assert_eq!(flags.status(), Status::Loaded);
    assert_eq!(flags.names(), ["b"]);
    assert_eq!(heard(), ["loaded", "update b"]);
}

#[test]
fn dropped_status_handle_removes_the_status_listener() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let heard = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&heard);
    let handle = flags.on_status_change(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    assert_eq!(heard.load(Ordering::SeqCst), 1);
    drop(handle);

    // The refresh that fails makes the manager stale, which a listener would hear.
    started
        .script
        .answer("ff.json", Err(Error::Fetch("gone".to_owned())));
    assert!(matches!(flags.status(), Status::Stale { .. }));
    assert_eq!(heard.load(Ordering::SeqCst), 1);
}

#[test]
fn revert_keeps_the_same_objects() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let configs = ageris.configs("configs.json");
    let started = start(ageris, script);
    let get = || configs.get::<serde_json::Value>("limits", &Context::new());

    started.script.answer("configs.json", Ok(CONFIGS));
    let held = get().unwrap();
    started.script.answer("configs.json", Ok("{"));
    started.script.answer("configs.json", Ok(CONFIGS));

    assert_eq!(configs.status(), Status::Loaded);
    assert!(Arc::ptr_eq(&held, &get().unwrap()));
}

#[test]
fn stale_manager_keeps_serving() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    started.script.answer("ff.json", Ok(BROKEN_ENTRY));

    assert!(matches!(flags.status(), Status::Stale { .. }));
    assert!(flags.is_active("a", &Context::new()));
    assert_eq!(flags.names(), ["a"]);
}

#[test]
fn managers_refresh_on_their_own() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let configs = ageris.configs("configs.json");
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    started.script.answer("configs.json", Ok("{"));
    started.script.answer("ff.json", Ok(B));

    assert_eq!(flags.status(), Status::Loaded);
    assert_eq!(flags.names(), ["b"]);
    assert!(matches!(configs.status(), Status::NotLoaded { .. }));
}

#[test]
fn managers_of_one_file_fetch_it_each() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let first = ageris.feature_flags("ff.json");
    let second = ageris.feature_flags("ff.json");
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    started.script.answer("ff.json", Ok(B));

    assert_eq!(first.names(), ["a"]);
    assert_eq!(second.names(), ["b"]);
}

#[test]
fn unchanged_content_is_not_loaded_again() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let updates = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&updates);
    flags
        .on_update(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .keep();
    let started = start(ageris, script);

    for _ in 0..3 {
        started.script.answer("ff.json", Ok(A));
    }

    assert_eq!(updates.load(Ordering::SeqCst), 1);
}

#[test]
fn await_first_load_waits_for_every_manager() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    ageris.feature_flags("ff.json");
    ageris.configs("configs.json");
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    let refused = started.loader.await_first_load(Duration::ZERO);
    assert_eq!(
        refused,
        Err(Error::Timeout(
            "not loaded within 0ns: configs.json (no attempt has ended yet)".to_owned()
        ))
    );

    started.script.reply("configs.json", Ok(CONFIGS));
    assert_eq!(started.loader.await_first_load(LONG), Ok(()));
}

#[test]
fn await_first_load_returns_after_listeners() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let called = Arc::new(AtomicBool::new(false));
    let set = Arc::clone(&called);
    flags
        .on_update(move |_| set.store(true, Ordering::SeqCst))
        .keep();
    let started = start(ageris, script);

    started.script.reply("ff.json", Ok(A));

    assert_eq!(started.loader.await_first_load(LONG), Ok(()));
    assert!(called.load(Ordering::SeqCst));
}

#[test]
fn failed_first_refresh_ends_only_the_wait_for_the_first_attempt() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let started = start(ageris, script);
    assert!(started.loader.await_first_attempt(Duration::ZERO).is_err());

    started
        .script
        .reply("ff.json", Err(Error::Fetch("gone".to_owned())));

    assert_eq!(started.loader.await_first_attempt(LONG), Ok(()));
    assert!(matches!(
        flags.status(),
        Status::NotLoaded { error: Some(_) }
    ));
    assert_eq!(
        started.loader.await_first_load(Duration::ZERO),
        Err(Error::Timeout(
            "not loaded within 0ns: ff.json (gone)".to_owned()
        ))
    );
}

#[test]
fn no_managers_waits_for_nothing() {
    let (fetcher, script) = scripted();
    let started = start(ageris(fetcher), script);

    assert_eq!(started.loader.await_first_load(Duration::ZERO), Ok(()));
    assert_eq!(started.loader.await_first_attempt(Duration::ZERO), Ok(()));
}

#[test]
fn very_large_timeout_waits_until_the_load() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    ageris.feature_flags("ff.json");
    let started = start(ageris, script);

    started.script.reply("ff.json", Ok(A));

    assert_eq!(started.loader.await_first_load(Duration::MAX), Ok(()));
}

#[test]
fn type_registered_after_the_start_is_used_from_the_next_refresh() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let configs = ageris.configs("configs.json");
    let started = start(ageris, script);
    let json = r#"{"configs":{"max":{"value":7}}}"#;
    started.script.answer("configs.json", Ok(json));

    let configs = configs.register::<u32>("max").unwrap();
    started.script.answer("configs.json", Ok(json));

    assert_eq!(*configs.get::<u32>("max", &Context::new()).unwrap(), 7);
}

/// Loads A into a flag manager, leaving the loader blocked in its second fetch.
fn loaded_flags() -> (FeatureFlagManager, Started) {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let started = start(ageris, script);
    started.script.answer("ff.json", Ok(A));
    (flags, started)
}

#[test]
fn shutdown_stops_and_joins_the_thread() {
    let (flags, Started { script, loader }) = loaded_flags();

    script.close();
    loader.shutdown();

    assert!(script.is_dropped());
    assert!(flags.is_active("a", &Context::new()));
}

#[test]
fn drop_signals_the_thread_without_waiting() {
    let (flags, Started { script, loader }) = loaded_flags();
    let (done, dropped) = mpsc::channel();
    thread::spawn(move || {
        drop(loader);
        let _ = done.send(());
    });
    assert_eq!(dropped.recv_timeout(LONG), Ok(()));
    assert!(!script.is_dropped(), "the fetch is still in progress");

    // The refresh in progress is finished, and no other one starts.
    script.reply("ff.json", Ok(B));
    script.wait_for_drop();
    assert!(flags.is_active("b", &Context::new()));
}

#[test]
fn drop_between_refreshes_ends_the_thread() {
    let (fetcher, script) = scripted();
    let ageris = Ageris::builder()
        .fetcher(fetcher)
        .refresh_every(Duration::from_secs(3600))
        .build()
        .unwrap();
    ageris.feature_flags("ff.json");
    let Started { script, loader } = start(ageris, script);
    script.reply("ff.json", Ok(A));
    assert_eq!(loader.await_first_load(LONG), Ok(()));

    drop(loader);

    script.wait_for_drop();
}

#[test]
fn shutdown_inside_a_listener_returns() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let slot = Arc::new(Mutex::new(None::<Loader>));
    let taken = Arc::clone(&slot);
    let returned = Arc::new(AtomicBool::new(false));
    let set = Arc::clone(&returned);
    flags
        .on_update(move |_| {
            if let Some(loader) = taken.lock().unwrap().take() {
                loader.shutdown();
            }
            set.store(true, Ordering::SeqCst);
        })
        .keep();
    *slot.lock().unwrap() = Some(ageris.start().unwrap());

    script.reply("ff.json", Ok(A));
    script.wait_for_drop();

    assert!(returned.load(Ordering::SeqCst));
}

#[test]
fn the_default_builder_is_the_one_of_builder() {
    assert_eq!(
        format!("{:?}", AgerisBuilder::default()),
        format!("{:?}", Ageris::builder())
    );
}

/// Loads once with a long `interval`, then shuts down while the loader waits for the next refresh.
fn shutdown_between_refreshes(interval: Duration) {
    let (fetcher, script) = scripted();
    let ageris = Ageris::builder()
        .fetcher(fetcher)
        .refresh_every(interval)
        .build()
        .unwrap();
    let flags = ageris.feature_flags("ff.json");
    let Started { script, loader } = start(ageris, script);
    script.reply("ff.json", Ok(A));
    assert_eq!(loader.await_first_load(LONG), Ok(()));

    loader.shutdown();

    assert!(script.is_dropped());
    assert_eq!(flags.status(), Status::Loaded);
}

#[test]
fn shutdown_while_waiting_for_the_next_refresh() {
    shutdown_between_refreshes(Duration::from_secs(3600));
}

#[test]
fn refresh_every_max_does_not_panic() {
    shutdown_between_refreshes(Duration::MAX);
}

#[test]
fn shutdown_without_managers() {
    let (fetcher, script) = scripted();
    let Started { script, loader } = start(ageris(fetcher), script);

    loader.shutdown();

    assert!(script.is_dropped());
}

#[test]
fn dropping_the_loader_inside_a_listener() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let slot = Arc::new(Mutex::new(None::<Loader>));
    let taken = Arc::clone(&slot);
    let dropped = Arc::new(AtomicBool::new(false));
    let set = Arc::clone(&dropped);
    flags
        .on_update(move |_| {
            drop(taken.lock().unwrap().take());
            set.store(true, Ordering::SeqCst);
        })
        .keep();
    *slot.lock().unwrap() = Some(ageris.start().unwrap());

    script.reply("ff.json", Ok(A));
    script.wait_for_drop();

    assert!(dropped.load(Ordering::SeqCst));
    assert!(flags.is_active("a", &Context::new()));
}

#[test]
fn fetcher_panic_is_the_recorded_failure() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    let started = start(ageris, script);

    started.script.panic("ff.json", "boom");
    assert_eq!(
        cause(&flags.status(), "ff.json"),
        Error::Fetch("the fetcher panicked: boom".to_owned())
    );

    started.script.answer("ff.json", Ok(A));
    assert_eq!(flags.status(), Status::Loaded);
}

/// A config type whose reading panics for negative numbers.
#[derive(Debug)]
struct Picky(i64);

impl<'de> serde::Deserialize<'de> for Picky {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let number = i64::deserialize(deserializer)?;
        assert!(number >= 0, "negative");
        Ok(Self(number))
    }
}

#[test]
fn panic_while_reading_a_config_keeps_the_last_good_one() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let configs = ageris.configs("c.json");
    configs.register::<Picky>("n").unwrap();
    let started = start(ageris, script);
    let script = &started.script;
    let number = || configs.get::<Picky>("n", &Context::new()).unwrap().0;

    script.answer("c.json", Ok(r#"{"configs":{"n":{"value":1}}}"#));
    script.answer("c.json", Ok(r#"{"configs":{"n":{"value":-1}}}"#));
    assert_eq!(
        cause(&configs.status(), "c.json"),
        Error::Format("reading the content panicked: negative".to_owned())
    );
    assert_eq!(number(), 1);

    script.answer("c.json", Ok(r#"{"configs":{"n":{"value":2}}}"#));
    assert_eq!(number(), 2);
}

#[test]
fn listener_panic_keeps_the_update_and_the_thread() {
    let (fetcher, script) = scripted();
    let ageris = ageris(fetcher);
    let flags = ageris.feature_flags("ff.json");
    flags.on_update(|_| panic!("an update listener")).keep();
    flags
        .on_status_change(|_| panic!("a status listener"))
        .keep();
    let events = recorded(&flags);
    let started = start(ageris, script);

    started.script.answer("ff.json", Ok(A));
    assert!(flags.is_active("a", &Context::new()));
    assert_eq!(flags.status(), Status::Loaded);

    started.script.answer("ff.json", Ok(B));
    assert!(flags.is_active("b", &Context::new()));
    assert_eq!(*events.lock().unwrap(), ["loaded", "update a", "update b"]);
}
