use crate::{
    ca::CertificateAuthority,
    portal::{ProxyBody, full_body, is_portal_request, serve_portal},
    throttle::ThrottleConfig,
    upstream::{ProxyEndpoint, connect_upstream_tcp, open_upstream_http, upstream_label},
    websocket::WsFrameParser,
};
use anyhow::{Context, Result};
use async_channel::Sender;
use bytes::Bytes;
use futures_util::stream;
use http::{HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use http_body::Frame;
use http_body_util::{BodyExt, StreamBody};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto,
};
use jetman_core::{
    BodyData, HeaderEntry, HttpExchange, MutationPhase, MutationStep, ProtocolKind, TimingMetrics,
    WsDirection, is_protobuf_content_type,
};

/// Responses larger than this threshold (when no body-rewrite or response-breakpoint rule matches)
/// are streamed directly chunk-by-chunk to prevent OOM on large downloads/video/Docker layers.
const STREAM_PASSTHROUGH_THRESHOLD: usize = 8 * 1024 * 1024;
/// Maximum request body bytes buffered for inspection/forwarding before capping.
const MAX_REQUEST_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Throttle interval for live SSE/streaming UI snapshot updates to avoid flooding the UI channel.
const STREAM_UI_EMIT_INTERVAL: Duration = Duration::from_millis(75);
use jetman_os::{combine_peer_and_ua, resolve_peer_app};
use jetman_rules::{RuleEngine, RuleSet};
use jiff::Timestamp;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{Mutex, mpsc, oneshot},
};
use tokio_rustls::TlsAcceptor;
use url::Url;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub listen_addr: SocketAddr,
    pub allow_lan: bool,
    pub ssl_decrypt_all: bool,
    pub ssl_hosts: Vec<String>,
    pub ssl_bypass_hosts: Vec<String>,
    pub upstream_proxy: Option<String>,
    pub throttle: ThrottleConfig,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            listen_addr: SocketAddr::from(([127, 0, 0, 1], 8888)),
            allow_lan: false,
            ssl_decrypt_all: true,
            ssl_hosts: vec![],
            ssl_bypass_hosts: vec![],
            upstream_proxy: None,
            throttle: ThrottleConfig::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProxyStatus {
    pub listening: bool,
    pub addr: SocketAddr,
    pub allow_lan: bool,
    pub recording: bool,
    pub ssl_decrypt_all: bool,
    pub ssl_bypass_count: usize,
    pub upstream_proxy: Option<String>,
    pub throttle: ThrottleConfig,
    pub ca_cert_path: String,
    pub ca_fingerprint: String,
    pub active_rules: usize,
}

#[derive(Debug, Clone)]
pub struct PendingBreakpoint {
    pub id: u64,
    pub exchange_id: u64,
    pub rule_name: String,
    pub phase: MutationPhase,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub headers: Vec<HeaderEntry>,
    pub body: String,
}

#[derive(Debug, Clone)]
pub enum BreakpointDecision {
    Continue {
        status: Option<u16>,
        headers: Vec<HeaderEntry>,
        body: String,
    },
    PassThrough,
    Abort,
}

#[derive(Debug, Clone)]
pub enum ProxyEvent {
    Status(ProxyStatus),
    Exchange(Box<HttpExchange>),
    BreakpointHit(Box<PendingBreakpoint>),
    Log(String),
}

#[derive(Debug, Clone)]
pub enum ProxyCommand {
    SetRecording(bool),
    SetSslDecryptAll(bool),
    SetSslBypassHosts(Vec<String>),
    SetUpstream(Option<String>),
    SetThrottle(ThrottleConfig),
    UpdateRules(RuleSet),
    ResolveBreakpoint {
        id: u64,
        decision: BreakpointDecision,
    },
}

struct SharedState {
    next_bp_id: AtomicU64,
    recording: Arc<AtomicBool>,
    ssl_decrypt_all: AtomicBool,
    ssl_hosts: RwLock<Vec<String>>,
    ssl_bypass_hosts: RwLock<Vec<String>>,
    upstream_proxy: RwLock<Option<String>>,
    throttle: RwLock<ThrottleConfig>,
    rules: RwLock<RuleEngine>,
    pending_breakpoints: std::sync::Mutex<HashMap<u64, oneshot::Sender<BreakpointDecision>>>,
    ca: Arc<CertificateAuthority>,
    events: Sender<ProxyEvent>,
    addr: SocketAddr,
    allow_lan: bool,
}

impl SharedState {
    fn next_bp_id(&self) -> u64 {
        self.next_bp_id.fetch_add(1, Ordering::Relaxed)
    }

    async fn suspend_at_breakpoint(&self, bp: PendingBreakpoint) -> BreakpointDecision {
        let bp_id = bp.id;
        let (tx, rx) = oneshot::channel::<BreakpointDecision>();
        if let Ok(mut guard) = self.pending_breakpoints.lock() {
            guard.insert(bp_id, tx);
        }
        let _ = self
            .events
            .try_send(ProxyEvent::BreakpointHit(Box::new(bp)));
        match tokio::time::timeout(Duration::from_secs(300), rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                if let Ok(mut guard) = self.pending_breakpoints.lock() {
                    guard.remove(&bp_id);
                }
                BreakpointDecision::PassThrough
            }
        }
    }

    fn resolve_breakpoint(&self, id: u64, decision: BreakpointDecision) {
        if let Ok(mut guard) = self.pending_breakpoints.lock()
            && let Some(tx) = guard.remove(&id)
        {
            let _ = tx.send(decision);
        }
    }

    fn should_decrypt(&self, host: &str) -> bool {
        let host_l = host.to_ascii_lowercase();
        if let Ok(bypass) = self.ssl_bypass_hosts.read()
            && bypass.iter().any(|p| host_matches_pattern(&host_l, p))
        {
            return false;
        }
        if self.ssl_decrypt_all.load(Ordering::Relaxed) {
            return true;
        }
        let Ok(guard) = self.ssl_hosts.read() else {
            return false;
        };
        guard
            .iter()
            .any(|pattern| host_matches_pattern(&host_l, pattern))
    }

    fn snapshot_status(&self) -> ProxyStatus {
        ProxyStatus {
            listening: true,
            addr: self.addr,
            allow_lan: self.allow_lan,
            recording: self.recording.load(Ordering::Relaxed),
            ssl_decrypt_all: self.ssl_decrypt_all.load(Ordering::Relaxed),
            ssl_bypass_count: self.ssl_bypass_hosts.read().map(|g| g.len()).unwrap_or(0),
            upstream_proxy: self.upstream_proxy.read().ok().and_then(|g| g.clone()),
            throttle: self.throttle.read().map(|g| g.clone()).unwrap_or_default(),
            ca_cert_path: self.ca.cert_path().display().to_string(),
            ca_fingerprint: self.ca.fingerprint_sha256().to_string(),
            active_rules: self.rules.read().map(|r| r.active_count()).unwrap_or(0),
        }
    }

    fn emit_exchange(&self, ex: HttpExchange) {
        if self.recording.load(Ordering::Relaxed) {
            let _ = self.events.try_send(ProxyEvent::Exchange(Box::new(ex)));
        }
    }
}

