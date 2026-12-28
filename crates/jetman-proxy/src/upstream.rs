use anyhow::{Context, Result, anyhow};
use base64::Engine;
use bytes::Bytes;
use http::{HeaderName, HeaderValue, Method, Request, Response};
use http_body_util::{BodyExt, Full};
use hyper::{
    body::Incoming,
    client::conn::{http1, http2},
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use jetman_core::{BodyData, HeaderEntry, HttpExchange, ProtocolKind, TimingMetrics};
use jiff::Timestamp;
use percent_encoding::percent_decode_str;
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use std::{
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpStream, lookup_host},
    sync::{Mutex, Semaphore},
    time::timeout,
};
use tokio_rustls::TlsConnector;
use url::Url;
use uuid::Uuid;

/// Resolve the port once, including defaults normalized away by the URL parser.
/// Keep credentials out of diagnostics, traffic records and the status bar.
#[derive(PartialEq, Eq)]
pub struct ProxyEndpoint {
    url: Url,
    port: u16,
}

impl ProxyEndpoint {
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        let url = if raw.contains("://") {
            Url::parse(raw)
        } else {
            Url::parse(&format!("http://{raw}"))
        }
        .context("invalid upstream proxy address")?;
        let port = match url.scheme() {
            "http" | "https" => url.port_or_known_default().context("missing proxy port")?,
            "socks5" | "socks5h" | "socks" => url.port().unwrap_or(1080),
            _ => return Err(anyhow!("unsupported upstream proxy scheme")),
        };
        anyhow::ensure!(
            port != 0
                && url.has_host()
                && matches!(url.path(), "" | "/")
                && url.query().is_none()
                && url.fragment().is_none(),
            "invalid upstream proxy address"
        );
        Ok(Self { url, port })
    }

    pub fn for_listener(raw: &str, listener_port: u16) -> Result<Self> {
        let proxy = Self::parse(raw)?;
        // A host may be an alias for one of the machine's LAN addresses.
        anyhow::ensure!(
            proxy.port != listener_port,
            "upstream conflicts with listener"
        );
        Ok(proxy)
    }

    pub fn label(&self) -> String {
        format!(
            "{}://{}:{}",
            self.url.scheme(),
            self.url.host_str().unwrap_or_default(),
            self.port
        )
    }

    fn is_http(&self) -> bool {
        matches!(self.url.scheme(), "http" | "https")
    }

    fn credentials(&self) -> Result<Option<(String, String)>> {
        if self.url.username().is_empty() && self.url.password().is_none() {
            return Ok(None);
        }
        Ok(Some((
            percent_decode_str(self.url.username())
                .decode_utf8()?
                .into_owned(),
            percent_decode_str(self.url.password().unwrap_or_default())
                .decode_utf8()?
                .into_owned(),
        )))
    }

    fn authorization(&self) -> Result<Option<String>> {
        Ok(self.credentials()?.map(|(user, password)| {
            let token =
                base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
            format!("Basic {token}")
        }))
    }

    async fn connect(&self) -> Result<(Box<dyn UpstreamIo>, Option<f64>, f64)> {
        let host = self
            .url
            .host_str()
            .context("missing upstream host")?
            .trim_matches(['[', ']']);
        let (stream, dns, tcp) = connect_tcp_timed(host, self.port).await?;
        if self.url.scheme() != "https" {
            return Ok((Box::new(stream), dns, tcp));
        }
        // Authenticate the proxy itself before sending any credentials or CONNECT.
        let started = Instant::now();
        let name = ServerName::try_from(host.to_owned())?;
        let connector = TlsConnector::from(tls_client_config(false));
        let secure = timeout(Duration::from_secs(15), connector.connect(name, stream))
            .await
            .context("upstream proxy TLS timeout")??;
        Ok((
            Box::new(secure),
            dns,
            tcp + started.elapsed().as_secs_f64() * 1000.,
        ))
    }
}

pub trait UpstreamIo: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> UpstreamIo for T {}

pub fn upstream_label(upstream: Option<&str>) -> Option<String> {
    upstream
        .and_then(|raw| ProxyEndpoint::parse(raw).ok())
        .map(|proxy| proxy.label())
}

#[derive(Debug, Clone)]
pub struct ComposeRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<HeaderEntry>,
    pub body: String,
    pub upstream_proxy: Option<String>,
}

