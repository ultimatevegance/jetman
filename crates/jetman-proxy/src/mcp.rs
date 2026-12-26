//! Opt-in, loopback-only, secret-redacted local MCP Server (JSON-RPC 2.0 over HTTP `POST /mcp`)
//! so AI coding agents can inspect captured failures, compare regressions, and propose mock rules
//! (disabled by default for explicit human approval).
use crate::portal::{ProxyBody, full_body};
use anyhow::{Context, Result};
use async_channel::Sender;
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt;
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use jetman_core::{FilterQuery, HttpExchange, RedactionPolicy, compare_sessions, parse_sse_stream};
use jetman_rules::{Rule, RuleAction, RuleSet};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{Arc, RwLock},
};
use tokio::{net::TcpListener, sync::oneshot};

#[derive(Debug, Clone, Default)]
pub struct McpSnapshot {
    pub exchanges: Vec<HttpExchange>,
    pub baseline: Vec<HttpExchange>,
    pub rules: RuleSet,
}

#[derive(Debug, Clone)]
pub struct McpStatus {
    pub running: bool,
    pub addr: SocketAddr,
}

pub struct McpServer {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
}

impl McpServer {
    pub async fn start(
        port: u16,
        snapshot: Arc<RwLock<McpSnapshot>>,
        proposed_rule_tx: Sender<Rule>,
    ) -> Result<Self> {
        // Strictly bind loopback only so LAN/external hosts can never reach the MCP server.
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
            .await
            .with_context(|| format!("bind JetMan MCP server on 127.0.0.1:{port}"))?;
        let addr = listener.local_addr()?;
        let (tx, mut rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else {
                            continue;
                        };
                        let snap = snapshot.clone();
                        let prop_tx = proposed_rule_tx.clone();
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let snap = snap.clone();
                                let prop_tx = prop_tx.clone();
                                async move { Ok::<_, hyper::Error>(handle_mcp_http(req, snap, prop_tx).await) }
                            });
                            let _ = http1::Builder::new().serve_connection(io, svc).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            shutdown: Some(tx),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

async fn handle_mcp_http(
    req: Request<Incoming>,
    snapshot: Arc<RwLock<McpSnapshot>>,
    proposed_rule_tx: Sender<Rule>,
) -> Response<ProxyBody> {
    if req.method() == Method::GET {
        let info = json!({
            "name": "jetman-mcp",
            "version": env!("CARGO_PKG_VERSION"),
            "endpoint": "/mcp",
            "redaction": "enabled",
        });
        return json_response(StatusCode::OK, &info);
    }

    if req.method() != Method::POST {
        return json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            &json!({ "error": "Use POST /mcp with JSON-RPC 2.0" }),
        );
    }

    let body = req
        .into_body()
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    let Ok(rpc) = serde_json::from_slice::<Value>(&body) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            }),
        );
    };

    let id = rpc.get("id").cloned().unwrap_or(Value::Null);
    let method = rpc.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = rpc.get("params").cloned().unwrap_or(Value::Null);

    let reply = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "jetman-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }),
        "notifications/initialized" => {
            return Response::builder()
                .status(StatusCode::ACCEPTED)
                .body(full_body(""))
                .unwrap();
        }
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = execute_tool(name, &args, &snapshot, &proposed_rule_tx);
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [
                        {
                            "type": "text",
                            "text": serde_json::to_string_pretty(&result).unwrap_or_default(),
                        }
                    ]
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unknown MCP method: {method}") }
        }),
    };

    json_response(StatusCode::OK, &reply)
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_exchanges",
            "description": "List captured HTTP/HTTPS/WSS/SSE exchanges using JetMan's filter syntax (e.g. `status:>=400 method:POST host:api duration:>200ms`). Secrets are always redacted.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional JetMan filter query" },
                    "limit": { "type": "integer", "description": "Maximum items to return (default 25, max 100)" }
                }
            }
        },
        {
            "name": "inspect_exchange",
            "description": "Inspect a single captured exchange by ID with redacted headers, decoded body, SSE/LLM summary, WebSocket frames, timings, and Rule Mutation Trace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "exchange_id": { "type": "integer", "description": "Numeric exchange ID from list_exchanges" }
                },
                "required": ["exchange_id"]
            }
        },
        {
            "name": "compare_baseline",
            "description": "Compare current captured session against the saved Baseline snapshot to detect status regressions, latency spikes, and JSON Schema Drift.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_rules",
            "description": "List configured JetMan Rules-as-Code entries and their enabled state.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "propose_mock_rule",
            "description": "Propose a Map Local mock rule in JetMan (created disabled by default so the developer can review and enable it explicitly).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "host": { "type": "string" },
                    "path": { "type": "string" },
                    "method": { "type": "string" },
                    "status": { "type": "integer" },
                    "body": { "type": "string" }
                },
                "required": ["name", "host", "path", "body"]
            }
        }
    ])
}

