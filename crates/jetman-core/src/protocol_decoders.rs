use crate::model::{BodyData, HttpExchange};
use flate2::read::GzDecoder;
use serde_json::{Map, Number, Value, json};
use std::io::Read;

// ---------------------------------------------------------------------------
// GraphQL Detection & Inspector
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphQlOpKind {
    Query,
    Mutation,
    Subscription,
    Unknown,
}

impl GraphQlOpKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Query => "QUERY",
            Self::Mutation => "MUTATION",
            Self::Subscription => "SUBSCRIPTION",
            Self::Unknown => "GRAPHQL",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedGraphQl {
    pub op_kind: GraphQlOpKind,
    pub operation_name: Option<String>,
    pub query: String,
    pub variables: Option<Value>,
    pub extensions: Option<Value>,
    pub response_data: Option<Value>,
    pub response_errors: Option<Value>,
}

/// Validate the request alone so protocol detection can skip response decoding.
pub(crate) fn graphql_request(path: &str, text: &str) -> Option<Map<String, Value>> {
    let Value::Object(obj) = serde_json::from_str(text).ok()? else {
        return None;
    };
    let query = obj.get("query")?.as_str()?.trim();
    if query.is_empty() {
        return None;
    }

    let looks_gql = obj.contains_key("operationName")
        || obj.contains_key("variables")
        || query.starts_with("query")
        || query.starts_with("mutation")
        || query.starts_with("subscription")
        || query.starts_with('{')
        || path
            .as_bytes()
            .windows(b"graphql".len())
            .any(|w| w.eq_ignore_ascii_case(b"graphql"));
    looks_gql.then_some(obj)
}

/// Detects and extracts GraphQL operation metadata, query text, variables, and response data/errors.
pub fn parse_graphql(ex: &HttpExchange) -> Option<ParsedGraphQl> {
    let req_text = ex.request_body.decoded_text()?;
    let obj = graphql_request(&ex.path, &req_text)?;
    let query = obj.get("query")?.as_str()?.trim().to_string();
    let (op_kind, inferred_name) = infer_graphql_op(&query);
    let operation_name = obj
        .get("operationName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(inferred_name);

    let variables = obj.get("variables").filter(|v| !v.is_null()).cloned();
    let extensions = obj.get("extensions").filter(|v| !v.is_null()).cloned();

    let (response_data, response_errors) = ex
        .response_body
        .decoded_text()
        .and_then(|txt| serde_json::from_str::<Value>(&txt).ok())
        .and_then(|v| v.as_object().cloned())
        .map(|m| (m.get("data").cloned(), m.get("errors").cloned()))
        .unwrap_or((None, None));

    Some(ParsedGraphQl {
        op_kind,
        operation_name,
        query,
        variables,
        extensions,
        response_data,
        response_errors,
    })
}

fn infer_graphql_op(query: &str) -> (GraphQlOpKind, Option<String>) {
    let trimmed = query.trim_start();
    let (kind, rest) = if let Some(r) = trimmed.strip_prefix("mutation") {
        (GraphQlOpKind::Mutation, r)
    } else if let Some(r) = trimmed.strip_prefix("subscription") {
        (GraphQlOpKind::Subscription, r)
    } else if let Some(r) = trimmed.strip_prefix("query") {
        (GraphQlOpKind::Query, r)
    } else if trimmed.starts_with('{') {
        return (GraphQlOpKind::Query, None);
    } else {
        return (GraphQlOpKind::Unknown, None);
    };

    let name_part = rest
        .trim_start()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (kind, name_part)
}

// ---------------------------------------------------------------------------
// gRPC & Schema-less Protobuf Wire-Format Decoder (No .proto required!)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DecodedGrpcFrame {
    pub index: usize,
    pub compressed: bool,
    pub raw_len: usize,
    pub message: Value,
}

