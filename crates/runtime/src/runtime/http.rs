//! Affordance's one HTTP client, as a browser has one network stack under every request it makes.
//! Model calls (token-id servers and hosted APIs alike) and an app's `fetch` all go through it:
//! one connection pool, one TLS implementation, one policy for certificates and proxies. HTTP/1.1
//! is read and written by hyper; `http/client.rs` makes the connections and keeps them.
//!
//! - **TLS** is rustls. A server's certificate must chain to a root the operating system trusts or
//!   to the Mozilla roots, so a company's own certificate authority works as it does in a browser,
//!   and a minimal container with no certificate store still reaches public servers.
//! - **Proxies** come from the environment (`HTTPS_PROXY`, `http_proxy`, `ALL_PROXY`, `NO_PROXY`),
//!   as curl reads them. Loopback addresses never go through a proxy.
//! - **Connections** are kept alive and pooled per host; an idle one is closed after 4 s (servers
//!   close idle ones at 5). A request that finds its pooled connection closed by the server before
//!   sending anything is sent again on a new one. Redirects are not followed and nothing else is
//!   retried here: callers decide, from the kind of failure.
//! - **Bounds**, as a browser bounds what it reads: a response body (or one stream event) of at
//!   most `BODY_MAX` bytes, the first `ERROR_BODY_MAX` bytes of a failure's body, a response
//!   head of at most 100 header fields (hyper's limits), and no more than 1 MiB read ahead of
//!   the caller. A misbehaving server fails its own request with a protocol error (not retried)
//!   and never makes the process that hosts every agent allocate what it sends.
//! - **Time**: a non-streaming request has one deadline for the whole exchange; a stream bounds
//!   each wait for data.
//! - **Cancellation** drops the request, which closes its connection: a model server stops
//!   generating for a client that went away.
//! - **Errors** name what failed, never the server's address: they reach journals and traces.
//!
//! The network runs on a small shared I/O runtime. Parsing, and every callback a caller passes,
//! run on the caller's own thread.
use super::cancel::CancelToken;
use serde_json::Value as J;
use std::time::{Duration, Instant};

/// Why a request failed, which decides whether sending it again can help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Before the request was sent (no address, a refused or timed-out connect): the server holds
    /// nothing of it.
    Unsent,
    /// The exchange broke after it was sent: closed, reset, timed out, stalled or cancelled.
    Transport,
    /// The server answered with this status (not 200).
    Status(u16),
    /// The answer broke the protocol or a bound, or the request could not be formed: sending it
    /// again will not change it.
    Protocol,
}

/// A failed request: what kind of failure, and a message that names what failed (never the
/// server's address).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpError {
    /// The kind of failure.
    pub failure: Failure,
    /// What failed.
    pub message: String,
    /// The `Retry-After` header of a response that failed with a status, as the server wrote it.
    pub retry_after: Option<String>,
}

impl HttpError {
    /// A failure of the given kind.
    pub fn new(failure: Failure, message: impl Into<String>) -> Self {
        HttpError {
            failure,
            message: message.into(),
            retry_after: None,
        }
    }
    /// The connection failed or was cut.
    pub fn transport(message: impl Into<String>) -> Self {
        Self::new(Failure::Transport, message)
    }
    /// The server answered with something that is not the protocol.
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(Failure::Protocol, message)
    }
    /// The HTTP status the server answered with, if it answered with one.
    pub fn status(&self) -> Option<u16> {
        match self.failure {
            Failure::Status(s) => Some(s),
            _ => None,
        }
    }
    /// Whether the failure may pass: a broken exchange, an unsent request, 429 or a 5xx.
    pub fn transient(&self) -> bool {
        match self.failure {
            Failure::Unsent | Failure::Transport => true,
            Failure::Status(s) => status_may_pass(s),
            Failure::Protocol => false,
        }
    }
    /// The same failure with its message rewritten (a prefix, a redaction).
    pub fn map(self, f: impl FnOnce(String) -> String) -> Self {
        HttpError {
            failure: self.failure,
            message: f(self.message),
            retry_after: self.retry_after,
        }
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<HttpError> for String {
    fn from(e: HttpError) -> String {
        e.message
    }
}

/// Captures and traces record a failure as its message.
impl serde::Serialize for HttpError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.message)
    }
}

/// An HTTP status that a later try may not get: the server is busy (429) or failing (5xx). The
/// one statement of that rule, for every client's retries and every error's `transient`.
pub fn status_may_pass(status: u16) -> bool {
    status == 429 || status >= 500
}

/// A response body (a non-streaming reply), or one event of a stream: generous (a 100k-token
/// reply is a few MiB of JSON), and still a bound.
pub const BODY_MAX: usize = 64 << 20;
/// What is read of a failure's body: it only goes into an error message.
pub const ERROR_BODY_MAX: usize = 8 << 10;

