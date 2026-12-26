use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::io::Read;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProtocolKind {
    Http1,
    Http2,
    HttpsTunnel,
    Sse,
    WebSocket,
    Mcp,
    GraphQl,
    Grpc,
}

impl ProtocolKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Http1 => "HTTP/1.1",
            Self::Http2 => "HTTP/2",
            Self::HttpsTunnel => "TUNNEL",
            Self::Sse => "SSE",
            Self::WebSocket => "WS",
            Self::Mcp => "MCP",
            Self::GraphQl => "GQL",
            Self::Grpc => "gRPC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderEntry {
    pub name: String,
    pub value: String,
}

impl HeaderEntry {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyData {
    /// Inline body bytes (capped for very large transfers; `total_len` retains true size).
    #[serde(with = "base64_bytes")]
    pub bytes: Vec<u8>,
    pub total_len: usize,
    pub truncated: bool,
    pub content_encoding: Option<String>,
}

mod base64_bytes {
    use base64::Engine as _;
    use serde::{Deserializer, Serializer, de};
    use std::fmt;

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        serializer.serialize_str(&encoded)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        struct BytesVisitor;
        impl<'de> de::Visitor<'de> for BytesVisitor {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a base64 string or byte array")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                base64::engine::general_purpose::STANDARD
                    .decode(v)
                    .map_err(de::Error::custom)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(b) = seq.next_element::<u8>()? {
                    out.push(b);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(BytesVisitor)
    }
}

impl BodyData {
    pub const INLINE_LIMIT: usize = 2 * 1024 * 1024;