pub struct ProxyServer {
    state: Arc<SharedState>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl ProxyServer {
    pub async fn start(
        config: ProxyConfig,
        ca: Arc<CertificateAuthority>,
        rules: RuleSet,
        events: Sender<ProxyEvent>,
    ) -> Result<Self> {
        Self::start_with_recording(config, ca, rules, events, Arc::new(AtomicBool::new(true))).await
    }

    /// Share the recording switch across listeners. A pause must take effect
    /// even while the worker is waiting for network settings authorization.
    pub async fn start_with_recording(
        config: ProxyConfig,
        ca: Arc<CertificateAuthority>,
        rules: RuleSet,
        events: Sender<ProxyEvent>,
        recording: Arc<AtomicBool>,
    ) -> Result<Self> {
        let bind_addr = if config.allow_lan {
            SocketAddr::from(([0, 0, 0, 0], config.listen_addr.port()))
        } else {
            config.listen_addr
        };
        let listener = TcpListener::bind(bind_addr)
            .await
            .with_context(|| format!("bind proxy listener on {bind_addr}"))?;
        let bound_addr = listener.local_addr()?;
        if let Some(raw) = config
            .upstream_proxy
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            ProxyEndpoint::for_listener(raw, bound_addr.port())?;
        }

        let state = Arc::new(SharedState {
            next_bp_id: AtomicU64::new(1),
            recording,
            ssl_decrypt_all: AtomicBool::new(config.ssl_decrypt_all),
            ssl_hosts: RwLock::new(config.ssl_hosts),
            ssl_bypass_hosts: RwLock::new(config.ssl_bypass_hosts),
            upstream_proxy: RwLock::new(config.upstream_proxy),
            throttle: RwLock::new(config.throttle),
            rules: RwLock::new(RuleEngine::new(rules)),
            pending_breakpoints: std::sync::Mutex::new(HashMap::new()),
            ca,
            events: events.clone(),
            addr: bound_addr,
            allow_lan: config.allow_lan,
        });

        let _ = events.try_send(ProxyEvent::Status(state.snapshot_status()));
        let (tx, mut rx) = oneshot::channel::<()>();
        let accept_state = state.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, peer)) = accepted else {
                            continue;
                        };
                        let conn_state = accept_state.clone();
                        tokio::spawn(async move {
                            let peer_app = tokio::task::spawn_blocking(move || resolve_peer_app(peer))
                                .await
                                .ok()
                                .flatten();
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let st = conn_state.clone();
                                let app = peer_app.clone();
                                async move { handle_proxy_request(st, req, app).await }
                            });
                            let _ = http1::Builder::new()
                                .preserve_header_case(true)
                                .title_case_headers(true)
                                .serve_connection(io, svc)
                                .with_upgrades()
                                .await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            state,
            shutdown: Some(tx),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.state.addr
    }

    pub fn status(&self) -> ProxyStatus {
        self.state.snapshot_status()
    }

    pub fn next_exchange_id(&self) -> u64 {
        HttpExchange::allocate_id()
    }

    pub fn apply_command(&self, cmd: ProxyCommand) {
        match cmd {
            ProxyCommand::SetRecording(on) => {
                self.state.recording.store(on, Ordering::Relaxed);
            }
            ProxyCommand::SetSslDecryptAll(on) => {
                self.state.ssl_decrypt_all.store(on, Ordering::Relaxed);
            }
            ProxyCommand::SetSslBypassHosts(hosts) => {
                if let Ok(mut guard) = self.state.ssl_bypass_hosts.write() {
                    *guard = hosts;
                }
            }
            ProxyCommand::SetUpstream(up) => {
                if let Some(raw) = up.as_deref().filter(|s| !s.trim().is_empty())
                    && ProxyEndpoint::for_listener(raw, self.addr().port()).is_err()
                {
                    return;
                }
                if let Ok(mut guard) = self.state.upstream_proxy.write() {
                    *guard = up.filter(|s| !s.trim().is_empty());
                }
            }
            ProxyCommand::SetThrottle(cfg) => {
                if let Ok(mut guard) = self.state.throttle.write() {
                    *guard = cfg;
                }
            }
            ProxyCommand::UpdateRules(ruleset) => {
                if let Ok(mut guard) = self.state.rules.write() {
                    *guard = RuleEngine::new(ruleset);
                }
            }
            ProxyCommand::ResolveBreakpoint { id, decision } => {
                self.state.resolve_breakpoint(id, decision);
                return;
            }
        }
        let _ = self
            .state
            .events
            .try_send(ProxyEvent::Status(self.state.snapshot_status()));
    }
}

impl Drop for ProxyServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub const CAPTURE_CHECK_URL: &str = "http://jetman.test/jetman-check";
const CHECK_JSON: &str = r#"{"proxy":"JetMan","status":200,"local":true}"#;

pub fn capture_check_url(attempt: Uuid) -> String {
    format!("{CAPTURE_CHECK_URL}?check={attempt}")
}

fn is_capture_check_uri(uri: &str) -> bool {
    let path = match uri.split_once('?') {
        None => uri,
        Some((path, query)) => {
            let Some(id) = query.strip_prefix("check=") else {
                return false;
            };
            if id.len() != 36 || Uuid::parse_str(id).is_err() {
                return false;
            }
            path
        }
    };
    matches!(
        path,
        CAPTURE_CHECK_URL | "http://jetman.test:80/jetman-check" | "/jetman-check"
    )
}

/// Send a single absolute-form request directly to the loopback proxy.
pub async fn check_capture(port: u16, attempt: Uuid) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let tcp = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).await?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tcp)).await?;
        tokio::spawn(conn);
        let req = Request::builder()
            .method(Method::GET)
            .uri(capture_check_url(attempt))
            .header("host", "jetman.test")
            .header("user-agent", "JetMan/1")
            .header("connection", "close")
            .body(full_body(Bytes::new()))?;
        let res = sender.send_request(req).await?;
        anyhow::ensure!(res.status() == StatusCode::OK, "HTTP {}", res.status());
        anyhow::ensure!(
            res.headers()
                .get("content-type")
                .is_some_and(|v| v == "application/json"),
            "Unexpected capture check content type"
        );
        let mut body = res.into_body();
        let mut remaining = CHECK_JSON.as_bytes();
        while let Some(frame) = body.frame().await {
            if let Some(data) = frame?.data_ref() {
                remaining = remaining
                    .strip_prefix(data.as_ref())
                    .context("Unexpected capture check body")?;
            }
        }
        anyhow::ensure!(remaining.is_empty(), "Incomplete capture check body");
        Ok(())
    })
    .await
    .context("Capture check timed out")?
}

fn header_entries(headers: &http::HeaderMap) -> Vec<HeaderEntry> {
    headers
        .iter()
        .map(|(k, v)| HeaderEntry::new(k.as_str(), v.to_str().unwrap_or("<binary>")))
        .collect()
}

fn capture_check_response(
    state: &SharedState,
    req: &Request<Incoming>,
    peer_app: Option<&str>,
) -> Response<ProxyBody> {
    let unavailable = || {
        Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header("cache-control", "no-store")
            .body(full_body(Bytes::new()))
            .unwrap()
    };
    if !state.recording.load(Ordering::Relaxed) {
        return unavailable();
    }
    let started_at = Timestamp::now();
    let t0 = Instant::now();
    let request_headers = header_entries(req.headers());
    let response = Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/json")
        .header("content-length", CHECK_JSON.len())
        .header("cache-control", "no-store")
        .body(full_body(CHECK_JSON))
        .unwrap();
    let exchange = HttpExchange {
        id: HttpExchange::allocate_id(),
        uuid: Uuid::new_v4(),
        started_at,
        client_app: resolve_client_app(peer_app, &request_headers),
        method: req.method().to_string(),
        scheme: "http".into(),
        host: "jetman.test".into(),
        port: 80,
        path: req.uri().path().into(),
        query: req.uri().query().map(str::to_owned),
        protocol: ProtocolKind::Http1,
        decrypted: false,
        status: Some(response.status().as_u16()),
        reason: Some("OK".into()),
        request_headers,
        response_headers: header_entries(response.headers()),
        request_body: BodyData::default(),
        response_body: BodyData::from_bytes(CHECK_JSON.as_bytes().to_vec(), None),
        ws_frames: vec![],
        timing: TimingMetrics {
            total_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
            ..Default::default()
        },
        mutations: vec![],
        upstream: None,
        error: None,
        completed: true,
    };
    if state
        .events
        .try_send(ProxyEvent::Exchange(Box::new(exchange)))
        .is_err()
    {
        return unavailable();
    }
    response
}