/// The prefix of an error from before the request was sent (no address, a refused or timed-out
/// connect): the server holds nothing of it.
#[cfg_attr(not(feature = "http"), allow(dead_code))]
const UNSENT: &str = "unreachable: ";

fn over(what: &str, max: usize) -> HttpError {
    HttpError::protocol(format!("ProtocolError: {what} over {max} bytes"))
}

fn cancelled(cancel: &CancelToken) -> HttpError {
    HttpError::transport(format!("cancelled: {}", cancel.reason()))
}

/// The error of a request out of time: past its deadline, or (a stream) waiting too long for `what`.
#[cfg_attr(not(feature = "http"), allow(dead_code))]
fn late(timeout: Duration, deadline: Option<Instant>, what: &str) -> HttpError {
    HttpError::transport(if deadline.is_some() {
        format!("timed out: no complete response in {}s", timeout.as_secs_f64())
    } else {
        format!("stalled: no {what} for {}s", timeout.as_secs_f64())
    })
}

/// A request to send: method, URL, headers and body.
pub struct Request<'a> {
    /// `GET` or `POST`.
    pub method: &'a str,
    /// An `http://` or `https://` URL.
    pub url: &'a str,
    /// Header fields, in order.
    pub headers: &'a [(&'a str, String)],
    /// The body (empty for none).
    pub body: Vec<u8>,
}

/// How long a request may take: `timeout` for the whole exchange (`whole`), or for each wait for
/// data (a stream). An exchange with one deadline may also bound each wait for a piece of its
/// body (`between`).
#[derive(Clone, Copy)]
pub struct Timing {
    /// The limit.
    pub timeout: Duration,
    /// It bounds the whole exchange, not each wait.
    pub whole: bool,
    /// With `whole`: the longest wait for the next piece of the body.
    pub between: Option<Duration>,
}

impl Timing {
    /// One deadline for the whole exchange.
    pub fn deadline(timeout: Duration) -> Self {
        Timing {
            timeout,
            whole: true,
            between: None,
        }
    }
    /// A limit on each wait for data.
    pub fn stall(timeout: Duration) -> Self {
        Timing {
            timeout,
            whole: false,
            between: None,
        }
    }
    /// This timing, with each wait for a piece of the body bounded as well.
    pub fn between(mut self, stall: Option<Duration>) -> Self {
        self.between = stall;
        self
    }
}

/// An exchange in progress: the response's status and headers have arrived; its body is read
/// with `body` or `events`. Dropping it before the body's end closes the connection.
pub struct Exchange {
    /// The response's status.
    pub status: u16,
    /// Its header fields, names in lowercase.
    pub headers: Vec<(String, String)>,
    /// The reason phrase the server sent with its status (`Not Found`), if any.
    pub reason: Option<String>,
    length: Option<u64>,
    #[cfg(feature = "http")]
    inner: net::Body,
    timing: Timing,
    deadline: Option<Instant>,
    cancel: CancelToken,
}

impl Exchange {
    /// The first value of header `name` (lowercase).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The next piece of the body; None at its end.
    pub fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, HttpError> {
        self.chunk("response")
    }

    fn chunk(&mut self, what: &str) -> Result<Option<Vec<u8>>, HttpError> {
        let left = self.deadline.map(|d| d.saturating_duration_since(Instant::now()));
        // The wait that ends first, and the limit it is: the whole exchange's, or one wait's.
        let (wait, timeout, deadline) = match (left, self.timing.between) {
            (Some(left), Some(stall)) if stall < left => (stall, stall, None),
            (Some(left), _) => (left, self.timing.timeout, self.deadline),
            (None, _) => (self.timing.timeout, self.timing.timeout, None),
        };
        #[cfg(feature = "http")]
        {
            self.inner.next(wait, &self.cancel, || late(timeout, deadline, what))
        }
        #[cfg(not(feature = "http"))]
        {
            let _ = (wait, timeout, deadline, what, &self.cancel);
            Ok(None)
        }
    }

    /// The whole body, at most `max` bytes: over it, a protocol error for a success, and the body
    /// cut at `max` for a failure (it only goes into an error message).
    pub fn body(mut self, max: usize) -> Result<Vec<u8>, HttpError> {
        let success = (200..300).contains(&self.status);
        if success && self.length.is_some_and(|n| n > max as u64) {
            return Err(over("response body", max));
        }
        let mut data = vec![];
        while let Some(piece) = self.chunk("response")? {
            if data.len() + piece.len() > max {
                if success {
                    return Err(over("response body", max));
                }
                data.extend_from_slice(&piece[..max - data.len()]);
                return Ok(data);
            }
            data.extend_from_slice(&piece);
        }
        Ok(data)
    }