/// Configuration for Charles-style `Repeat Advanced` concurrent stress/regression replay.
#[derive(Debug, Clone)]
pub struct RepeatBatchConfig {
    pub request: ComposeRequest,
    pub iterations: usize,
    pub concurrency: usize,
    pub delay_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct RepeatBatchStats {
    pub completed: usize,
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub min_ms: Option<f64>,
    pub avg_ms: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub done: bool,
}

impl RepeatBatchStats {
    pub fn from_latencies(
        completed: usize,
        total: usize,
        succeeded: usize,
        failed: usize,
        latencies: &[f64],
        done: bool,
    ) -> Self {
        if latencies.is_empty() {
            return Self {
                completed,
                total,
                succeeded,
                failed,
                done,
                ..Default::default()
            };
        }
        let mut sorted = latencies.to_vec();
        sorted.sort_by(f64::total_cmp);
        let sum: f64 = sorted.iter().sum();
        let avg = sum / sorted.len() as f64;
        let percentile = |p: f64| -> f64 {
            let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
            sorted[idx.min(sorted.len() - 1)]
        };
        Self {
            completed,
            total,
            succeeded,
            failed,
            min_ms: sorted.first().copied(),
            avg_ms: Some(avg),
            p50_ms: Some(percentile(0.50)),
            p95_ms: Some(percentile(0.95)),
            max_ms: sorted.last().copied(),
            done,
        }
    }
}

/// Executes a bounded-concurrency batch of HTTP requests (Repeat Advanced), emitting
/// every captured `HttpExchange` and live percentile statistics.
pub async fn run_repeat_batch(
    cfg: RepeatBatchConfig,
    next_id: Arc<dyn Fn() -> u64 + Send + Sync>,
    on_exchange: Arc<dyn Fn(HttpExchange) + Send + Sync>,
    on_progress: Arc<dyn Fn(RepeatBatchStats) + Send + Sync>,
) {
    let total = cfg.iterations.clamp(1, 500);
    let concurrency = cfg.concurrency.clamp(1, 50);
    let sem = Arc::new(Semaphore::new(concurrency));
    let state = Arc::new(Mutex::new((
        0usize,
        0usize,
        0usize,
        Vec::<f64>::with_capacity(total),
    )));

    on_progress(RepeatBatchStats::from_latencies(0, total, 0, 0, &[], false));

    let mut handles = Vec::with_capacity(total);
    for i in 0..total {
        if i > 0 && cfg.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(cfg.delay_ms)).await;
        }
        let Ok(permit) = sem.clone().acquire_owned().await else {
            break;
        };
        let req = cfg.request.clone();
        let next_id_c = next_id.clone();
        let on_ex_c = on_exchange.clone();
        let on_prog_c = on_progress.clone();
        let st_c = state.clone();
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            let id = next_id_c();
            let mut ex = execute_compose(id, req).await;
            ex.client_app = Some("JetMan Repeat".into());
            let ok = ex.error.is_none() && ex.status.is_some_and(|s| s < 400);
            let ms = ex.timing.total_ms;
            on_ex_c(ex);
            let snapshot = {
                let mut guard = st_c.lock().await;
                guard.0 += 1;
                if ok {
                    guard.1 += 1;
                } else {
                    guard.2 += 1;
                }
                if let Some(v) = ms {
                    guard.3.push(v);
                }
                RepeatBatchStats::from_latencies(
                    guard.0,
                    total,
                    guard.1,
                    guard.2,
                    &guard.3,
                    guard.0 >= total,
                )
            };
            on_prog_c(snapshot);
        }));
    }

    for h in handles {
        let _ = h.await;
    }
    let final_snap = {
        let guard = state.lock().await;
        RepeatBatchStats::from_latencies(guard.0, total, guard.1, guard.2, &guard.3, true)
    };
    on_progress(final_snap);
}

#[derive(Debug, Clone)]
pub struct ForwardedResponse {
    pub status: u16,
    pub reason: Option<String>,
    pub headers: Vec<HeaderEntry>,
    pub body: Vec<u8>,
    pub protocol: ProtocolKind,
    pub timing: TimingMetrics,
}