async fn handle_proxy_request(
    state: Arc<SharedState>,
    req: Request<Incoming>,
    peer_app: Option<String>,
) -> Result<Response<ProxyBody>, hyper::Error> {
    if req.method() == Method::CONNECT {
        return Ok(handle_connect(state, req, peer_app).await);
    }

    let raw_uri = req.uri().to_string();
    let is_origin_form = !(raw_uri.starts_with("http://") || raw_uri.starts_with("https://"));
    let url = if !is_origin_form {
        Url::parse(&raw_uri)
    } else {
        let host = req
            .headers()
            .get("host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("localhost");
        Url::parse(&format!("http://{host}{raw_uri}"))
    };

    let Ok(url) = url else {
        return Ok(error_response(StatusCode::BAD_REQUEST, "Invalid proxy URL"));
    };

    // Keep incidental browser requests (e.g. favicon.ico) off the network too.
    if url.host_str() == Some("jetman.test") {
        if req.method() == Method::GET
            && is_capture_check_uri(&raw_uri)
            && req
                .headers()
                .get("host")
                .is_some_and(|v| v == "jetman.test" || v == "jetman.test:80")
            && !req.headers().contains_key("transfer-encoding")
            && req.headers().get("content-length").is_none_or(|v| v == "0")
        {
            return Ok(capture_check_response(&state, &req, peer_app.as_deref()));
        }
        return Ok(error_response(StatusCode::NOT_FOUND, ""));
    }

    if is_portal_request(&url, state.addr.port(), is_origin_form) {
        return Ok(serve_portal(&url, &state.ca));
    }

    Ok(process_http_exchange(state, req, url, false, peer_app).await)
}

async fn handle_connect(
    state: Arc<SharedState>,
    req: Request<Incoming>,
    peer_app: Option<String>,
) -> Response<ProxyBody> {
    let authority = req
        .uri()
        .authority()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let (host, port) = split_host_port(&authority, 443);
    let decrypt = state.should_decrypt(&host);

    if decrypt {
        let state_clone = state.clone();
        let host_clone = host.clone();
        let app_clone = peer_app.clone();
        tokio::spawn(async move {
            let Ok(upgraded) = hyper::upgrade::on(req).await else {
                return;
            };
            let Ok(tls_cfg) = state_clone.ca.server_config_for_host(&host_clone) else {
                let _ = state_clone
                    .events
                    .try_send(ProxyEvent::Log(format!("CA sign failed for {host_clone}")));
                return;
            };
            let acceptor = TlsAcceptor::from(tls_cfg);
            let tls_stream = match acceptor.accept(TokioIo::new(upgraded)).await {
                Ok(s) => s,
                Err(err) => {
                    let id = HttpExchange::allocate_id();
                    let upstream = state_clone
                        .upstream_proxy
                        .read()
                        .ok()
                        .and_then(|g| g.clone());
                    state_clone.emit_exchange(HttpExchange {
                        id,
                        uuid: Uuid::new_v4(),
                        started_at: Timestamp::now(),
                        client_app: app_clone,
                        method: "CONNECT".into(),
                        scheme: "https".into(),
                        host: host_clone.clone(),
                        port,
                        path: "/".into(),
                        query: None,
                        protocol: ProtocolKind::HttpsTunnel,
                        decrypted: false,
                        status: None,
                        reason: Some("TLS Handshake Failed".into()),
                        request_headers: vec![],
                        response_headers: vec![],
                        request_body: BodyData::default(),
                        response_body: BodyData::default(),
                        ws_frames: vec![],
                        timing: TimingMetrics::default(),
                        mutations: vec![],
                        upstream: upstream_label(upstream.as_deref()),
                        error: Some(format!(
                            "Client rejected TLS certificate for {host_clone} (likely SSL Pinning or untrusted CA): {err}. Add `{host_clone}` to SSL Bypass to passthrough."
                        )),
                        completed: true,
                    });
                    return;
                }
            };
            let io = TokioIo::new(tls_stream);
            let svc_state = state_clone.clone();
            let svc_host = host_clone.clone();
            let svc = service_fn(move |inner_req: Request<Incoming>| {
                let st = svc_state.clone();
                let h = svc_host.clone();
                let app = app_clone.clone();
                async move {
                    let path_q = inner_req
                        .uri()
                        .path_and_query()
                        .map(|p| p.as_str())
                        .unwrap_or("/");
                    let url_str = if port == 443 {
                        format!("https://{h}{path_q}")
                    } else {
                        format!("https://{h}:{port}{path_q}")
                    };
                    let resp = match Url::parse(&url_str) {
                        Ok(url) => process_http_exchange(st, inner_req, url, true, app).await,
                        Err(_) => error_response(StatusCode::BAD_REQUEST, "Invalid tunneled URL"),
                    };
                    Ok::<_, hyper::Error>(resp)
                }
            });
            let mut builder = auto::Builder::new(TokioExecutor::new());
            builder
                .http1()
                .preserve_header_case(true)
                .title_case_headers(true);
            let _ = builder.serve_connection_with_upgrades(io, svc).await;
        });
    } else {
        let id = HttpExchange::allocate_id();
        let started_at = Timestamp::now();
        let upstream = state.upstream_proxy.read().ok().and_then(|g| g.clone());
        let events = state
            .recording
            .load(Ordering::Relaxed)
            .then(|| state.events.clone());
        tokio::spawn(async move {
            let t0 = Instant::now();
            let Ok(upgraded) = hyper::upgrade::on(req).await else {
                return;
            };
            let mut client_io = TokioIo::new(upgraded);
            let mut exchange = HttpExchange {
                id,
                uuid: Uuid::new_v4(),
                started_at,
                client_app: peer_app,
                method: "CONNECT".into(),
                scheme: "https".into(),
                host,
                port,
                path: "/".into(),
                query: None,
                protocol: ProtocolKind::HttpsTunnel,
                decrypted: false,
                status: None,
                reason: None,
                request_headers: vec![],
                response_headers: vec![],
                request_body: BodyData::default(),
                response_body: BodyData::default(),
                ws_frames: vec![],
                timing: TimingMetrics::default(),
                mutations: vec![],
                upstream: upstream_label(upstream.as_deref()),
                error: None,
                completed: false,
            };
            match connect_upstream_tcp(&exchange.host, port, upstream.as_deref()).await {
                Ok((mut server_io, dns_ms, connect_ms)) => {
                    exchange.status = Some(200);
                    exchange.reason = Some("Tunnel Established".into());
                    exchange.timing.dns_ms = dns_ms;
                    exchange.timing.connect_ms = Some(connect_ms);
                    exchange.request_body.truncated = true;
                    exchange.response_body.truncated = true;
                    if let Some(tx) = &events {
                        let _ = tx.try_send(ProxyEvent::Exchange(Box::new(exchange.clone())));
                    }
                    match copy_bidirectional(&mut client_io, &mut server_io).await {
                        Ok((tx, rx)) => {
                            exchange.request_body.total_len = tx as usize;
                            exchange.response_body.total_len = rx as usize;
                        }
                        Err(err) => exchange.error = Some(err.to_string()),
                    }
                }
                Err(err) => {
                    exchange.status = Some(502);
                    exchange.reason = Some("Bad Gateway".into());
                    exchange.error = Some(err.to_string());
                }
            }
            if let Some(tx) = events {
                exchange.completed = true;
                exchange.timing.total_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                let _ = tx.try_send(ProxyEvent::Exchange(Box::new(exchange)));
            }
        });
    }

    Response::builder()
        .status(StatusCode::OK)
        .body(full_body(Bytes::new()))
        .unwrap()
}

fn is_websocket_upgrade(headers: &[HeaderEntry]) -> bool {
    headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("upgrade") && h.value.to_ascii_lowercase().contains("websocket")
    })
}

