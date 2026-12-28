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
            "description": "Inspect a captured exchange by ID with redacted headers and structured bodies, SSE counts, WebSocket frame metadata, timings, and rule mutation metadata.",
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
                        "host": policy.redact_url(&ex.host),
                        "path": policy.redact_url(&ex.path_and_query()),
                        "protocol": ex.protocol.label(),
                        "client_app": ex.client_app.as_deref().map(|app| policy.redact_label(app)),
                        "duration_ms": ex.timing.total_ms,
                        "response_bytes": ex.response_body.total_len,
                        "mutated": ex.is_mutated(),
                        "error": ex.error.as_ref().map(|_| "<REDACTED>"),
                    })
                })
                .collect();
            json!({ "count": items.len(), "exchanges": items, "redacted": true })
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
            let req_body = policy.redact_body(&ex.request_body, ex.request_header("content-type"));
            let res_body = policy.redact_body(&ex.response_body, ex.content_type());
            // Stream fragments, mutation snapshots and summaries can contain arbitrary text.
            let sse = ex.is_sse().then(|| {
                let summary =
                    parse_sse_stream(&ex.response_body.decoded_text().unwrap_or_default());
                json!({
                    "frames_count": summary.frames.len(),
                    "prompt_tokens": summary.prompt_tokens,
                    "completion_tokens": summary.completion_tokens,
                })
            });
            let frames: Vec<_> = ex.ws_frames.iter().take(40).map(|frame| json!({
                "index": frame.index, "timestamp": frame.timestamp, "direction": frame.direction,
                "opcode": frame.opcode, "size": frame.size,
            })).collect();
            let mutations: Vec<_> = ex
                .mutations
                .iter()
                .map(|step| {
                    json!({
                        "rule_name": policy.redact_label(&step.rule_name), "phase": step.phase,
                        "action": policy.redact_label(&step.action),
                    })
                })
                .collect();
            json!({
                "id": ex.id,
                "method": ex.method,
                "url": policy.redact_url(&ex.url()),
                "status": ex.status,
                "protocol": ex.protocol.label(),
                "client_app": ex.client_app.as_deref().map(|app| policy.redact_label(app)),
                "timing": ex.timing,
                "request_headers": req_headers,
                "request_body": truncate_str(&req_body, 16_000),
                "response_headers": res_headers,
                "response_body": truncate_str(&res_body, 16_000),
                "sse_summary": sse,
                "ws_frames_count": ex.ws_frames.len(),
                "ws_frames_preview": frames,
                "mutations": mutations,
                "redacted": true,
            })
        }
        "compare_baseline" => {
            let mut report = compare_sessions(&snap.baseline, &snap.exchanges);
            for endpoint in report
                .missing_in_candidate
                .iter_mut()
                .chain(&mut report.new_in_candidate)
                .chain(report.matched.iter_mut().map(|diff| &mut diff.endpoint))
            {
                if let Some((method, target)) = endpoint.split_once(' ') {
                    *endpoint = format!("{method} {}", policy.redact_url(target));
                }
            }
            for diff in &mut report.matched {
                // Drift values may be abbreviated JSON subtrees with no reliable key context.
                for drift in &mut diff.json_drifts {
                    drift.path = policy.redact_label(&drift.path).into();
                    drift.left = None;
                    drift.right = None;
                }
                for header in &mut diff.response_header_diffs {
                    header.left = None;
                    header.right = None;
                }
            }
            json!({
                "redacted": true,
                "baseline_count": snap.baseline.len(),
                "current_count": snap.exchanges.len(),
                "report": report,
            })
        }
        "list_rules" => {
            let rules: Vec<_> = snap
                .rules
                .rules
                .iter()
                .map(|rule| {
                    json!({
                        "name": policy.redact_label(&rule.name), "enabled": rule.enabled, "method": rule.method,
                        "host": rule.host.as_deref().map(|host| policy.redact_url(host)),
                        "path": rule.path.as_deref().map(|path| policy.redact_url(path)),
                        "action": rule.action.kind_label(),
                    })
                })
                .collect();
            json!({ "rules": rules, "redacted": true })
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

    fn snapshot() -> McpSnapshot {
        McpSnapshot {
            exchanges: vec![HttpExchange {
                id: 77,
                uuid: Uuid::new_v4(),
                started_at: Timestamp::now(),
                client_app: Some("Node.js".into()),
                method: "POST".into(),
                scheme: "https".into(),
                host: "LEAKuser:LEAKpass@api.example.com".into(),
                port: 443,
                path: "/v1/pay".into(),
                query: Some("page=2&token=LEAKquery".into()),
                protocol: ProtocolKind::Http1,
                decrypted: true,
                status: Some(422),
                reason: Some("Unprocessable Entity".into()),
                request_headers: vec![
                    HeaderEntry::new("Authorization", "Bearer sk-top-secret-999"),
                    HeaderEntry::new("Cookie", "sid=LEAKcookie"),
                    HeaderEntry::new("X-Refresh-Token", "LEAKtoken"),
                ],
                response_headers: vec![HeaderEntry::new("Set-Cookie", "sid=supersecret")],
                request_body: BodyData::from_bytes(
                    br#"{"password":"LEAKbody","items":[{"apiKey":"LEAKnested","qty":4}]}"#
                        .to_vec(),
                    None,
                ),
                response_body: BodyData::from_bytes(
                    br#"{"error":"bad_qty","access_token":"LEAKresponse"}"#.to_vec(),
                    None,
                ),
                ws_frames: vec![],
                timing: TimingMetrics::default(),
                mutations: vec![],
                upstream: None,
                error: Some("failed at /?token=LEAKerror".into()),
                completed: true,
            }],
            baseline: vec![],
            rules: RuleSet::default(),
        }
    }

    #[test]
    fn mcp_read_tools_omit_secrets_in_secondary_outputs() {
        use jetman_core::{MutationPhase, MutationStep, WsDirection, WsFrame, WsOpcode};
        let mut snap = snapshot();
        let mut baseline = snap.exchanges[0].clone();
        baseline.response_body =
            BodyData::from_bytes(br#"{"access_token":"LEAKold"}"#.to_vec(), None);
        baseline.response_headers.clear();
        snap.baseline.push(baseline);
        let ex = &mut snap.exchanges[0];
        ex.request_headers.push(HeaderEntry::new(
            "Content-Type",
            "application/x-www-form-urlencoded",
        ));
        ex.request_body = BodyData::from_bytes(b"qty=4&pass%77ord=LEAKform".to_vec(), None);
        ex.ws_frames.push(WsFrame {
            index: 1,
            timestamp: Timestamp::now(),
            direction: WsDirection::ClientToServer,
            opcode: WsOpcode::Text,
            size: 6,
            payload_text: Some("LEAKws".into()),
        });
        ex.mutations.push(MutationStep {
            rule_name: "demo".into(),
            action: "Req Header".into(),
            phase: MutationPhase::Request,
            summary: "LEAKsummary".into(),
            before: Some("LEAKbefore".into()),
            after: Some("LEAKafter".into()),
        });
        snap.rules.rules.push(Rule {
            name: "demo".into(),
            enabled: false,
            method: None,
            host: Some(ex.host.clone()),
            path: Some(ex.path_and_query()),
            action: RuleAction::SetRequestHeader {
                header: "Authorization".into(),
                value: "LEAKrule".into(),
            },
        });
        let snap = Arc::new(RwLock::new(snap));
        let (tx, _rx) = async_channel::unbounded();
        let call = |name| {
            let result = execute_tool(
                name,
                &json!({"exchange_id":77,"redacted":false}),
                &snap,
                &tx,
            );
            let text = result.to_string();
            assert_eq!(result["redacted"], true);
            assert!(
                !text.contains("LEAK") && !text.contains("supersecret"),
                "{text}"
            );
            result
        };
        assert!(
            call("list_exchanges")["exchanges"][0]["path"]
                .as_str()
                .unwrap()
                .contains("page=2")
        );
        assert!(
            call("inspect_exchange")["request_body"]
                .as_str()
                .unwrap()
                .contains("qty=4")
        );
        assert_eq!(call("list_rules")["rules"][0]["name"], "demo");
        assert_eq!(
            call("compare_baseline")["report"]["matched"][0]["status_right"],
            422
        );
        {
            let mut snap = snap.write().unwrap();
            let ex = &mut snap.exchanges[0];
            ex.protocol = ProtocolKind::Sse;
            ex.response_body = BodyData::from_bytes(b"data: LEAKstream\n\n".to_vec(), None);
            ex.request_body.truncated = true;
        }
        let detail = call("inspect_exchange");
        assert_eq!(detail["request_body"], "<REDACTED>");
        assert_eq!(detail["sse_summary"]["frames_count"], 1);
    }

    #[tokio::test]
    async fn mcp_server_lists_and_redacts_secrets_on_inspect() {
        let snap = Arc::new(RwLock::new(snapshot()));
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
        assert!(resp.contains("page=2") && resp.contains("qty"));
        assert!(!resp.contains("LEAK"), "resp={resp}");
        assert!(resp.contains("<REDACTED>"), "resp={resp}");
        assert!(!resp.contains("sk-top-secret-999"), "secret leaked: {resp}");
        assert!(!resp.contains("supersecret"), "cookie leaked: {resp}");
    }
}
