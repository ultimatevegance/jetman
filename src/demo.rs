use jetman_core::{
    BodyData, HeaderEntry, HttpExchange, MutationPhase, MutationStep, ProtocolKind, TimingMetrics,
    WsDirection, WsFrame, WsOpcode,
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// Generates a rich synthetic multi-protocol debugging session covering HTTP/2 + JWT,
/// GraphQL, gRPC/Protobuf, OpenAI SSE streaming, MCP JSON-RPC, WebSocket, and 422 errors.
pub fn build_sample_session(start_id: u64) -> Vec<HttpExchange> {
    let mut seq = start_id;
    let mut next = || {
        seq += 1;
        seq
    };
    let now = Timestamp::now();

    let sse_payload = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Checking Tokyo weather via tool...\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Let me check the current weather in Tokyo for you. \"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\\\"Tokyo\\\",\\\"unit\\\":\\\"C\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"It is currently 14°C and clear.\"}}],\"usage\":{\"prompt_tokens\":128,\"completion_tokens\":34}}\n\n",
        "data: [DONE]\n\n"
    );

    vec![
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(42),
            client_app: Some("Node.js".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.openai.com".into(),
            port: 443,
            path: "/v1/chat/completions".into(),
            query: None,
            protocol: ProtocolKind::Sse,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Authorization", "Bearer sk-demo-redacted-9812"),
                HeaderEntry::new("Content-Type", "application/json"),
            ],
            response_headers: vec![
                HeaderEntry::new("content-type", "text/event-stream; charset=utf-8"),
                HeaderEntry::new("x-request-id", "req_jetman_sse_01"),
            ],
            request_body: BodyData::from_bytes(
                br#"{"model":"gpt-4.1","stream":true,"messages":[{"role":"user","content":"Weather in Tokyo?"}]}"#.to_vec(),
                None,
            ),
            response_body: BodyData::from_bytes(sse_payload.as_bytes().to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: Some(8.2),
                connect_ms: Some(24.1),
                tls_ms: Some(38.6),
                ttfb_ms: Some(242.0),
                download_ms: Some(612.5),
                total_ms: Some(925.4),
            },
            mutations: vec![],
            upstream: Some("http://127.0.0.1:7890".into()),
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(28),
            client_app: Some("JetMan App".into()),
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.shop.dev".into(),
            port: 443,
            path: "/v1/orders/48210".into(),
            query: Some("expand=items&currency=USD&include_tax=true".into()),
            protocol: ProtocolKind::Http2,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Accept", "application/json"),
                HeaderEntry::new(
                    "Authorization",
                    "Bearer eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1c3JfOTJhMSIsImlzcyI6ImF1dGguc2hvcC5kZXYiLCJ0aWVyIjoicHJvIiwic2NvcGUiOiJvcmRlcnM6cmVhZCBvcmRlcnM6d3JpdGUiLCJleHAiOjE5MDAwMDAwMDB9.demo_sig",
                ),
                HeaderEntry::new("Cookie", "session_id=jm_8812a; region=us-west; theme=dark"),
                HeaderEntry::new("X-JetMan-Debug", "1"),
            ],
            response_headers: vec![
                HeaderEntry::new("content-type", "application/json"),
                HeaderEntry::new(
                    "set-cookie",
                    "jm_session=tok_9402ab; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=86400",
                ),
                HeaderEntry::new("x-jetman-rewritten", "true"),
            ],
            request_body: BodyData::default(),
            response_body: BodyData::from_bytes(
                br#"{"id":"48210","currency":"USD","total_cents":4900,"beta_checkout":true,"customer":{"id":"cus_92a1","tier":"pro","verified":true},"pricing":{"subtotal":4500,"tax":400,"discount":null},"items":[{"sku":"JM-PRO-1","name":"JetMan License","qty":1,"price":4500},{"sku":"JM-SUP-2","name":"Priority Support","qty":1,"price":400}]}"#.to_vec(),
                None,
            ),
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: Some(3.1),
                connect_ms: Some(14.5),
                tls_ms: Some(22.0),
                ttfb_ms: Some(48.3),
                download_ms: Some(4.1),
                total_ms: Some(92.0),
            },
            mutations: vec![
                MutationStep {
                    rule_name: "Inject Debug Header".into(),
                    action: "Set Req Header".into(),
                    phase: MutationPhase::Request,
                    summary: "Set request header `X-JetMan-Debug`".into(),
                    before: None,
                    after: Some("X-JetMan-Debug: 1".into()),
                },
                MutationStep {
                    rule_name: "Enable Beta Checkout".into(),
                    action: "Rewrite Body".into(),
                    phase: MutationPhase::Response,
                    summary: "Rewrote response body matching /\"beta_checkout\":false/".into(),
                    before: Some(r#""beta_checkout":false"#.into()),
                    after: Some(r#""beta_checkout":true"#.into()),
                },
            ],
            upstream: None,
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(15),
            client_app: Some("Agent".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "mcp.internal.dev".into(),
            port: 443,
            path: "/mcp".into(),
            query: None,
            protocol: ProtocolKind::Mcp,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Content-Type", "application/json"),
                HeaderEntry::new("MCP-Session-Id", "sess_94a01f"),
            ],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::from_bytes(
                br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"query_orders","arguments":{"limit":5}}}"#.to_vec(),
                None,
            ),
            response_body: BodyData::from_bytes(
                br#"{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"Returned 5 orders"}]}}"#.to_vec(),
                None,
            ),
            ws_frames: vec![],
            timing: TimingMetrics {
                connect_ms: Some(6.0),
                tls_ms: Some(11.4),
                ttfb_ms: Some(31.2),
                download_ms: Some(2.0),
                total_ms: Some(50.6),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(9),
            client_app: Some("Chrome".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.shop.dev".into(),
            port: 443,
            path: "/v1/checkout".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(422),
            reason: Some("Unprocessable Entity".into()),
            request_headers: vec![
                HeaderEntry::new("Content-Type", "application/json"),
                HeaderEntry::new("Cookie", "session=secret_cookie_val"),
            ],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::from_bytes(
                br#"{"coupon":"WINTER26","items":[{"sku":"JM-1","qty":0}]}"#.to_vec(),
                None,
            ),
            response_body: BodyData::from_bytes(
                br#"{"error":{"code":"INVALID_QTY","field":"items[0].qty","message":"Quantity must be >= 1"}}"#.to_vec(),
                None,
            ),
            ws_frames: vec![],
            timing: TimingMetrics {
                connect_ms: Some(18.0),
                tls_ms: Some(25.0),
                ttfb_ms: Some(185.0),
                download_ms: Some(3.0),
                total_ms: Some(231.0),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(6),
            client_app: Some("Web Dashboard".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.shop.dev".into(),
            port: 443,
            path: "/graphql".into(),
            query: None,
            protocol: ProtocolKind::GraphQl,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Content-Type", "application/json"),
                HeaderEntry::new("Accept", "application/json"),
            ],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::from_bytes(
                br#"{"operationName":"GetOrderDetails","query":"query GetOrderDetails($id: ID!, $withItems: Boolean!) {\n  order(id: $id) {\n    id\n    status\n    totalCents\n    items @include(if: $withItems) { sku name qty }\n  }\n}","variables":{"id":"48210","withItems":true}}"#.to_vec(),
                None,
            ),
            response_body: BodyData::from_bytes(
                br#"{"data":{"order":{"id":"48210","status":"PAID","totalCents":4900,"items":[{"sku":"JM-PRO-1","name":"JetMan License","qty":1}]}}}"#.to_vec(),
                None,
            ),
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: Some(2.1),
                connect_ms: Some(11.4),
                tls_ms: Some(19.2),
                ttfb_ms: Some(38.5),
                download_ms: Some(2.4),
                total_ms: Some(73.6),
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(3),
            client_app: Some("Go Backend".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "grpc.shop.dev".into(),
            port: 443,
            path: "/shop.v1.OrderService/GetOrder".into(),
            query: None,
            protocol: ProtocolKind::Grpc,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Content-Type", "application/grpc+proto"),
                HeaderEntry::new("TE", "trailers"),
            ],
            response_headers: vec![
                HeaderEntry::new("content-type", "application/grpc+proto"),
                HeaderEntry::new("grpc-status", "0"),
            ],
            request_body: BodyData::from_bytes(sample_grpc_request(), None),
            response_body: BodyData::from_bytes(sample_grpc_response(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: Some(1.4),
                connect_ms: Some(6.8),
                tls_ms: Some(12.1),
                ttfb_ms: Some(18.0),
                download_ms: Some(1.2),
                total_ms: Some(39.5),
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        },
        HttpExchange {
            id: next(),
            uuid: Uuid::new_v4(),
            started_at: now - SignedDuration::from_secs(1),
            client_app: Some("iOS App".into()),
            method: "GET".into(),
            scheme: "wss".into(),
            host: "realtime.shop.dev".into(),
            port: 443,
            path: "/v1/stream".into(),
            query: Some("channel=orders".into()),
            protocol: ProtocolKind::WebSocket,
            decrypted: true,
            status: Some(101),
            reason: Some("Switching Protocols".into()),
            request_headers: vec![
                HeaderEntry::new("Upgrade", "websocket"),
                HeaderEntry::new("Connection", "Upgrade"),
                HeaderEntry::new("Sec-WebSocket-Version", "13"),
            ],
            response_headers: vec![
                HeaderEntry::new("Upgrade", "websocket"),
                HeaderEntry::new("Connection", "Upgrade"),
            ],
            request_body: BodyData::default(),
            response_body: BodyData::default(),
            ws_frames: vec![
                WsFrame {
                    index: 1,
                    timestamp: now - SignedDuration::from_secs(1),
                    direction: WsDirection::ClientToServer,
                    opcode: WsOpcode::Text,
                    size: 52,
                    payload_text: Some(
                        r#"{"op":"subscribe","channel":"orders","order_id":"48210"}"#.into(),
                    ),
                },
                WsFrame {
                    index: 2,
                    timestamp: now,
                    direction: WsDirection::ServerToClient,
                    opcode: WsOpcode::Text,
                    size: 46,
                    payload_text: Some(r#"{"op":"subscribed","channel":"orders","ok":true}"#.into()),
                },
                WsFrame {
                    index: 3,
                    timestamp: now,
                    direction: WsDirection::ServerToClient,
                    opcode: WsOpcode::Text,
                    size: 88,
                    payload_text: Some(
                        r#"{"event":"order.updated","order_id":"48210","state":"paid","total_cents":4900}"#
                            .into(),
                    ),
                },
                WsFrame {
                    index: 4,
                    timestamp: now,
                    direction: WsDirection::ClientToServer,
                    opcode: WsOpcode::Ping,
                    size: 4,
                    payload_text: Some("ping".into()),
                },
            ],
            timing: TimingMetrics {
                connect_ms: Some(16.4),
                tls_ms: Some(21.8),
                ttfb_ms: Some(19.2),
                total_ms: Some(1240.0),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: false,
        },
    ]
}

fn wrap_grpc_frame(msg: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + msg.len());
    out.push(0u8);
    out.extend_from_slice(&(msg.len() as u32).to_be_bytes());
    out.extend_from_slice(msg);
    out
}

fn sample_grpc_request() -> Vec<u8> {
    let mut msg = vec![(1 << 3) | 2, 5];
    msg.extend_from_slice(b"48210");
    msg.extend_from_slice(&[2 << 3, 1]);
    wrap_grpc_frame(&msg)
}

fn sample_grpc_response() -> Vec<u8> {
    let mut cust = vec![(1 << 3) | 2, 8];
    cust.extend_from_slice(b"cus_92a1");
    cust.extend_from_slice(&[(2 << 3) | 2, 3]);
    cust.extend_from_slice(b"pro");

    let mut msg = vec![(1 << 3) | 2, 5];
    msg.extend_from_slice(b"48210");
    msg.extend_from_slice(&[(2 << 3) | 2, 4]);
    msg.extend_from_slice(b"PAID");
    msg.extend_from_slice(&[3 << 3, 0xa4, 0x26, (4 << 3) | 2, cust.len() as u8]);
    msg.extend_from_slice(&cust);
    wrap_grpc_frame(&msg)
}
