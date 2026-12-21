// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Reading files over HTTP and HTTPS, behind the feature `http`.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ureq::http::{HeaderMap, Response, Uri};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body};

use crate::status::lock;
use crate::{Error, Fetcher};

const FILE: &str = "{file}";
const MAX_REDIRECTS: usize = 10;
const NOT_MODIFIED: u16 = 304;

/// A hundred years. ureq adds a timeout to the current time, and panics if the sum is too large for an `Instant`.
const LONGEST_TIMEOUT: Duration = Duration::from_secs(100 * 365 * 24 * 60 * 60);

type Headers = Vec<(String, String)>;
type HeaderSupplier = Box<dyn Fn() -> Result<Headers, Error> + Send + Sync>;

/// Reads files over HTTP or HTTPS. It is there only with the feature `http`.
///
/// Files are read as UTF-8, whatever the content type says. The `ETag` and `Last-Modified` of a file are sent back on
/// the next refresh, so that a server can answer 304 Not Modified instead of sending the file again. Up to ten
/// redirects are followed, but none from HTTPS to HTTP. The certificates the operating system trusts are trusted, and
/// the proxies named in the environment (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`) are used.
///
/// Messages name a URL without its user name, password and query string, since these may hold secrets.
///
/// ```
/// use std::time::Duration;
/// use ageris::{Ageris, HttpFetcher};
///
/// # fn main() -> Result<(), ageris::Error> {
/// let fetcher = HttpFetcher::for_base_url("https://config.example.com/shop")
///     .headers(|| Ok(vec![("X-Team".to_owned(), "checkout".to_owned())]))
///     .request_timeout(Duration::from_secs(5))
///     .build()?;
/// let ageris = Ageris::builder().fetcher(fetcher).build()?;
/// # Ok(())
/// # }
/// ```
pub struct HttpFetcher {
    agent: Agent,
    template: String,
    headers: HeaderSupplier,
    request_timeout: Duration,
    max_body_bytes: u64,
    /// The last content of each URL asked for.
    fetched: Mutex<HashMap<String, Fetched>>,
}

struct Fetched {
    body: String,
    etag: Option<String>,
    last_modified: Option<String>,
}

/// Settings of an [`HttpFetcher`]. It is there only with the feature `http`.
#[must_use]
pub struct HttpFetcherBuilder {
    template: Result<String, Error>,
    headers: HeaderSupplier,
    connect_timeout: Duration,
    request_timeout: Duration,
    max_body_bytes: u64,
}

impl HttpFetcher {
    /// Reads each file below the URL `base`: `team/flags.json` at `base/team/flags.json`. A leading slash of the file
    /// and a trailing one of `base` make no difference.
    pub fn for_base_url(base: &str) -> HttpFetcherBuilder {
        HttpFetcherBuilder::new(template_below(base))
    }

    /// Reads each file at the URL that `template` gives with the name of the file in the place of `{file}`, as in
    /// `https://example.com/{file}?version=2`.
    pub fn for_url_template(template: &str) -> HttpFetcherBuilder {
        HttpFetcherBuilder::new(checked_template(template))
    }