pub struct OpenedUpstreamResponse {
    pub response: Response<Incoming>,
    pub status: u16,
    pub reason: Option<String>,
    pub headers: Vec<HeaderEntry>,
    pub protocol: ProtocolKind,
    pub dns_ms: Option<f64>,
    pub connect_ms: f64,
    pub tls_ms: Option<f64>,
    pub ttfb_ms: f64,
    pub started: Instant,
}

fn tls_client_config(allow_h2: bool) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = if allow_h2 {
        vec![b"h2".to_vec(), b"http/1.1".to_vec()]
    } else {
        vec![b"http/1.1".to_vec()]
    };
    Arc::new(cfg)
}

/// Normalizes `Accept-Encoding` during MITM inspection to encodings JetMan can natively
/// decompress (`gzip`, `deflate`), preventing unreadable `br`/`zstd` payloads in JSON/Rules.
pub fn normalize_accept_encoding(raw: &str) -> String {
    let mut kept = Vec::new();
    for token in raw.split(',') {
        let trimmed = token.trim();
        let enc = trimmed
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if matches!(enc.as_str(), "gzip" | "x-gzip" | "deflate" | "identity") {
            kept.push(trimmed);
        }
    }
    if kept.is_empty() {
        "gzip, deflate".to_string()
    } else {
        kept.join(", ")
    }
}

/// Resolves DNS explicitly (when not an IP literal) and connects TCP, returning
/// `(stream, dns_ms, tcp_connect_ms)`.
async fn connect_tcp_timed(host: &str, port: u16) -> Result<(TcpStream, Option<f64>, f64)> {
    let host = host.trim_matches(['[', ']']);
    let (addr, dns_ms) = if let Ok(ip) = host.parse::<IpAddr>() {
        (std::net::SocketAddr::new(ip, port), None)
    } else {
        let dns_t0 = Instant::now();
        let mut resolved = timeout(Duration::from_secs(10), lookup_host((host, port)))
            .await
            .with_context(|| format!("DNS lookup timeout for {host}"))?
            .with_context(|| format!("DNS lookup failed for {host}"))?;
        let first = resolved
            .next()
            .ok_or_else(|| anyhow!("DNS returned no addresses for {host}"))?;
        (first, Some(dns_t0.elapsed().as_secs_f64() * 1000.0))
    };

    let tcp_t0 = Instant::now();
    let stream = timeout(Duration::from_secs(15), TcpStream::connect(addr))
        .await
        .with_context(|| format!("TCP connect timeout to {host}:{port}"))?
        .with_context(|| format!("TCP connect failed to {host}:{port}"))?;
    let _ = stream.set_nodelay(true);
    let connect_ms = tcp_t0.elapsed().as_secs_f64() * 1000.0;
    Ok((stream, dns_ms, connect_ms))
}