#[derive(Debug, Clone)]
pub struct DecodedProtobufPayload {
    pub is_grpc_framed: bool,
    pub frames: Vec<DecodedGrpcFrame>,
}

impl DecodedProtobufPayload {
    /// Returns a clean JSON representation suitable for JetMan's syntax-highlighted Pretty/Table views.
    pub fn as_json_value(&self) -> Value {
        if self.frames.len() == 1 {
            self.frames[0].message.clone()
        } else {
            Value::Array(
                self.frames
                    .iter()
                    .map(|f| {
                        json!({
                            "frame": f.index,
                            "compressed": f.compressed,
                            "bytes": f.raw_len,
                            "message": f.message,
                        })
                    })
                    .collect(),
            )
        }
    }
}

/// Checks whether a content-type indicates gRPC or Protobuf binary traffic.
pub fn is_protobuf_content_type(ct: Option<&str>) -> bool {
    let Some(ct) = ct else {
        return false;
    };
    let lower = ct.to_ascii_lowercase();
    lower.contains("application/grpc")
        || lower.contains("application/protobuf")
        || lower.contains("application/x-protobuf")
        || lower.contains("application/vnd.google.protobuf")
}

/// Decodes either gRPC 5-byte length-prefixed Protobuf frames or raw schema-less Protobuf bytes.
pub fn decode_grpc_or_protobuf(
    content_type: Option<&str>,
    body: &BodyData,
) -> Option<DecodedProtobufPayload> {
    if body.bytes.is_empty() {
        return None;
    }
    let ct_lower = content_type
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let expect_grpc = ct_lower.contains("application/grpc");

    // 1. Try gRPC 5-byte framing ([compressed:1][len:4 BE][msg])
    if (expect_grpc || looks_like_grpc_frame(&body.bytes))
        && let Some(frames) = decode_grpc_frames(&body.bytes)
    {
        return Some(DecodedProtobufPayload {
            is_grpc_framed: true,
            frames,
        });
    }

    // 2. Fallback: raw Protobuf wire-format message (only when CT indicates protobuf)
    if is_protobuf_content_type(content_type)
        && let Some(val) = decode_protobuf_message(&body.bytes, 0)
    {
        return Some(DecodedProtobufPayload {
            is_grpc_framed: false,
            frames: vec![DecodedGrpcFrame {
                index: 1,
                compressed: false,
                raw_len: body.bytes.len(),
                message: val,
            }],
        });
    }

    None
}

fn looks_like_grpc_frame(bytes: &[u8]) -> bool {
    if bytes.len() < 5 {
        return false;
    }
    let comp = bytes[0];
    if comp > 1 {
        return false;
    }
    let len = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]) as usize;
    len > 0 && 5 + len <= bytes.len()
}

