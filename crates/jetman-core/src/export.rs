use crate::{
    inspect::parse_query_params,
    model::{HeaderEntry, HttpExchange},
};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct RedactionPolicy {
    pub enabled: bool,
    pub sensitive_headers: Vec<String>,
}

impl Default for RedactionPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            sensitive_headers: vec![
                "authorization".into(),
                "proxy-authorization".into(),
                "cookie".into(),
                "set-cookie".into(),
                "x-api-key".into(),
                "api-key".into(),
                "x-auth-token".into(),
            ],
        }
    }
}

impl RedactionPolicy {
    pub fn none() -> Self {
        Self {
            enabled: false,
            sensitive_headers: vec![],
        }
    }

    pub fn redact_header<'a>(&self, h: &'a HeaderEntry) -> &'a str {
        if self.enabled
            && self
                .sensitive_headers
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&h.name))
        {
            "<REDACTED>"
        } else {
            &h.value
        }
    }
}

pub fn to_curl(ex: &HttpExchange, policy: &RedactionPolicy) -> String {
    let mut parts = vec![format!("curl -X {}", ex.method)];
    for h in &ex.request_headers {
        if h.name.eq_ignore_ascii_case("host") || h.name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        let val = policy.redact_header(h).replace('\'', "'\\''");
        parts.push(format!("-H '{}: {}'", h.name, val));
    }
    if let Some(body) = ex.request_body.decoded_text()
        && !body.is_empty()
    {
        let escaped = body.replace('\'', "'\\''");
        parts.push(format!("--data-raw '{escaped}'"));
    }
    parts.push(format!("'{}'", ex.url().replace('\'', "'\\''")));
    parts.join(" \\\n  ")
}

/// Generates a clean JavaScript / TypeScript `fetch()` snippet for the exchange.
pub fn to_fetch_js(ex: &HttpExchange, policy: &RedactionPolicy) -> String {
    let mut headers = serde_json::Map::new();
    for h in &ex.request_headers {
        if h.name.eq_ignore_ascii_case("host") || h.name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        headers.insert(
            h.name.clone(),
            Value::String(policy.redact_header(h).to_string()),
        );
    }
    let headers_json = serde_json::to_string_pretty(&Value::Object(headers))
        .unwrap_or_else(|_| "{}".into())
        .replace('\n', "\n  ");

    let body_line = ex
        .request_body
        .decoded_text()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let escaped = serde_json::to_string(&b).unwrap_or_else(|_| "\"\"".into());
            format!(",\n  body: {escaped}")
        })
        .unwrap_or_default();

    let url_lit = serde_json::to_string(&ex.url()).unwrap_or_else(|_| "\"\"".into());
    format!(
        "const response = await fetch({url_lit}, {{\n  method: \"{}\",\n  headers: {headers_json}{body_line}\n}});\nconst data = await response.text();",
        ex.method
    )
}

/// Generates a Python `requests` snippet for the exchange.
pub fn to_python_requests(ex: &HttpExchange, policy: &RedactionPolicy) -> String {
    let mut header_lines = Vec::new();
    for h in &ex.request_headers {
        if h.name.eq_ignore_ascii_case("host") || h.name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        let k = serde_json::to_string(&h.name).unwrap_or_else(|_| "\"\"".into());
        let v = serde_json::to_string(policy.redact_header(h)).unwrap_or_else(|_| "\"\"".into());
        header_lines.push(format!("    {k}: {v},"));
    }
    let headers_block = if header_lines.is_empty() {
        "{}".to_string()
    } else {
        format!("{{\n{}\n}}", header_lines.join("\n"))
    };
    let url_lit = serde_json::to_string(&ex.url()).unwrap_or_else(|_| "\"\"".into());
    let method_lit = serde_json::to_string(&ex.method).unwrap_or_else(|_| "\"GET\"".into());
    let body_arg = ex
        .request_body
        .decoded_text()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let lit = serde_json::to_string(&b).unwrap_or_else(|_| "\"\"".into());
            format!(",\n    data={lit}")
        })
        .unwrap_or_default();
    format!(
        "import requests\n\nheaders = {headers_block}\nresponse = requests.request(\n    {method_lit},\n    {url_lit},\n    headers=headers{body_arg}\n)\nprint(response.status_code, response.text)"
    )
}