    /// Read the body as server-sent events, calling `on_event(name, data)` for each (`name` is
    /// `message` unless the event names itself). Chunk boundaries and event boundaries are
    /// independent. Returning false stops reading and closes the connection.
    pub fn events(self, on_event: impl FnMut(&str, &str) -> Result<bool, HttpError>) -> Result<(), HttpError> {
        self.events_until(&std::cell::Cell::new(false), on_event)
    }

    /// `events`, for a stream that says when it is over (`[DONE]`): once `on_event` sets `over`,
    /// what is left of the body is read to its end, for a moment, and nothing in it is an error.
    /// The body's end is what returns the connection to the pool; a response dropped at its last
    /// event, with the body's end still on its way, closes the connection instead, and the next
    /// call pays for a new one.
    pub fn events_until(
        mut self,
        over: &std::cell::Cell<bool>,
        mut on_event: impl FnMut(&str, &str) -> Result<bool, HttpError>,
    ) -> Result<(), HttpError> {
        let mut parser = SseParser::default();
        loop {
            // A body with no length that is not chunked ends when the server closes the
            // connection: there is nothing to keep, so nothing to wait for.
            let framed = self.length.is_some()
                || self
                    .header("transfer-encoding")
                    .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
            if over.get() && !framed {
                return Ok(());
            }
            if over.get() {
                let until = Instant::now() + Duration::from_millis(250);
                while let Ok(Some(_)) = self.chunk_within(until.saturating_duration_since(Instant::now())) {}
                return Ok(());
            }
            let piece = self.chunk("data")?;
            let end = piece.is_none();
            if !parser.feed(&piece.unwrap_or_default(), end, &mut on_event)? {
                return Ok(());
            }
            // A success with no events and other text is not an event stream (an HTML page from a
            // wrong base URL or a login portal, a JSON body): it breaks the protocol, as the same
            // body does unstreamed. Only whitespace is a stream that ended early.
            // Its text is not quoted: a gateway's page may echo the request's credentials.
            if end && !parser.seen && !parser.stray.is_empty() {
                let kind = self.header("content-type").unwrap_or("no content type").to_string();
                return Err(HttpError::protocol(format!(
                    "the response is not an event stream ({kind})"
                )));
            }
            if end {
                return Ok(());
            }
        }
    }