fn execute_tool(
    name: &str,
    args: &Value,
    snapshot: &Arc<RwLock<McpSnapshot>>,
    proposed_rule_tx: &Sender<Rule>,
) -> Value {
    let policy = RedactionPolicy::default();
    let Ok(snap) = snapshot.read() else {
        return json!({ "error": "Snapshot lock poisoned" });
    };

    match name {
        "list_exchanges" => {
            let q = FilterQuery::parse(args.get("query").and_then(|v| v.as_str()).unwrap_or(""));
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(25)
                .clamp(1, 100) as usize;
            let items: Vec<Value> = snap
                .exchanges
                .iter()
                .rev()
                .filter(|ex| q.matches(ex))
                .take(limit)
                .map(|ex| {
                    json!({
                        "id": ex.id,
                        "method": ex.method,
                        "status": ex.status,
                        "host": ex.host,
                        "path": ex.path_and_query(),
                        "protocol": ex.protocol.label(),
                        "client_app": ex.client_app,
                        "duration_ms": ex.timing.total_ms,
                        "response_bytes": ex.response_body.total_len,
                        "mutated": ex.is_mutated(),
                        "error": ex.error,
                    })
                })
                .collect();
            json!({ "count": items.len(), "exchanges": items })
        }
        "inspect_exchange" => {
            let Some(target_id) = args.get("exchange_id").and_then(|v| v.as_u64()) else {
                return json!({ "error": "Missing numeric exchange_id" });
            };
            let Some(ex) = snap.exchanges.iter().rev().find(|e| e.id == target_id) else {
                return json!({ "error": format!("Exchange #{target_id} not found") });
            };
            let req_headers: Vec<Value> = ex
                .request_headers
                .iter()
                .map(|h| json!({ "name": h.name, "value": policy.redact_header(h) }))
                .collect();
            let res_headers: Vec<Value> = ex
                .response_headers
                .iter()
                .map(|h| json!({ "name": h.name, "value": policy.redact_header(h) }))
                .collect();
            let req_body = ex.request_body.decoded_text().unwrap_or_default();
            let res_body = ex.response_body.decoded_text().unwrap_or_default();
            let sse = ex.is_sse().then(|| parse_sse_stream(&res_body));
            json!({
                "id": ex.id,
                "method": ex.method,
                "url": ex.url(),
                "status": ex.status,
                "protocol": ex.protocol.label(),
                "client_app": ex.client_app,
                "timing": ex.timing,
                "request_headers": req_headers,
                "request_body": truncate_str(&req_body, 16_000),
                "response_headers": res_headers,
                "response_body": truncate_str(&res_body, 16_000),
                "sse_summary": sse,
                "ws_frames_count": ex.ws_frames.len(),
                "ws_frames_preview": ex.ws_frames.iter().take(40).collect::<Vec<_>>(),
                "mutations": ex.mutations,
                "redacted": true,
            })
        }
        "compare_baseline" => {
            let report = compare_sessions(&snap.baseline, &snap.exchanges);
            json!({
                "baseline_count": snap.baseline.len(),
                "current_count": snap.exchanges.len(),
                "report": report,
            })
        }
        "list_rules" => {
            json!({ "rules": snap.rules.rules })
        }
        "propose_mock_rule" => {
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Proposed Mock")
                .to_string();
            let host = args
                .get("host")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("/")
                .to_string();
            let method = args
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_uppercase());
            let status = args.get("status").and_then(|v| v.as_u64()).unwrap_or(200) as u16;
            let body = args
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("{}")
                .to_string();
            let rule = Rule {
                name: name.clone(),
                enabled: false, // Always requires explicit user approval in JetMan UI
                host: (!host.is_empty()).then_some(host),
                path: (!path.is_empty()).then_some(path),
                method,
                action: RuleAction::MapLocal {
                    status,
                    content_type: "application/json; charset=utf-8".into(),
                    body,
                    file_path: None,
                },
            };
            let _ = proposed_rule_tx.try_send(rule);
            json!({
                "status": "proposed",
                "enabled": false,
                "message": format!("Proposed disabled rule `{name}` in JetMan. Review and toggle ON in the Rules tab.")
            })
        }
        other => json!({ "error": format!("Unknown tool `{other}`") }),
    }
}

fn json_response(status: StatusCode, val: &Value) -> Response<ProxyBody> {
    let text = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .header("cache-control", "no-store")
        .body(full_body(text))
        .unwrap()
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars).collect();
        format!("{cut}… [truncated]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetman_core::{BodyData, HeaderEntry, ProtocolKind, TimingMetrics};
    use jiff::Timestamp;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use uuid::Uuid;

    #[tokio::test]
    async fn mcp_server_lists_and_redacts_secrets_on_inspect() {
        let snap = Arc::new(RwLock::new(McpSnapshot {
            exchanges: vec![HttpExchange {
                id: 77,
                uuid: Uuid::new_v4(),
                started_at: Timestamp::now(),
                client_app: Some("Node.js".into()),
                method: "POST".into(),
                scheme: "https".into(),
                host: "api.example.com".into(),
                port: 443,
                path: "/v1/pay".into(),
                query: None,
                protocol: ProtocolKind::Http1,
                decrypted: true,
                status: Some(422),
                reason: Some("Unprocessable Entity".into()),
                request_headers: vec![HeaderEntry::new(
                    "Authorization",
                    "Bearer sk-top-secret-999",
                )],
                response_headers: vec![HeaderEntry::new("Set-Cookie", "sid=supersecret")],
                request_body: BodyData::default(),
                response_body: BodyData::from_bytes(br#"{"error":"bad_qty"}"#.to_vec(), None),
                ws_frames: vec![],
                timing: TimingMetrics::default(),
                mutations: vec![],
                upstream: None,
                error: None,
                completed: true,
            }],
            baseline: vec![],
            rules: RuleSet::default(),
        }));
        let (prop_tx, _prop_rx) = async_channel::unbounded();
        let srv = McpServer::start(0, snap, prop_tx).await.unwrap();

        let payload = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "inspect_exchange",
                "arguments": { "exchange_id": 77 }
            }
        }))
        .unwrap();

        let mut sock = tokio::net::TcpStream::connect(srv.addr()).await.unwrap();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        sock.read_to_string(&mut resp).await.unwrap();

        assert!(resp.contains("bad_qty"), "resp={resp}");
        assert!(resp.contains("<REDACTED>"), "resp={resp}");
        assert!(!resp.contains("sk-top-secret-999"), "secret leaked: {resp}");
        assert!(!resp.contains("supersecret"), "cookie leaked: {resp}");
    }
}