async fn process_http_exchange(
    state: Arc<SharedState>,
    req: Request<Incoming>,
    initial_url: Url,
    decrypted: bool,
    peer_app: Option<String>,
) -> Response<ProxyBody> {
    let id = HttpExchange::allocate_id();
    let started_at = Timestamp::now();
    let method = req.method().as_str().to_string();
    let client_is_h2 = req.version() == http::Version::HTTP_2;
    let initial_headers = header_entries(req.headers());

    // Handle live WebSocket (WS and decrypted WSS) upgrades with passive RFC 6455 frame capture
    if is_websocket_upgrade(&initial_headers) {
        return handle_websocket_upgrade(
            state,
            id,
            started_at,
            req,
            initial_url,
            initial_headers,
            decrypted,
            peer_app,
        )
        .await;
    }

    // All snapshots of one HTTP request share the same persistent identity.
    let uuid = Uuid::new_v4();
    // Pause affects new HTTP exchanges only, including when a stream outlives this handler.
    let events = state
        .recording
        .load(Ordering::Relaxed)
        .then(|| state.events.clone());
    let emit_exchange = move |ex| {
        if let Some(tx) = &events {
            let _ = tx.try_send(ProxyEvent::Exchange(Box::new(ex)));
        }
    };

    let req_encoding = initial_headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
        .map(|h| h.value.clone());
    let (mut req_body, req_body_total_len) =
        read_body_bounded(req.into_body(), MAX_REQUEST_BODY_BYTES).await;

    let route = state.upstream_proxy.read().ok().and_then(|g| g.clone());
    let upstream = upstream_label(route.as_deref());
    let req_rule_out = state
        .rules
        .read()
        .map(|engine| engine.apply_request(&method, &initial_url, &initial_headers))
        .unwrap_or_else(|_| jetman_rules::RequestMutationResult {
            url: initial_url.clone(),
            headers: initial_headers.clone(),
            short_circuit: None,
            delay_ms: 0,
            mutations: vec![],
        });

    if req_rule_out.delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(req_rule_out.delay_ms)).await;
    }

    let final_url = req_rule_out.url;
    let mut req_headers = req_rule_out.headers;
    let host = final_url.host_str().unwrap_or("localhost").to_string();
    let scheme = final_url.scheme().to_string();
    let port = final_url
        .port_or_known_default()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let path = final_url.path().to_string();
    let query = final_url.query().map(str::to_string);
    let mut mutations = req_rule_out.mutations;
    let client_app = resolve_client_app(peer_app.as_deref(), &req_headers);

    // Interactive Request Breakpoint
    let req_bp_rule =
        state.rules.read().ok().and_then(|engine| {
            engine.match_breakpoint(&method, &final_url, MutationPhase::Request)
        });
    if let Some(rule_name) = req_bp_rule {
        let before_body = String::from_utf8_lossy(&req_body).into_owned();
        emit_exchange(HttpExchange {
            id,
            uuid,
            started_at,
            client_app: client_app.clone(),
            method: method.clone(),
            scheme: scheme.clone(),
            host: host.clone(),
            port,
            path: path.clone(),
            query: query.clone(),
            protocol: ProtocolKind::Http1,
            decrypted,
            status: None,
            reason: Some("Paused (Request Breakpoint)".into()),
            request_headers: req_headers.clone(),
            response_headers: vec![],
            request_body: BodyData::from_bytes(req_body.clone(), req_encoding.clone()),
            response_body: BodyData::default(),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: mutations.clone(),
            upstream: upstream.clone(),
            error: None,
            completed: false,
        });
        let decision = state
            .suspend_at_breakpoint(PendingBreakpoint {
                id: state.next_bp_id(),
                exchange_id: id,
                rule_name: rule_name.clone(),
                phase: MutationPhase::Request,
                method: method.clone(),
                url: final_url.to_string(),
                status: None,
                headers: req_headers.clone(),
                body: before_body.clone(),
            })
            .await;
        match decision {
            BreakpointDecision::Abort => {
                let reason = "Aborted at JetMan Request Breakpoint";
                mutations.push(MutationStep {
                    rule_name,
                    action: "Breakpoint".into(),
                    phase: MutationPhase::Request,
                    summary: reason.into(),
                    before: Some(final_url.to_string()),
                    after: Some("HTTP 499 Aborted".into()),
                });
                emit_exchange(HttpExchange {
                    id,
                    uuid,
                    started_at,
                    client_app,
                    method,
                    scheme,
                    host,
                    port,
                    path,
                    query,
                    protocol: ProtocolKind::Http1,
                    decrypted,
                    status: Some(499),
                    reason: Some("Breakpoint Aborted".into()),
                    request_headers: req_headers,
                    response_headers: vec![],
                    request_body: BodyData::from_bytes(req_body, req_encoding),
                    response_body: BodyData::from_bytes(reason.as_bytes().to_vec(), None),
                    ws_frames: vec![],
                    timing: TimingMetrics::default(),
                    mutations,
                    upstream,
                    error: Some(reason.into()),
                    completed: true,
                });
                return error_response(
                    StatusCode::from_u16(499).unwrap_or(StatusCode::BAD_REQUEST),
                    reason,
                );
            }
            BreakpointDecision::Continue {
                headers: new_headers,
                body: new_body,
                ..
            } => {
                let edited = new_headers != req_headers || new_body != before_body;
                if edited {
                    mutations.push(MutationStep {
                        rule_name,
                        action: "Breakpoint".into(),
                        phase: MutationPhase::Request,
                        summary: "Edited request in-flight at Breakpoint".into(),
                        before: Some(preview_snippet(&before_body)),
                        after: Some(preview_snippet(&new_body)),
                    });
                    req_headers = new_headers;
                    req_body = new_body.into_bytes();
                }
            }
            BreakpointDecision::PassThrough => {}
        }
    }

    if let Some(mock) = req_rule_out.short_circuit {
        let resp_body = mock.body.clone();
        let ex = HttpExchange {
            id,
            uuid,
            started_at,
            client_app,
            method,
            scheme,
            host,
            port,
            path,
            query,
            protocol: ProtocolKind::Http1,
            decrypted,
            status: Some(mock.status),
            reason: Some(mock.reason),
            request_headers: req_headers,
            response_headers: mock.headers.clone(),
            request_body: BodyData::from_bytes(req_body, req_encoding),
            response_body: BodyData::from_bytes(resp_body.clone(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                total_ms: Some(req_rule_out.delay_ms as f64),
                ..Default::default()
            },
            mutations,
            upstream: Some("JetMan Local Rule".into()),
            error: None,
            completed: true,
        };
        emit_exchange(ex);
        return build_hyper_response(mock.status, &mock.headers, resp_body);
    }

    let initial_proto = if client_is_h2 {
        ProtocolKind::Http2
    } else {
        ProtocolKind::Http1
    };
    let req_body_data = if req_body_total_len > req_body.len() {
        BodyData {
            bytes: req_body[..req_body.len().min(BodyData::INLINE_LIMIT)].to_vec(),
            total_len: req_body_total_len,
            truncated: true,
            content_encoding: req_encoding.clone(),
        }
    } else {
        BodyData::from_bytes(req_body.clone(), req_encoding.clone())
    };

    // Emit live pending exchange immediately so slow or hung requests are visible in-flight
    emit_exchange(HttpExchange {
        id,
        uuid,
        started_at,
        client_app: client_app.clone(),
        method: method.clone(),
        scheme: scheme.clone(),
        host: host.clone(),
        port,
        path: path.clone(),
        query: query.clone(),
        protocol: initial_proto,
        decrypted,
        status: None,
        reason: Some("Pending…".into()),
        request_headers: req_headers.clone(),
        response_headers: vec![],
        request_body: req_body_data.clone(),
        response_body: BodyData::default(),
        ws_frames: vec![],
        timing: TimingMetrics::default(),
        mutations: mutations.clone(),
        upstream: upstream.clone(),
        error: None,
        completed: false,
    });

    // Global Network Conditioning (latency, upload bandwidth pacing, simulated drop)
    let throttle_cfg = state.throttle.read().map(|g| g.clone()).unwrap_or_default();
    if throttle_cfg.is_active() {
        if throttle_cfg.should_drop(id) {
            let reason = format!(
                "Simulated Network Drop ({})",
                throttle_cfg.profile.short_label()
            );
            emit_exchange(HttpExchange {
                id,
                uuid,
                started_at,
                client_app,
                method,
                scheme,
                host,
                port,
                path,
                query,
                protocol: initial_proto,
                decrypted,
                status: Some(503),
                reason: Some("Network Drop (Simulated)".into()),
                request_headers: req_headers,
                response_headers: vec![],
                request_body: req_body_data,
                response_body: BodyData::from_bytes(reason.as_bytes().to_vec(), None),
                ws_frames: vec![],
                timing: TimingMetrics::default(),
                mutations,
                upstream,
                error: Some(reason.clone()),
                completed: true,
            });
            return error_response(StatusCode::SERVICE_UNAVAILABLE, &reason);
        }
        let upload_wait = Duration::from_millis(throttle_cfg.latency_ms)
            + ThrottleConfig::transfer_delay(req_body.len(), throttle_cfg.upload_kbps);
        if !upload_wait.is_zero() {
            tokio::time::sleep(upload_wait).await;
        }
    }

    let (msg, response, protocol) = match open_upstream_http(
        &method,
        &final_url,
        &req_headers,
        req_body.clone(),
        route.as_deref(),
        false,
    )
    .await
    {
        Ok(opened) => 'response: {
            let ct = opened
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map(|h| h.value.as_str())
                .unwrap_or("");
            let ct_lower = ct.to_ascii_lowercase();
            let is_sse = ct_lower.contains("text/event-stream");
            let declared_len: Option<usize> = opened
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-length"))
                .and_then(|h| h.value.trim().parse::<usize>().ok());
            let requires_buffer = state
                .rules
                .read()
                .map(|engine| engine.requires_response_buffering(&method, &final_url))
                .unwrap_or(false);
            let is_large_or_media_stream = !requires_buffer
                && (declared_len.is_some_and(|n| n > STREAM_PASSTHROUGH_THRESHOLD)
                    || ct_lower.starts_with("video/")
                    || ct_lower.starts_with("audio/")
                    || (ct_lower.contains("application/octet-stream")
                        && declared_len.is_none_or(|n| n > 1024 * 1024)));

            // Real-time chunk-by-chunk streaming pass-through for SSE / LLM streams AND large downloads (zero OOM!)
            if is_sse || is_large_or_media_stream {
                let (mut stream_headers, hdr_mutations) = state
                    .rules
                    .read()
                    .map(|engine| {
                        engine.apply_response_headers(&method, &final_url, &opened.headers)
                    })
                    .unwrap_or_else(|_| (opened.headers.clone(), vec![]));
                mutations.extend(hdr_mutations);
                let res_enc = stream_headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                    .map(|h| h.value.clone());

                let (chunk_tx, chunk_rx) = mpsc::channel::<Result<Frame<Bytes>, hyper::Error>>(64);
                let mut builder = Response::builder().status(opened.status);
                for h in &stream_headers {
                    if h.name.eq_ignore_ascii_case("transfer-encoding")
                        || h.name.eq_ignore_ascii_case("connection")
                        || (is_sse && h.name.eq_ignore_ascii_case("content-length"))
                    {
                        continue;
                    }
                    if let (Ok(k), Ok(v)) = (
                        HeaderName::from_bytes(h.name.as_bytes()),
                        HeaderValue::from_str(&h.value),
                    ) {
                        builder = builder.header(k, v);
                    }
                }
                if is_sse {
                    stream_headers.retain(|h| !h.name.eq_ignore_ascii_case("content-length"));
                }

                let stream_proto = if is_sse {
                    ProtocolKind::Sse
                } else if client_is_h2 || opened.protocol == ProtocolKind::Http2 {
                    ProtocolKind::Http2
                } else {
                    ProtocolKind::Http1
                };

                let mut live_ex = HttpExchange {
                    id,
                    uuid,
                    started_at,
                    client_app,
                    method,
                    scheme,
                    host,
                    port,
                    path,
                    query,
                    protocol: stream_proto,
                    decrypted,
                    status: Some(opened.status),
                    reason: opened.reason.clone(),
                    request_headers: req_headers,
                    response_headers: stream_headers,
                    request_body: req_body_data,
                    response_body: BodyData::from_bytes(Vec::new(), res_enc.clone()),
                    ws_frames: vec![],
                    timing: TimingMetrics {
                        dns_ms: opened.dns_ms,
                        connect_ms: Some(opened.connect_ms),
                        tls_ms: opened.tls_ms,
                        ttfb_ms: Some(opened.ttfb_ms),
                        download_ms: None,
                        total_ms: Some(opened.started.elapsed().as_secs_f64() * 1000.0),
                    },
                    mutations,
                    upstream,
                    error: None,
                    completed: false,
                };
                emit_exchange(live_ex.clone());

                tokio::spawn(async move {
                    let dl_t0 = Instant::now();
                    let mut body = opened.response.into_body();
                    let mut captured = Vec::new();
                    let mut total_bytes = 0usize;
                    let mut truncated = false;
                    let mut last_emit = Instant::now() - STREAM_UI_EMIT_INTERVAL;
                    const DISCONNECTED: &str = "Client disconnected before response body completed";
                    loop {
                        // Count only frames already sent: losing the final data frame is an error.
                        let sent_full_body = declared_len == Some(total_bytes);
                        // Prefer a ready EOF when Hyper drops the receiver after the last byte.
                        let frame_res = tokio::select! {
                            biased;
                            frame = body.frame() => match frame {
                                Some(frame) => frame,
                                None => break,
                            },
                            _ = chunk_tx.closed() => {
                                if !sent_full_body {
                                    live_ex.error = Some(DISCONNECTED.into());
                                }
                                break;
                            }
                        };
                        match frame_res {
                            Ok(frame) => {
                                if let Some(data) = frame.data_ref() {
                                    total_bytes = total_bytes.saturating_add(data.len());
                                    if captured.len() < BodyData::INLINE_LIMIT {
                                        let avail = BodyData::INLINE_LIMIT - captured.len();
                                        let take = data.len().min(avail);
                                        captured.extend_from_slice(&data[..take]);
                                        if take < data.len() {
                                            truncated = true;
                                        }
                                    } else {
                                        truncated = true;
                                    }
                                    if last_emit.elapsed() >= STREAM_UI_EMIT_INTERVAL {
                                        live_ex.response_body = BodyData {
                                            bytes: captured.clone(),
                                            total_len: total_bytes,
                                            truncated,
                                            content_encoding: res_enc.clone(),
                                        };
                                        live_ex.timing.download_ms =
                                            Some(dl_t0.elapsed().as_secs_f64() * 1000.0);
                                        live_ex.timing.total_ms =
                                            Some(opened.started.elapsed().as_secs_f64() * 1000.0);
                                        emit_exchange(live_ex.clone());
                                        last_emit = Instant::now();
                                    }
                                }
                                if chunk_tx.send(Ok(frame)).await.is_err() {
                                    if !sent_full_body {
                                        live_ex.error = Some(DISCONNECTED.into());
                                    }
                                    break;
                                }
                            }
                            Err(err) => {
                                live_ex.error = Some(err.to_string());
                                let _ = chunk_tx.send(Err(err)).await;
                                break;
                            }
                        }
                    }
                    live_ex.completed = true;
                    live_ex.response_body = BodyData {
                        bytes: captured,
                        total_len: total_bytes,
                        truncated,
                        content_encoding: res_enc,
                    };
                    live_ex.timing.download_ms = Some(dl_t0.elapsed().as_secs_f64() * 1000.0);
                    live_ex.timing.total_ms = Some(opened.started.elapsed().as_secs_f64() * 1000.0);
                    emit_exchange(live_ex);
                });

                let body_stream = stream::unfold(chunk_rx, |mut rx| async move {
                    rx.recv().await.map(|item| (item, rx))
                });
                let boxed: ProxyBody = BodyExt::boxed(StreamBody::new(body_stream));
                return builder.body(boxed).unwrap_or_else(|_| {
                    error_response(StatusCode::INTERNAL_SERVER_ERROR, "stream build error")
                });
            }

            // Standard buffered HTTP response (supports RewriteResponseBody, header rules, and Response Breakpoint)
            let dl_t0 = Instant::now();
            let raw_body = match opened.response.into_body().collect().await {
                Ok(b) => b.to_bytes().to_vec(),
                Err(err) => {
                    let msg = format!("Read upstream body: {err}");
                    let response = error_response(StatusCode::BAD_GATEWAY, &msg);
                    let protocol = if client_is_h2 || opened.protocol == ProtocolKind::Http2 {
                        ProtocolKind::Http2
                    } else {
                        ProtocolKind::Http1
                    };
                    break 'response (msg, response, protocol);
                }
            };
            let download_ms = dl_t0.elapsed().as_secs_f64() * 1000.0;

            let res_rule_out = state
                .rules
                .read()
                .map(|engine| {
                    engine.apply_response(&method, &final_url, &opened.headers, &raw_body)
                })
                .unwrap_or_else(|_| jetman_rules::ResponseMutationResult {
                    headers: opened.headers.clone(),
                    body: raw_body.clone(),
                    mutations: vec![],
                });
            mutations.extend(res_rule_out.mutations);

            let mut final_status = opened.status;
            let mut final_res_headers = res_rule_out.headers;
            let mut response_bytes = res_rule_out.body;

            // Interactive Response Breakpoint
            let res_bp_rule = state.rules.read().ok().and_then(|engine| {
                engine.match_breakpoint(&method, &final_url, MutationPhase::Response)
            });
            if let Some(rule_name) = res_bp_rule {
                let res_enc_tmp = final_res_headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                    .map(|h| h.value.clone());
                let decoded_before = BodyData::from_bytes(response_bytes.clone(), res_enc_tmp)
                    .decoded_text()
                    .unwrap_or_else(|| String::from_utf8_lossy(&response_bytes).into_owned());
                emit_exchange(HttpExchange {
                    id,
                    uuid,
                    started_at,
                    client_app: client_app.clone(),
                    method: method.clone(),
                    scheme: scheme.clone(),
                    host: host.clone(),
                    port,
                    path: path.clone(),
                    query: query.clone(),
                    protocol: ProtocolKind::Http1,
                    decrypted,
                    status: Some(final_status),
                    reason: Some("Paused (Response Breakpoint)".into()),
                    request_headers: req_headers.clone(),
                    response_headers: final_res_headers.clone(),
                    request_body: BodyData::from_bytes(req_body.clone(), req_encoding.clone()),
                    response_body: BodyData::from_bytes(decoded_before.as_bytes().to_vec(), None),
                    ws_frames: vec![],
                    timing: TimingMetrics {
                        dns_ms: None,
                        connect_ms: Some(opened.connect_ms),
                        tls_ms: opened.tls_ms,
                        ttfb_ms: Some(opened.ttfb_ms),
                        download_ms: Some(download_ms),
                        total_ms: Some(opened.started.elapsed().as_secs_f64() * 1000.0),
                    },
                    mutations: mutations.clone(),
                    upstream: upstream.clone(),
                    error: None,
                    completed: false,
                });
                let decision = state
                    .suspend_at_breakpoint(PendingBreakpoint {
                        id: state.next_bp_id(),
                        exchange_id: id,
                        rule_name: rule_name.clone(),
                        phase: MutationPhase::Response,
                        method: method.clone(),
                        url: final_url.to_string(),
                        status: Some(final_status),
                        headers: final_res_headers.clone(),
                        body: decoded_before.clone(),
                    })
                    .await;
                match decision {
                    BreakpointDecision::Abort => {
                        let reason = "Aborted at JetMan Response Breakpoint";
                        mutations.push(MutationStep {
                            rule_name,
                            action: "Breakpoint".into(),
                            phase: MutationPhase::Response,
                            summary: reason.into(),
                            before: Some(format!("HTTP {final_status}")),
                            after: Some("HTTP 499 Aborted".into()),
                        });
                        emit_exchange(HttpExchange {
                            id,
                            uuid,
                            started_at,
                            client_app,
                            method,
                            scheme,
                            host,
                            port,
                            path,
                            query,
                            protocol: ProtocolKind::Http1,
                            decrypted,
                            status: Some(499),
                            reason: Some("Breakpoint Aborted".into()),
                            request_headers: req_headers,
                            response_headers: vec![],
                            request_body: BodyData::from_bytes(req_body, req_encoding),
                            response_body: BodyData::from_bytes(reason.as_bytes().to_vec(), None),
                            ws_frames: vec![],
                            timing: TimingMetrics::default(),
                            mutations,
                            upstream,
                            error: Some(reason.into()),
                            completed: true,
                        });
                        return error_response(
                            StatusCode::from_u16(499).unwrap_or(StatusCode::BAD_GATEWAY),
                            reason,
                        );
                    }
                    BreakpointDecision::Continue {
                        status: new_status,
                        headers: new_headers,
                        body: new_body,
                    } => {
                        let next_status = new_status.unwrap_or(final_status);
                        let edited = next_status != final_status
                            || new_headers != final_res_headers
                            || new_body != decoded_before;
                        if edited {
                            mutations.push(MutationStep {
                                rule_name,
                                action: "Breakpoint".into(),
                                phase: MutationPhase::Response,
                                summary: format!(
                                    "Edited response in-flight at Breakpoint (HTTP {final_status} → {next_status})"
                                ),
                                before: Some(preview_snippet(&decoded_before)),
                                after: Some(preview_snippet(&new_body)),
                            });
                            final_status = next_status;
                            // Clear content-encoding when replacing with plain decoded body
                            final_res_headers = new_headers
                                .into_iter()
                                .filter(|h| !h.name.eq_ignore_ascii_case("content-encoding"))
                                .collect();
                            response_bytes = new_body.into_bytes();
                        }
                    }
                    BreakpointDecision::PassThrough => {}
                }
            }

            let total_ms = opened.started.elapsed().as_secs_f64() * 1000.0;
            if throttle_cfg.is_active() && throttle_cfg.download_kbps > 0 {
                let dl_wait = ThrottleConfig::transfer_delay(
                    response_bytes.len(),
                    throttle_cfg.download_kbps,
                );
                if !dl_wait.is_zero() {
                    tokio::time::sleep(dl_wait).await;
                }
            }
            let res_enc = final_res_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.clone());
            let req_ct = req_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map(|h| h.value.as_str());
            let res_ct = final_res_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map(|h| h.value.as_str());
            let protocol = if is_protobuf_content_type(req_ct) || is_protobuf_content_type(res_ct) {
                ProtocolKind::Grpc
            } else if path.to_ascii_lowercase().contains("graphql")
                || req_body_data.decoded_text().is_some_and(|t| {
                    t.contains("\"query\"")
                        && (t.contains("\"operationName\"") || t.contains("\"variables\""))
                })
            {
                ProtocolKind::GraphQl
            } else if path.contains("/mcp")
                || req_headers
                    .iter()
                    .any(|h| h.name.eq_ignore_ascii_case("mcp-session-id"))
            {
                ProtocolKind::Mcp
            } else if client_is_h2 || opened.protocol == ProtocolKind::Http2 {
                ProtocolKind::Http2
            } else {
                ProtocolKind::Http1
            };

            let ex = HttpExchange {
                id,
                uuid,
                started_at,
                client_app,
                method,
                scheme,
                host,
                port,
                path,
                query,
                protocol,
                decrypted,
                status: Some(final_status),
                reason: opened.reason,
                request_headers: req_headers,
                response_headers: final_res_headers.clone(),
                request_body: req_body_data,
                response_body: BodyData::from_bytes(response_bytes.clone(), res_enc),
                ws_frames: vec![],
                timing: TimingMetrics {
                    dns_ms: opened.dns_ms,
                    connect_ms: Some(opened.connect_ms),
                    tls_ms: opened.tls_ms,
                    ttfb_ms: Some(opened.ttfb_ms),
                    download_ms: Some(download_ms),
                    total_ms: Some(total_ms),
                },
                mutations,
                upstream,
                error: None,
                completed: true,
            };
            emit_exchange(ex);
            return build_hyper_response(final_status, &final_res_headers, response_bytes);
        }
        Err(err) => {
            let msg = err.to_string();
            let response = error_response(
                StatusCode::BAD_GATEWAY,
                &format!("JetMan proxy error: {msg}"),
            );
            (msg, response, initial_proto)
        }
    };
    emit_exchange(HttpExchange {
        id,
        uuid,
        started_at,
        client_app,
        method,
        scheme,
        host,
        port,
        path,
        query,
        protocol,
        decrypted,
        status: Some(502),
        reason: Some("Bad Gateway".into()),
        request_headers: req_headers,
        response_headers: vec![],
        request_body: req_body_data,
        response_body: BodyData::from_bytes(msg.as_bytes().to_vec(), None),
        ws_frames: vec![],
        timing: TimingMetrics::default(),
        mutations,
        upstream,
        error: Some(msg),
        completed: true,
    });
    response
}

