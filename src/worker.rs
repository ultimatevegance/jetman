use anyhow::Result;
use async_channel::{Receiver, Sender};
use jetman_core::HttpExchange;
use jetman_os::system_proxy::{ProxyAuthorizationDenied, ProxyConflict};
use jetman_os::{BrowserSession, CaptureBrowser, SystemProxyManager};
use jetman_proxy::{
    CertificateAuthority, ComposeRequest, McpServer, McpSnapshot, McpStatus, PendingBreakpoint,
    ProxyCommand, ProxyConfig, ProxyEvent, ProxyServer, ProxyStatus, RepeatBatchConfig,
    RepeatBatchStats, ThrottleConfig, execute_compose, run_repeat_batch,
};
use jetman_rules::{Rule, RuleSet};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum WorkerCommand {
    Proxy(ProxyCommand),
    Setup(SetupAction, u64, Arc<AtomicBool>),
    CheckCapture(Uuid),
    LaunchBrowser(CaptureBrowser, Uuid, Instant),
    CancelBrowser(Uuid),
    CloseBrowser,
    Rebind { port: u16, allow_lan: bool },
    SetMcp { enabled: bool, port: u16 },
    SyncMcpSnapshot(McpSnapshot),
    SendCompose(ComposeRequest),
    RunRepeatBatch(RepeatBatchConfig),
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Status(ProxyStatus),
    RecoveryRequired,
    Setup(SetupAction, SetupStatus, Option<String>),
    CaptureChecked(Uuid, Result<(), String>),
    BrowserState(bool, Option<String>),
    McpStatus(McpStatus),
    Exchange(Box<HttpExchange>),
    ComposeResult(Box<HttpExchange>),
    RepeatProgress(RepeatBatchStats),
    BreakpointHit(Box<PendingBreakpoint>),
    ProposedRule(Box<Rule>),
    Log(String),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupAction {
    Refresh,
    Enable,
    Restore,
    Recover,
    Archive,
}

#[derive(Clone, Debug, Default)]
pub struct SetupStatus {
    pub generation: u64,
    pub network: Option<String>,
    pub vpn_managed: bool,
    pub owned_service: Option<String>,
    pub pending_recovery: bool,
    pub listener_deferred: bool,
    pub conflict: bool,
    pub authorization_denied: bool,
    pub effective: bool,
    pub trusted: Option<bool>,
}

pub struct WorkerHandle {
    pub tx: Sender<WorkerCommand>,
    pub rx: Receiver<WorkerEvent>,
    pub recording: Arc<AtomicBool>,
    pub ca_cert_path: PathBuf,
    pub ca_fingerprint: String,
    data_dir: PathBuf,
    stopped: mpsc::Receiver<ShutdownReport>,
}

#[derive(Default)]
pub struct ShutdownReport {
    pub proxy_error: Option<String>,
    pub browser_error: Option<String>,
}

// An existing system route must be in effect before the first redirected
// request. Never silently replace a different user-configured upstream.
fn capture_upstream(
    configured: Option<&str>,
    existing: Option<&str>,
    port: u16,
) -> Result<Option<String>> {
    let parse =
        |raw: &str| jetman_proxy::ProxyEndpoint::for_listener(raw, port).map_err(|_| ProxyConflict);
    if let (Some(a), Some(b)) = (
        configured.map(parse).transpose()?,
        existing.map(parse).transpose()?,
    ) {
        anyhow::ensure!(a == b, ProxyConflict);
    }
    Ok(configured.or(existing).map(str::to_owned))
}

pub struct WorkerStartConfig {
    pub sys_proxy: Arc<Mutex<SystemProxyManager>>,
    pub data_dir: PathBuf,
    pub port: u16,
    pub allow_lan: bool,
    pub ssl_decrypt_all: bool,
    pub ssl_bypass_hosts: Vec<String>,
    pub upstream_proxy: Option<String>,
    pub throttle: ThrottleConfig,
    pub rules: RuleSet,
    pub mcp_enabled: bool,
    pub mcp_port: u16,
}

impl WorkerHandle {
    pub fn spawn(cfg: WorkerStartConfig) -> Result<Self> {
        let WorkerStartConfig {
            sys_proxy,
            data_dir,
            port,
            allow_lan,
            ssl_decrypt_all,
            ssl_bypass_hosts,
            upstream_proxy,
            throttle,
            rules,
            mcp_enabled,
            mcp_port,
        } = cfg;
        let ca_dir = data_dir.join("ca");
        let ca = CertificateAuthority::load_or_create(&ca_dir)?;
        let ca_cert_path = ca.cert_path().to_path_buf();
        let ca_fingerprint = ca.fingerprint_sha256().to_string();

        let (cmd_tx, cmd_rx) = async_channel::unbounded::<WorkerCommand>();
        let (evt_tx, evt_rx) = async_channel::unbounded::<WorkerEvent>();

        let (done, stopped) = mpsc::channel();
        let shutdown_dir = data_dir.clone();
        let recording = Arc::new(AtomicBool::new(true));
        let current_recording = recording.clone();
        thread::Builder::new()
            .name("jetman-proxy-worker".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .worker_threads(4)
                    .build()
                else {
                    let _ = evt_tx.try_send(WorkerEvent::Error(
                        "Failed to start Tokio proxy runtime".into(),
                    ));
                    return;
                };

                rt.block_on(async move {
                    let (proxy_evt_tx, proxy_evt_rx) = async_channel::unbounded::<ProxyEvent>();
                    let mut current_config = ProxyConfig {
                        listen_addr: SocketAddr::from(([127, 0, 0, 1], port)),
                        allow_lan,
                        ssl_decrypt_all,
                        ssl_hosts: vec![],
                        ssl_bypass_hosts,
                        upstream_proxy,
                        throttle,
                    };
                    let mut current_rules = rules;
                    let mut temporary_upstream = false;

                    let ui_tx = evt_tx.clone();
                    tokio::spawn(async move {
                        while let Ok(ev) = proxy_evt_rx.recv().await {
                            let mapped = match ev {
                                ProxyEvent::Status(s) => WorkerEvent::Status(s),
                                ProxyEvent::Exchange(ex) => WorkerEvent::Exchange(ex),
                                ProxyEvent::BreakpointHit(bp) => WorkerEvent::BreakpointHit(bp),
                                ProxyEvent::Log(msg) => WorkerEvent::Log(msg),
                            };
                            let _ = ui_tx.send(mapped).await;
                        }
                    });

                    // A stale OS route might still point at this port and depend
                    // on an upstream from the previous capture. Don't accept a
                    // single request on it until recovery is resolved.
                    let mut server = if SystemProxyManager::pending_recovery(&data_dir) {
                        let _ = evt_tx.try_send(WorkerEvent::RecoveryRequired);
                        None
                    } else {
                        start_with_fallback(
                            &current_config,
                            &ca,
                            &current_rules,
                            &proxy_evt_tx,
                            &evt_tx,
                            &current_recording,
                        )
                        .await
                    };

                    let mcp_snapshot = Arc::new(RwLock::new(McpSnapshot {
                        exchanges: vec![],
                        baseline: vec![],
                        rules: current_rules.clone(),
                    }));
                    let (proposed_tx, proposed_rx) = async_channel::unbounded::<Rule>();
                    let ui_prop_tx = evt_tx.clone();
                    tokio::spawn(async move {
                        while let Ok(rule) = proposed_rx.recv().await {
                            let _ = ui_prop_tx
                                .send(WorkerEvent::ProposedRule(Box::new(rule)))
                                .await;
                        }
                    });

                    let mut mcp_server: Option<McpServer> = if mcp_enabled {
                        match McpServer::start(mcp_port, mcp_snapshot.clone(), proposed_tx.clone())
                            .await
                        {
                            Ok(srv) => {
                                let _ = evt_tx
                                    .send(WorkerEvent::McpStatus(McpStatus {
                                        running: true,
                                        addr: srv.addr(),
                                    }))
                                    .await;
                                Some(srv)
                            }
                            Err(err) => {
                                let _ = evt_tx
                                    .send(WorkerEvent::Error(format!("MCP server failed: {err}")))
                                    .await;
                                None
                            }
                        }
                    } else {
                        None
                    };

                    let mut browser_session: Option<(Uuid, BrowserSession)> = None;
                    loop {
                        // Closing the command channel has priority over queued work,
                        // particularly a pending request to enable the system proxy.
                        if cmd_rx.is_closed() {
                            break;
                        }
                        if browser_session
                            .as_mut()
                            .is_some_and(|(_, s)| !s.is_running())
                        {
                            browser_session = None;
                            let _ = evt_tx.try_send(WorkerEvent::BrowserState(false, None));
                        }
                        let received = if browser_session.is_some() {
                            match tokio::time::timeout(Duration::from_secs(1), cmd_rx.recv()).await
                            {
                                Ok(value) => value,
                                Err(_) => continue,
                            }
                        } else {
                            cmd_rx.recv().await
                        };
                        let Ok(cmd) = received else { break };
                        if cmd_rx.is_closed() {
                            break;
                        }
                        match cmd {
                            WorkerCommand::CheckCapture(attempt) => {
                                let port = server.as_ref().map(|s| s.addr().port());
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let result = if let Some(port) = port {
                                        jetman_proxy::check_capture(port, attempt)
                                            .await
                                            .map_err(|e| e.to_string())
                                    } else {
                                        Err(String::new())
                                    };
                                    let _ =
                                        tx.try_send(WorkerEvent::CaptureChecked(attempt, result));
                                });
                            }
                            WorkerCommand::LaunchBrowser(browser, attempt, deadline) => {
                                let port = server.as_ref().map_or(0, |s| s.addr().port());
                                let url = jetman_proxy::capture_check_url(attempt);
                                let result = if browser_session.is_some()
                                    || port == 0
                                    || Instant::now() >= deadline
                                {
                                    Err(String::new())
                                } else {
                                    browser
                                        .launch(port, &url)
                                        .and_then(|session| {
                                            anyhow::ensure!(
                                                Instant::now() < deadline && !cmd_rx.is_closed(),
                                                "Browser launch expired"
                                            );
                                            browser_session = Some((attempt, session));
                                            let _ = evt_tx
                                                .try_send(WorkerEvent::BrowserState(true, None));
                                            Ok(())
                                        })
                                        .map_err(|e| e.to_string())
                                };
                                let _ =
                                    evt_tx.try_send(WorkerEvent::CaptureChecked(attempt, result));
                            }
                            WorkerCommand::CloseBrowser | WorkerCommand::CancelBrowser(_) => {
                                if let WorkerCommand::CancelBrowser(attempt) = cmd
                                    && !browser_session
                                        .as_ref()
                                        .is_some_and(|(id, _)| *id == attempt)
                                {
                                    continue;
                                }
                                let error = browser_session
                                    .as_mut()
                                    .and_then(|(_, s)| s.close().err())
                                    .map(|e| e.to_string());
                                if error.is_none() {
                                    browser_session = None;
                                }
                                let _ = evt_tx.try_send(WorkerEvent::BrowserState(
                                    browser_session.is_some(),
                                    error,
                                ));
                            }
                            WorkerCommand::Setup(action, generation, quit_requested) => {
                                // Serial with listener rebind/shutdown; the UI and proxy
                                // connections stay responsive during macOS authorization.
                                let port = server.as_ref().map_or(0, |s| s.addr().port());
                                let (result, owned_service, shared_socks_port) = {
                                    let mut manager =
                                        sys_proxy.lock().unwrap_or_else(|e| e.into_inner());
                                    let result = match action {
                                        SetupAction::Refresh => Ok(()),
                                        SetupAction::Recover => {
                                            SystemProxyManager::recover_stale_backup(&data_dir)
                                                .map(|_| ())
                                        }
                                        SetupAction::Archive => {
                                            SystemProxyManager::archive_stale_backup(&data_dir)
                                        }
                                        SetupAction::Enable => manager
                                            .enable_while_running(
                                                &data_dir,
                                                port,
                                                |existing| {
                                                    let srv =
                                                        server.as_ref().ok_or(ProxyConflict)?;
                                                    let upstream = capture_upstream(
                                                        current_config.upstream_proxy.as_deref(),
                                                        existing,
                                                        port,
                                                    )?;
                                                    if upstream != current_config.upstream_proxy {
                                                        temporary_upstream = true;
                                                        current_config.upstream_proxy =
                                                            upstream.clone();
                                                        srv.apply_command(
                                                            ProxyCommand::SetUpstream(
                                                                upstream.clone(),
                                                            ),
                                                        );
                                                    }
                                                    anyhow::ensure!(
                                                        srv.status().upstream_proxy == upstream
                                                            && !cmd_rx.is_closed(),
                                                        ProxyConflict
                                                    );
                                                    Ok(())
                                                },
                                                || {
                                                    !cmd_rx.is_closed()
                                                        && !quit_requested.load(Ordering::Acquire)
                                                },
                                            )
                                            .map(|_| ()),
                                        SetupAction::Restore => {
                                            manager.disable_and_restore(&data_dir)
                                        }
                                    };
                                    // Also undo the temporary route on failed takeover. If
                                    // rollback itself failed, keep it until restoration succeeds.
                                    if temporary_upstream && !manager.is_active() {
                                        current_config.upstream_proxy = None;
                                        temporary_upstream = false;
                                        if let Some(srv) = &server {
                                            srv.apply_command(ProxyCommand::SetUpstream(None));
                                        }
                                    }
                                    (
                                        result,
                                        manager.active_service().map(str::to_owned),
                                        manager.shared_socks_port(),
                                    )
                                };
                                let pending_recovery = owned_service.is_none()
                                    && SystemProxyManager::pending_recovery(&data_dir);
                                let resume_listener = server.is_none()
                                    && matches!(
                                        action,
                                        SetupAction::Recover
                                            | SetupAction::Archive
                                            | SetupAction::Refresh
                                    )
                                    && result.is_ok()
                                    && !pending_recovery
                                    && !cmd_rx.is_closed();
                                let listener_deferred =
                                    resume_listener && quit_requested.load(Ordering::Acquire);
                                if resume_listener && !listener_deferred {
                                    server = start_with_fallback(
                                        &current_config,
                                        &ca,
                                        &current_rules,
                                        &proxy_evt_tx,
                                        &evt_tx,
                                        &current_recording,
                                    )
                                    .await;
                                }
                                let port = server.as_ref().map_or(0, |s| s.addr().port());
                                // Read-only probes must not hold the manager lock or block
                                // request handling, rebinds or restoration during shutdown.
                                let tx = evt_tx.clone();
                                let cert = ca.cert_path().to_owned();
                                tokio::task::spawn_blocking(move || {
                                    let status = SetupStatus {
                                        generation,
                                        network: SystemProxyManager::recommended_service().ok(),
                                        vpn_managed: SystemProxyManager::vpn_manages_proxy(),
                                        pending_recovery,
                                        listener_deferred,
                                        conflict: result
                                            .as_ref()
                                            .is_err_and(|e| e.is::<ProxyConflict>()),
                                        authorization_denied: result
                                            .as_ref()
                                            .is_err_and(|e| e.is::<ProxyAuthorizationDenied>()),
                                        owned_service,
                                        effective: port != 0
                                            && SystemProxyManager::is_effective_with_socks(
                                                port,
                                                shared_socks_port,
                                            ),
                                        trusted: jetman_os::ca_is_trusted(&cert),
                                    };
                                    let _ = tx.try_send(WorkerEvent::Setup(
                                        action,
                                        status,
                                        result.err().map(|err| format!("{err:#}")),
                                    ));
                                });
                            }
                            WorkerCommand::Proxy(pcmd) => {
                                match &pcmd {
                                    ProxyCommand::SetRecording(r) => {
                                        current_recording.store(*r, Ordering::Release);
                                        continue;
                                    }
                                    ProxyCommand::SetSslDecryptAll(s) => {
                                        current_config.ssl_decrypt_all = *s;
                                    }
                                    ProxyCommand::SetSslBypassHosts(hosts) => {
                                        current_config.ssl_bypass_hosts = hosts.clone();
                                    }
                                    ProxyCommand::SetUpstream(u) => {
                                        let port = server.as_ref().map_or(0, |s| s.addr().port());
                                        if capture_upstream(u.as_deref(), None, port).is_err()
                                            || sys_proxy
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .is_active()
                                        {
                                            continue;
                                        }
                                        current_config.upstream_proxy = u.clone();
                                    }
                                    ProxyCommand::SetThrottle(t) => {
                                        current_config.throttle = t.clone();
                                    }
                                    ProxyCommand::UpdateRules(rs) => {
                                        current_rules = rs.clone();
                                    }
                                    ProxyCommand::ResolveBreakpoint { .. } => {}
                                }
                                if let Some(srv) = &server {
                                    srv.apply_command(pcmd);
                                }
                            }
                            WorkerCommand::Rebind { port, allow_lan } => {
                                if browser_session.is_some()
                                    || SystemProxyManager::pending_recovery(&data_dir)
                                    || sys_proxy
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .is_active()
                                {
                                    continue;
                                }
                                drop(server.take());
                                current_config.listen_addr =
                                    SocketAddr::from(([127, 0, 0, 1], port));
                                current_config.allow_lan = allow_lan;
                                server = start_with_fallback(
                                    &current_config,
                                    &ca,
                                    &current_rules,
                                    &proxy_evt_tx,
                                    &evt_tx,
                                    &current_recording,
                                )
                                .await;
                            }
                            WorkerCommand::SetMcp { enabled, port } => {
                                drop(mcp_server.take());
                                if enabled {
                                    match McpServer::start(
                                        port,
                                        mcp_snapshot.clone(),
                                        proposed_tx.clone(),
                                    )
                                    .await
                                    {
                                        Ok(srv) => {
                                            let _ = evt_tx
                                                .send(WorkerEvent::McpStatus(McpStatus {
                                                    running: true,
                                                    addr: srv.addr(),
                                                }))
                                                .await;
                                            mcp_server = Some(srv);
                                        }
                                        Err(err) => {
                                            let _ = evt_tx
                                                .send(WorkerEvent::McpStatus(McpStatus {
                                                    running: false,
                                                    addr: SocketAddr::from(([127, 0, 0, 1], port)),
                                                }))
                                                .await;
                                            let _ = evt_tx
                                                .send(WorkerEvent::Error(format!(
                                                    "MCP bind failed: {err}"
                                                )))
                                                .await;
                                        }
                                    }
                                } else {
                                    let _ = evt_tx
                                        .send(WorkerEvent::McpStatus(McpStatus {
                                            running: false,
                                            addr: SocketAddr::from(([127, 0, 0, 1], port)),
                                        }))
                                        .await;
                                }
                            }
                            WorkerCommand::SyncMcpSnapshot(snap) => {
                                if let Ok(mut guard) = mcp_snapshot.write() {
                                    *guard = snap;
                                }
                            }
                            WorkerCommand::SendCompose(req) => {
                                let id = HttpExchange::allocate_id();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let ex = execute_compose(id, req).await;
                                    let _ = tx.send(WorkerEvent::ComposeResult(Box::new(ex))).await;
                                });
                            }
                            WorkerCommand::RunRepeatBatch(batch_cfg) => {
                                let id_gen: Arc<dyn Fn() -> u64 + Send + Sync> =
                                    Arc::new(HttpExchange::allocate_id);
                                let tx_ex = evt_tx.clone();
                                let on_ex: Arc<dyn Fn(HttpExchange) + Send + Sync> =
                                    Arc::new(move |ex| {
                                        let _ = tx_ex.try_send(WorkerEvent::Exchange(Box::new(ex)));
                                    });
                                let tx_prog = evt_tx.clone();
                                let on_prog: Arc<dyn Fn(RepeatBatchStats) + Send + Sync> =
                                    Arc::new(move |stats| {
                                        let _ =
                                            tx_prog.try_send(WorkerEvent::RepeatProgress(stats));
                                    });
                                tokio::spawn(async move {
                                    run_repeat_batch(batch_cfg, id_gen, on_ex, on_prog).await;
                                });
                            }
                        }
                    }
                    let restored = {
                        let mut manager = sys_proxy.lock().unwrap_or_else(|e| e.into_inner());
                        if manager.is_active() {
                            manager
                                .disable_and_restore(&data_dir)
                                .map_err(|e| format!("{e:#}"))
                        } else {
                            Ok(())
                        }
                    };
                    let browser_error = browser_session
                        .as_mut()
                        .and_then(|(_, session)| session.close().err())
                        .map(|e| format!("{e:#}"));
                    drop(browser_session);
                    drop(mcp_server);
                    drop(server);
                    let _ = done.send(ShutdownReport {
                        proxy_error: restored.err(),
                        browser_error,
                    });
                });
                rt.shutdown_timeout(Duration::from_millis(200));
            })?;

        Ok(Self {
            tx: cmd_tx,
            rx: evt_rx,
            recording,
            ca_cert_path,
            ca_fingerprint,
            data_dir: shutdown_dir,
            stopped,
        })
    }

    pub fn shutdown(self) -> ShutdownReport {
        self.tx.close();
        // Normal window closes restore asynchronously before reaching this point.
        // System-initiated termination can skip that step. Authorization Services
        // may wait indefinitely, so give a pending restore a separate grace period.
        wait_for_shutdown(
            &self.stopped,
            &self.data_dir,
            Duration::from_secs(7),
            Duration::from_secs(60),
        )
    }
}