    /// The next piece of the body if it comes within `wait`.
    fn chunk_within(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, HttpError> {
        #[cfg(feature = "http")]
        {
            self.inner
                .next(wait, &self.cancel, || HttpError::transport("the body did not end"))
        }
        #[cfg(not(feature = "http"))]
        {
            let _ = wait;
            Ok(None)
        }
    }
}

/// Server-sent events from the bytes of a stream, however they are cut into pieces: `event:`
/// names one (`message` otherwise), `data:` lines are its data, a blank line ends it. The one
/// parser: a live response and a recorded stream in a test go through it.
#[derive(Default)]
pub struct SseParser {
    /// Whether any event was completed.
    pub seen: bool,
    /// The start of the first text that is not event-stream syntax (an HTML page, a JSON body),
    /// kept to say what came instead of events.
    pub stray: String,
    pending: Vec<u8>,
    /// Where the search for the next line end resumes: bytes before it hold none.
    searched: usize,
    name: String,
    data: String,
}

impl SseParser {
    /// Take more of the stream (`end`: there is no more). Calls `on_event(name, data)` for each
    /// event completed; false from it stops the stream, and this returns false.
    pub fn feed(
        &mut self,
        piece: &[u8],
        end: bool,
        on_event: &mut impl FnMut(&str, &str) -> Result<bool, HttpError>,
    ) -> Result<bool, HttpError> {
        self.pending.extend_from_slice(piece);
        let mut from = 0;
        loop {
            // Every complete line; at the end, the rest as a last line.
            let (line_end, cut) = match self.pending[self.searched.max(from)..].iter().position(|b| *b == b'\n') {
                Some(i) => (self.searched.max(from) + i + 1, false),
                None if end && from < self.pending.len() => (self.pending.len(), true),
                None => break,
            };
            // The stream's last line, with no end, may be cut anywhere (inside a character, inside
            // a field's name): one that is not UTF-8 is a stream that broke, not a protocol error.
            let line = match std::str::from_utf8(&self.pending[from..line_end]) {
                Ok(line) => line.trim_end_matches(['\r', '\n']),
                // Cut inside a character (the bytes end early): the event it belonged to goes too.
                Err(e) if cut && e.error_len().is_none() => {
                    from = line_end;
                    self.data.clear();
                    break;
                }
                Err(_) => return Err(HttpError::protocol("event stream is not UTF-8")),
            };
            (from, self.searched) = (line_end, line_end);
            let field = |f: &str| line.starts_with(f);
            if self.stray.is_empty()
                && !(cut && ["data:", "event:", "id:", "retry:"].iter().any(|f| f.starts_with(line)))
                && !line.trim().is_empty()
                && !(field("data:") || field("event:") || field("id:") || field("retry:") || field(":"))
            {
                self.stray = line.chars().take(300).collect();
            }
            if line.is_empty() {
                if !self.data.is_empty() {
                    self.seen = true;
                    let event = if self.name.is_empty() { "message" } else { &self.name };
                    if !on_event(event, self.data.trim_end_matches('\n'))? {
                        return Ok(false);
                    }
                }
                self.name.clear();
                self.data.clear();
            } else if let Some(value) = line.strip_prefix("data:") {
                let value = value.strip_prefix(' ').unwrap_or(value);
                if self.data.len() + value.len() > BODY_MAX {
                    return Err(over("event", BODY_MAX));
                }
                self.data.push_str(value);
                self.data.push('\n');
            } else if let Some(value) = line.strip_prefix("event:") {
                self.name = value.trim().to_string();
            }
        }
        // What is left is the start of a line still arriving: kept, and not searched again.
        self.pending.drain(..from);
        self.searched = self.pending.len();
        if self.pending.len() > BODY_MAX {
            return Err(over("event stream line", BODY_MAX));
        }
        // An event the stream ended in the middle of (no blank line after it) is dropped, as the
        // event-stream standard says, unless it is a whole JSON value (a server that ends its last
        // event at the stream's end): cut JSON is a stream that broke, not a malformed reply.
        let data = self.data.trim_end_matches('\n');
        if end && !data.is_empty() && (data == "[DONE]" || serde_json::from_str::<serde::de::IgnoredAny>(data).is_ok())
        {
            self.seen = true;
            let event = if self.name.is_empty() { "message" } else { &self.name };
            on_event(event, data)?;
        }
        Ok(true)
    }
}

/// What a server answered, for an error message: without the credential the request carried, which a
/// gateway may put in its page.
fn without_key(answer: &str, headers: &[(&str, String)]) -> String {
    super::model::redact_credentials(answer.to_string(), headers)
}

/// The start of what a server answered. The credential is taken out before the cut, which could leave
/// a part of it that no later search would find.
fn quoted(answer: &str, headers: &[(&str, String)]) -> String {
    without_key(answer, headers).chars().take(300).collect()
}

/// Send `request` and wait for the response's status and headers.
pub fn exchange(request: Request<'_>, timing: Timing, cancel: &CancelToken) -> Result<Exchange, HttpError> {
    if cancel.is_cancelled() {
        return Err(cancelled(cancel));
    }
    let deadline = timing.whole.then(|| super::host::after(timing.timeout));
    #[cfg(feature = "http")]
    {
        let net::Head {
            status,
            headers,
            reason,
            length,
            body: inner,
        } = net::send(request, timing, deadline, cancel)?;
        Ok(Exchange {
            status,
            headers,
            reason,
            length,
            inner,
            timing,
            deadline,
            cancel: cancel.clone(),
        })
    }
    #[cfg(not(feature = "http"))]
    {
        let _ = (request, deadline);
        Err(HttpError::new(
            Failure::Unsent,
            "network requests need Affordance built with the http feature",
        ))
    }
}

/// POST a JSON body; return the HTTP status and decoded JSON. A failure's body need not be JSON
/// (a proxy's 401, a 502 page): it comes back as a string, and its status decides what follows.
/// `timeout` bounds the whole request, from connecting to the body's last byte.
pub fn post_json(
    url: &str,
    payload: &[u8],
    headers: &[(&str, String)],
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(u16, J), HttpError> {
    post_json_asked(url, payload, headers, timeout, cancel).map(|(status, json, _)| (status, json))
}

/// `post_json`, with the response's `Retry-After` header as the server wrote it.
pub fn post_json_asked(
    url: &str,
    payload: &[u8],
    headers: &[(&str, String)],
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(u16, J, Option<String>), HttpError> {
    json_request_with_head("POST", url, payload.to_vec(), headers, timeout, cancel, |_| {})
}

/// `post_json_asked`, invoking `on_head` as soon as HTTP status and headers arrive (before
/// reading the body, so response metadata and 429 cooldowns are recorded even on body failure).
pub(crate) fn post_json_with_head(
    url: &str,
    payload: &[u8],
    headers: &[(&str, String)],
    timeout: Duration,
    cancel: &CancelToken,
    on_head: impl FnMut(&Exchange),
) -> Result<(u16, J, Option<String>), HttpError> {
    json_request_with_head("POST", url, payload.to_vec(), headers, timeout, cancel, on_head)
}

/// GET a JSON resource (a server's `/v1/models`); the answer is read as `post_json` reads it.
pub fn get_json(
    url: &str,
    headers: &[(&str, String)],
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(u16, J), HttpError> {
    json_request_with_head("GET", url, vec![], headers, timeout, cancel, |_| {}).map(|(status, json, _)| (status, json))
}

fn json_request_with_head(
    method: &str,
    url: &str,
    body: Vec<u8>,
    headers: &[(&str, String)],
    timeout: Duration,
    cancel: &CancelToken,
    mut on_head: impl FnMut(&Exchange),
) -> Result<(u16, J, Option<String>), HttpError> {
    let mut fields: Vec<(&str, String)> = vec![];
    if method == "POST" {
        fields.push(("Content-Type", "application/json".into()));
    }
    fields.extend(headers.iter().cloned());
    let request = Request {
        method,
        url,
        headers: &fields,
        body,
    };
    let response = exchange(request, Timing::deadline(timeout), cancel)?;
    on_head(&response);
    let status = response.status;
    let retry_after = response.header("retry-after").map(str::to_string);
    let data = response.body(if status == 200 { BODY_MAX } else { ERROR_BODY_MAX })?;
    let text = || quoted(&String::from_utf8_lossy(&data), headers);
    let json = match serde_json::from_slice(&data) {
        Ok(json) => json,
        Err(_) if status != 200 => J::String(String::from_utf8_lossy(&data).into_owned()),
        // A body of only whitespace is no answer: a gateway that sent keep-alive newlines while it
        // waited, then ended the response when its upstream dropped. The exchange failed (it may
        // pass on another attempt). Any other body that is not JSON breaks the protocol.
        Err(e) if data.iter().all(u8::is_ascii_whitespace) => {
            return Err(HttpError::new(
                Failure::Transport,
                format!("HTTP {status}, response has no JSON, only whitespace ({e})"),
            ));
        }
        Err(e) => {
            return Err(HttpError::protocol(format!(
                "HTTP {status}, response is not JSON ({e}): {}",
                text()
            )));
        }
    };
    Ok((status, json, retry_after))
}

/// POST JSON and stream SSE data events, each decoded as JSON, until `[DONE]` or the end.
/// Returning false from `on_event` closes the request to stop generation. `stall` bounds each
/// wait for data.
pub fn post_sse(
    url: &str,
    payload: &[u8],
    headers: &[(&str, String)],
    stall: Duration,
    cancel: &CancelToken,
    on_event: impl FnMut(J) -> Result<bool, HttpError>,
) -> Result<(), HttpError> {
    post_sse_with_head(url, payload, headers, stall, cancel, |_| {}, on_event)
}

/// `post_sse`, invoking `on_head` as soon as HTTP status and headers arrive (before reading
/// an error body or the SSE stream).
pub(crate) fn post_sse_with_head(
    url: &str,
    payload: &[u8],
    headers: &[(&str, String)],
    stall: Duration,
    cancel: &CancelToken,
    mut on_head: impl FnMut(&Exchange),
    mut on_event: impl FnMut(J) -> Result<bool, HttpError>,
) -> Result<(), HttpError> {
    let mut fields: Vec<(&str, String)> = vec![
        ("Content-Type", "application/json".into()),
        ("Accept", "text/event-stream".into()),
    ];
    fields.extend(headers.iter().cloned());
    let request = Request {
        method: "POST",
        url,
        headers: &fields,
        body: payload.to_vec(),
    };
    let response = exchange(request, Timing::stall(stall), cancel)?;
    on_head(&response);
    let status = response.status;
    if status != 200 {
        let retry_after = response.header("retry-after").map(str::to_string);
        let rest = response.body(ERROR_BODY_MAX)?;
        let mut error = HttpError::new(
            Failure::Status(status),
            format!(
                "HTTP {status}: {}",
                without_key(&String::from_utf8_lossy(&rest), headers).trim()
            ),
        );
        error.retry_after = retry_after;
        return Err(error);
    }
    let over = std::cell::Cell::new(false);
    response.events_until(&over, |_, data| {
        if data == "[DONE]" {
            over.set(true);
            return Ok(true);
        }
        let event = serde_json::from_str(data)
            .map_err(|e| HttpError::protocol(format!("bad event ({e}): {}", quoted(data, headers))))?;
        on_event(event)
    })
}

/// A JSON object whose first field is a token-id array, written straight to bytes (no JSON value
/// per id: a 100k-token prompt is one pass of integer formatting), then `rest`'s fields.
pub fn ids_body(key: &str, ids: &[u32], rest: &J) -> Vec<u8> {
    let mut out = Vec::with_capacity(ids.len() * 7 + 512);
    out.extend_from_slice(b"{");
    serde_json::to_writer(&mut out, key).unwrap();
    out.extend_from_slice(b":[");
    let mut buf = itoa::Buffer::new();
    for (i, t) in ids.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(buf.format(*t).as_bytes());
    }
    out.push(b']');
    for (k, v) in rest.as_object().into_iter().flatten() {
        out.push(b',');
        serde_json::to_writer(&mut out, k).unwrap();
        out.push(b':');
        serde_json::to_writer(&mut out, v).unwrap();
    }
    out.push(b'}');
    out
}

#[cfg(feature = "http")]
mod client;
#[cfg(all(test, feature = "http"))]
mod pool_tests;
#[cfg(feature = "http")]
mod proxy;

/// The network itself: the shared client and the I/O runtime it runs on.
#[cfg(feature = "http")]
mod net {
    use super::client::{Client, Failed};
    use super::{CancelToken, Failure, HttpError, Request, Timing, UNSENT, cancelled, late};
    use crate::url::{BadUrl, Url};
    use hyper::Method;
    use hyper::header::{HeaderMap, HeaderName, HeaderValue};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    /// What the I/O task hands the caller: the body's pieces, then its end or a failure.
    enum Piece {
        Data(bytes::Bytes),
        End,
        Failed(HttpError),
    }

    /// How far the I/O task reads ahead of its caller: a server that floods a response is read
    /// no further than the caller asked, plus this.
    const READ_AHEAD: usize = 1 << 20;

    /// The body of a response being read on the I/O runtime.
    pub(super) struct Body {
        pieces: Receiver<Piece>,
        /// Bytes handed over and not yet taken, and the wake-up for a task waiting on them.
        queued: Arc<(AtomicUsize, tokio::sync::Notify)>,
        task: tokio::task::AbortHandle,
        done: bool,
    }

    impl Drop for Body {
        fn drop(&mut self) {
            // Dropping the response before its end closes the connection.
            self.task.abort();
        }
    }

    impl Body {
        pub(super) fn next(
            &mut self,
            wait: Duration,
            cancel: &CancelToken,
            late: impl FnOnce() -> HttpError,
        ) -> Result<Option<Vec<u8>>, HttpError> {
            if self.done {
                return Ok(None);
            }
            // A caller that was cancelled, or has no time left, gets nothing more, also of what has
            // already arrived.
            if cancel.is_cancelled() {
                return Err(cancelled(cancel));
            }
            if wait.is_zero() {
                return Err(late());
            }
            match self.pieces.recv_timeout(wait) {
                Ok(Piece::Data(b)) => {
                    self.queued.0.fetch_sub(b.len(), Ordering::SeqCst);
                    self.queued.1.notify_one();
                    Ok(Some(b.to_vec()))
                }
                Ok(Piece::End) => {
                    self.done = true;
                    Ok(None)
                }
                Ok(Piece::Failed(e)) => Err(e),
                Err(_) if cancel.is_cancelled() => Err(cancelled(cancel)),
                Err(RecvTimeoutError::Timeout) => Err(late()),
                Err(RecvTimeoutError::Disconnected) => Err(HttpError::transport("the connection closed")),
            }
        }
    }

    struct Net {
        runtime: tokio::runtime::Runtime,
        client: Arc<Client>,
    }

    fn net() -> Result<&'static Net, HttpError> {
        static NET: OnceLock<Result<Net, String>> = OnceLock::new();
        NET.get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("affordance-net")
                .enable_all()
                .build()
                .map_err(|e| format!("cannot start the network: {e}"))?;
            let client = Arc::new(Client::new(|name| std::env::var(name).ok())?);
            Ok(Net { runtime, client })
        })
        .as_ref()
        .map_err(|e| HttpError::new(Failure::Unsent, e.clone()))
    }