    /// Sends the request, and follows redirects. Returns the first other response, with the URL it came from.
    fn request(&self, asked: &str) -> Result<(String, Response<Body>), Error> {
        let headers = (self.headers)().map_err(|error| {
            let url = shown(asked);
            Error::Fetch(format!("cannot get the headers for {url}: {error}"))
        })?;
        let deadline = Instant::now().checked_add(self.request_timeout);
        let mut url = asked.to_owned();
        let mut redirects = 0;
        loop {
            let response = self.send(asked, &url, &headers, deadline)?;
            let status = response.status().as_u16();
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                return Ok((url, response));
            }
            let from = shown(&url);
            let next = header(response.headers(), "location")
                .and_then(|location| resolve(&url, &location))
                .ok_or_else(|| {
                    Error::Fetch(format!("{from} answered {status} without a Location"))
                })?;
            let to = shown(&next);
            if !redirect_allowed(&url, &next) {
                return Err(Error::Fetch(format!(
                    "{from} redirects to {to}, which is not followed"
                )));
            }
            if redirects == MAX_REDIRECTS {
                let asked = shown(asked);
                return Err(Error::Fetch(format!(
                    "{asked} was redirected more than {MAX_REDIRECTS} times, last to {to}"
                )));
            }
            redirects += 1;
            url = next;
        }
    }

    fn send(
        &self,
        asked: &str,
        url: &str,
        headers: &Headers,
        deadline: Option<Instant>,
    ) -> Result<Response<Body>, Error> {
        let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        if left.is_some_and(|left| left.is_zero()) {
            let url = shown(url);
            return Err(Error::Fetch(format!("cannot fetch {url}: timeout")));
        }
        let mut request = self.agent.get(url).config().timeout_global(left).build();
        if let Some(fetched) = lock(&self.fetched).get(asked) {
            if let Some(etag) = &fetched.etag {
                request = request.header("If-None-Match", etag);
            }
            if let Some(last_modified) = &fetched.last_modified {
                request = request.header("If-Modified-Since", last_modified);
            }
        }
        // They may hold a token, which is nobody's business but the server's it was meant for.
        if same_origin(asked, url) {
            for (name, value) in headers {
                request = request.header(name, value);
            }
        }
        request
            .call()
            .map_err(|error| cannot_fetch(url, &error.to_string()))
    }

    fn read(&self, url: &str, response: &mut Response<Body>) -> Result<String, Error> {
        let limit = self.max_body_bytes;
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| cannot_fetch(url, &error.to_string()))?;
        if u64::try_from(bytes.len()).is_ok_and(|length| length <= limit) {
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            let url = shown(url);
            Err(Error::Fetch(format!("{url} sent more than {limit} bytes")))
        }
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, file: &str) -> Result<String, Error> {
        let asked = self.template.replace(FILE, &encoded(file));
        let (url, mut response) = self.request(&asked)?;
        match response.status().as_u16() {
            200 => {
                let body = self.read(&url, &mut response)?;
                let fetched = Fetched {
                    body: body.clone(),
                    etag: header(response.headers(), "etag"),
                    last_modified: header(response.headers(), "last-modified"),
                };
                lock(&self.fetched).insert(asked, fetched);
                Ok(body)
            }
            NOT_MODIFIED => lock(&self.fetched)
                .get(&asked)
                .map(|fetched| fetched.body.clone())
                .ok_or_else(|| {
                    let url = shown(&url);
                    Error::Fetch(format!(
                        "{url} answered 304 Not Modified, but nothing was fetched from it before"
                    ))
                }),
            404 => Err(Error::Fetch(format!("{} not found (404)", shown(&url)))),
            status => Err(Error::Fetch(format!("{} answered {status}", shown(&url)))),
        }
    }
}

impl fmt::Debug for HttpFetcher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpFetcher")
            .field("url", &shown(&self.template))
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for HttpFetcherBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The error of a refused URL names it without its secrets too.
        formatter
            .debug_struct("HttpFetcherBuilder")
            .field("url", &self.template.as_deref().map(shown))
            .field("connect_timeout", &self.connect_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("max_body_bytes", &self.max_body_bytes)
            .finish_non_exhaustive()
    }
}

impl HttpFetcherBuilder {
    fn new(template: Result<String, Error>) -> Self {
        Self {
            template,
            headers: Box::new(|| Ok(Vec::new())),
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            max_body_bytes: 16 * 1024 * 1024,
        }
    }

    /// Sends the headers, as names and values, that `supplier` returns. It is called before each fetch, so it can
    /// return a token that changes; an error fails the fetch. They are not sent along when a redirect leads to another
    /// scheme, host or port.
    pub fn headers(
        mut self,
        supplier: impl Fn() -> Result<Vec<(String, String)>, Error> + Send + Sync + 'static,
    ) -> Self {
        self.headers = Box::new(supplier);
        self
    }

    /// How long connecting may take. The default is 5 seconds.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// How long a fetch may take in all, with connecting, redirects and reading the body. The default is 10 seconds.
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// The size of the largest file to accept. The default is 16 MiB; a larger file fails the fetch.
    pub fn max_body_bytes(mut self, bytes: u64) -> Self {
        self.max_body_bytes = bytes;
        self
    }