fn wait_for_shutdown(
    stopped: &mpsc::Receiver<ShutdownReport>,
    data_dir: &std::path::Path,
    timeout: Duration,
    restore_timeout: Duration,
) -> ShutdownReport {
    let mut result = stopped.recv_timeout(timeout);
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout))
        && SystemProxyManager::pending_recovery(data_dir)
    {
        result = stopped.recv_timeout(restore_timeout);
    }
    result.unwrap_or_else(|error| {
        eprintln!("JetMan worker shutdown: {error}");
        ShutdownReport {
            // A cancelled, uncommitted enable has no backup and needs no recovery.
            proxy_error: SystemProxyManager::pending_recovery(data_dir).then(|| error.to_string()),
            browser_error: None,
        }
    })
}

async fn start_with_fallback(
    config: &ProxyConfig,
    ca: &std::sync::Arc<CertificateAuthority>,
    rules: &RuleSet,
    proxy_evt_tx: &Sender<ProxyEvent>,
    evt_tx: &Sender<WorkerEvent>,
    recording: &Arc<AtomicBool>,
) -> Option<ProxyServer> {
    match ProxyServer::start_with_recording(
        config.clone(),
        ca.clone(),
        rules.clone(),
        proxy_evt_tx.clone(),
        recording.clone(),
    )
    .await
    {
        Ok(s) => Some(s),
        Err(err) => {
            let _ = evt_tx
                .send(WorkerEvent::Log(format!(
                    "Port {} busy ({err}); falling back to an available port",
                    config.listen_addr.port()
                )))
                .await;
            let mut fallback = config.clone();
            fallback.listen_addr = SocketAddr::from(([127, 0, 0, 1], 0));
            match ProxyServer::start_with_recording(
                fallback,
                ca.clone(),
                rules.clone(),
                proxy_evt_tx.clone(),
                recording.clone(),
            )
            .await
            {
                Ok(s) => Some(s),
                Err(e2) => {
                    let _ = evt_tx
                        .send(WorkerEvent::Error(format!(
                            "Failed to start proxy listener: {e2}"
                        )))
                        .await;
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SetupAction, ShutdownReport, WorkerCommand, WorkerEvent, WorkerHandle, WorkerStartConfig,
        capture_upstream, wait_for_shutdown,
    };
    use std::{
        fs,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn cancelled_quit_resumes_recovered_listener_with_latest_recording_choice() {
        let dir = std::env::temp_dir().join(format!("jetman-recovery-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let backup = dir.join("system_proxy_backup.json");
        fs::write(&backup, b"pending").unwrap();
        let worker = WorkerHandle::spawn(WorkerStartConfig {
            data_dir: dir.clone(),
            sys_proxy: Default::default(),
            port: 0,
            allow_lan: false,
            ssl_decrypt_all: false,
            ssl_bypass_hosts: vec![],
            upstream_proxy: None,
            throttle: Default::default(),
            rules: Default::default(),
            mcp_enabled: false,
            mcp_port: 0,
        })
        .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(15), async {
            assert!(matches!(
                worker.rx.recv().await.unwrap(),
                WorkerEvent::RecoveryRequired
            ));
            // Simulate recovery being resolved externally. Never ask macOS to
            // change network settings in a workspace test.
            fs::remove_file(backup).unwrap();
            let quit = Arc::new(AtomicBool::new(true));
            let setup = |action, generation| {
                worker
                    .tx
                    .try_send(WorkerCommand::Setup(action, generation, quit.clone()))
                    .unwrap();
            };
            setup(SetupAction::Recover, 1);
            match worker.rx.recv().await.unwrap() {
                WorkerEvent::Setup(SetupAction::Recover, status, None) => {
                    assert!(status.listener_deferred);
                    assert!(!status.pending_recovery);
                }
                event => panic!("expected deferred listener, got {event:?}"),
            }
            worker.recording.store(false, Ordering::Release);
            quit.store(false, Ordering::Release);
            setup(SetupAction::Refresh, 2);
            let port = loop {
                match worker.rx.recv().await.unwrap() {
                    WorkerEvent::Status(status) if status.listening => {
                        assert!(!status.recording);
                        break status.addr.port();
                    }
                    WorkerEvent::Error(error) => panic!("{error}"),
                    _ => {}
                }
            };
            let paused = jetman_proxy::check_capture(port, Uuid::new_v4())
                .await
                .unwrap_err();
            assert!(paused.to_string().contains("HTTP 503"), "{paused:#}");
            worker.recording.store(true, Ordering::Release);
            let id = Uuid::new_v4();
            jetman_proxy::check_capture(port, id).await.unwrap();
            loop {
                if let WorkerEvent::Exchange(ex) = worker.rx.recv().await.unwrap() {
                    assert_eq!(ex.url(), jetman_proxy::capture_check_url(id));
                    if ex.completed {
                        assert_eq!(ex.status, Some(200));
                        break;
                    }
                }
            }
        })
        .await;
        let report = worker.shutdown();
        fs::remove_dir_all(dir).unwrap();
        assert!(report.proxy_error.is_none());
        result.expect("timed out waiting for the resumed listener");
    }

    #[test]
    fn shutdown_timeout_preserves_pending_backup_and_skips_uncommitted_enable() {
        let dir = std::env::temp_dir().join(format!("jetman-shutdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let backup = dir.join("system_proxy_backup.json");
        let (tx, rx) = mpsc::channel();
        let wait = || wait_for_shutdown(&rx, &dir, Duration::ZERO, Duration::ZERO);
        assert!(wait().proxy_error.is_none());
        fs::write(&backup, b"pending").unwrap();
        assert!(wait().proxy_error.is_some());
        drop(tx);
        assert!(wait().proxy_error.is_some());
        assert_eq!(fs::read(&backup).unwrap(), b"pending");
        fs::remove_file(backup).unwrap();
        assert!(wait().proxy_error.is_none());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn worker_shutdown_forwards_restore_and_browser_errors() {
        let (tx, rx) = mpsc::channel();
        tx.send(ShutdownReport {
            proxy_error: Some("restore failed".into()),
            browser_error: Some("browser busy".into()),
        })
        .unwrap();
        let result = wait_for_shutdown(&rx, &std::env::temp_dir(), Duration::ZERO, Duration::ZERO);
        assert_eq!(result.proxy_error.as_deref(), Some("restore failed"));
        assert_eq!(result.browser_error.as_deref(), Some("browser busy"));
    }

    #[test]
    fn desktop_capture_preserves_routes_and_rejects_conflicts() {
        let existing = Some("http://gateway.test:8080");
        assert_eq!(
            capture_upstream(None, existing, 8888).unwrap().as_deref(),
            existing
        );
        assert_eq!(
            capture_upstream(existing, None, 8888).unwrap().as_deref(),
            existing
        );
        assert!(capture_upstream(Some("http://gateway.test:8080/"), existing, 8888).is_ok());
        assert!(capture_upstream(Some("http://other.test:8080"), existing, 8888).is_err());
        assert!(capture_upstream(Some("http://127.0.0.1:8888"), None, 8888).is_err());
        assert!(capture_upstream(None, Some("localhost:8888"), 8888).is_err());
        assert!(capture_upstream(Some("socks5://localhost"), None, 1080).is_err());
        assert!(capture_upstream(Some("localhost:80"), Some("http://localhost/"), 7890).is_ok());
        assert!(capture_upstream(None, None, 8888).unwrap().is_none());
    }
}