#[allow(clippy::too_many_arguments)]
async fn handle_websocket_upgrade(
    state: Arc<SharedState>,
    id: u64,
    started_at: Timestamp,
    mut client_req: Request<Incoming>,
    url: Url,
    req_headers: Vec<HeaderEntry>,
    decrypted: bool,
    peer_app: Option<String>,
) -> Response<ProxyBody> {
    let route = state.upstream_proxy.read().ok().and_then(|g| g.clone());
    let upstream = upstream_label(route.as_deref());
    let host = url.host_str().unwrap_or("localhost").to_string();
    let scheme = if decrypted || url.scheme() == "https" {
        "wss".to_string()
    } else {
        "ws".to_string()
    };
    let port = url
        .port_or_known_default()
        .unwrap_or(if scheme == "wss" { 443 } else { 80 });
    let path = url.path().to_string();
    let query = url.query().map(str::to_string);

    let opened = match open_upstream_http(
        client_req.method().as_str(),
        &url,
        &req_headers,
        Vec::new(),
        route.as_deref(),
        true,
    )
    .await
    {
        Ok(o) => o,
        Err(err) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                &format!("WebSocket upstream error: {err}"),
            );
        }
    };

    let status = opened.status;
    let resp_headers = opened.headers.clone();
    let mut builder = Response::builder().status(status);
    for h in &resp_headers {
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            builder = builder.header(k, v);
        }
    }

    if status == 101 {
        let exchange = Arc::new(Mutex::new(HttpExchange {
            id,
            uuid: Uuid::new_v4(),
            started_at,
            client_app: resolve_client_app(peer_app.as_deref(), &req_headers),
            method: "GET".into(),
            scheme,
            host,
            port,
            path,
            query,
            protocol: ProtocolKind::WebSocket,
            decrypted,
            status: Some(101),
            reason: Some("Switching Protocols".into()),
            request_headers: req_headers,
            response_headers: resp_headers,
            request_body: BodyData::default(),
            response_body: BodyData::default(),
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: opened.dns_ms,
                connect_ms: Some(opened.connect_ms),
                tls_ms: opened.tls_ms,
                ttfb_ms: Some(opened.ttfb_ms),
                download_ms: None,
                total_ms: Some(opened.started.elapsed().as_secs_f64() * 1000.0),
            },
            mutations: vec![],
            upstream,
            error: None,
            completed: false,
        }));
        {
            let snap = exchange.lock().await.clone();
            state.emit_exchange(snap);
        }

        let state_bg = state.clone();
        let mut upstream_resp = opened.response;
        let started_inst = opened.started;
        tokio::spawn(async move {
            let (Ok(client_up), Ok(server_up)) = (
                hyper::upgrade::on(&mut client_req).await,
                hyper::upgrade::on(&mut upstream_resp).await,
            ) else {
                return;
            };
            let (mut cr, mut cw) = tokio::io::split(TokioIo::new(client_up));
            let (mut sr, mut sw) = tokio::io::split(TokioIo::new(server_up));
            let frame_seq = Arc::new(Mutex::new(1usize));

            let ex_c2s = exchange.clone();
            let st_c2s = state_bg.clone();
            let seq_c2s = frame_seq.clone();
            let c2s = async move {
                let mut parser = WsFrameParser::default();
                let mut buf = [0u8; 8192];
                while let Ok(n) = cr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if sw.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    let mut seq = seq_c2s.lock().await;
                    let frames =
                        parser.push_bytes(&buf[..n], WsDirection::ClientToServer, &mut seq);
                    drop(seq);
                    if !frames.is_empty() {
                        let mut guard = ex_c2s.lock().await;
                        guard.request_body.total_len += n;
                        guard.ws_frames.extend(frames);
                        guard.timing.total_ms = Some(started_inst.elapsed().as_secs_f64() * 1000.0);
                        st_c2s.emit_exchange(guard.clone());
                    }
                }
                let _ = sw.shutdown().await;
            };

            let ex_s2c = exchange.clone();
            let st_s2c = state_bg.clone();
            let seq_s2c = frame_seq.clone();
            let s2c = async move {
                let mut parser = WsFrameParser::default();
                let mut buf = [0u8; 8192];
                while let Ok(n) = sr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if cw.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    let mut seq = seq_s2c.lock().await;
                    let frames =
                        parser.push_bytes(&buf[..n], WsDirection::ServerToClient, &mut seq);
                    drop(seq);
                    if !frames.is_empty() {
                        let mut guard = ex_s2c.lock().await;
                        guard.response_body.total_len += n;
                        guard.ws_frames.extend(frames);
                        guard.timing.total_ms = Some(started_inst.elapsed().as_secs_f64() * 1000.0);
                        st_s2c.emit_exchange(guard.clone());
                    }
                }
                let _ = cw.shutdown().await;
            };

            let _ = tokio::join!(c2s, s2c);
            let mut guard = exchange.lock().await;
            guard.completed = true;
            guard.timing.total_ms = Some(started_inst.elapsed().as_secs_f64() * 1000.0);
            state_bg.emit_exchange(guard.clone());
        });
    }

    builder.body(full_body(Bytes::new())).unwrap_or_else(|_| {
        error_response(StatusCode::INTERNAL_SERVER_ERROR, "WS upgrade build error")
    })
}