    /// How many idle connections to the server of `url` are kept.
    #[cfg(test)]
    pub(super) fn idle(url: &str) -> usize {
        net().unwrap().client.idle(&Url::parse(url).unwrap())
    }

    /// What failed, without the server's address, and whether the request was sent.
    pub(super) fn failure(failed: Failed) -> HttpError {
        let (error, unsent): (&(dyn std::error::Error + 'static), bool) = match &failed {
            Failed::Connect(e) => (&**e, true),
            Failed::Exchange(e) => (e, false),
            Failed::Request(what) => return HttpError::protocol(format!("invalid request: {what}")),
            Failed::Proxy(what) => return HttpError::protocol(what.clone()),
        };
        let causes: Vec<String> = std::iter::successors(Some(error), |e| e.source())
            .map(|e| e.to_string())
            .collect();
        let detail = causes.last().cloned().unwrap_or_default();
        let any = |text: &str| causes.iter().any(|c| c.contains(text));
        if any("not valid for name") {
            // The text goes on with the server's name and the names in its certificate.
            HttpError::protocol("TLS: the server's certificate is not for the host of the URL")
        } else if any("certificate") || any("InvalidContentType") || any("received corrupt message") {
            HttpError::protocol(format!("TLS: {detail}"))
        } else if unsent {
            HttpError::new(Failure::Unsent, format!("{UNSENT}{detail}"))
        } else if any("message head is too large") || any("too many headers") {
            HttpError::protocol(
                "ProtocolError: response head too large (over 100 header fields, or a header over the read buffer)",
            )
        } else {
            HttpError::transport(detail)
        }
    }

    /// A response's head, and its body to read.
    pub(super) struct Head {
        pub(super) status: u16,
        pub(super) headers: Vec<(String, String)>,
        pub(super) reason: Option<String>,
        pub(super) length: Option<u64>,
        pub(super) body: Body,
    }
    type Received = (u16, Vec<(String, String)>, Option<String>, Option<u64>);

    pub(super) fn send(
        request: Request<'_>,
        timing: Timing,
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<Head, HttpError> {
        let net = net()?;
        let method = Method::from_bytes(request.method.as_bytes())
            .map_err(|_| HttpError::protocol("invalid request: method"))?;
        let url = Url::parse(request.url).map_err(|e| {
            HttpError::protocol(match e {
                BadUrl::Syntax => "invalid request: URL",
                BadUrl::Scheme => "invalid request: only http:// and https:// URLs",
                BadUrl::Unicode => "invalid request: the host of a URL is written in ASCII, in its xn-- form",
            })
        })?;
        // A field name goes on the wire once: a sender must not repeat a singleton field such as
        // Content-Type (RFC 9110, 5.3), and strict servers refuse a request that does.
        let mut fields = HeaderMap::new();
        for (name, value) in request.headers {
            let field = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| HttpError::protocol(format!("invalid request: header name {name}")))?;
            let value = HeaderValue::from_str(value)
                .map_err(|_| HttpError::protocol(format!("invalid request: the value of header {name}")))?;
            if fields.insert(field, value).is_some() {
                return Err(HttpError::protocol(format!(
                    "invalid request: header {name} given twice"
                )));
            }
        }
        let (head_tx, head_rx) = channel::<Result<Received, HttpError>>();
        let (piece_tx, pieces) = channel::<Piece>();
        let queued = Arc::new((AtomicUsize::new(0), tokio::sync::Notify::new()));
        let counted = queued.clone();
        let client = net.client.clone();
        let task = net.runtime.spawn(async move {
            let mut reply = match client.send(url, method, fields, request.body).await {
                Ok(reply) => reply,
                Err(e) => {
                    let _ = head_tx.send(Err(failure(e)));
                    return;
                }
            };
            let response = &reply.response;
            let headers = response
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let length = hyper::body::Body::size_hint(response.body()).exact();
            let reason = response
                .extensions()
                .get::<hyper::ext::ReasonPhrase>()
                .map(|r| r.as_bytes().iter().map(|b| char::from(*b)).collect());
            if head_tx
                .send(Ok((response.status().as_u16(), headers, reason, length)))
                .is_err()
            {
                return;
            }
            loop {
                // Wait while the caller is behind: what it has not taken stays in the socket.
                loop {
                    let woken = counted.1.notified();
                    if counted.0.load(Ordering::SeqCst) <= READ_AHEAD {
                        break;
                    }
                    woken.await;
                }
                match reply.chunk().await {
                    Ok(Some(b)) => {
                        counted.0.fetch_add(b.len(), Ordering::SeqCst);
                        if piece_tx.send(Piece::Data(b)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {
                        // The connection reaches the pool before the caller sends its next request.
                        reply.keep().await;
                        let _ = piece_tx.send(Piece::End);
                        return;
                    }
                    Err(e) => {
                        let _ = piece_tx.send(Piece::Failed(failure(Failed::Exchange(e))));
                        return;
                    }
                }
            }
        });
        let abort = task.abort_handle();
        let on_cancel = abort.clone();
        cancel.on_cancel(move || on_cancel.abort());
        let body = Body {
            pieces,
            queued,
            task: abort,
            done: false,
        };
        let wait = deadline.map_or(timing.timeout, |d| d.saturating_duration_since(Instant::now()));
        match head_rx.recv_timeout(wait) {
            Ok(Ok((status, headers, reason, length))) => Ok(Head {
                status,
                headers,
                reason,
                length,
                body,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) if cancel.is_cancelled() => Err(cancelled(cancel)),
            Err(RecvTimeoutError::Timeout) => Err(late(timing.timeout, deadline, "response")),
            Err(RecvTimeoutError::Disconnected) => Err(HttpError::transport("the connection closed")),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_body_is_the_json_of_the_object() {
        let rest = serde_json::json!({"sampling_params": {"max_new_tokens": 8, "stop_token_ids": [2]}, "stream": true, "rid": "r\"1"});
        let raw = super::ids_body("input_ids", &[0, 7, 4294967295], &rest);
        let mut want = serde_json::json!({"input_ids": [0, 7, 4294967295u32]});
        for (k, v) in rest.as_object().unwrap() {
            want[k] = v.clone();
        }
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&raw).unwrap(), want);
    }

    /// A repeated field (two Content-Type lines) makes a strict server refuse the request, so the
    /// client refuses to send one, whichever layer added the second.
    #[test]
    #[cfg(feature = "http")]
    fn a_header_given_twice_is_refused_before_anything_is_sent() {
        use super::{CancelToken, Failure, Request, Timing, exchange};
        let headers = [
            ("Content-Type", "application/json".to_string()),
            ("content-type", "application/json".to_string()),
        ];
        let request = Request {
            method: "POST",
            url: "http://127.0.0.1:9/",
            headers: &headers,
            body: vec![],
        };
        let timing = Timing::deadline(std::time::Duration::from_secs(1));
        let error = exchange(request, timing, &CancelToken::new()).err().unwrap();
        assert_eq!(error.failure, Failure::Protocol);
        assert_eq!(error.message, "invalid request: header content-type given twice");
    }

    /// A request cancelled while it waits for a response is reported cancelled, not as the
    /// server closing the connection; and no error names the server's address.
    #[cfg(feature = "http")]
    #[test]
    fn a_cancelled_request_is_cancelled_not_closed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // The request is cancelled once the server holds its connection, however long the
        // client took to start (its first use loads the system's certificates).
        let token = super::CancelToken::new();
        let t = token.clone();
        let held = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            t.cancel("the run is closing");
            std::thread::sleep(std::time::Duration::from_millis(700));
            drop(s)
        });
        let url = format!("http://127.0.0.1:{port}/generate");
        let e = super::post_json(&url, b"{}", &[], std::time::Duration::from_secs(5), &token).unwrap_err();
        assert_eq!(e.message, "cancelled: the run is closing");
        held.join().unwrap();
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let e = super::post_json(
            &format!("http://127.0.0.1:{closed}/generate"),
            b"{}",
            &[],
            std::time::Duration::from_secs(2),
            &super::CancelToken::new(),
        )
        .unwrap_err();
        assert_eq!(e.failure, super::Failure::Unsent);
        assert!(
            !e.message.contains("127.0.0.1") && !e.message.contains(&closed.to_string()),
            "{e}"
        );
    }

    /// A server that answers the TLS handshake with plain HTTP fails as a protocol error: sending
    /// again will not help.
    #[cfg(feature = "http")]
    #[test]
    fn a_failed_tls_handshake_is_not_retried() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = s.read(&mut [0; 512]);
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        });
        let e = super::get_json(
            &format!("https://127.0.0.1:{port}/v1/models"),
            &[],
            std::time::Duration::from_secs(5),
            &super::CancelToken::new(),
        )
        .unwrap_err();
        assert_eq!(e.failure, super::Failure::Protocol, "{e}");
        assert!(e.message.starts_with("TLS: "), "{e}");
        server.join().unwrap();
    }

    /// A 200 whose body ends before its JSON does (a gateway's keep-alive newlines, then the
    /// connection closed) is a broken exchange, tried again; a complete body that is not JSON
    /// breaks the protocol.
    #[test]
    fn a_cut_json_body_is_a_broken_exchange() {
        use std::io::{Read, Write};
        for (body, failure) in [
            ("\n\n\n", super::Failure::Transport),
            ("not json", super::Failure::Protocol),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let _ = s.read(&mut [0; 4096]);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
            });
            let e = super::get_json(
                &format!("http://127.0.0.1:{port}/v1/models"),
                &[],
                std::time::Duration::from_secs(5),
                &super::CancelToken::new(),
            )
            .unwrap_err();
            assert_eq!(e.failure, failure, "{body:?}: {e}");
            server.join().unwrap();
        }
    }

    /// A real hosted server over TLS (needs the network): `cargo test -- --ignored https_reaches`.
    #[cfg(feature = "http")]
    #[test]
    #[ignore]
    fn https_reaches_a_hosted_server() {
        let (status, body) = super::get_json(
            "https://api.github.com/",
            &[("User-Instance", "affordance-test".into())],
            std::time::Duration::from_secs(20),
            &super::CancelToken::new(),
        )
        .unwrap();
        assert_eq!(status, 200, "{body}");
        assert!(body["current_user_url"].is_string(), "{body}");
    }

    /// rustls writes the server's name, and the names in its certificate, into this error.
    #[cfg(feature = "http")]
    #[test]
    fn a_certificate_for_another_host_is_a_failure_that_names_neither() {
        use rustls::CertificateError::NotValidForNameContext;
        let wrong_name = NotValidForNameContext {
            expected: "model.example".try_into().unwrap(),
            presented: vec!["DnsName(\"other.example\")".into()],
        };
        let e = std::io::Error::other(rustls::Error::InvalidCertificate(wrong_name));
        assert!(e.to_string().contains("model.example"), "{e}");
        let e = super::net::failure(super::client::Failed::Connect(e.into()));
        assert_eq!(e.failure, super::Failure::Protocol);
        assert_eq!(
            e.message,
            "TLS: the server's certificate is not for the host of the URL"
        );
    }
}