fn decode_grpc_frames(bytes: &[u8]) -> Option<Vec<DecodedGrpcFrame>> {
    let mut pos = 0usize;
    let mut frames = Vec::new();
    while pos + 5 <= bytes.len() {
        let compressed = bytes[pos] == 1;
        if bytes[pos] > 1 {
            return None;
        }
        let len = u32::from_be_bytes([
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
            bytes[pos + 4],
        ]) as usize;
        pos += 5;
        if pos + len > bytes.len() {
            break;
        }
        let slice = &bytes[pos..pos + len];
        pos += len;

        let payload_vec: Vec<u8> = if compressed {
            let mut dec = GzDecoder::new(slice);
            let mut out = Vec::new();
            if dec.read_to_end(&mut out).is_ok() {
                out
            } else {
                slice.to_vec()
            }
        } else {
            slice.to_vec()
        };

        let message = decode_protobuf_message(&payload_vec, 0)
            .unwrap_or_else(|| json!({ "raw_hex": hex_inline(&payload_vec, 128) }));
        frames.push(DecodedGrpcFrame {
            index: frames.len() + 1,
            compressed,
            raw_len: len,
            message,
        });
        if frames.len() >= 64 {
            break;
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

/// Recursively decodes a raw Protobuf wire-format byte slice without a `.proto` schema.
pub fn decode_protobuf_message(bytes: &[u8], depth: usize) -> Option<Value> {
    if bytes.is_empty() || depth > 8 {
        return None;
    }
    let mut pos = 0usize;
    let mut fields: Map<String, Value> = Map::new();
    let mut field_count = 0usize;

    while pos < bytes.len() {
        let (tag, next_pos) = read_varint(bytes, pos)?;
        pos = next_pos;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        if field_num == 0 || field_num > 536_870_911 {
            return None;
        }

        let (type_label, val) = match wire_type {
            // Varint (int32/int64/uint32/uint64/sint/bool/enum)
            0 => {
                let (v, np) = read_varint(bytes, pos)?;
                pos = np;
                ("varint", Value::Number(Number::from(v)))
            }
            // 64-bit fixed (fixed64 / sfixed64 / double)
            1 => {
                if pos + 8 > bytes.len() {
                    return None;
                }
                let raw = u64::from_le_bytes(bytes[pos..pos + 8].try_into().ok()?);
                let as_f64 = f64::from_bits(raw);
                pos += 8;
                let v = if as_f64.is_finite() && as_f64.abs() > 1e-12 && as_f64.abs() < 1e15 {
                    json!({ "u64": raw, "f64": as_f64 })
                } else {
                    Value::Number(Number::from(raw))
                };
                ("fixed64", v)
            }
            // Length-delimited (string / bytes / embedded message / packed repeated)
            2 => {
                let (len_u64, np) = read_varint(bytes, pos)?;
                let len = usize::try_from(len_u64).ok()?;
                pos = np;
                if pos + len > bytes.len() {
                    return None;
                }
                let slice = &bytes[pos..pos + len];
                pos += len;

                if let Some(sub) = decode_protobuf_message(slice, depth + 1)
                    && !looks_like_plain_printable_string(slice)
                {
                    ("message", sub)
                } else if let Ok(s) = std::str::from_utf8(slice)
                    && looks_like_plain_printable_string(slice)
                {
                    ("string", Value::String(s.to_string()))
                } else if let Some(sub) = decode_protobuf_message(slice, depth + 1) {
                    ("message", sub)
                } else {
                    ("bytes", Value::String(hex_inline(slice, 64)))
                }
            }
            // 32-bit fixed (fixed32 / sfixed32 / float)
            5 => {
                if pos + 4 > bytes.len() {
                    return None;
                }
                let raw = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?);
                let as_f32 = f32::from_bits(raw);
                pos += 4;
                let v = if as_f32.is_finite() && as_f32.abs() > 1e-6 && as_f32.abs() < 1e10 {
                    json!({ "u32": raw, "f32": as_f32 })
                } else {
                    Value::Number(Number::from(raw))
                };
                ("fixed32", v)
            }
            _ => return None,
        };

        let key = format!("#{field_num} ({type_label})");
        if let Some(existing) = fields.get_mut(&key) {
            if let Value::Array(arr) = existing {
                arr.push(val);
            } else {
                let prev = existing.take();
                *existing = Value::Array(vec![prev, val]);
            }
        } else {
            fields.insert(key, val);
        }
        field_count += 1;
        if field_count > 512 {
            break;
        }
    }

    if field_count == 0 {
        None
    } else {
        Some(Value::Object(fields))
    }
}

fn read_varint(bytes: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while pos < bytes.len() && shift < 64 {
        let b = bytes[pos];
        pos += 1;
        result |= u64::from(b & 0x7f) << shift;
        if (b & 0x80) == 0 {
            return Some((result, pos));
        }
        shift += 7;
    }
    None
}

fn looks_like_plain_printable_string(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let Ok(s) = std::str::from_utf8(bytes) else {
        return false;
    };
    s.chars()
        .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}

fn hex_inline(bytes: &[u8], max_len: usize) -> String {
    let mut out = String::from("0x");
    for b in bytes.iter().take(max_len) {
        out.push_str(&format!("{b:02x}"));
    }
    if bytes.len() > max_len {
        out.push_str(&format!("… ({} bytes)", bytes.len()));
    }
    out
}

// ---------------------------------------------------------------------------
// Media / Binary Payload Metadata Inspector (Images & PDF)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
    Pdf,
}

impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG Image",
            Self::Jpeg => "JPEG Image",
            Self::Gif => "GIF Image",
            Self::Webp => "WebP Image",
            Self::Svg => "SVG Vector",
            Self::Pdf => "PDF Document",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub dimensions: Option<(u32, u32)>,
    pub detail: String,
}

