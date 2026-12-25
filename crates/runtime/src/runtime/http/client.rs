//! The connections under `runtime::http`: made (a name's addresses, a proxy, TLS), given requests,
//! and kept for the next request to the same server. HTTP/1.1 on a connection is hyper's, and TLS
//! is rustls with ring.
use super::proxy::{Proxies, Proxy, basic};
use crate::hyper_io::Stream;
use crate::runtime::host::lock;
use crate::url::Url;
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::client::conn::http1;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, Uri};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, ServerName};
use socket2::{SockRef, TcpKeepalive};
use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

/// How long a connection may take to make, with TLS and the way through a proxy.
const CONNECT: Duration = Duration::from_secs(10);
/// How long an idle connection is kept. Servers close idle ones after 5 s.
const IDLE: Duration = Duration::from_secs(4);
/// How many idle connections are kept for one server.
const IDLE_MAX: usize = 1024;
/// How long the addresses of a name's first kind (IPv6 or IPv4) are tried before the other kind is
/// tried beside them.
const HEAD_START: Duration = Duration::from_millis(300);
/// After how long a silent connection is probed, and how long lies between two probes.
const PROBE: Duration = Duration::from_secs(15);
const PROBES: u32 = 3;
/// How long the other end may leave what was sent unacknowledged.
#[cfg(target_os = "linux")]
const UNACKNOWLEDGED: Duration = Duration::from_secs(30);
/// The largest head of a proxy's answer.
const TUNNEL_HEAD: usize = 8 << 10;
/// Some hosted APIs, and the proxies in front of them, refuse a request that names no client.
const AGENT: &str = concat!("affordance/", env!("CARGO_PKG_VERSION"));

type Cause = Box<dyn std::error::Error + Send + Sync>;
type Sender = http1::SendRequest<Whole>;

/// Why a request has no response.
pub(super) enum Failed {
    /// There is no connection to the server: nothing was sent.
    Connect(Cause),
    /// The exchange broke on its connection.
    Exchange(hyper::Error),
    /// The request cannot be written.
    Request(&'static str),
    /// The environment names a proxy for it that cannot be used.
    Proxy(String),
}

/// A request's body, sent whole. An empty one is no body.
pub(super) struct Whole(Option<Bytes>);

impl Body for Whole {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Ready(self.0.take().map(|bytes| Ok(Frame::data(bytes))))
    }
    fn is_end_stream(&self) -> bool {
        self.0.is_none()
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.as_ref().map_or(0, |bytes| bytes.len() as u64))
    }
}

/// What a connection leads to.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Server {
    https: bool,
    host: String,
    port: u16,
}

pub(super) struct Client {
    tls: TlsConnector,
    tls_to_proxy: TlsConnector,
    proxies: Proxies,
    pool: Arc<Pool>,
}

impl Client {
    /// A client that goes through the proxies `var` names, given an environment variable's name.
    pub(super) fn new(var: impl Fn(&str) -> Option<String>) -> Result<Client, String> {
        let roots = roots(rustls_native_certs::load_native_certs().certs)?;
        // An embedder may have chosen another provider for the process.
        let provider = rustls::crypto::CryptoProvider::get_default().cloned();
        let provider = provider.unwrap_or_else(|| Arc::new(rustls::crypto::ring::default_provider()));
        let plain = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("cannot create the HTTP client: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut http1 = plain.clone();
        http1.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Client {
            tls: Arc::new(http1).into(),
            tls_to_proxy: Arc::new(plain).into(),
            proxies: Proxies::from(var),
            pool: Arc::default(),
        })
    }