fn build_hyper_response(
    status: u16,
    headers: &[HeaderEntry],
    body: Vec<u8>,
) -> Response<ProxyBody> {
    let mut builder = Response::builder().status(status);
    for h in headers {
        if h.name.eq_ignore_ascii_case("transfer-encoding")
            || h.name.eq_ignore_ascii_case("content-length")
            || h.name.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            builder = builder.header(k, v);
        }
    }
    builder = builder.header("content-length", body.len().to_string());
    builder.body(full_body(body)).unwrap_or_else(|_| {
        error_response(StatusCode::INTERNAL_SERVER_ERROR, "response build error")
    })
}

fn error_response(status: StatusCode, msg: &str) -> Response<ProxyBody> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(full_body(msg.to_string()))
        .unwrap()
}

fn split_host_port(authority: &str, default_port: u16) -> (String, u16) {
    if let Some((h, p)) = authority.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (h.trim_matches(['[', ']']).to_string(), port);
    }
    (authority.trim_matches(['[', ']']).to_string(), default_port)
}

fn resolve_client_app(peer_app: Option<&str>, headers: &[HeaderEntry]) -> Option<String> {
    let ua = headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("user-agent"))
        .map(|h| h.value.as_str());
    combine_peer_and_ua(peer_app, ua)
}

