// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Reading files over HTTP, from a server on 127.0.0.1.
#![cfg(feature = "http")]

#[path = "common/http_server.rs"]
mod http_server;

use std::io::Write;
use std::net::TcpListener;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use ageris::{Ageris, Context, Error, Fetcher, HttpFetcher};
use http_server::{HttpServer, Served};

const MIB: usize = 1024 * 1024;

fn at_base(server: &HttpServer) -> HttpFetcher {
    HttpFetcher::for_base_url(&server.url("/ageris"))
        .build()
        .unwrap()
}

/// The message of a fetch that must fail with [`Error::Fetch`].
fn refusal(fetcher: &HttpFetcher, file: &str) -> String {
    match fetcher.fetch(file) {
        Err(Error::Fetch(message)) => message,
        other => panic!("expected Error::Fetch, got {other:?}"),
    }
}

#[test]
fn base_url_with_and_without_leading_slash() {
    let server = HttpServer::serving(vec![Served::ok("a"), Served::ok("b"), Served::ok("c")]);
    let fetcher = at_base(&server);
    let with_slash = HttpFetcher::for_base_url(&server.url("/ageris/"))
        .build()
        .unwrap();

    assert_eq!(fetcher.fetch("feature-flags.json").unwrap(), "a");
    assert_eq!(fetcher.fetch("/feature-flags.json").unwrap(), "b");
    assert_eq!(with_slash.fetch("feature-flags.json").unwrap(), "c");

    for request in server.received() {
        assert_eq!(request.target, "/ageris/feature-flags.json");
    }
}

#[test]
fn template_puts_the_encoded_file_in_place() {
    let server = HttpServer::serving(vec![Served::ok("content")]);
    let fetcher = HttpFetcher::for_url_template(&server.url("/x/{file}?version=2"))
        .build()
        .unwrap();

    fetcher.fetch("team a/ü.json").unwrap();

    let target = &server.received()[0].target;
    assert_eq!(target, "/x/team%20a/%C3%BC.json?version=2");
}

#[test]
fn settings_are_checked_at_build() {
    let base = || HttpFetcher::for_base_url("https://example.com/ageris");
    let refused = [
        HttpFetcher::for_base_url("ftp://example.com"),
        HttpFetcher::for_base_url("example.com/ageris"),
        HttpFetcher::for_base_url("user:secret@example.com/ageris"),
        HttpFetcher::for_base_url("https://"),
        HttpFetcher::for_base_url("https://example.com/a?sig=secret"),
        HttpFetcher::for_base_url("https://example.com/a#part"),
        HttpFetcher::for_url_template("https://example.com/ff.json?sig=secret"),
        HttpFetcher::for_url_template("https://example.com/{env}/{file}?sig=secret"),
        HttpFetcher::for_url_template("ftp://example.com/{file}"),
        base().connect_timeout(Duration::ZERO),
        base().request_timeout(Duration::ZERO),
        base().max_body_bytes(0),
    ];
    for (index, builder) in refused.into_iter().enumerate() {
        let error = builder.build().unwrap_err();
        assert!(matches!(error, Error::Settings(_)), "{index}: {error:?}");
        assert!(!error.to_string().contains("secret"), "{index}: {error}");
    }
    assert!(base().build().is_ok());
    assert!(base().request_timeout(Duration::MAX).build().is_ok());
}

#[test]
fn builder_debug_shows_the_url_without_secrets() {
    let template = "https://user:secret@example.com/{file}?sig=secret";
    let builder = HttpFetcher::for_url_template(template)
        .headers(|| Ok(vec![("X-Token".to_owned(), "secret".to_owned())]));
    let refused = HttpFetcher::for_base_url("ftp://user:secret@example.com/a?sig=secret");

    let (builder, refused) = (format!("{builder:?}"), format!("{refused:?}"));

    assert!(builder.contains("https://example.com/{file}"), "{builder}");
    assert!(refused.contains("ftp://example.com/a"), "{refused}");
    assert!(!builder.contains("secret"), "{builder}");
    assert!(!refused.contains("secret"), "{refused}");
}

