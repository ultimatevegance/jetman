use anyhow::Result;
use async_channel::{Receiver, Sender};
use jetman_core::HttpExchange;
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
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

#[derive(Debug, Clone)]
pub enum WorkerCommand {
    Proxy(ProxyCommand),
    Rebind { port: u16, allow_lan: bool },
    SetMcp { enabled: bool, port: u16 },
    SyncMcpSnapshot(McpSnapshot),
    SendCompose(ComposeRequest),
    RunRepeatBatch(RepeatBatchConfig),
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Status(ProxyStatus),
    McpStatus(McpStatus),
    Exchange(Box<HttpExchange>),
    ComposeResult(Box<HttpExchange>),
    RepeatProgress(RepeatBatchStats),
    BreakpointHit(Box<PendingBreakpoint>),
    ProposedRule(Box<Rule>),
    Log(String),
    Error(String),
}

pub struct WorkerHandle {
    pub tx: Sender<WorkerCommand>,
    pub rx: Receiver<WorkerEvent>,
    pub ca_cert_path: PathBuf,
    pub ca_fingerprint: String,
    thread: Option<thread::JoinHandle<()>>,
}

pub struct WorkerStartConfig {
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

        let handle = thread::Builder::new()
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
                    let mut current_recording = true;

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

                    let mut server = start_with_fallback(
                        &current_config,
                        &ca,
                        &current_rules,
                        &proxy_evt_tx,
                        &evt_tx,
                    )
                    .await;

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

                    let compose_fallback_id = Arc::new(AtomicU64::new(1_000_000));
                    while let Ok(cmd) = cmd_rx.recv().await {
                        match cmd {
                            WorkerCommand::Proxy(pcmd) => {
                                match &pcmd {
                                    ProxyCommand::SetRecording(r) => current_recording = *r,
                                    ProxyCommand::SetSslDecryptAll(s) => {
                                        current_config.ssl_decrypt_all = *s;
                                    }
                                    ProxyCommand::SetSslBypassHosts(hosts) => {
                                        current_config.ssl_bypass_hosts = hosts.clone();
                                    }
                                    ProxyCommand::SetUpstream(u) => {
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
                                )
                                .await;
                                if let Some(srv) = &server {
                                    srv.apply_command(ProxyCommand::SetRecording(
                                        current_recording,
                                    ));
                                }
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
                                let id = server
                                    .as_ref()
                                    .map(|s| s.next_exchange_id())
                                    .unwrap_or_else(|| {
                                        compose_fallback_id.fetch_add(1, Ordering::Relaxed)
                                    });
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let ex = execute_compose(id, req).await;
                                    let _ = tx.send(WorkerEvent::ComposeResult(Box::new(ex))).await;
                                });
                            }
                            WorkerCommand::RunRepeatBatch(batch_cfg) => {
                                let seq = compose_fallback_id.clone();
                                let id_gen: Arc<dyn Fn() -> u64 + Send + Sync> =
                                    Arc::new(move || seq.fetch_add(1, Ordering::Relaxed));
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
                            WorkerCommand::Shutdown => break,
                        }
                    }
                    drop(mcp_server);
                    drop(server);
                });
            })?;

        Ok(Self {
            tx: cmd_tx,
            rx: evt_rx,
            ca_cert_path,
            ca_fingerprint,
            thread: Some(handle),
        })
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.try_send(WorkerCommand::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn start_with_fallback(
    config: &ProxyConfig,
    ca: &std::sync::Arc<CertificateAuthority>,
    rules: &RuleSet,
    proxy_evt_tx: &Sender<ProxyEvent>,
    evt_tx: &Sender<WorkerEvent>,
) -> Option<ProxyServer> {
    match ProxyServer::start(
        config.clone(),
        ca.clone(),
        rules.clone(),
        proxy_evt_tx.clone(),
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
            match ProxyServer::start(fallback, ca.clone(), rules.clone(), proxy_evt_tx.clone())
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