    /// Sends a request to the server of `url`, and returns when the head of its response has come.
    pub(super) async fn send(
        self: Arc<Client>,
        url: Url,
        method: Method,
        mut headers: HeaderMap,
        body: Vec<u8>,
    ) -> Result<Reply, Failed> {
        let server = Server {
            https: url.https(),
            host: url.host().to_string(),
            port: url.port(),
        };
        let proxy = self.proxies.of(server.https, bare(&server.host));
        let proxy = proxy.map_err(Failed::Proxy)?.cloned();
        // A proxy passes a plain request on, and so it is the proxy that reads its head.
        let passed_on = proxy.as_ref().filter(|_| !server.https);
        for (name, value) in [
            (header::AUTHORIZATION, url.login().map(|login| basic(&login))),
            (header::ACCEPT, Some("*/*".into())),
            (header::USER_AGENT, Some(AGENT.into())),
            (header::PROXY_AUTHORIZATION, passed_on.and_then(|p| p.login.clone())),
            (header::HOST, Some(url.authority())),
        ] {
            // The caller's own field stands.
            if let Some(value) = value.and_then(|v| HeaderValue::from_str(&v).ok()) {
                headers.entry(name).or_insert(value);
            }
        }
        let target = match passed_on {
            Some(_) => format!("http://{}{}", url.authority(), url.target()),
            None => url.target(),
        };
        let mut request = Request::new(Whole(Some(Bytes::from(body)).filter(|b| !b.is_empty())));
        *request.method_mut() = method;
        *request.uri_mut() = Uri::try_from(target).map_err(|_| Failed::Request("URL"))?;
        *request.headers_mut() = headers;
        loop {
            let (mut sender, used) = self.connection(&server, &proxy).await.map_err(Failed::Connect)?;
            match sender.try_send_request(request).await {
                Ok(response) => {
                    return Ok(Reply {
                        response,
                        sender,
                        server,
                        pool: self.pool.clone(),
                    });
                }
                Err(mut e) => match e.take_message() {
                    // The server closed the idle connection before it got anything of the request.
                    Some(unsent) if used => request = unsent,
                    _ => return Err(Failed::Exchange(e.into_error())),
                },
            }
        }
    }

    /// A connection to `server`, and whether it was used before: an idle one, or else the first to
    /// come of a new one and one that another request is done with.
    async fn connection(self: &Arc<Client>, server: &Server, proxy: &Option<Proxy>) -> Result<(Sender, bool), Cause> {
        let mut returned = match self.pool.take(server) {
            Ok(sender) => return Ok((sender, true)),
            Err(returned) => returned,
        };
        let mut made = Box::pin(self.clone().connect(server.clone(), proxy.clone()));
        let first = poll_fn(|cx| match Pin::new(&mut returned).poll(cx) {
            Poll::Ready(Ok(sender)) => Poll::Ready(Ok((sender, true))),
            // The pool drops no request that waits, so this is never `Ready(Err)`.
            _ => made.as_mut().poll(cx).map(|made| made.map(|sender| (sender, false))),
        });
        let first = first.await?;
        if first.1 {
            // The new one is for the next request.
            let (pool, server) = (self.pool.clone(), server.clone());
            tokio::spawn(async move {
                if let Ok(mut sender) = made.await
                    && sender.ready().await.is_ok()
                {
                    pool.put(server, sender);
                }
            });
        }
        Ok(first)
    }

    #[cfg(test)]
    pub(super) fn idle(&self, url: &Url) -> usize {
        let server = Server {
            https: url.https(),
            host: url.host().to_string(),
            port: url.port(),
        };
        lock(&self.pool.0).shelves.get(&server).map_or(0, |s| s.idle.len())
    }

    async fn connect(self: Arc<Client>, server: Server, proxy: Option<Proxy>) -> Result<Sender, Cause> {
        let opened = timeout(CONNECT, self.open(&server, proxy.as_ref())).await;
        let stream = opened.map_err(|_| format!("no connection in {} s", CONNECT.as_secs()))??;
        let (sender, connection) = http1::handshake(Stream(stream)).await?;
        tokio::spawn(connection);
        Ok(sender)
    }

    async fn open(&self, server: &Server, proxy: Option<&Proxy>) -> Result<Box<dyn Duplex>, Cause> {
        let mut stream: Box<dyn Duplex> = match proxy {
            None => Box::new(tcp(&server.host, server.port).await?),
            Some(proxy) => {
                let mut stream: Box<dyn Duplex> = Box::new(tcp(&proxy.host, proxy.port).await?);
                if proxy.https {
                    stream = secure(&self.tls_to_proxy, &proxy.host, stream).await?;
                }
                if server.https {
                    tunnel(&mut stream, server, proxy).await?;
                }
                stream
            }
        };
        if server.https {
            stream = secure(&self.tls, &server.host, stream).await?;
        }
        Ok(stream)
    }
}

