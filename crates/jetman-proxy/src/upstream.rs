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
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use std::{
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpStream, lookup_host},
    sync::{Mutex, Semaphore},
    time::timeout,
};
use tokio_rustls::TlsConnector;
use url::Url;
use uuid::Uuid;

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
    stream: &mut TcpStream,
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

/// Opens a TCP tunnel to `(target_host, target_port)` directly, via an HTTP CONNECT proxy
/// (with optional Basic auth), or via a SOCKS5/SOCKS5h proxy (with optional user/pass auth).
/// Returns `(stream, dns_ms, connect_ms)`.
pub async fn connect_upstream_tcp(
    target_host: &str,
    target_port: u16,
    upstream_proxy: Option<&str>,
) -> Result<(TcpStream, Option<f64>, f64)> {
    if let Some(proxy_raw) = upstream_proxy
        && !proxy_raw.trim().is_empty()
    {
        let proxy_url = Url::parse(proxy_raw.trim())
            .or_else(|_| Url::parse(&format!("http://{}", proxy_raw.trim())))
            .with_context(|| format!("invalid upstream proxy `{proxy_raw}`"))?;
        let scheme = proxy_url.scheme().to_ascii_lowercase();
        let phost = proxy_url
            .host_str()
            .ok_or_else(|| anyhow!("upstream proxy missing host"))?;
        let is_socks5 = scheme == "socks5" || scheme == "socks5h" || scheme == "socks";
        let default_port = if is_socks5 { 1080 } else { 7890 };
        let pport = proxy_url.port().unwrap_or(default_port);

        let (mut stream, dns_ms, tcp_ms) = connect_tcp_timed(phost, pport).await?;
        let handshake_t0 = Instant::now();

        let auth_pair = if !proxy_url.username().is_empty() {
            Some((
                proxy_url.username(),
                proxy_url.password().unwrap_or_default(),
            ))
        } else {
            None
        };

        if is_socks5 {
            timeout(
                Duration::from_secs(15),
                socks5_handshake(&mut stream, target_host, target_port, auth_pair),
            )
            .await
            .context("SOCKS5 handshake timeout")??;
        } else {
            let auth_hdr = auth_pair
                .map(|(u, p)| {
                    let token =
                        base64::engine::general_purpose::STANDARD.encode(format!("{u}:{p}"));
                    format!("Proxy-Authorization: Basic {token}\r\n")
                })
                .unwrap_or_default();
            let connect_req = format!(
                "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n{auth_hdr}Proxy-Connection: Keep-Alive\r\n\r\n"
            );
            stream.write_all(connect_req.as_bytes()).await?;
            let mut reader = BufReader::new(&mut stream);
            let mut status_line = String::new();
            timeout(Duration::from_secs(15), reader.read_line(&mut status_line))
                .await
                .context("upstream proxy CONNECT timeout")??;
            if !status_line.contains(" 200") {
                return Err(anyhow!(
                    "upstream proxy rejected CONNECT: {}",
                    status_line.trim()
                ));
            }
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await?;
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
            }
        }

        let total_connect_ms = tcp_ms + handshake_t0.elapsed().as_secs_f64() * 1000.0;
        return Ok((stream, dns_ms, total_connect_ms));
    }

    connect_tcp_timed(target_host, target_port).await
}

fn build_upstream_request(
    method: &str,
    url: &Url,
    headers: &[HeaderEntry],
    body: Vec<u8>,
    use_h2: bool,
    preserve_upgrade: bool,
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
    let uri = if use_h2 {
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

    let (tcp, dns_ms, connect_ms) = connect_upstream_tcp(&host, port, upstream_proxy).await?;

    let (response, protocol, tls_ms, ttfb_ms) = if is_https {
        let tls_t0 = Instant::now();
        let allow_h2 = !preserve_upgrade;
        let connector = TlsConnector::from(tls_client_config(allow_h2));
        let server_name = ServerName::try_from(host.clone())
            .map_err(|_| anyhow!("invalid TLS server name: {host}"))?;
        let tls_stream = timeout(Duration::from_secs(15), connector.connect(server_name, tcp))
            .await
            .with_context(|| format!("TLS handshake timeout for {host}"))?
            .with_context(|| format!("TLS handshake failed for {host}"))?;
        let tls_ms = tls_t0.elapsed().as_secs_f64() * 1000.0;
        let negotiated_h2 = tls_stream.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());

        let io = TokioIo::new(tls_stream);
        if negotiated_h2 {
            let req = build_upstream_request(method, url, headers, body, true, false)?;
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
            let req = build_upstream_request(method, url, headers, body, false, preserve_upgrade)?;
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
        let req = build_upstream_request(method, url, headers, body, false, preserve_upgrade)?;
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
            upstream: req.upstream_proxy,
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
                upstream: req.upstream_proxy,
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
            upstream: req.upstream_proxy,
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