#[test]
fn body_limit_is_enforced() {
    let server = HttpServer::serving(vec![
        Served::ok("0123456789"),
        Served::ok("0123456789a"),
        Served::chunked("0123456789a"),
    ]);
    let fetcher = HttpFetcher::for_url_template(&server.url("/{file}?sig=secret-sig"))
        .max_body_bytes(10)
        .build()
        .unwrap();

    assert_eq!(fetcher.fetch("ff.json").unwrap(), "0123456789");
    for _ in ["with its length", "chunked"] {
        let message = refusal(&fetcher, "ff.json");
        let url = server.url("/ff.json");
        assert_eq!(message, format!("{url} sent more than 10 bytes"));
    }
}

#[test]
fn default_body_limit_is_16_mib() {
    let server = HttpServer::serving(vec![
        Served::chunked(vec![b' '; 16 * MIB]),
        Served::chunked(vec![b' '; 16 * MIB + 1]),
    ]);
    let fetcher = at_base(&server);

    assert_eq!(fetcher.fetch("ff.json").unwrap().len(), 16 * MIB);
    assert!(refusal(&fetcher, "ff.json").ends_with("sent more than 16777216 bytes"));
}

#[test]
fn etag_and_last_modified_then_304() {
    let modified = "Wed, 16 Dec 2026 10:00:00 GMT";
    let server = HttpServer::serving(vec![
        Served::ok("first")
            .with("ETag", "\"v1\"")
            .with("Last-Modified", modified),
        Served::status(304, ""),
        Served::ok("second").with("ETag", "\"v2\""),
        Served::status(304, ""),
    ]);
    let fetcher = at_base(&server);

    let contents: Vec<_> = (0..4).map(|_| fetcher.fetch("ff.json").unwrap()).collect();

    assert_eq!(contents, ["first", "first", "second", "second"]);
    let sent: Vec<_> = server
        .received()
        .iter()
        .map(|request| {
            let header = |name| request.header(name).map(str::to_owned);
            (header("if-none-match"), header("if-modified-since"))
        })
        .collect();
    let v1 = (Some("\"v1\"".to_owned()), Some(modified.to_owned()));
    let v2 = (Some("\"v2\"".to_owned()), None);
    assert_eq!(sent, [(None, None), v1.clone(), v1, v2]);
}

#[test]
fn files_do_not_share_validators() {
    let server = HttpServer::serving(vec![
        Served::ok("flags").with("ETag", "\"v1\""),
        Served::ok("config"),
    ]);
    let fetcher = at_base(&server);

    fetcher.fetch("ff.json").unwrap();
    fetcher.fetch("config.json").unwrap();

    assert_eq!(server.received()[1].header("if-none-match"), None);
}

#[test]
fn no_validators_none_sent() {
    let server = HttpServer::serving(vec![Served::ok("first"), Served::ok("second")]);
    let fetcher = at_base(&server);

    fetcher.fetch("ff.json").unwrap();
    assert_eq!(fetcher.fetch("ff.json").unwrap(), "second");

    let second = &server.received()[1];
    assert_eq!(second.header("if-none-match"), None);
    assert_eq!(second.header("if-modified-since"), None);
}

#[test]
fn not_modified_without_a_stored_body_fails() {
    let server = HttpServer::serving(vec![Served::status(304, "")]);

    let message = refusal(&at_base(&server), "ff.json");

    let url = server.url("/ageris/ff.json");
    let expected =
        format!("{url} answered 304 Not Modified, but nothing was fetched from it before");
    assert_eq!(message, expected);
}

#[test]
fn not_found_and_server_error_fail_naming_the_url() {
    let server = HttpServer::serving(vec![
        Served::status(404, "no such file"),
        Served::status(500, "broken"),
        Served::status(204, ""),
    ]);
    let fetcher = at_base(&server);
    let url = server.url("/ageris/ff.json");

    assert_eq!(
        refusal(&fetcher, "ff.json"),
        format!("{url} not found (404)")
    );
    assert_eq!(refusal(&fetcher, "ff.json"), format!("{url} answered 500"));
    assert_eq!(refusal(&fetcher, "ff.json"), format!("{url} answered 204"));
}