/// The certificate authorities trusted: Mozilla's, and those of the system's store.
fn roots(native: Vec<CertificateDer<'static>>) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // The system's store may hold ancient certificates that do not parse: they are left out. A
    // store of which nothing parses is broken, and is not passed over in silence.
    match roots.add_parsable_certificates(native) {
        (0, 1..) => {
            Err("cannot create the HTTP client: the system's certificate store has no valid certificate".into())
        }
        _ => Ok(roots),
    }
}

/// A connection's bytes, whatever carries them.
trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

/// The host without the brackets of an IPv6 address.
fn bare(host: &str) -> &str {
    host.trim_start_matches('[').trim_end_matches(']')
}

async fn secure(tls: &TlsConnector, host: &str, stream: Box<dyn Duplex>) -> Result<Box<dyn Duplex>, Cause> {
    let name = ServerName::try_from(bare(host).to_string())?;
    Ok(Box::new(tls.connect(name, stream).await?))
}

/// Asks the proxy at the other end of `stream` to connect it to `server`.
async fn tunnel(stream: &mut Box<dyn Duplex>, server: &Server, proxy: &Proxy) -> Result<(), Cause> {
    let to = format!("{}:{}", server.host, server.port);
    let mut request = format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\nUser-Agent: {AGENT}\r\n");
    if let Some(login) = &proxy.login {
        request += &format!("Proxy-Authorization: {login}\r\n");
    }
    request += "\r\n";
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    let mut head = vec![];
    // Some proxies end a line without its carriage return, and some leave out the status's reason.
    while !(head.ends_with(b"\n\r\n") || head.ends_with(b"\n\n")) {
        if head.len() == TUNNEL_HEAD {
            return Err("the proxy's answer has no end".into());
        }
        // One byte at a time: what follows the head belongs to the server.
        head.push(
            stream
                .read_u8()
                .await
                .map_err(|e| format!("the proxy gave no answer: {e}"))?,
        );
    }
    if !head.starts_with(b"HTTP/1.") {
        return Err("the proxy's answer is not HTTP".into());
    }
    match tunnel_status(&head) {
        Some(200..=299) => Ok(()),
        Some(407) => Err("the proxy wants a login: its URL takes one, as in http://name:password@proxy".into()),
        Some(status) => Err(format!("the proxy refused the connection (status {status})").into()),
        None => Err("the proxy's answer has no status".into()),
    }
}

/// The status in the first line of a proxy's answer. A line without one has none, whatever the
/// lines after it say.
fn tunnel_status(head: &[u8]) -> Option<u16> {
    let line = head.split(|b| *b == b'\n').next()?;
    let status = line.split(u8::is_ascii_whitespace).nth(1)?;
    std::str::from_utf8(status).ok()?.parse().ok()
}

/// A connection to `host`, of whichever kind of its addresses answers.
async fn tcp(host: &str, port: u16) -> io::Result<TcpStream> {
    let found: Vec<SocketAddr> = tokio::net::lookup_host((bare(host), port)).await?.collect();
    let first_kind = found.first().map(SocketAddr::is_ipv6);
    let (first, other): (Vec<_>, Vec<_>) = found.into_iter().partition(|a| Some(a.is_ipv6()) == first_kind);
    let stream = if other.is_empty() {
        any(&first).await
    } else {
        either(any(&first), any(&other)).await
    }?;
    // A connection works without these.
    let socket = SockRef::from(&stream);
    let _ = socket.set_tcp_nodelay(true);
    let probes = TcpKeepalive::new()
        .with_time(PROBE)
        .with_interval(PROBE)
        .with_retries(PROBES);
    let _ = socket.set_tcp_keepalive(&probes);
    #[cfg(target_os = "linux")]
    let _ = socket.set_tcp_user_timeout(Some(UNACKNOWLEDGED));
    Ok(stream)
}

