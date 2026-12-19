// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! A fetcher that a test answers by hand, so that it steps the loader from refresh to refresh without sleeping.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use ageris::{Error, Fetcher};

/// Only ever waited out by a test that fails.
const PATIENCE: Duration = Duration::from_secs(10);

enum Reply {
    Content(String),
    Error(Error),
    Panic(String),
}

struct Request {
    file: String,
    reply: Sender<Reply>,
}

/// The fetcher given to the loader. Each fetch waits for the reply of its [`Script`].
pub struct Scripted {
    requests: Sender<Request>,
    _alive: Sender<()>,
}

/// Answers the fetches of a [`Scripted`], in the order the loader makes them. Dropping it fails every later fetch.
pub struct Script {
    requests: Mutex<Option<Receiver<Request>>>,
    /// A request received while waiting for the refresh before it to end.
    next: Mutex<Option<Request>>,
    alive: Receiver<()>,
}

pub fn scripted() -> (Scripted, Script) {
    let (requests, received) = mpsc::channel();
    let (held, alive) = mpsc::channel();
    let scripted = Scripted {
        requests,
        _alive: held,
    };
    let script = Script {
        requests: Mutex::new(Some(received)),
        next: Mutex::new(None),
        alive,
    };
    (scripted, script)
}

impl Fetcher for Scripted {
    fn fetch(&self, file: &str) -> Result<String, Error> {
        let ended = || Error::Fetch("the script has ended".to_owned());
        let (reply, answer) = mpsc::channel();
        let request = Request {
            file: file.to_owned(),
            reply,
        };
        self.requests.send(request).map_err(|_| ended())?;
        match answer.recv().map_err(|_| ended())? {
            Reply::Content(content) => Ok(content),
            Reply::Error(error) => Err(error),
            Reply::Panic(message) => panic!("{message}"),
        }
    }
}

impl Script {
    /// Answers the next fetch, which must be one of `file`.
    pub fn reply(&self, file: &str, content: Result<&str, Error>) {
        self.send(
            file,
            match content {
                Ok(content) => Reply::Content(content.to_owned()),
                Err(error) => Reply::Error(error),
            },
        );
    }

    /// Answers the next fetch, then waits until the loader makes another one. The loader works on one thread, so the
    /// refresh that was answered is over by then, with its status set and its listeners called.
    pub fn answer(&self, file: &str, content: Result<&str, Error>) {
        self.reply(file, content);
        self.wait_for_request();
    }

    /// Like [`answer`](Self::answer), with a fetcher that panics.
    pub fn panic(&self, file: &str, message: &str) {
        self.send(file, Reply::Panic(message.to_owned()));
        self.wait_for_request();
    }

    /// Fails the fetch the loader waits for, and every later one.
    pub fn close(&self) {
        self.requests.lock().unwrap().take();
        self.next.lock().unwrap().take();
    }

    /// Whether the loader's thread has let go of the fetcher, which it does when it ends.
    pub fn is_dropped(&self) -> bool {
        self.alive.try_recv() == Err(TryRecvError::Disconnected)
    }

    /// Waits until the loader's thread has let go of the fetcher.
    pub fn wait_for_drop(&self) {
        let ended = self.alive.recv_timeout(PATIENCE);
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
    }

    fn send(&self, file: &str, reply: Reply) {
        self.wait_for_request();
        let request = self.next.lock().unwrap().take().unwrap();
        assert_eq!(request.file, file);
        request.reply.send(reply).unwrap();
    }

    fn wait_for_request(&self) {
        let mut next = self.next.lock().unwrap();
        if next.is_none() {
            let requests = self.requests.lock().unwrap();
            let request = requests.as_ref().unwrap().recv_timeout(PATIENCE);
            *next = Some(request.expect("the loader makes another fetch"));
        }
    }
}