    /// The fetcher with these settings, or [`Error::Settings`] for a URL that is not a complete `http` or `https` one,
    /// a base URL with a query string, a template without `{file}`, or a timeout or size of zero.
    ///
    /// # Errors
    ///
    /// [`Error::Settings`], in the cases above.
    pub fn build(self) -> Result<HttpFetcher, Error> {
        let template = self.template?;
        let refused = |message: &str| Err(Error::Settings(message.to_owned()));
        if self.connect_timeout.is_zero() || self.request_timeout.is_zero() {
            return refused("the timeouts of an HttpFetcher must be longer than zero");
        }
        if self.max_body_bytes == 0 {
            return refused("the largest body an HttpFetcher accepts must be larger than zero");
        }
        Ok(HttpFetcher {
            agent: agent(self.connect_timeout.min(LONGEST_TIMEOUT)),
            template,
            headers: self.headers,
            request_timeout: self.request_timeout.min(LONGEST_TIMEOUT),
            max_body_bytes: self.max_body_bytes,
            fetched: Mutex::default(),
        })
    }
}

fn agent(connect_timeout: Duration) -> Agent {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    Agent::config_builder()
        .http_status_as_error(false)
        // Redirects are followed here, to refuse those to HTTP and to keep the headers from other servers.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_connect(Some(connect_timeout))
        .tls_config(tls)
        .build()
        .into()
}

fn template_below(base: &str) -> Result<String, Error> {
    if base.contains(['?', '#', '{', '}']) {
        let url = shown(base);
        return Err(Error::Settings(format!(
            "the base URL {url} must have no query string, fragment or braces; a URL template can have a query string"
        )));
    }
    checked_template(&format!("{}/{FILE}", base.trim_end_matches('/')))
}

fn checked_template(template: &str) -> Result<String, Error> {
    let refused = |problem: &str| {
        let url = shown(template);
        Err(Error::Settings(format!("the URL {url} {problem}")))
    };
    if !template.contains(FILE) {
        return refused("must have {file} in the place of the file");
    }
    let example = template.replace(FILE, "file");
    if example.contains(['{', '}']) {
        return refused("may have no placeholder but {file}");
    }
    match example.parse::<Uri>() {
        Ok(uri) if is_complete(&uri) => Ok(template.to_owned()),
        _ => refused("is not a complete http or https URL"),
    }
}

/// Whether `uri` is an `http` or `https` one that names a host.
fn is_complete(uri: &Uri) -> bool {
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri.host().is_some_and(|host| !host.is_empty())
}

/// The name of a file as part of a URL. Its slashes still separate, except a leading one, which is left out.
fn encoded(file: &str) -> String {
    let mut encoded = String::with_capacity(file.len());
    for byte in file.trim_start_matches('/').bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// `url` as messages show it: without the parts that may hold secrets.
fn shown(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let url = &url[..end];
    // A URL that build() refuses may have no scheme, and a password all the same.
    let (scheme, rest) = url.split_at(url.find("://").map_or(0, |at| at + "://".len()));
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}{host}{path}")
}

fn cannot_fetch(url: &str, problem: &str) -> Error {
    let shown = shown(url);
    let problem = problem.replace(url, &shown);
    Error::Fetch(format!("cannot fetch {shown}: {problem}"))
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    Some(headers.get(name)?.to_str().ok()?.to_owned())
}

/// The URL that the `Location` of a response from `url` stands for.
fn resolve(url: &str, location: &str) -> Option<String> {
    let location = location.split('#').next().unwrap_or_default();
    let has_scheme = location
        .find([':', '/', '?'])
        .is_some_and(|at| location[at..].starts_with(':'));
    if has_scheme {
        return Some(location.to_owned());
    }
    let from: Uri = url.parse().ok()?;
    let scheme = from.scheme_str()?;
    if location.starts_with("//") {
        return Some(format!("{scheme}:{location}"));
    }
    let (path, query) = location.split_at(location.find('?').unwrap_or(location.len()));
    let path = if path.starts_with('/') {
        without_dots(path)
    } else if path.is_empty() {
        from.path().to_owned()
    } else {
        let directory = from.path().rfind('/').map_or("/", |at| &from.path()[..=at]);
        without_dots(&format!("{directory}{path}"))
    };
    Some(format!("{scheme}://{}{path}{query}", from.authority()?))
}