/// The base URL of a port that nothing listens on.
fn refusing() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[test]
fn refused_connection_fails() {
    let base = refusing();
    let fetcher = HttpFetcher::for_base_url(&base).build().unwrap();

    let message = refusal(&fetcher, "ff.json");

    let expected = format!("Cannot fetch {base}/ff.json: ");
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn request_timeout_fails() {
    let server = HttpServer::serving(vec![Served::Hang]);
    let fetcher = HttpFetcher::for_base_url(&server.url(""))
        .request_timeout(Duration::from_millis(200))
        .build()
        .unwrap();

    let message = refusal(&fetcher, "ff.json");

    let expected = format!("Cannot fetch {}: ", server.url("/ff.json"));
    assert!(message.starts_with(&expected), "{message}");
    assert!(message.contains("timeout"), "{message}");
}

/// The time is for the whole fetch, not for each hop: the loader has one thread for every file.
#[test]
fn request_timeout_covers_redirects() {
    let server = HttpServer::serving(vec![Served::redirect("/elsewhere"), Served::Hang]);
    let fetcher = HttpFetcher::for_base_url(&server.url(""))
        .request_timeout(Duration::from_millis(200))
        .build()
        .unwrap();

    let message = refusal(&fetcher, "ff.json");

    let expected = format!("Cannot fetch {}: ", server.url("/elsewhere"));
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn endless_timeouts_are_allowed() {
    let server = HttpServer::serving(vec![Served::ok("content")]);
    let fetcher = HttpFetcher::for_base_url(&server.url(""))
        .connect_timeout(Duration::MAX)
        .request_timeout(Duration::MAX)
        .build()
        .unwrap();

    assert_eq!(fetcher.fetch("ff.json").unwrap(), "content");
}

#[test]
fn headers_come_from_the_supplier_on_each_request() {
    let server = HttpServer::serving(vec![Served::ok("a"), Served::ok("b")]);
    let tokens = Mutex::new(vec!["two", "one"]);
    let fetcher = HttpFetcher::for_base_url(&server.url(""))
        .headers(move || {
            let token = tokens.lock().unwrap().pop();
            let token = token.ok_or_else(|| Error::Fetch("no token left".to_owned()))?;
            Ok(vec![(
                "Authorization".to_owned(),
                format!("Bearer {token}"),
            )])
        })
        .build()
        .unwrap();

    fetcher.fetch("ff.json").unwrap();
    fetcher.fetch("ff.json").unwrap();
    let message = refusal(&fetcher, "ff.json");

    let received = server.received();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].header("authorization"), Some("Bearer one"));
    assert_eq!(received[1].header("authorization"), Some("Bearer two"));
    let url = server.url("/ff.json");
    assert_eq!(
        message,
        format!("Cannot get the headers for {url}: no token left")
    );
}

#[test]
fn messages_hold_no_secrets() {
    let server = HttpServer::serving(vec![
        Served::status(500, "secret-body"),
        Served::status(404, "secret-body"),
        Served::redirect("ftp://user:secret@example.com/ff.json?sig=secret"),
    ]);
    let with_secrets = |base: &str| {
        let base = base.replace("http://", "http://user:secret-password@");
        HttpFetcher::for_url_template(&format!("{base}/{{file}}?X-Amz-Signature=secret-sig"))
            .headers(|| Ok(vec![("X-Token".to_owned(), "secret-token".to_owned())]))
            .build()
            .unwrap()
    };
    let fetcher = with_secrets(&server.url(""));
    let unsendable = HttpFetcher::for_base_url(&server.url(""))
        .headers(|| Ok(vec![("X-Token".to_owned(), "secret\n".to_owned())]))
        .build()
        .unwrap();

    let mut messages: Vec<_> = (0..3).map(|_| refusal(&fetcher, "ff.json")).collect();
    messages.push(refusal(&with_secrets(&refusing()), "ff.json"));
    messages.push(refusal(&unsendable, "ff.json"));
    messages.push(format!("{fetcher:?}"));

    for message in messages {
        assert!(!message.contains("secret"), "{message}");
    }
}