/// Performs an RFC 1928 SOCKS5 CONNECT handshake (with optional RFC 1929 username/password auth).
async fn socks5_handshake(
    stream: &mut dyn UpstreamIo,
    target_host: &str,
    target_port: u16,
    auth: Option<(&str, &str)>,
) -> Result<()> {
    // 1. Greeting: VER=5, NMETHODS, METHODS (0x00 no-auth, optionally 0x02 user/pass)
    if auth.is_some() {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00]).await?;
    }
    let mut method_resp = [0u8; 2];
    stream.read_exact(&mut method_resp).await?;
    if method_resp[0] != 0x05 {
        return Err(anyhow!("SOCKS5 invalid version byte: {}", method_resp[0]));
    }
    match method_resp[1] {
        0x00 => {}
        0x02 => {
            let (user, pass) =
                auth.ok_or_else(|| anyhow!("SOCKS5 proxy requires username/password"))?;
            let ub = user.as_bytes();
            let pb = pass.as_bytes();
            if ub.len() > 255 || pb.len() > 255 {
                return Err(anyhow!("SOCKS5 credentials exceed 255 bytes"));
            }
            let mut req = Vec::with_capacity(3 + ub.len() + pb.len());
            req.push(0x01);
            req.push(ub.len() as u8);
            req.extend_from_slice(ub);
            req.push(pb.len() as u8);
            req.extend_from_slice(pb);
            stream.write_all(&req).await?;
            let mut auth_resp = [0u8; 2];
            stream.read_exact(&mut auth_resp).await?;
            if auth_resp[1] != 0x00 {
                return Err(anyhow!("SOCKS5 authentication rejected"));
            }
        }
        other => {
            return Err(anyhow!(
                "SOCKS5 proxy rejected authentication methods (code 0x{other:02x})"
            ));
        }
    }

    // 2. CONNECT request
    let mut req = Vec::with_capacity(7 + target_host.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00]); // VER=5, CMD=CONNECT, RSV=0
    match target_host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            req.push(0x01);
            req.extend_from_slice(&v4.octets());
        }
        Ok(IpAddr::V6(v6)) => {
            req.push(0x04);
            req.extend_from_slice(&v6.octets());
        }
        Err(_) => {
            let hb = target_host.as_bytes();
            if hb.len() > 255 {
                return Err(anyhow!("SOCKS5 target hostname too long"));
            }
            req.push(0x03);
            req.push(hb.len() as u8);
            req.extend_from_slice(hb);
        }
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&req).await?;

    // 3. CONNECT reply
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    if head[0] != 0x05 {
        return Err(anyhow!("SOCKS5 invalid reply version"));
    }
    if head[1] != 0x00 {
        return Err(anyhow!("SOCKS5 CONNECT failed with code 0x{:02x}", head[1]));
    }
    match head[3] {
        0x01 => {
            let mut skip = [0u8; 6];
            stream.read_exact(&mut skip).await?;
        }
        0x03 => {
            let mut len_buf = [0u8; 1];
            stream.read_exact(&mut len_buf).await?;
            let mut skip = vec![0u8; len_buf[0] as usize + 2];
            stream.read_exact(&mut skip).await?;
        }
        0x04 => {
            let mut skip = [0u8; 18];
            stream.read_exact(&mut skip).await?;
        }
        other => return Err(anyhow!("SOCKS5 unknown ATYP 0x{other:02x}")),
    }
    Ok(())
}

/// Opens a direct, HTTP CONNECT or SOCKS tunnel. The proxy may itself be over TLS.
pub async fn connect_upstream_tcp(
    target_host: &str,
    target_port: u16,
    upstream_proxy: Option<&str>,
) -> Result<(Box<dyn UpstreamIo>, Option<f64>, f64)> {
    let proxy = upstream_proxy
        .filter(|s| !s.trim().is_empty())
        .map(ProxyEndpoint::parse)
        .transpose()?;
    connect_tunnel(target_host, target_port, proxy.as_ref()).await
}

async fn connect_tunnel(
    target_host: &str,
    target_port: u16,
    proxy: Option<&ProxyEndpoint>,
) -> Result<(Box<dyn UpstreamIo>, Option<f64>, f64)> {
    let Some(proxy) = proxy else {
        let (stream, dns, tcp) = connect_tcp_timed(target_host, target_port).await?;
        return Ok((Box::new(stream), dns, tcp));
    };
    let (mut stream, dns, tcp) = proxy.connect().await?;
    let start = Instant::now();
    if proxy.is_http() {
        stream = timeout(
            Duration::from_secs(15),
            http_tunnel(stream, proxy, target_host, target_port),
        )
        .await
        .context("upstream proxy CONNECT timeout")??;
    } else {
        let auth = proxy.credentials()?;
        let pair = auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
        timeout(
            Duration::from_secs(15),
            socks5_handshake(&mut *stream, target_host, target_port, pair),
        )
        .await
        .context("SOCKS5 handshake timeout")??;
    }
    Ok((stream, dns, tcp + start.elapsed().as_secs_f64() * 1000.))
}

async fn http_tunnel(
    mut stream: Box<dyn UpstreamIo>,
    proxy: &ProxyEndpoint,
    host: &str,
    port: u16,
) -> Result<Box<dyn UpstreamIo>> {
    let auth = proxy
        .authorization()?
        .map(|value| format!("Proxy-Authorization: {value}\r\n"))
        .unwrap_or_default();
    let authority = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n{auth}\r\n");
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    // Keep the buffered reader when the proxy sends tunnel bytes alongside its response.
    let mut reader = BufReader::new(stream);
    let mut limited = (&mut reader).take(64 * 1024);
    let mut line = String::new();
    limited.read_line(&mut line).await?;
    let status = line
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok());
    anyhow::ensure!(
        matches!(status, Some(200..=299)),
        "upstream proxy rejected CONNECT"
    );
    loop {
        line.clear();
        anyhow::ensure!(
            limited.read_line(&mut line).await? > 0,
            "incomplete CONNECT response"
        );
        if line == "\r\n" || line == "\n" {
            return Ok(Box::new(reader));
        }
    }
}