/// An absolute path with its `.` and `..` resolved, as RFC 3986 says in section 5.2.4.
fn without_dots(path: &str) -> String {
    let mut kept = Vec::new();
    let mut segments = path.split('/').skip(1).peekable();
    while let Some(segment) = segments.next() {
        let last = segments.peek().is_none();
        match segment {
            "." | ".." => {
                if segment == ".." {
                    kept.pop();
                }
                if last {
                    kept.push("");
                }
            }
            _ => kept.push(segment),
        }
    }
    format!("/{}", kept.join("/"))
}

/// Whether to follow a redirect: to a complete HTTP or HTTPS URL only, and from HTTPS only to HTTPS.
pub(crate) fn redirect_allowed(from: &str, to: &str) -> bool {
    let (Ok(from), Ok(to)) = (from.parse::<Uri>(), to.parse::<Uri>()) else {
        return false;
    };
    is_complete(&to) && (from.scheme_str() != Some("https") || to.scheme_str() == Some("https"))
}

fn same_origin(one: &str, other: &str) -> bool {
    let origin = |url: &str| {
        let uri: Uri = url.parse().ok()?;
        let secure = uri.scheme_str()? == "https";
        let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        Some((secure, uri.host()?.to_ascii_lowercase(), port))
    };
    origin(one).is_some_and(|one| origin(other) == Some(one))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_never_leave_https() {
        for (from, to, allowed) in [
            ("https://a.example/x", "http://a.example/x", false),
            ("https://a.example/x", "HTTP://a.example/x", false),
            ("http://a.example/x", "https://a.example/x", true),
            ("https://a.example/x", "https://b.example/x", true),
            ("https://a.example/x", "HTTPS://b.example/x", true),
            ("http://a.example/x", "http://b.example/x", true),
            ("http://a.example/x", "ftp://a.example/x", false),
            ("http://a.example/x", "file:///etc/hosts", false),
            ("http://a.example/x", "https://", false),
            ("https://a.example/x", "https:/path", false),
            ("https://a.example/x", "https:///path", false),
            ("https://a.example/x", "https://:443/path", false),
            ("https://a.example/x", "https:path", false),
        ] {
            assert_eq!(redirect_allowed(from, to), allowed, "{from} to {to}");
        }
    }

    #[test]
    fn locations_are_resolved() {
        let url = "http://u:p@a.example:81/b/c/d;p?q";
        for (location, resolved) in [
            ("https://b.example/x?y#z", "https://b.example/x?y"),
            ("//b.example/x", "http://b.example/x"),
            ("/x/./y", "http://u:p@a.example:81/x/y"),
            ("g", "http://u:p@a.example:81/b/c/g"),
            ("g?y/../x", "http://u:p@a.example:81/b/c/g?y/../x"),
            ("?y", "http://u:p@a.example:81/b/c/d;p?y"),
            ("../g", "http://u:p@a.example:81/b/g"),
            ("../../../g", "http://u:p@a.example:81/g"),
            ("..", "http://u:p@a.example:81/b/"),
            (".", "http://u:p@a.example:81/b/c/"),
            ("g:h", "g:h"),
            ("./g:h", "http://u:p@a.example:81/b/c/g:h"),
        ] {
            assert_eq!(resolve(url, location).unwrap(), resolved, "{location}");
        }
    }

    /// Each hop gets what is left of the time for the whole fetch, so a hop after the deadline is not even tried.
    #[test]
    fn no_request_is_sent_after_the_deadline() {
        let fetcher = HttpFetcher::for_base_url("http://127.0.0.1:1")
            .build()
            .unwrap();
        let url = "http://127.0.0.1:1/ff.json";

        let refused = fetcher.send(url, url, &Vec::new(), Some(Instant::now()));

        let expected = Error::Fetch(format!("cannot fetch {url}: timeout"));
        assert_eq!(refused.unwrap_err(), expected);
    }

    #[test]
    fn origin_is_scheme_host_and_port() {
        let url = "https://a.example/x";
        assert!(same_origin(url, "https://A.example:443/y?z"));
        assert!(!same_origin(url, "http://a.example/x"));
        assert!(!same_origin(url, "https://a.example:8443/x"));
        assert!(!same_origin(url, "https://b.example/x"));
    }
}