#[test]
fn body_is_read_as_utf8_whatever_the_content_type() {
    let latin1 = "text/plain; charset=latin1";
    let server = HttpServer::serving(vec![
        Served::ok("ü").with("Content-Type", latin1),
        Served::ok(b"a\xff".to_vec()),
    ]);
    let fetcher = at_base(&server);

    assert_eq!(fetcher.fetch("ff.json").unwrap(), "ü");
    assert_eq!(fetcher.fetch("ff.json").unwrap(), "a\u{FFFD}");
}

#[test]
fn redirect_is_followed() {
    let server = HttpServer::serving(vec![
        Served::redirect("../other/ff.json?v=1"),
        Served::ok("content").with("ETag", "\"v1\""),
        Served::status(304, ""),
    ]);
    let fetcher = HttpFetcher::for_base_url(&server.url("/ageris"))
        .headers(|| Ok(vec![("X-Token".to_owned(), "token".to_owned())]))
        .build()
        .unwrap();

    assert_eq!(fetcher.fetch("ff.json").unwrap(), "content");
    assert_eq!(fetcher.fetch("ff.json").unwrap(), "content");

    let received = server.received();
    assert_eq!(received[1].target, "/other/ff.json?v=1");
    assert_eq!(received[1].header("x-token"), Some("token"));
    assert_eq!(received[2].target, "/ageris/ff.json");
    assert_eq!(received[2].header("if-none-match"), Some("\"v1\""));
}

#[test]
fn headers_are_not_sent_to_another_origin() {
    let other = HttpServer::serving(vec![Served::ok("content")]);
    let server = HttpServer::serving(vec![Served::redirect(other.url("/ff.json"))]);
    let fetcher = HttpFetcher::for_base_url(&server.url(""))
        .headers(|| Ok(vec![("X-Token".to_owned(), "token".to_owned())]))
        .build()
        .unwrap();

    assert_eq!(fetcher.fetch("ff.json").unwrap(), "content");

    assert_eq!(server.received()[0].header("x-token"), Some("token"));
    assert_eq!(other.received()[0].header("x-token"), None);
}

#[test]
fn too_many_redirects_fail() {
    let redirects = |count| (0..count).map(|_| Served::redirect("/again?sig=secret"));
    let refused = HttpServer::serving(redirects(11).collect());
    let followed = HttpServer::serving(redirects(10).chain([Served::ok("content")]).collect());

    let message = refusal(&at_base(&refused), "ff.json");

    let (from, to) = (refused.url("/ageris/ff.json"), refused.url("/again"));
    let expected = format!("{from} was redirected more than 10 times, last to {to}");
    assert_eq!(message, expected);
    assert_eq!(at_base(&followed).fetch("ff.json").unwrap(), "content");
}

#[test]
fn redirect_without_a_location_fails() {
    let server = HttpServer::serving(vec![Served::status(302, "")]);

    let message = refusal(&at_base(&server), "ff.json");

    let url = server.url("/ageris/ff.json");
    assert_eq!(message, format!("{url} answered 302 without a Location"));
}

/// Nothing here has a certificate, so this only shows that TLS starts, and that its failure is an error.
#[test]
fn https_fails_against_a_server_without_tls() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("https://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
    });
    let fetcher = HttpFetcher::for_base_url(&base).build().unwrap();

    let message = refusal(&fetcher, "ff.json");

    server.join().unwrap();
    let expected = format!("Cannot fetch {base}/ff.json: ");
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn loader_reads_flags_over_http() {
    let flags = r#"{"feature-flags":{"new-checkout":{"value":true}}}"#;
    let server = HttpServer::serving(vec![Served::ok(flags)]);
    let ageris = Ageris::builder().fetcher(at_base(&server)).build().unwrap();
    let manager = ageris.feature_flags("feature-flags.json");

    let loader = ageris.start().unwrap();
    loader.await_first_load(Duration::from_secs(10)).unwrap();

    assert!(manager.is_active("new-checkout", &Context::new()));
}