/// Exports captured exchanges as HAR 1.2 JSON with optional secret redaction.
pub fn to_har(exchanges: &[HttpExchange], policy: &RedactionPolicy) -> String {
    let entries: Vec<Value> = exchanges
        .iter()
        .map(|ex| {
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
            let res_text = ex.response_body.decoded_text().unwrap_or_default();
            json!({
                "startedDateTime": ex.started_at.to_string(),
                "time": ex.timing.total_ms.unwrap_or(0.0),
                "request": {
                    "method": ex.method,
                    "url": ex.url(),
                    "httpVersion": ex.protocol.label(),
                    "headers": req_headers,
                    "queryString": parse_query_params(ex.query.as_deref())
                        .into_iter()
                        .map(|kv| json!({ "name": kv.name, "value": kv.value }))
                        .collect::<Vec<_>>(),
                    "headersSize": -1,
                    "bodySize": ex.request_body.total_len,
                },
                "response": {
                    "status": ex.status.unwrap_or(0),
                    "statusText": ex.reason.clone().unwrap_or_default(),
                    "httpVersion": ex.protocol.label(),
                    "headers": res_headers,
                    "content": {
                        "size": ex.response_body.total_len,
                        "mimeType": ex.content_type().unwrap_or("application/octet-stream"),
                        "text": res_text,
                    },
                    "redirectURL": "",
                    "headersSize": -1,
                    "bodySize": ex.response_body.total_len,
                },
                "cache": {},
                "timings": {
                    "dns": ex.timing.dns_ms.unwrap_or(-1.0),
                    "connect": ex.timing.connect_ms.unwrap_or(-1.0),
                    "ssl": ex.timing.tls_ms.unwrap_or(-1.0),
                    "send": 0,
                    "wait": ex.timing.ttfb_ms.unwrap_or(0.0),
                    "receive": ex.timing.download_ms.unwrap_or(0.0),
                }
            })
        })
        .collect();

    let har = json!({
        "log": {
            "version": "1.2",
            "creator": {
                "name": "JetMan",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "entries": entries,
        }
    });
    serde_json::to_string_pretty(&har).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BodyData, ProtocolKind, TimingMetrics};
    use jiff::Timestamp;
    use uuid::Uuid;

    #[test]
    fn redacts_secrets_in_curl_and_har_exports() {
        let ex = HttpExchange {
            id: 1,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: None,
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            port: 443,
            path: "/v1/chat".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![
                HeaderEntry::new("Authorization", "Bearer sk-secret-12345"),
                HeaderEntry::new("Content-Type", "application/json"),
            ],
            response_headers: vec![HeaderEntry::new("Set-Cookie", "sid=supersecret")],
            request_body: BodyData::from_bytes(br#"{"hi":1}"#.to_vec(), None),
            response_body: BodyData::from_bytes(br#"{"ok":true}"#.to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        };

        let curl = to_curl(&ex, &RedactionPolicy::default());
        assert!(!curl.contains("sk-secret-12345"));
        assert!(curl.contains("<REDACTED>"));

        let js = to_fetch_js(&ex, &RedactionPolicy::default());
        assert!(js.contains("fetch(\"https://api.example.com/v1/chat\""));
        assert!(!js.contains("sk-secret-12345"));
        assert!(js.contains("<REDACTED>"));

        let py = to_python_requests(&ex, &RedactionPolicy::default());
        assert!(py.contains("import requests"));
        assert!(!py.contains("sk-secret-12345"));
        assert!(py.contains("<REDACTED>"));

        let har = to_har(&[ex], &RedactionPolicy::default());
        assert!(!har.contains("sk-secret-12345"));
        assert!(!har.contains("supersecret"));
        assert!(har.contains("\"version\": \"1.2\""));
    }
}
