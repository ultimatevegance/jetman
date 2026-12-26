use crate::model::{BodyData, HeaderEntry, HttpExchange, ProtocolKind, TimingMetrics};
use anyhow::{Context, Result, anyhow};
use base64::Engine;
use jiff::Timestamp;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCurl {
    pub method: String,
    pub url: String,
    pub headers: Vec<HeaderEntry>,
    pub body: String,
}

/// Imports a standard HAR 1.2 JSON document (from Chrome DevTools, Proxyman, Charles, or JetMan)
/// into `HttpExchange` records ready for inspection and baseline diffing.
pub fn import_har(raw_json: &str, start_id: u64) -> Result<Vec<HttpExchange>> {
    let root: Value = serde_json::from_str(raw_json).context("invalid HAR JSON")?;
    let entries = root
        .get("log")
        .and_then(|l| l.get("entries"))
        .and_then(|e| e.as_array())
        .ok_or_else(|| anyhow!("HAR missing `log.entries` array"))?;

    let mut out = Vec::with_capacity(entries.len());
    for (idx, entry) in entries.iter().enumerate() {
        let req = entry.get("request").unwrap_or(&Value::Null);
        let res = entry.get("response").unwrap_or(&Value::Null);

        let method = req
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_uppercase();
        let url_str = req.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let parsed_url = Url::parse(url_str)
            .or_else(|_| Url::parse(&format!("https://{url_str}")))
            .unwrap_or_else(|_| Url::parse("http://unknown.local/").unwrap());

        let scheme = parsed_url.scheme().to_string();
        let host = parsed_url.host_str().unwrap_or("unknown").to_string();
        let port = parsed_url
            .port_or_known_default()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });
        let path = parsed_url.path().to_string();
        let query = parsed_url.query().map(str::to_string);

        let started_at = entry
            .get("startedDateTime")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<Timestamp>().ok())
            .unwrap_or_else(Timestamp::now);

        let request_headers = parse_har_headers(req.get("headers"));
        let response_headers = parse_har_headers(res.get("headers"));

        let req_text = req
            .get("postData")
            .and_then(|p| p.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let request_body = BodyData::from_bytes(req_text.as_bytes().to_vec(), None);

        let content = res.get("content").unwrap_or(&Value::Null);
        let res_bytes = match (
            content.get("text").and_then(|v| v.as_str()),
            content.get("encoding").and_then(|v| v.as_str()),
        ) {
            (Some(text), Some(enc)) if enc.eq_ignore_ascii_case("base64") => {
                base64::engine::general_purpose::STANDARD
                    .decode(text)
                    .unwrap_or_else(|_| text.as_bytes().to_vec())
            }
            (Some(text), _) => text.as_bytes().to_vec(),
            _ => Vec::new(),
        };
        let response_body = BodyData::from_bytes(res_bytes, None);

        let status = res
            .get("status")
            .and_then(|v| v.as_u64())
            .and_then(|s| (s > 0).then_some(s as u16));
        let reason = res
            .get("statusText")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let timings = entry.get("timings").unwrap_or(&Value::Null);
        let pos_ms = |k: &str| {
            timings
                .get(k)
                .and_then(|v| v.as_f64())
                .filter(|&v| v >= 0.0)
        };
        let total_ms = entry
            .get("time")
            .and_then(|v| v.as_f64())
            .filter(|&v| v >= 0.0);

        let mime = content
            .get("mimeType")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let http_ver = res
            .get("httpVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let protocol = if mime.to_ascii_lowercase().contains("text/event-stream") {
            ProtocolKind::Sse
        } else if path.contains("/mcp") {
            ProtocolKind::Mcp
        } else if http_ver.contains('2') {
            ProtocolKind::Http2
        } else {
            ProtocolKind::Http1
        };

        out.push(HttpExchange {
            id: start_id + idx as u64,
            uuid: Uuid::new_v4(),
            started_at,
            client_app: Some("HAR Import".into()),
            method,
            scheme: scheme.clone(),
            host,
            port,
            path,
            query,
            protocol,
            decrypted: scheme == "https",
            status,
            reason,
            request_headers,
            response_headers,
            request_body,
            response_body,
            ws_frames: vec![],
            timing: TimingMetrics {
                dns_ms: pos_ms("dns"),
                connect_ms: pos_ms("connect"),
                tls_ms: pos_ms("ssl"),
                ttfb_ms: pos_ms("wait"),
                download_ms: pos_ms("receive"),
                total_ms,
            },
            mutations: vec![],
            upstream: Some("HAR Import".into()),
            error: None,
            completed: true,
        });
    }
    Ok(out)
}

fn parse_har_headers(val: Option<&Value>) -> Vec<HeaderEntry> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?;
                    let value = item.get("value")?.as_str().unwrap_or("");
                    if name.starts_with(':') {
                        return None;
                    }
                    Some(HeaderEntry::new(name, value))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a `curl` command (single- or multi-line with backslash continuations)
