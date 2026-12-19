// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! A web server on 127.0.0.1 that gives the answers a test lists, in order, and records the requests.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// The answer to one request.
pub enum Served {
    /// A whole response. The headers about the body's length are added to `headers`.
    Response {
        status: u16,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
        chunked: bool,
    },
    /// No answer; the connection stays open until the server is dropped.
    Hang,
}

impl Served {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::status(200, body)
    }

    pub fn status(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self::Response {
            status,
            headers: Vec::new(),
            body: body.into(),
            chunked: false,
        }
    }

    /// A 200 whose body is sent in chunks, without its length.
    pub fn chunked(body: impl Into<Vec<u8>>) -> Self {
        Self::Response {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            chunked: true,
        }
    }

    pub fn redirect(location: impl Into<String>) -> Self {
        Self::status(302, "moved").with("Location", location)
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        if let Self::Response { headers, .. } = &mut self {
            headers.push((name, value.into()));
        }
        self
    }
}

/// A request as received. Header names are in lower case.
#[derive(Debug, Clone)]
pub struct Received {
    /// The path with the query string.
    pub target: String,
    pub headers: HashMap<String, String>,
}

impl Received {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

pub struct HttpServer {
    address: SocketAddr,
    received: Arc<Mutex<Vec<Received>>>,
    stopped: Arc<AtomicBool>,
    hold: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl HttpServer {
    /// Serves `answers`, one for each connection, then refuses connections.
    pub fn serving(answers: Vec<Served>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let (hold, held) = mpsc::channel();
        let thread = thread::spawn({
            let (received, stopped) = (received.clone(), stopped.clone());
            move || {
                for answer in answers {
                    let Ok((stream, _)) = listener.accept() else {
                        return;
                    };
                    if stopped.load(Ordering::SeqCst) {
                        return;
                    }
                    serve(stream, answer, &received, &held);
                }
            }
        });
        Self {
            address,
            received,
            stopped,
            hold: Some(hold),
            thread: Some(thread),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.hold.take();
        // Wakes a thread that still waits for a connection. If it has ended, there is nothing to wake.
        let _ = TcpStream::connect(self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Errors are ignored: a client may hang up early, as it does when a body is too large.
fn serve(
    mut stream: TcpStream,
    answer: Served,
    received: &Mutex<Vec<Received>>,
    held: &Receiver<()>,
) {
    if let Some(request) = read_request(&stream) {
        received.lock().unwrap().push(request);
    }
    match answer {
        Served::Hang => {
            let _ = held.recv();
        }
        Served::Response {
            status,
            headers,
            body,
            chunked,
        } => {
            let mut response = format!("HTTP/1.1 {status} Scripted\r\nConnection: close\r\n");
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            let mut response = response.into_bytes();
            if chunked {
                response.extend(b"Transfer-Encoding: chunked\r\n\r\n");
                for chunk in body.chunks(64 * 1024) {
                    response.extend(format!("{:x}\r\n", chunk.len()).bytes());
                    response.extend(chunk);
                    response.extend(b"\r\n");
                }
                response.extend(b"0\r\n\r\n");
            } else if status == 204 || status == 304 {
                response.extend(b"\r\n");
            } else {
                response.extend(format!("Content-Length: {}\r\n\r\n", body.len()).bytes());
                response.extend(body);
            }
            let _ = stream.write_all(&response);
        }
    }
}

fn read_request(stream: &TcpStream) -> Option<Received> {
    let mut lines = BufReader::new(stream).lines();
    let request = lines.next()?.ok()?;
    let target = request.split(' ').nth(1)?.to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        let line = line.ok()?;
        let Some((name, value)) = line.split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    Some(Received { target, headers })
}