/// Inspects binary magic headers + content-type for PNG/JPEG/GIF/WebP/SVG/PDF previewing.
pub fn inspect_media(content_type: Option<&str>, bytes: &[u8]) -> Option<MediaInfo> {
    let ct = content_type
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    // PNG: 89 50 4E 47 0D 0A 1A 0A, IHDR width/height at offsets 16..24
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        let dims = if bytes.len() >= 24 {
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            Some((w, h))
        } else {
            None
        };
        let detail = dims
            .map(|(w, h)| format!("{w} × {h} px"))
            .unwrap_or_else(|| "PNG raster".into());
        return Some(MediaInfo {
            kind: MediaKind::Png,
            dimensions: dims,
            detail,
        });
    }

    // JPEG: FF D8 FF
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        let dims = jpeg_dimensions(bytes);
        let detail = dims
            .map(|(w, h)| format!("{w} × {h} px"))
            .unwrap_or_else(|| "JPEG raster".into());
        return Some(MediaInfo {
            kind: MediaKind::Jpeg,
            dimensions: dims,
            detail,
        });
    }

    // GIF: GIF87a / GIF89a
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let dims = if bytes.len() >= 10 {
            let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
            let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
            Some((w, h))
        } else {
            None
        };
        let detail = dims
            .map(|(w, h)| format!("{w} × {h} px"))
            .unwrap_or_else(|| "GIF image".into());
        return Some(MediaInfo {
            kind: MediaKind::Gif,
            dimensions: dims,
            detail,
        });
    }

    // WebP: RIFF....WEBP
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(MediaInfo {
            kind: MediaKind::Webp,
            dimensions: None,
            detail: "WebP image".into(),
        });
    }

    // PDF: %PDF-x.y
    if bytes.starts_with(b"%PDF-") || ct.contains("application/pdf") {
        let ver = bytes
            .get(0..8)
            .and_then(|s| std::str::from_utf8(s).ok())
            .unwrap_or("%PDF");
        return Some(MediaInfo {
            kind: MediaKind::Pdf,
            dimensions: None,
            detail: format!("PDF header `{}`", ver.trim()),
        });
    }

    if ct.contains("image/svg+xml") {
        return Some(MediaInfo {
            kind: MediaKind::Svg,
            dimensions: None,
            detail: "SVG XML graphic".into(),
        });
    }

    None
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xff {
            break;
        }
        let marker = bytes[i + 1];
        i += 2;
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if matches!(marker, 0xc0..=0xc2) && i + 7 < bytes.len() {
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            return Some((w, h));
        }
        if seg_len < 2 {
            break;
        }
        i += seg_len;
    }
    None
}