fn preview_snippet(s: &str) -> String {
    if s.len() > 140 {
        format!("{}…", &s[..140])
    } else {
        s.to_string()
    }
}

fn host_matches_pattern(host_lower: &str, pattern: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    if p == "*" {
        return true;
    }
    if let Some(suffix) = p.strip_prefix("*.") {
        host_lower == suffix || host_lower.ends_with(&format!(".{suffix}"))
    } else {
        host_lower == p
    }
}

async fn read_body_bounded(mut body: Incoming, max_bytes: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut total = 0usize;
    while let Some(frame_res) = body.frame().await {
        match frame_res {
            Ok(frame) => {
                if let Some(data) = frame.data_ref() {
                    total = total.saturating_add(data.len());
                    if out.len() < max_bytes {
                        let take = data.len().min(max_bytes - out.len());
                        out.extend_from_slice(&data[..take]);
                    }
                }
            }
            Err(_) => break,
        }
    }
    (out, total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetman_rules::{Rule, RuleAction};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn loopback_proxy() -> (ProxyServer, async_channel::Receiver<ProxyEvent>) {
        let tmp = tempfile::tempdir().unwrap();
        let ca = CertificateAuthority::load_or_create(tmp.path()).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let proxy = ProxyServer::start(
            ProxyConfig {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ..Default::default()
            },
            ca,
            RuleSet::default(),
            tx,
        )
        .await
        .unwrap();
        (proxy, rx)
    }

    async fn next_exchange(rx: &async_channel::Receiver<ProxyEvent>) -> Box<HttpExchange> {
        loop {
            if let ProxyEvent::Exchange(ex) = rx.recv().await.unwrap() {
                return ex;
            }
        }
    }

    #[tokio::test]
    async fn capture_check_is_local_recorded_once_and_rejects_pause() {
        let (proxy, rx) = loopback_proxy().await;
        let port = proxy.addr().port();
        proxy.apply_command(ProxyCommand::SetUpstream(Some("http://127.0.0.1:0".into())));
        proxy.apply_command(ProxyCommand::SetThrottle(ThrottleConfig {
            drop_rate_pct: 100,
            ..Default::default()
        }));
        proxy.apply_command(ProxyCommand::UpdateRules(RuleSet {
            rules: vec![Rule {
                name: "Inject".into(),
                enabled: true,
                host: Some("jetman.test".into()),
                path: None,
                method: None,
                action: RuleAction::SetRequestHeader {
                    header: "X-Injected".into(),
                    value: "yes".into(),
                },
            }],
        }));
        let attempt = Uuid::new_v4();
        check_capture(port, attempt).await.unwrap();
        let ex = tokio::time::timeout(Duration::from_secs(1), next_exchange(&rx))
            .await
            .unwrap();
        assert!(ex.completed && ex.upstream.is_none() && ex.mutations.is_empty());
        assert_eq!(ex.status, Some(200));
        assert_eq!(ex.host, "jetman.test");
        assert_eq!(ex.path, "/jetman-check");
        assert_eq!(ex.url(), capture_check_url(attempt));
        assert_eq!(ex.response_body.bytes, CHECK_JSON.as_bytes());
        assert!(
            ex.request_headers
                .iter()
                .any(|h| h.name == "host" && h.value == "jetman.test")
        );
        assert!(
            ex.response_headers
                .iter()
                .any(|h| h.name == "content-type" && h.value == "application/json")
        );
        proxy.apply_command(ProxyCommand::SetRecording(false));
        assert!(
            check_capture(port, Uuid::new_v4())
                .await
                .unwrap_err()
                .to_string()
                .contains("503")
        );
        while let Ok(event) = rx.try_recv() {
            assert!(!matches!(event, ProxyEvent::Exchange(_)));
        }
    }

    #[test]
    fn capture_check_accepts_only_the_reserved_path_and_optional_attempt() {
        let url = capture_check_url(Uuid::new_v4());
        assert!(is_capture_check_uri(&url));
        assert!(is_capture_check_uri(CAPTURE_CHECK_URL));
        assert!(is_capture_check_uri("/jetman-check"));
        assert!(!is_capture_check_uri(&format!("{url}&more=1")));
        assert!(!is_capture_check_uri("/jetman-check?check=bad"));
        assert!(!is_capture_check_uri("/jetman-check?other=1"));
        assert!(!is_capture_check_uri("/favicon.ico"));
    }

    #[tokio::test]
    async fn capture_check_rejects_unrelated_http_success() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let attempt = Uuid::new_v4();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(sock.read_u8().await.unwrap());
            }
            let request = format!("GET {} HTTP/1.1\r\n", capture_check_url(attempt));
            assert!(headers.starts_with(request.as_bytes()));
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
            )
            .await
            .unwrap();
        });
        assert!(check_capture(port, attempt).await.is_err());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn tunnel_is_visible_before_eof_and_keeps_its_recording_decision() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (proxy, rx) = loopback_proxy().await;
            proxy.apply_command(ProxyCommand::SetSslDecryptAll(false));
            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = origin.local_addr().unwrap();
            for recording in [true, false] {
                let mut client = TcpStream::connect(proxy.addr()).await.unwrap();
                let req = format!("CONNECT {addr} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
                client.write_all(req.as_bytes()).await.unwrap();
                let (mut sock, _) = origin.accept().await.unwrap();
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(client.read_u8().await.unwrap());
                }
                assert!(headers.starts_with(b"HTTP/1.1 200"));
                let pending = if recording {
                    let ex = next_exchange(&rx).await;
                    assert!(!ex.completed);
                    assert_eq!(ex.status, Some(200));
                    assert_eq!(ex.protocol, ProtocolKind::HttpsTunnel);
                    Some(ex)
                } else {
                    None
                };
                proxy.apply_command(ProxyCommand::SetRecording(!recording));
                client.write_all(b"a").await.unwrap();
                assert_eq!(sock.read_u8().await.unwrap(), b'a');
                sock.write_all(b"bc").await.unwrap();
                client.shutdown().await.unwrap();
                sock.shutdown().await.unwrap();
                let mut bytes = Vec::new();
                client.read_to_end(&mut bytes).await.unwrap();
                assert_eq!(bytes, b"bc");
                if let Some(open) = pending {
                    let done = next_exchange(&rx).await;
                    assert!(done.completed && done.error.is_none());
                    assert_eq!((open.id, open.uuid), (done.id, done.uuid));
                    assert_eq!(done.request_body.total_len, 1);
                    assert_eq!(done.response_body.total_len, 2);
                }
                while let Ok(event) = rx.try_recv() {
                    assert!(!matches!(event, ProxyEvent::Exchange(_)));
                }
            }
        })
        .await
        .unwrap();
    }

    async fn start_request(
        proxy: &ProxyServer,
        origin: &TcpListener,
    ) -> (tokio::net::TcpStream, tokio::net::TcpStream) {
        let addr = origin.local_addr().unwrap();
        let mut client = tokio::net::TcpStream::connect(proxy.addr()).await.unwrap();
        let request = format!("GET http://{addr}/ HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        client.write_all(request.as_bytes()).await.unwrap();
        let (mut sock, _) = origin.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(sock.read_u8().await.unwrap());
        }
        (client, sock)
    }

    #[tokio::test]
    async fn recording_is_decided_when_http_request_starts() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (proxy, rx) = loopback_proxy().await;
            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            for recording in [true, false] {
                // The origin has received the request but hasn't sent a response yet.
                let (mut client, mut sock) = start_request(&proxy, &origin).await;
                proxy.apply_command(ProxyCommand::SetRecording(!recording));
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await
                    .unwrap();
                let mut response = Vec::new();
                while !response.ends_with(b"\r\n\r\nok") {
                    response.push(client.read_u8().await.unwrap());
                }
                let mut exchanges = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|event| {
                    if let ProxyEvent::Exchange(ex) = event {
                        Some(ex)
                    } else {
                        None
                    }
                });
                if recording {
                    let pending = exchanges.next().expect("pending before pause");
                    assert!(!pending.completed);
                    let done = exchanges.next().expect("completion during pause");
                    assert_eq!(pending.id, done.id);
                    assert_eq!(pending.uuid, done.uuid);
                    assert!(done.completed);
                    assert_eq!(done.status, Some(200));
                }
                assert!(exchanges.next().is_none());
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn disconnected_stream_completes_with_error_and_original_status() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (proxy, rx) = loopback_proxy().await;
            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (mut client, mut sock) = start_request(&proxy, &origin).await;
            sock.write_all(
                b"HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: 10\r\n\r\nshort",
            )
            .await
            .unwrap();
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\nshort") {
                response.push(client.read_u8().await.unwrap());
            }
            assert!(response.starts_with(b"HTTP/1.1 206"));
            drop(client);
            // Keep the origin idle so only the downstream disconnect can finish the stream.
            loop {
                if let ProxyEvent::Exchange(ex) = rx.recv().await.unwrap()
                    && ex.completed
                {
                    assert_eq!(ex.status, Some(206));
                    assert_eq!(ex.response_body.bytes, b"short");
                    assert!(ex.error.unwrap().contains("Client disconnected"));
                    break;
                }
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn proxies_http_captures_exchange_and_traces_rule_mutations() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = origin.accept().await {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let has_injected = req_text.to_ascii_lowercase().contains("x-jetman: active");
                let body = format!(r#"{{"hello":"world","injected":{has_injected}}}"#);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let ca = CertificateAuthority::load_or_create(tmp.path()).unwrap();
        let rules = RuleSet {
            rules: vec![
                Rule {
                    name: "Inject Header".into(),
                    enabled: true,
                    host: Some("127.0.0.1".into()),
                    path: Some("/api/demo".into()),
                    method: Some("GET".into()),
                    action: RuleAction::SetRequestHeader {
                        header: "X-JetMan".into(),
                        value: "active".into(),
                    },
                },
                Rule {
                    name: "Rewrite Greeting".into(),
                    enabled: true,
                    host: Some("127.0.0.1".into()),
                    path: Some("/api/demo".into()),
                    method: None,
                    action: RuleAction::RewriteResponseBody {
                        pattern: "world".into(),
                        replacement: "jetman".into(),
                    },
                },
            ],
        };
        let (tx, rx) = async_channel::unbounded();
        let proxy = ProxyServer::start(
            ProxyConfig {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ..Default::default()
            },
            ca,
            rules,
            tx,
        )
        .await
        .unwrap();

        let mut client = tokio::net::TcpStream::connect(proxy.addr()).await.unwrap();
        let raw_req = format!(
            "GET http://{origin_addr}/api/demo HTTP/1.1\r\nHost: {origin_addr}\r\nUser-Agent: curl/8.7.1\r\nConnection: close\r\n\r\n"
        );
        client.write_all(raw_req.as_bytes()).await.unwrap();
        let mut raw_resp = String::new();
        client.read_to_string(&mut raw_resp).await.unwrap();
        assert!(raw_resp.contains(r#""hello":"jetman""#), "resp={raw_resp}");
        assert!(raw_resp.contains(r#""injected":true"#), "resp={raw_resp}");

        let mut captured = None;
        for _ in 0..8 {
            match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
                Ok(Ok(ProxyEvent::Exchange(ex))) if ex.completed => {
                    captured = Some(*ex);
                    break;
                }
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
        let ex = captured.expect("should capture exchange");
        assert_eq!(ex.status, Some(200));
        assert_eq!(ex.client_app.as_deref(), Some("curl"));
        assert_eq!(ex.mutations.len(), 2);
        assert_eq!(ex.mutations[0].rule_name, "Inject Header");
        assert_eq!(ex.mutations[1].rule_name, "Rewrite Greeting");
    }

    #[tokio::test]
    async fn truncated_buffered_response_completes_pending_exchange() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = origin.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(sock.read_u8().await.unwrap());
            }
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nshort",
            )
            .await
            .unwrap();
            sock.shutdown().await.unwrap();
        });

        let (proxy, rx) = loopback_proxy().await;

        let mut client = tokio::net::TcpStream::connect(proxy.addr()).await.unwrap();
        let request = format!(
            "GET http://{origin_addr}/short HTTP/1.1\r\nHost: {origin_addr}\r\nConnection: close\r\n\r\n"
        );
        client.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with("HTTP/1.1 502"), "{response}");

        let mut exchanges = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|event| {
            if let ProxyEvent::Exchange(ex) = event {
                Some(ex)
            } else {
                None
            }
        });
        let pending = exchanges.next().expect("pending exchange");
        assert!(!pending.completed);
        let failed = exchanges.next().expect("completed exchange");
        assert_eq!(failed.id, pending.id);
        assert_eq!(failed.uuid, pending.uuid);
        assert!(failed.completed);
        assert_eq!(failed.status, Some(502));
        assert_eq!(failed.path, "/short");
        assert_eq!(failed.protocol, pending.protocol);
        let error = failed.error.as_deref().expect("body read error");
        assert!(error.starts_with("Read upstream body: "));
        assert!(response.contains(error));
        assert_eq!(failed.response_body.bytes, error.as_bytes());
    }

    #[tokio::test]
    async fn serves_mobile_certificate_portal_and_mobileconfig() {
        let tmp = tempfile::tempdir().unwrap();
        let ca = CertificateAuthority::load_or_create(tmp.path()).unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let proxy = ProxyServer::start(
            ProxyConfig {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ..Default::default()
            },
            ca,
            RuleSet::default(),
            tx,
        )
        .await
        .unwrap();

        let mut sock = tokio::net::TcpStream::connect(proxy.addr()).await.unwrap();
        let req = format!(
            "GET /ca.mobileconfig HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            proxy.addr()
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        sock.read_to_string(&mut resp).await.unwrap();
        assert!(
            resp.contains("application/x-apple-aspen-config"),
            "resp={resp}"
        );
        assert!(resp.contains("com.apple.security.root"), "resp={resp}");
    }

    #[tokio::test]
    async fn pauses_at_response_breakpoint_edits_and_resumes() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = origin.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"ok":true,"price":100}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let ca = CertificateAuthority::load_or_create(tmp.path()).unwrap();
        let rules = RuleSet {
            rules: vec![Rule {
                name: "Pause Checkout".into(),
                enabled: true,
                host: Some("127.0.0.1".into()),
                path: Some("/checkout".into()),
                method: None,
                action: RuleAction::Breakpoint {
                    request: false,
                    response: true,
                },
            }],
        };
        let (tx, rx) = async_channel::unbounded();
        let proxy = ProxyServer::start(
            ProxyConfig {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ..Default::default()
            },
            ca,
            rules,
            tx,
        )
        .await
        .unwrap();
        let proxy_addr = proxy.addr();

        // Issue request in background task while waiting for breakpoint event
        let client_task = tokio::spawn(async move {
            let mut client = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
            let raw_req = format!(
                "GET http://{origin_addr}/checkout HTTP/1.1\r\nHost: {origin_addr}\r\nConnection: close\r\n\r\n"
            );
            client.write_all(raw_req.as_bytes()).await.unwrap();
            let mut raw_resp = String::new();
            client.read_to_string(&mut raw_resp).await.unwrap();
            raw_resp
        });

        let mut hit = None;
        for _ in 0..8 {
            match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
                Ok(Ok(ProxyEvent::BreakpointHit(bp))) => {
                    hit = Some(*bp);
                    break;
                }
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
        let bp = hit.expect("should hit response breakpoint");
        assert_eq!(bp.status, Some(200));
        assert!(bp.body.contains("\"price\":100"));

        proxy.apply_command(ProxyCommand::ResolveBreakpoint {
            id: bp.id,
            decision: BreakpointDecision::Continue {
                status: Some(422),
                headers: bp.headers,
                body: r#"{"ok":false,"edited":"by-breakpoint"}"#.into(),
            },
        });

        let raw_resp = client_task.await.unwrap();
        assert!(raw_resp.contains("422"), "resp={raw_resp}");
        assert!(
            raw_resp.contains(r#""edited":"by-breakpoint""#),
            "resp={raw_resp}"
        );
    }

    #[test]
    fn ssl_bypass_wildcard_matches_subdomains_and_root() {
        assert!(host_matches_pattern("gateway.icloud.com", "*.icloud.com"));
        assert!(host_matches_pattern("icloud.com", "*.icloud.com"));
        assert!(!host_matches_pattern("noticloud.com", "*.icloud.com"));
        assert!(host_matches_pattern("api.bank.com", "api.bank.com"));
    }

    #[tokio::test]
    async fn streams_media_response_passthrough_with_bounded_capture() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        let payload = vec![b'J'; 256 * 1024];
        let payload_len = payload.len();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = origin.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {payload_len}\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&payload).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let ca = CertificateAuthority::load_or_create(tmp.path()).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let proxy = ProxyServer::start(
            ProxyConfig {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ..Default::default()
            },
            ca,
            RuleSet::default(),
            tx,
        )
        .await
        .unwrap();

        let mut client = tokio::net::TcpStream::connect(proxy.addr()).await.unwrap();
        let raw_req = format!(
            "GET http://{origin_addr}/clip.mp4 HTTP/1.1\r\nHost: {origin_addr}\r\nConnection: close\r\n\r\n"
        );
        client.write_all(raw_req.as_bytes()).await.unwrap();
        let mut resp_bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut resp_bytes))
            .await
            .unwrap()
            .unwrap();
        let header_end = resp_bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        assert_eq!(resp_bytes.len() - (header_end + 4), payload_len);

        let mut completed = None;
        for _ in 0..16 {
            match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
                Ok(Ok(ProxyEvent::Exchange(ex))) if ex.completed => {
                    completed = Some(*ex);
                    break;
                }
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
        let ex = completed.expect("should emit completed streamed exchange");
        assert_eq!(ex.error, None);
        assert_eq!(ex.response_body.total_len, payload_len);
    }
}