/// A connection to the first of `addresses` that takes one.
async fn any(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut failed = None;
    for address in addresses {
        let made = timeout(CONNECT / addresses.len() as u32, TcpStream::connect(address)).await;
        match made.unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "the connection timed out"))) {
            Ok(stream) => return Ok(stream),
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    Err(failed.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the name has no address")))
}

/// The first of two attempts to succeed, or the later error. `second` starts after a head start of
/// `first`, or when `first` has failed.
async fn either<T, E>(
    first: impl Future<Output = Result<T, E>>,
    second: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let (mut first, mut second) = (pin!(first), pin!(second));
    let mut head_start = pin!(tokio::time::sleep(HEAD_START));
    let (mut first_runs, mut second_runs) = (true, true);
    // `second` runs. The head start is a future too, and is not polled again once it is over.
    let mut started = false;
    poll_fn(|cx| {
        if first_runs && let Poll::Ready(made) = first.as_mut().poll(cx) {
            first_runs = false;
            if made.is_ok() || !second_runs {
                return Poll::Ready(made);
            }
        }
        started = started || !first_runs || head_start.as_mut().poll(cx).is_ready();
        if second_runs
            && started
            && let Poll::Ready(made) = second.as_mut().poll(cx)
        {
            second_runs = false;
            if made.is_ok() || !first_runs {
                return Poll::Ready(made);
            }
        }
        Poll::Pending
    })
    .await
}

/// A response, on the connection it came by.
pub(super) struct Reply {
    pub(super) response: Response<Incoming>,
    sender: Sender,
    server: Server,
    pool: Arc<Pool>,
}

impl Reply {
    /// The next piece of the body; None at its end.
    pub(super) async fn chunk(&mut self) -> Result<Option<Bytes>, hyper::Error> {
        loop {
            let body = self.response.body_mut();
            match poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await {
                Some(Ok(frame)) => {
                    // The other kind of frame is the trailers, which nobody asked for.
                    if let Ok(data) = frame.into_data() {
                        return Ok(Some(data));
                    }
                }
                Some(Err(e)) => return Err(e),
                None => return Ok(None),
            }
        }
    }

    /// Keeps the connection for another request. For the end of the body: a response dropped before
    /// it closes its connection.
    pub(super) async fn keep(self) {
        let Reply {
            mut sender,
            server,
            pool,
            ..
        } = self;
        // The connection is ready a moment after the body's end, and the caller's next request
        // should find it. A server that answers before it has read the request can take longer.
        match timeout(Duration::from_millis(20), sender.ready()).await {
            Ok(Ok(())) => pool.put(server, sender),
            Ok(Err(_)) => {}
            Err(_) => {
                tokio::spawn(async move {
                    if sender.ready().await.is_ok() {
                        pool.put(server, sender);
                    }
                });
            }
        }
    }
}

/// The idle connections, by the server they lead to.
#[derive(Default)]
struct Pool(Mutex<Shelves>);

#[derive(Default)]
struct Shelves {
    shelves: HashMap<Server, Shelf>,
    /// Whether the task runs that clears them (`sweep`).
    swept: bool,
}

#[derive(Default)]
struct Shelf {
    /// The latest last, each with the time since when it is idle.
    idle: Vec<(Instant, Sender)>,
    /// The requests that take a connection as soon as one is idle, the first come first.
    wanted: VecDeque<oneshot::Sender<Sender>>,
}

impl Pool {
    /// The latest idle connection to `server`, or what brings the next one.
    fn take(self: &Arc<Pool>, server: &Server) -> Result<Sender, oneshot::Receiver<Sender>> {
        self.shelf(server.clone(), |shelf| {
            while let Some((since, sender)) = shelf.idle.pop() {
                if sender.is_ready() && since.elapsed() < IDLE {
                    return Ok(sender);
                }
            }
            shelf.wanted.retain(|wanted| !wanted.is_closed());
            let (wanted, returned) = oneshot::channel();
            shelf.wanted.push_back(wanted);
            Err(returned)
        })
    }

    /// Keeps a connection that is ready for a request.
    fn put(self: &Arc<Pool>, server: Server, mut sender: Sender) {
        self.shelf(server, |shelf| {
            while let Some(wanted) = shelf.wanted.pop_front() {
                match wanted.send(sender) {
                    Ok(()) => return,
                    Err(unwanted) => sender = unwanted,
                }
            }
            if shelf.idle.len() < IDLE_MAX {
                shelf.idle.push((Instant::now(), sender));
            }
        })
    }

    /// Changes one shelf, and sees to it that what is left on it is cleared.
    fn shelf<T>(self: &Arc<Pool>, server: Server, change: impl FnOnce(&mut Shelf) -> T) -> T {
        let mut pool = lock(&self.0);
        if !std::mem::replace(&mut pool.swept, true) {
            tokio::spawn(self.clone().sweep());
        }
        change(pool.shelves.entry(server).or_default())
    }

    /// Closes each connection when it has been idle for too long, until no shelf has anything.
    async fn sweep(self: Arc<Pool>) {
        loop {
            let next = {
                let mut pool = lock(&self.0);
                pool.shelves.retain(|_, shelf| {
                    shelf
                        .idle
                        .retain(|(since, sender)| since.elapsed() < IDLE && !sender.is_closed());
                    shelf.wanted.retain(|wanted| !wanted.is_closed());
                    !(shelf.idle.is_empty() && shelf.wanted.is_empty())
                });
                if pool.shelves.is_empty() {
                    pool.swept = false;
                    return;
                }
                let oldest = pool.shelves.values().filter_map(|shelf| Some(shelf.idle.first()?.0));
                oldest.min().unwrap_or_else(Instant::now) + IDLE
            };
            tokio::time::sleep_until(next.into()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn run<T>(test: impl Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build();
        runtime
            .unwrap()
            .block_on(async { timeout(Duration::from_secs(20), test).await.expect("the test hangs") })
    }

    /// A server whose connections each read one request and give one answer; it returns what they read.
    async fn server(answers: Vec<&'static str>) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let mut seen = vec![];
            for answer in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(stream.read_u8().await.unwrap());
                }
                seen.push(String::from_utf8(request).unwrap());
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
            seen
        });
        (port, seen)
    }

    async fn get(client: &Arc<Client>, url: &str) -> Result<u16, String> {
        let url = Url::parse(url).unwrap();
        match client.clone().send(url, Method::GET, HeaderMap::new(), vec![]).await {
            Ok(reply) => Ok(reply.response.status().as_u16()),
            Err(Failed::Connect(e)) => Err(format!("connect: {e}")),
            Err(Failed::Exchange(e)) => Err(format!("exchange: {e}")),
            Err(Failed::Request(e)) => Err(format!("request: {e}")),
            Err(Failed::Proxy(e)) => Err(format!("proxy: {e}")),
        }
    }

    #[test]
    fn a_system_store_without_a_valid_certificate_is_an_error() {
        let mozilla = webpki_roots::TLS_SERVER_ROOTS.len();
        assert_eq!(roots(vec![]).unwrap().len(), mozilla);
        let error = roots(vec![vec![0; 8].into()]).unwrap_err();
        assert!(error.contains("no valid certificate"), "{error}");
    }

    #[test]
    fn a_plain_request_goes_to_its_proxy_whole() {
        run(async {
            let (port, seen) = server(vec!["HTTP/1.1 204 No Content\r\n\r\n"]).await;
            let var = |name: &str| (name == "http_proxy").then(|| format!("http://me:pw@127.0.0.1:{port}"));
            let client = Arc::new(Client::new(var).unwrap());
            assert_eq!(get(&client, "http://model.invalid:81/v1?a=b#c").await, Ok(204));
            let request = seen.await.unwrap().remove(0);
            assert!(
                request.starts_with("GET http://model.invalid:81/v1?a=b HTTP/1.1\r\n"),
                "{request}"
            );
            assert!(request.contains("host: model.invalid:81\r\n"), "{request}");
            assert!(request.contains("proxy-authorization: Basic bWU6cHc=\r\n"), "{request}");
        });
    }

    #[test]
    fn an_https_request_asks_its_proxy_for_a_tunnel_and_says_why_there_is_none() {
        run(async {
            let (port, seen) = server(vec![
                "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n",
                "HTTP/1.1 502 Bad Gateway\r\n\r\n",
                "SSH-2.0\r\n\r\n",
                "SSH-2.0 200 OK\r\n\r\n",
                "HTTP/2 200 OK\r\n\r\n",
                "HTTP/1.1 fine\r\n\r\n",
                "HTTP/1.1\n200 OK\n\n",
                "",
                "HTTP/1.1 200 OK\r\n\r\nHTTP/1.1 400 This is no TLS\r\n\r\n",
                "HTTP/1.1 200\r\n\r\nHTTP/1.1 400 This is no TLS\r\n\r\n",
                "HTTP/1.0 200 OK\nServer: old\n\nHTTP/1.1 400 This is no TLS\r\n\r\n",
            ])
            .await;
            let var = |name: &str| (name == "ALL_PROXY").then(|| format!("127.0.0.1:{port}"));
            let client = Arc::new(Client::new(var).unwrap());
            for want in [
                "connect: the proxy wants a login",
                "connect: the proxy refused the connection (status 502)",
                "connect: the proxy's answer is not HTTP",
                "connect: the proxy's answer is not HTTP",
                "connect: the proxy's answer is not HTTP",
                "connect: the proxy's answer has no status",
                "connect: the proxy's answer has no status",
                "connect: the proxy gave no answer",
                "connect: received corrupt message",
                "connect: received corrupt message",
                "connect: received corrupt message",
            ] {
                let error = get(&client, "https://model.invalid/v1").await.unwrap_err();
                assert!(error.starts_with(want), "{error}");
            }
            for request in seen.await.unwrap() {
                let to = "model.invalid:443";
                assert!(
                    request.starts_with(&format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n")),
                    "{request}"
                );
            }
        });
    }

    #[test]
    fn a_request_takes_the_connection_that_another_is_done_with_before_its_own_is_made() {
        run(async {
            // This server takes connections and never answers a TLS handshake.
            let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let client = Arc::new(Client::new(|_| None).unwrap());
            let server = Server {
                https: true,
                host: "127.0.0.1".into(),
                port: silent.local_addr().unwrap().port(),
            };
            let (wanting, to) = (client.clone(), server.clone());
            let wanted = tokio::spawn(async move { wanting.connection(&to, &None).await.map(|(_, used)| used) });
            let _handshake = silent.accept().await.unwrap();
            let stream = TcpStream::connect(silent.local_addr().unwrap()).await.unwrap();
            let (mut sender, connection) = http1::handshake(Stream(stream)).await.unwrap();
            tokio::spawn(connection);
            sender.ready().await.unwrap();
            client.pool.put(server, sender);
            assert!(wanted.await.unwrap().unwrap());
        });
    }

    #[test]
    fn the_second_kind_of_address_is_tried_after_a_moment_or_a_failure() {
        run(async {
            let fails = |e: &'static str, after: u64| async move {
                tokio::time::sleep(Duration::from_millis(after)).await;
                Err::<&str, _>(e)
            };
            let start = Instant::now();
            let hangs = std::future::pending::<Result<&str, &str>>;
            assert_eq!(either(hangs(), async { Ok("second") }).await, Ok("second"));
            assert!(start.elapsed() >= HEAD_START);
            // The second is polled many times after the head start is over.
            let slowly = async {
                for _ in 0..3 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Ok("second")
            };
            assert_eq!(either(hangs(), slowly).await, Ok("second"));
            assert_eq!(either(async { Ok("first") }, hangs()).await, Ok("first"));
            assert_eq!(either(fails("first", 0), async { Ok("second") }).await, Ok("second"));
            assert_eq!(either(fails("first", 0), fails("second", 0)).await, Err("second"));
            assert_eq!(either(fails("first", 400), fails("second", 0)).await, Err("first"));
        });
    }
}