fn build_upstream_request(
    method: &str,
    url: &Url,
    headers: &[HeaderEntry],
    body: Vec<u8>,
    use_h2: bool,
    preserve_upgrade: bool,
    forward_proxy: Option<&ProxyEndpoint>,
) -> Result<Request<Full<Bytes>>> {
    let is_https =
        url.scheme().eq_ignore_ascii_case("https") || url.scheme().eq_ignore_ascii_case("wss");
    let host = url.host_str().unwrap_or("localhost");
    let port = url
        .port_or_known_default()
        .unwrap_or(if is_https { 443 } else { 80 });
    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let uri = if use_h2 || forward_proxy.is_some() {
        let authority = if (is_https && port == 443) || (!is_https && port == 80) {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        format!(
            "{}://{}{}",
            if is_https { "https" } else { "http" },
            authority,
            path_and_query
        )
    } else {
        path_and_query
    };

    let mut req_builder = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET))
        .uri(&uri);

    let mut has_host = false;
    for h in headers {
        let lower = h.name.to_ascii_lowercase();
        if lower == "proxy-connection"
            || lower == "proxy-authorization"
            || (forward_proxy.is_some() && lower == "host")
            || lower == "transfer-encoding"
            || lower == "content-length"
            || lower == "keep-alive"
            || (use_h2 && (lower == "host" || lower == "connection" || lower == "upgrade"))
        {
            continue;
        }
        if !preserve_upgrade && lower == "connection" {
            continue;
        }
        if lower == "host" {
            has_host = true;
        }
        let val_str = if lower == "accept-encoding" {
            normalize_accept_encoding(&h.value)
        } else {
            h.value.clone()
        };
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&val_str),
        ) {
            req_builder = req_builder.header(name, val);
        }
    }
    if !use_h2 && !has_host {
        let host_hdr = if (is_https && port == 443) || (!is_https && port == 80) {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        req_builder = req_builder.header("host", host_hdr);
    }
    if !body.is_empty() {
        req_builder = req_builder.header("content-length", body.len().to_string());
    }
    if let Some(proxy) = forward_proxy
        && let Some(auth) = proxy.authorization()?
    {
        req_builder = req_builder.header("proxy-authorization", auth);
    }
    Ok(req_builder.body(Full::new(Bytes::from(body)))?)
}