/// Suggests a sensible default filename when saving a request or response body to disk.
pub fn suggested_body_filename(path: &str, content_type: Option<&str>, scope: &str) -> String {
    let last_seg = path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && s.contains('.') && s.len() <= 64);
    if let Some(name) = last_seg {
        return name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
    }
    let ext = match content_type.unwrap_or("").to_ascii_lowercase().as_str() {
        s if s.contains("json") => "json",
        s if s.contains("html") => "html",
        s if s.contains("xml") || s.contains("svg") => "xml",
        s if s.contains("png") => "png",
        s if s.contains("jpeg") || s.contains("jpg") => "jpg",
        s if s.contains("gif") => "gif",
        s if s.contains("webp") => "webp",
        s if s.contains("pdf") => "pdf",
        s if s.contains("grpc") || s.contains("protobuf") => "pb",
        s if s.contains("text/") => "txt",
        _ => "bin",
    };
    format!("jetman-{scope}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HeaderEntry, ProtocolKind, TimingMetrics};
    use flate2::{Compression, write::GzEncoder};
    use jiff::Timestamp;
    use std::io::Write;
    use uuid::Uuid;

    #[test]
    fn detects_and_parses_graphql_query_and_variables() {
        let ex = HttpExchange {
            id: 1,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: None,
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
            request_headers: vec![HeaderEntry::new("Content-Type", "application/json")],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::from_bytes(
                br#"{"operationName":"GetOrder","query":"query GetOrder($id: ID!) { order(id: $id) { id total } }","variables":{"id":"ord_42"}}"#.to_vec(),
                None,
            ),
            response_body: BodyData::from_bytes(
                br#"{"data":{"order":{"id":"ord_42","total":4900}}}"#.to_vec(),
                None,
            ),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        };
        let gql = parse_graphql(&ex).expect("should detect graphql");
        assert_eq!(gql.op_kind, GraphQlOpKind::Query);
        assert_eq!(gql.operation_name.as_deref(), Some("GetOrder"));
        assert_eq!(gql.variables.unwrap()["id"], "ord_42");
        assert_eq!(gql.response_data.unwrap()["order"]["total"], 4900);
    }

    #[test]
    fn decodes_nested_grpc_protobuf_without_proto_schema() {
        // Construct nested protobuf:
        // inner msg: field 1 (string) = "jetman", field 2 (varint) = 200
        let mut inner = vec![(1 << 3) | 2, 6];
        inner.extend_from_slice(b"jetman");
        inner.extend_from_slice(&[2 << 3, 0xc8, 0x01]); // field 2, varint 200

        // outer msg: field 1 (varint) = 42, field 2 (nested msg) = inner
        let mut outer = vec![1 << 3, 42, (2 << 3) | 2, inner.len() as u8];
        outer.extend_from_slice(&inner);

        // Wrap in compressed gRPC 5-byte frame
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&outer).unwrap();
        let gz_bytes = gz.finish().unwrap();
        let mut grpc_frame = vec![1u8];
        grpc_frame.extend_from_slice(&(gz_bytes.len() as u32).to_be_bytes());
        grpc_frame.extend_from_slice(&gz_bytes);

        let body = BodyData::from_bytes(grpc_frame, None);
        let decoded = decode_grpc_or_protobuf(Some("application/grpc+proto"), &body)
            .expect("should decode compressed gRPC frame");
        assert!(decoded.is_grpc_framed);
        assert_eq!(decoded.frames.len(), 1);
        assert!(decoded.frames[0].compressed);
        let msg = &decoded.frames[0].message;
        assert_eq!(msg["#1 (varint)"], 42);
        assert_eq!(msg["#2 (message)"]["#1 (string)"], "jetman");
        assert_eq!(msg["#2 (message)"]["#2 (varint)"], 200);
    }

    #[test]
    fn detects_png_dimensions_and_pdf_header() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        png.extend_from_slice(&320u32.to_be_bytes());
        png.extend_from_slice(&240u32.to_be_bytes());
        let info = inspect_media(Some("image/png"), &png).unwrap();
        assert_eq!(info.kind, MediaKind::Png);
        assert_eq!(info.dimensions, Some((320, 240)));

        let pdf = inspect_media(Some("application/pdf"), b"%PDF-1.7\n...").unwrap();
        assert_eq!(pdf.kind, MediaKind::Pdf);
    }
}