    pub fn from_bytes(raw: Vec<u8>, content_encoding: Option<String>) -> Self {
        let total_len = raw.len();
        if total_len > Self::INLINE_LIMIT {
            Self {
                bytes: raw[..Self::INLINE_LIMIT].to_vec(),
                total_len,
                truncated: true,
                content_encoding,
            }
        } else {
            Self {
                bytes: raw,
                total_len,
                truncated: false,
                content_encoding,
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    /// Returns decoded UTF-8 text (automatically decompressing `gzip` and `deflate`).
    pub fn decoded_text(&self) -> Option<String> {
        if self.bytes.is_empty() {
            return Some(String::new());
        }
        let enc_lower = self
            .content_encoding
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if enc_lower.contains("gzip") {
            let mut decoder = GzDecoder::new(self.bytes.as_slice());
            let mut out = Vec::new();
            if decoder.read_to_end(&mut out).is_ok() {
                return Some(String::from_utf8_lossy(&out).into_owned());
            }
        } else if enc_lower.contains("deflate") {
            let mut z = ZlibDecoder::new(self.bytes.as_slice());
            let mut out = Vec::new();
            if z.read_to_end(&mut out).is_ok() {
                return Some(String::from_utf8_lossy(&out).into_owned());
            }
            let mut raw = DeflateDecoder::new(self.bytes.as_slice());
            let mut raw_out = Vec::new();
            if raw.read_to_end(&mut raw_out).is_ok() {
                return Some(String::from_utf8_lossy(&raw_out).into_owned());
            }
        }
        if std::str::from_utf8(&self.bytes).is_ok() {
            Some(String::from_utf8_lossy(&self.bytes).into_owned())
        } else {
            None
        }
    }

    pub fn hex_preview(&self, max_bytes: usize) -> String {
        let slice = &self.bytes[..self.bytes.len().min(max_bytes)];
        let mut out = String::new();
        for (idx, chunk) in slice.chunks(16).enumerate() {
            out.push_str(&format!("{:08x}  ", idx * 16));
            for i in 0..16 {
                if let Some(b) = chunk.get(i) {
                    out.push_str(&format!("{b:02x} "));
                } else {
                    out.push_str("   ");
                }
                if i == 7 {
                    out.push(' ');
                }
            }
            out.push_str(" |");
            for &b in chunk {
                let c = if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                };
                out.push(c);
            }
            out.push_str("|\n");
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TimingMetrics {
    pub dns_ms: Option<f64>,
    pub connect_ms: Option<f64>,
    pub tls_ms: Option<f64>,
    pub ttfb_ms: Option<f64>,
    pub download_ms: Option<f64>,
    pub total_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MutationPhase {
    Request,
    Response,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationStep {
    pub rule_name: String,
    pub action: String,
    pub phase: MutationPhase,
    pub summary: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WsDirection {
    ClientToServer,
    ServerToClient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WsOpcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl WsOpcode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Continuation => "CONT",
            Self::Text => "TEXT",
            Self::Binary => "BIN",
            Self::Close => "CLOSE",
            Self::Ping => "PING",
            Self::Pong => "PONG",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsFrame {
    pub index: usize,
    pub timestamp: Timestamp,
    pub direction: WsDirection,
    pub opcode: WsOpcode,
    pub size: usize,
    pub payload_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpExchange {
    pub id: u64,
    pub uuid: Uuid,
    pub started_at: Timestamp,
    pub client_app: Option<String>,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub query: Option<String>,
    pub protocol: ProtocolKind,
    pub decrypted: bool,
    pub status: Option<u16>,
    pub reason: Option<String>,
    pub request_headers: Vec<HeaderEntry>,
    pub response_headers: Vec<HeaderEntry>,
    pub request_body: BodyData,
    pub response_body: BodyData,
    #[serde(default)]
    pub ws_frames: Vec<WsFrame>,
    pub timing: TimingMetrics,
    pub mutations: Vec<MutationStep>,
    pub upstream: Option<String>,
    pub error: Option<String>,
    pub completed: bool,
}

pub(crate) fn app_label(app: &str) -> &str {
    match app.trim() {
        "" => "Unknown",
        name => name,
    }
}

impl HttpExchange {
    /// Process-local row identity. Allocate once per request and reuse it for
    /// every update, including after a proxy listener has been restarted.
    pub fn allocate_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn app_label(&self) -> &str {
        app_label(self.client_app.as_deref().unwrap_or_default())
    }

    pub fn url(&self) -> String {
        let default_port = (self.scheme == "http" && self.port == 80)
            || (self.scheme == "https" && self.port == 443);
        let authority = if default_port || self.port == 0 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        };
        match &self.query {
            Some(q) if !q.is_empty() => {
                format!("{}://{}{}?{}", self.scheme, authority, self.path, q)
            }
            _ => format!("{}://{}{}", self.scheme, authority, self.path),
        }
    }

    pub fn path_and_query(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => format!("{}?{}", self.path, q),
            _ => self.path.clone(),
        }
    }

    pub fn request_header(&self, name: &str) -> Option<&str> {
        self.request_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str())
    }

    pub fn response_header(&self, name: &str) -> Option<&str> {
        self.response_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.response_header("content-type")
            .map(|v| v.split(';').next().unwrap_or(v).trim())
    }

    pub fn is_json(&self) -> bool {
        self.content_type()
            .is_some_and(|ct| ct.contains("json") || ct.ends_with("+json"))
    }

    pub fn is_sse(&self) -> bool {
        self.protocol == ProtocolKind::Sse
            || self
                .content_type()
                .is_some_and(|ct| ct.eq_ignore_ascii_case("text/event-stream"))
    }

    pub fn is_mcp(&self) -> bool {
        self.is_mcp_with(|| self.request_body.decoded_text())
    }

    pub(crate) fn is_mcp_with<T: AsRef<str>>(&self, request: impl FnOnce() -> Option<T>) -> bool {
        self.protocol == ProtocolKind::Mcp
            || self.path.contains("/mcp")
            || self.request_header("mcp-session-id").is_some()
            || self.response_header("mcp-session-id").is_some()
            || request().is_some_and(|text| {
                let text = text.as_ref();
                text.contains("\"jsonrpc\"") && text.contains("\"2.0\"")
            })
    }

    pub fn is_graphql(&self) -> bool {
        self.protocol == ProtocolKind::GraphQl
            || self.request_body.decoded_text().is_some_and(|text| {
                crate::protocol_decoders::graphql_request(&self.path, &text).is_some()
            })
    }

    pub fn is_grpc(&self) -> bool {
        self.protocol == ProtocolKind::Grpc
            || crate::protocol_decoders::is_protobuf_content_type(
                self.request_header("content-type"),
            )
            || crate::protocol_decoders::is_protobuf_content_type(self.content_type())
    }

    pub fn is_mutated(&self) -> bool {
        !self.mutations.is_empty()
    }

    /// Normalizes numeric and UUID path segments for baseline regression matching.
    pub fn normalized_path(&self) -> String {
        let segments: Vec<String> = self
            .path
            .split('/')
            .map(|seg| {
                if seg.is_empty() {
                    String::new()
                } else if seg.chars().all(|c| c.is_ascii_digit()) {
                    "{id}".to_string()
                } else if Uuid::parse_str(seg).is_ok() {
                    "{uuid}".to_string()
                } else {
                    seg.to_string()
                }
            })
            .collect();
        segments.join("/")
    }

    pub fn pretty_response_json(&self) -> Option<String> {
        let text = self.response_body.decoded_text()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        serde_json::to_string_pretty(&value).ok()
    }

    pub fn pretty_request_json(&self) -> Option<String> {
        let text = self.request_body.decoded_text()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        serde_json::to_string_pretty(&value).ok()
    }
}

pub fn format_bytes(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", bytes as f64 / KB)
    } else {
        format!("{:.2} MB", bytes as f64 / MB)
    }
}

pub fn format_duration(ms: Option<f64>) -> String {
    match ms {
        None => "—".to_string(),
        Some(v) if v < 1.0 => format!("{:.2} ms", v),
        Some(v) if v < 1000.0 => format!("{:.0} ms", v),
        Some(v) => format!("{:.2} s", v / 1000.0),
    }
}

pub fn format_time_local(ts: Timestamp) -> String {
    let zoned = ts.to_zoned(jiff::tz::TimeZone::system());
    zoned.strftime("%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn decodes_gzip_and_deflate_body_transparently() {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(br#"{"ok":true,"service":"jetman"}"#).unwrap();
        let compressed = enc.finish().unwrap();
        let body = BodyData::from_bytes(compressed, Some("gzip".into()));
        assert_eq!(
            body.decoded_text().as_deref(),
            Some(r#"{"ok":true,"service":"jetman"}"#)
        );

        let mut zenc = flate2::write::ZlibEncoder::new(Vec::new(), Compression::default());
        zenc.write_all(br#"{"codec":"deflate"}"#).unwrap();
        let deflated = zenc.finish().unwrap();
        let zbody = BodyData::from_bytes(deflated, Some("deflate".into()));
        assert_eq!(
            zbody.decoded_text().as_deref(),
            Some(r#"{"codec":"deflate"}"#)
        );
    }

    #[test]
    fn normalizes_ids_and_uuids_in_paths() {
        let ex = HttpExchange {
            id: 1,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: None,
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            port: 443,
            path: "/v1/orders/98234/items/550e8400-e29b-41d4-a716-446655440000".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![],
            response_headers: vec![],
            request_body: BodyData::default(),
            response_body: BodyData::default(),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        };
        assert_eq!(ex.normalized_path(), "/v1/orders/{id}/items/{uuid}");
    }
}