/// into a structured request ready for JetMan's Composer.
pub fn parse_curl(input: &str) -> Result<ParsedCurl> {
    let cleaned = input.replace("\\\r\n", " ").replace("\\\n", " ");
    let tokens = shell_split(&cleaned)?;
    if tokens.is_empty() {
        return Err(anyhow!("Empty cURL command"));
    }

    let mut method: Option<String> = None;
    let mut url: Option<String> = None;
    let mut headers: Vec<HeaderEntry> = Vec::new();
    let mut bodies: Vec<String> = Vec::new();

    let mut i = 0usize;
    if tokens[0].eq_ignore_ascii_case("curl") {
        i = 1;
    }

    while i < tokens.len() {
        let tok = tokens[i].as_str();
        match tok {
            "-X" | "--request" => {
                if let Some(m) = tokens.get(i + 1) {
                    method = Some(m.to_uppercase());
                    i += 2;
                    continue;
                }
            }
            "-H" | "--header" => {
                if let Some(h) = tokens.get(i + 1) {
                    if let Some((k, v)) = h.split_once(':') {
                        headers.push(HeaderEntry::new(k.trim(), v.trim()));
                    }
                    i += 2;
                    continue;
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => {
                if let Some(b) = tokens.get(i + 1) {
                    bodies.push(b.clone());
                    i += 2;
                    continue;
                }
            }
            "-A" | "--user-agent" => {
                if let Some(ua) = tokens.get(i + 1) {
                    headers.push(HeaderEntry::new("User-Agent", ua.clone()));
                    i += 2;
                    continue;
                }
            }
            "-b" | "--cookie" => {
                if let Some(cookie) = tokens.get(i + 1) {
                    headers.push(HeaderEntry::new("Cookie", cookie.clone()));
                    i += 2;
                    continue;
                }
            }
            "--url" => {
                if let Some(u) = tokens.get(i + 1) {
                    url = Some(u.clone());
                    i += 2;
                    continue;
                }
            }
            s if s.starts_with('-') => {
                // Skip unknown flags cleanly (skip value too for common flags that take an arg)
                if matches!(
                    s,
                    "-u" | "--user"
                        | "-o"
                        | "--output"
                        | "-x"
                        | "--proxy"
                        | "--connect-timeout"
                        | "-m"
                        | "--max-time"
                ) {
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            other => {
                if url.is_none()
                    && (other.starts_with("http://")
                        || other.starts_with("https://")
                        || other.contains('.'))
                {
                    url = Some(other.to_string());
                }
            }
        }
        i += 1;
    }

    let url = url.ok_or_else(|| anyhow!("No URL found in cURL command"))?;
    let body = bodies.join("&");
    let method = method.unwrap_or_else(|| {
        if body.is_empty() {
            "GET".into()
        } else {
            "POST".into()
        }
    });

    Ok(ParsedCurl {
        method,
        url,
        headers,
        body,
    })
}

fn shell_split(src: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    let mut has_token = false;

    for ch in src.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            has_token = true;
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            has_token = true;
            continue;
        }
        if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => escape = true,
                _ => cur.push(ch),
            }
            has_token = true;
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                has_token = true;
            }
            '"' => {
                in_double = true;
                has_token = true;
            }
            '\\' => {
                escape = true;
                has_token = true;
            }
            c if c.is_whitespace() => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            other => {
                cur.push(other);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{RedactionPolicy, to_har};

    #[test]
    fn round_trips_har_export_and_import() {
        let ex = HttpExchange {
            id: 1,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: Some("curl".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.jetman.dev".into(),
            port: 443,
            path: "/v1/items".into(),
            query: Some("limit=5".into()),
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(201),
            reason: Some("Created".into()),
            request_headers: vec![HeaderEntry::new("Content-Type", "application/json")],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::from_bytes(br#"{"name":"jetman"}"#.to_vec(), None),
            response_body: BodyData::from_bytes(br#"{"id":99}"#.to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                total_ms: Some(120.0),
                ttfb_ms: Some(80.0),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        };
        let har = to_har(&[ex], &RedactionPolicy::none());
        let imported = import_har(&har, 500).unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].id, 500);
        assert_eq!(imported[0].method, "POST");
        assert_eq!(imported[0].host, "api.jetman.dev");
        assert_eq!(imported[0].status, Some(201));
        assert_eq!(
            imported[0].response_body.decoded_text().as_deref(),
            Some(r#"{"id":99}"#)
        );
    }

    #[test]
    fn parses_multiline_curl_command() {
        let cmd = r#"curl -X POST \
  -H 'Content-Type: application/json' \
  -H "Authorization: Bearer tok_123" \
  --data-raw '{"model":"gpt-4.1","stream":true}' \
  'https://api.openai.com/v1/chat/completions'"#;
        let parsed = parse_curl(cmd).unwrap();
        assert_eq!(parsed.method, "POST");
        assert_eq!(parsed.url, "https://api.openai.com/v1/chat/completions");
        assert_eq!(parsed.headers.len(), 2);
        assert!(parsed.body.contains("gpt-4.1"));
    }
}