/// Sends an HTTP/HTTPS request (supporting HTTP/2 ALPN negotiation, HTTP/1.1 keep-alive,
/// SSE streaming, and WebSocket upgrades) and returns the open response head + `Incoming` stream.
pub async fn open_upstream_http(
    method: &str,
    url: &Url,
    headers: &[HeaderEntry],
    body: Vec<u8>,
    upstream_proxy: Option<&str>,
    preserve_upgrade: bool,
) -> Result<OpenedUpstreamResponse> {
    let overall_start = Instant::now();
    let is_https =
        url.scheme().eq_ignore_ascii_case("https") || url.scheme().eq_ignore_ascii_case("wss");
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("URL missing host: {url}"))?
        .to_string();
    let port = url
        .port_or_known_default()
        .unwrap_or(if is_https { 443 } else { 80 });

    let proxy = upstream_proxy
        .filter(|s| !s.trim().is_empty())
        .map(ProxyEndpoint::parse)
        .transpose()?;
    // Standard forward proxies accept absolute-form HTTP requests and may disallow
    // CONNECT to cleartext ports. Use a tunnel only for TLS or SOCKS.
    let forward_proxy = proxy.as_ref().filter(|p| !is_https && p.is_http());
    let (tcp, dns_ms, connect_ms) = if let Some(proxy) = forward_proxy {
        proxy.connect().await?
    } else {
        connect_tunnel(&host, port, proxy.as_ref()).await?
    };

    let (response, protocol, tls_ms, ttfb_ms) = if is_https {
        let tls_t0 = Instant::now();
        let allow_h2 = !preserve_upgrade;
        let connector = TlsConnector::from(tls_client_config(allow_h2));
        let server_name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
            .map_err(|_| anyhow!("invalid TLS server name: {host}"))?;
        let tls_stream = timeout(Duration::from_secs(15), connector.connect(server_name, tcp))
            .await
            .with_context(|| format!("TLS handshake timeout for {host}"))?
            .with_context(|| format!("TLS handshake failed for {host}"))?;
        let tls_ms = tls_t0.elapsed().as_secs_f64() * 1000.0;
        let negotiated_h2 = tls_stream.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());

        let io = TokioIo::new(tls_stream);
        if negotiated_h2 {
            let req = build_upstream_request(method, url, headers, body, true, false, None)?;
            let (mut sender, conn) = http2::handshake(TokioExecutor::new(), io).await?;
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let req_t0 = Instant::now();
            let res = timeout(Duration::from_secs(60), sender.send_request(req))
                .await
                .context("upstream HTTP/2 response timeout")??;
            let ttfb_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
            (res, ProtocolKind::Http2, Some(tls_ms), ttfb_ms)
        } else {
            let req =
                build_upstream_request(method, url, headers, body, false, preserve_upgrade, None)?;
            let (mut sender, conn) = http1::handshake(io).await?;
            tokio::spawn(async move {
                let _ = conn.with_upgrades().await;
            });
            let req_t0 = Instant::now();
            let res = timeout(Duration::from_secs(60), sender.send_request(req))
                .await
                .context("upstream response timeout")??;
            let ttfb_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
            (res, ProtocolKind::Http1, Some(tls_ms), ttfb_ms)
        }
    } else {
        let req = build_upstream_request(
            method,
            url,
            headers,
            body,
            false,
            preserve_upgrade,
            forward_proxy,
        )?;
        let io = TokioIo::new(tcp);
        let (mut sender, conn) = http1::handshake(io).await?;
        tokio::spawn(async move {
            let _ = conn.with_upgrades().await;
        });
        let req_t0 = Instant::now();
        let res = timeout(Duration::from_secs(60), sender.send_request(req))
            .await
            .context("upstream response timeout")??;
        let ttfb_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
        (res, ProtocolKind::Http1, None, ttfb_ms)
    };

    let status = response.status().as_u16();
    let reason = response.status().canonical_reason().map(str::to_string);
    let resp_headers: Vec<HeaderEntry> = response
        .headers()
        .iter()
        .map(|(k, v)| HeaderEntry::new(k.as_str(), v.to_str().unwrap_or("<binary>")))
        .collect();

    Ok(OpenedUpstreamResponse {
        response,
        status,
        reason,
        headers: resp_headers,
        protocol,
        dns_ms,
        connect_ms,
        tls_ms,
        ttfb_ms,
        started: overall_start,
    })
}

/// Forwards an HTTP/HTTPS request to its origin (or via an upstream HTTP/SOCKS5 proxy)
/// and collects the complete response body + detailed per-phase timing metrics.
pub async fn forward_http(
    method: &str,
    url: &Url,
    headers: &[HeaderEntry],
    body: Vec<u8>,
    upstream_proxy: Option<&str>,
) -> Result<ForwardedResponse> {
    let opened = open_upstream_http(method, url, headers, body, upstream_proxy, false).await?;
    let dl_t0 = Instant::now();
    let collected = opened
        .response
        .into_body()
        .collect()
        .await?
        .to_bytes()
        .to_vec();
    let download_ms = dl_t0.elapsed().as_secs_f64() * 1000.0;
    let total_ms = opened.started.elapsed().as_secs_f64() * 1000.0;

    Ok(ForwardedResponse {
        status: opened.status,
        reason: opened.reason,
        headers: opened.headers,
        body: collected,
        protocol: opened.protocol,
        timing: TimingMetrics {
            dns_ms: opened.dns_ms,
            connect_ms: Some(opened.connect_ms),
            tls_ms: opened.tls_ms,
            ttfb_ms: Some(opened.ttfb_ms),
            download_ms: Some(download_ms),
            total_ms: Some(total_ms),
        },
    })
}

/// Executes a request directly from JetMan's built-in API Composer or Repeat action and returns
/// a full `HttpExchange` ready to insert into the live capture store.
pub async fn execute_compose(id: u64, req: ComposeRequest) -> HttpExchange {
    let started_at = Timestamp::now();
    let parsed = Url::parse(&req.url).or_else(|_| Url::parse(&format!("https://{}", req.url)));
    let Ok(url) = parsed else {
        return HttpExchange {
            id,
            uuid: Uuid::new_v4(),
            started_at,
            client_app: Some("JetMan Composer".into()),
            method: req.method,
            scheme: "http".into(),
            host: req.url,
            port: 80,
            path: "/".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: None,
            reason: None,
            request_headers: req.headers,
            response_headers: vec![],
            request_body: BodyData::from_bytes(req.body.into_bytes(), None),
            response_body: BodyData::default(),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: upstream_label(req.upstream_proxy.as_deref()),
            error: Some("Invalid URL".into()),
            completed: true,
        };
    };

    let host = url.host_str().unwrap_or("localhost").to_string();
    let scheme = url.scheme().to_string();
    let port = url
        .port_or_known_default()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let path = url.path().to_string();
    let query = url.query().map(str::to_string);
    let body_bytes = req.body.into_bytes();

    match forward_http(
        &req.method,
        &url,
        &req.headers,
        body_bytes.clone(),
        req.upstream_proxy.as_deref(),
    )
    .await
    {
        Ok(resp) => {
            let ct = resp
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map(|h| h.value.as_str())
                .unwrap_or("");
            let enc = resp
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.clone());
            let protocol = if ct.to_ascii_lowercase().contains("text/event-stream") {
                ProtocolKind::Sse
            } else {
                resp.protocol
            };
            HttpExchange {
                id,
                uuid: Uuid::new_v4(),
                started_at,
                client_app: Some("JetMan Composer".into()),
                method: req.method,
                scheme,
                host,
                port,
                path,
                query,
                protocol,
                decrypted: true,
                status: Some(resp.status),
                reason: resp.reason,
                request_headers: req.headers,
                response_headers: resp.headers,
                request_body: BodyData::from_bytes(body_bytes, None),
                response_body: BodyData::from_bytes(resp.body, enc),
                ws_frames: vec![],
                timing: resp.timing,
                mutations: vec![],
                upstream: upstream_label(req.upstream_proxy.as_deref()),
                error: None,
                completed: true,
            }
        }
        Err(err) => HttpExchange {
            id,
            uuid: Uuid::new_v4(),
            started_at,
            client_app: Some("JetMan Composer".into()),
            method: req.method,
            scheme,
            host,
            port,
            path,
            query,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: None,
            reason: None,
            request_headers: req.headers,
            response_headers: vec![],
            request_body: BodyData::from_bytes(body_bytes, None),
            response_body: BodyData::default(),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: upstream_label(req.upstream_proxy.as_deref()),
            error: Some(err.to_string()),
            completed: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn upstream_ports_match_the_transport_and_labels_omit_credentials() {
        for (raw, expected) in [
            ("127.0.0.1:7890", "http://127.0.0.1:7890"),
            ("http://dev:pass@localhost:80", "http://localhost:80"),
            ("https://[::1]", "https://[::1]:443"),
            ("socks5h://localhost", "socks5h://localhost:1080"),
        ] {
            let endpoint = ProxyEndpoint::parse(raw).unwrap();
            assert_eq!(endpoint.label(), expected);
            assert!(ProxyEndpoint::for_listener(raw, endpoint.port).is_err());
        }
        for raw in [
            "",
            "http://",
            "://",
            "127.0.0.1:0",
            "ftp://example.test",
            "http://a/path",
        ] {
            assert!(ProxyEndpoint::parse(raw).is_err(), "{raw}");
        }
    }

    async fn read_headers(stream: &mut TcpStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
        }
        headers
    }

    #[tokio::test]
    async fn http_proxy_receives_absolute_uri_and_only_its_own_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let headers = read_headers(&mut stream).await;
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            headers
        });
        let url = Url::parse("http://example.test:8080/hello?q=a%20b").unwrap();
        let headers = [
            HeaderEntry::new("Host", "previous.test"),
            HeaderEntry::new("Proxy-Authorization", "Basic client-secret"),
        ];
        let proxy = format!("http://dev:p%40ss@{address}");
        let result = open_upstream_http("GET", &url, &headers, vec![], Some(&proxy), false)
            .await
            .unwrap();
        assert_eq!(result.status, 204);
        let wire = task.await.unwrap();
        assert!(wire.starts_with("GET http://example.test:8080/hello?q=a%20b HTTP/1.1\r\n"));
        assert!(wire.contains("host: example.test:8080\r\n"));
        assert!(wire.contains("proxy-authorization: Basic ZGV2OnBAc3M=\r\n"));
        assert!(!wire.contains("client-secret") && !wire.contains("previous.test"));
        let direct =
            build_upstream_request("GET", &url, &headers, vec![], false, false, None).unwrap();
        assert!(!direct.headers().contains_key("proxy-authorization"));
        assert_eq!(direct.uri(), "/hello?q=a%20b");
    }

    #[tokio::test]
    async fn http_connect_preserves_the_first_bytes_of_the_tunnel() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = listener.local_addr().unwrap().to_string();
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let headers = read_headers(&mut stream).await;
            assert!(headers.starts_with("CONNECT example.test:443 HTTP/1.1\r\n"));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\nhello")
                .await
                .unwrap();
        });
        let (mut tunnel, ..) = connect_upstream_tcp("example.test", 443, Some(&proxy))
            .await
            .unwrap();
        let mut bytes = [0; 5];
        tunnel.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"hello");
        task.await.unwrap();
    }

    #[test]
    fn normalizes_accept_encoding_to_supported_codecs() {
        assert_eq!(
            normalize_accept_encoding("gzip, deflate, br, zstd"),
            "gzip, deflate"
        );
        assert_eq!(normalize_accept_encoding("br, zstd"), "gzip, deflate");
        assert_eq!(
            normalize_accept_encoding("gzip;q=1.0, br;q=0.8"),
            "gzip;q=1.0"
        );
    }

    #[test]
    fn computes_repeat_batch_latency_percentiles() {
        let stats =
            RepeatBatchStats::from_latencies(5, 5, 4, 1, &[10.0, 20.0, 30.0, 40.0, 200.0], true);
        assert_eq!(stats.min_ms, Some(10.0));
        assert_eq!(stats.p50_ms, Some(30.0));
        assert_eq!(stats.max_ms, Some(200.0));
        assert!((stats.avg_ms.unwrap() - 60.0).abs() < 0.01);
        assert!(stats.done);
    }

    #[tokio::test]
    async fn tunnels_through_socks5_upstream_with_auth() {
        let socks = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks.local_addr().unwrap();

        tokio::spawn(async move {
            let (mut sock, _) = socks.accept().await.unwrap();
            let mut greet = [0u8; 4];
            sock.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [0x05, 0x02, 0x00, 0x02]);
            // Choose username/password auth (0x02)
            sock.write_all(&[0x05, 0x02]).await.unwrap();

            let mut auth_head = [0u8; 2];
            sock.read_exact(&mut auth_head).await.unwrap();
            assert_eq!(auth_head[0], 0x01);
            let mut u = vec![0u8; auth_head[1] as usize];
            sock.read_exact(&mut u).await.unwrap();
            let mut plen = [0u8; 1];
            sock.read_exact(&mut plen).await.unwrap();
            let mut p = vec![0u8; plen[0] as usize];
            sock.read_exact(&mut p).await.unwrap();
            assert_eq!(u, b"dev");
            assert_eq!(p, b"secret");
            sock.write_all(&[0x01, 0x00]).await.unwrap();

            // Read CONNECT request (domain name)
            let mut cmd = [0u8; 5];
            sock.read_exact(&mut cmd).await.unwrap();
            assert_eq!(&cmd[..4], &[0x05, 0x01, 0x00, 0x03]);
            let mut rest = vec![0u8; cmd[4] as usize + 2];
            sock.read_exact(&mut rest).await.unwrap();
            assert_eq!(&rest[..cmd[4] as usize], b"api.internal.dev");
            assert_eq!(
                u16::from_be_bytes([rest[cmd[4] as usize], rest[cmd[4] as usize + 1]]),
                443
            );

            // Reply success bound to 127.0.0.1:0
            sock.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            sock.write_all(b"OK_TUNNEL").await.unwrap();
        });

        let proxy_url = format!("socks5h://dev:secret@{socks_addr}");
        let (mut stream, _dns_ms, _conn_ms) =
            connect_upstream_tcp("api.internal.dev", 443, Some(&proxy_url))
                .await
                .unwrap();
        let mut out = [0u8; 9];
        stream.read_exact(&mut out).await.unwrap();
        assert_eq!(&out, b"OK_TUNNEL");
    }
}
