use crate::{
    inspect::parse_query_params,
    model::{BodyData, HeaderEntry, HttpExchange},
};
use serde_json::{Value, json};

const MASK: &str = "<REDACTED>";

fn sensitive(name: &str) -> bool {
    let key = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                "key" | "sig" | "sid" | "pwd" | "jwt" | "pin" | "otp" | "pass" | "bearer" | "auth"
            )
        })
        || [
            "authorization",
            "authcode",
            "token",
            "secret",
            "password",
            "passwd",
            "passcode",
            "apikey",
            "accesskey",
            "privatekey",
            "cookie",
            "session",
            "signature",
            "credential",
            "csrf",
            "xsrf",
        ]
        .iter()
        .any(|part| key.contains(part))
}

// A string may itself contain a URL, serialized credentials or another structured payload.
fn embedded_secret(text: &str) -> bool {
    let text = text.trim();
    text.starts_with(['{', '['])
        || (text.contains('@') && (text.contains(':') || text.starts_with("//")))
        || text.contains('?')
        || text.split_whitespace().next().is_some_and(|scheme| {
            scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic")
        })
        || (text.contains(['=', ':']) && sensitive(text))
}

fn redact_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            // Header and form entries are also commonly encoded as {name, value}.
            let secret_entry = ["name", "key", "header"].iter().any(|name| {
                map.get(*name)
                    .and_then(Value::as_str)
                    .is_some_and(sensitive)
            });
            for (name, field) in map {
                if sensitive(name) || (secret_entry && name.eq_ignore_ascii_case("value")) {
                    *field = Value::String(MASK.into());
                } else {
                    redact_json(field);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if item.is_string() {
                    // Unlabelled strings (including header tuples) have no field to check.
                    *item = Value::String(MASK.into());
                } else {
                    redact_json(item);
                }
            }
        }
        Value::String(text) if embedded_secret(text) => *text = MASK.into(),
        _ => {}
    }
}

// Decode names before matching, but retain the original encoding and order of safe pairs.
fn redact_pairs(raw: &str) -> String {
    let mut pairs = Vec::new();
    for pair in raw.split('&').filter(|s| !s.is_empty()) {
        let Some((name, _)) = pair.split_once('=') else {
            return MASK.into();
        };
        if name.is_empty()
            || pair.matches('=').count() != 1
            || pair.contains(char::is_whitespace)
            || pair.contains([';', '"', '{', '}'])
            || pair.match_indices('%').any(|(i, _)| {
                !pair
                    .as_bytes()
                    .get(i + 1..i + 3)
                    .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            })
        {
            return MASK.into();
        }
        let Some(decoded) = parse_query_params(Some(pair)).pop() else {
            return MASK.into();
        };
        if decoded
            .name
            .contains(['\u{fffd}', ':', '@', '?', '=', '{', '"'])
            || decoded.value.contains('\u{fffd}')
        {
            return MASK.into();
        }
        pairs.push(
            if sensitive(&decoded.name)
                || decoded.name.eq_ignore_ascii_case("code")
                || embedded_secret(&decoded.value)
            {
                format!("{name}=%3CREDACTED%3E")
            } else {
                pair.to_owned()
            },
        );
    }
    pairs.join("&")
}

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
            && (sensitive(&h.name)
                || embedded_secret(&h.value)
                || h.value.contains('@')
                || self
                    .sensitive_headers
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&h.name)))
        {
            MASK
        } else {
            &h.value
        }
    }

    pub fn redact_label<'a>(&self, text: &'a str) -> &'a str {
        if self.enabled && embedded_secret(text) {
            MASK
        } else {
            text
        }
    }

    pub fn redact_url(&self, raw: &str) -> String {
        if !self.enabled {
            return raw.into();
        }
        let raw = raw.split('#').next().unwrap_or_default();
        let (base, query) = raw
            .split_once('?')
            .map_or((raw, None), |(base, q)| (base, Some(q)));
        let mut result = if let Some((scheme, rest)) = base.split_once("://") {
            let authority = rest.split('/').next().unwrap_or_default();
            let host = authority.rsplit('@').next().unwrap_or_default();
            let path = &rest[authority.len()..];
            if path.contains('@') && path.contains(':') {
                return MASK.into();
            }
            format!("{scheme}://{host}{path}")
        } else {
            base.rsplit('@').next().unwrap_or_default().into()
        };
        if let Some(q) = query {
            result.push('?');
            result.push_str(&redact_pairs(q));
        }
        result
    }

    pub fn redact_body(&self, body: &BodyData, content_type: Option<&str>) -> String {
        if !self.enabled {
            return body.decoded_text().unwrap_or_default();
        }
        if body.truncated || body.total_len != body.bytes.len() {
            return MASK.into();
        }
        let Some(text) = body.decoded_text() else {
            return MASK.into();
        };
        if text.is_empty() {
            return text;
        }
        if content_type.is_some_and(|ct| {
            ct.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        }) {
            return redact_pairs(&text);
        }
        // Parse the complete capture before applying any display limit. Never fall back
        // to raw text for scalar JSON, broken captures, streams or unknown formats.
        match serde_json::from_str::<Value>(&text) {
            Ok(mut value @ (Value::Object(_) | Value::Array(_))) => {
                redact_json(&mut value);
                value.to_string()
            }
            _ => MASK.into(),
        }
    }

    fn request_text(&self, ex: &HttpExchange) -> Option<String> {
        let text = self.redact_body(&ex.request_body, ex.request_header("content-type"));
        (!text.is_empty()).then_some(text)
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
    if let Some(body) = policy.request_text(ex) {
        let escaped = body.replace('\'', "'\\''");
        parts.push(format!("--data-raw '{escaped}'"));
    }
    parts.push(format!(
        "'{}'",
        policy.redact_url(&ex.url()).replace('\'', "'\\''")
    ));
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

    let body_line = policy
        .request_text(ex)
        .map(|b| {
            let escaped = serde_json::to_string(&b).unwrap_or_else(|_| "\"\"".into());
            format!(",\n  body: {escaped}")
        })
        .unwrap_or_default();

    let url_lit =
        serde_json::to_string(&policy.redact_url(&ex.url())).unwrap_or_else(|_| "\"\"".into());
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
    let url_lit =
        serde_json::to_string(&policy.redact_url(&ex.url())).unwrap_or_else(|_| "\"\"".into());
    let method_lit = serde_json::to_string(&ex.method).unwrap_or_else(|_| "\"GET\"".into());
    let body_arg = policy
        .request_text(ex)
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
            let res_text = policy.redact_body(&ex.response_body, ex.content_type());
            let url = policy.redact_url(&ex.url());
            let query = if policy.enabled {
                url.split_once('?').map(|(_, q)| q)
            } else {
                ex.query.as_deref()
            };
            json!({
                "startedDateTime": ex.started_at.to_string(),
                "time": ex.timing.total_ms.unwrap_or(0.0),
                "request": {
                    "method": ex.method,
                    "url": url,
                    "httpVersion": ex.protocol.label(),
                    "headers": req_headers,
                    "queryString": parse_query_params(query)
                        .into_iter()
                        .map(|kv| json!({ "name": kv.name, "value": kv.value }))
                        .collect::<Vec<_>>(),
                    "headersSize": -1,
                    "bodySize": ex.request_body.total_len,
                },
                "response": {
                    "status": ex.status.unwrap_or(0),
                    "statusText": policy.redact_label(ex.reason.as_deref().unwrap_or_default()),
                    "httpVersion": ex.protocol.label(),
                    "headers": res_headers,
                    "content": {
                        "size": ex.response_body.total_len,
                        "mimeType": policy.redact_label(ex.content_type().unwrap_or("application/octet-stream")),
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

        let har = to_har(std::slice::from_ref(&ex), &RedactionPolicy::default());
        assert!(!har.contains("sk-secret-12345"));
        assert!(!har.contains("supersecret"));
        assert!(har.contains("\"version\": \"1.2\""));

        let mut ex = ex;
        ex.host = "LEAKuser:LEAKpassword@api.example.com".into();
        ex.query = Some("page=2&%74oken=LEAKquery&token=LEAKagain&api_key=LEAKkey".into());
        ex.request_headers
            .push(HeaderEntry::new("X-Custom-Token", "LEAKheader"));
        ex.response_headers.push(HeaderEntry::new(
            "Location",
            "https://LEAKuser@host/?token=LEAKredirect",
        ));
        ex.response_body = BodyData::from_bytes(
            br#"{"ok":true,"access_token":"LEAKresponse"}"#.to_vec(),
            None,
        );
        for (ct, body) in [
            (
                "application/json",
                r#"{"items":[{"clientSecret":"LEAKbody","label":"visible"},{"name":"Cookie","value":"LEAKcookie"},["Authorization","LEAKtuple"]]}"#,
            ),
            (
                "application/x-www-form-urlencoded; charset=utf-8",
                "label=visible&user%5Bpassword%5D=LEAKbody",
            ),
        ] {
            ex.request_headers[1].value = ct.into();
            ex.request_body = BodyData::from_bytes(body.as_bytes().to_vec(), None);
            for export in [to_curl, to_fetch_js, to_python_requests] {
                let safe = export(&ex, &RedactionPolicy::default());
                assert!(!safe.contains("LEAK"), "{safe}");
                assert!(safe.contains("visible") && safe.contains("page=2"));
                let raw = export(&ex, &RedactionPolicy::none());
                for secret in ["LEAKuser", "LEAKquery", "LEAKbody", "LEAKheader"] {
                    assert!(raw.contains(secret));
                }
            }
        }
        let safe = to_har(std::slice::from_ref(&ex), &RedactionPolicy::default());
        assert!(!safe.contains("LEAK"), "{safe}");
        let har: Value = serde_json::from_str(&safe).unwrap();
        let entry = &har["log"]["entries"][0];
        assert_eq!(entry["request"]["queryString"][1]["value"], MASK);
        assert!(
            entry["response"]["content"]["text"]
                .as_str()
                .unwrap()
                .contains("ok")
        );
        let raw = to_har(&[ex], &RedactionPolicy::none());
        assert!(raw.contains("LEAKquery") && raw.contains("LEAKresponse"));
    }

    #[test]
    fn unsafe_previews_fail_closed() {
        for (ct, text) in [
            ("application/json", r#"{"password":"unsafe""#),
            ("application/json", r#""unsafe""#),
            ("text/plain", "unsafe"),
            ("application/x-www-form-urlencoded", "label=unsafe&broken"),
            ("application/x-www-form-urlencoded", "label=unsafe%ZZ"),
        ] {
            let body = BodyData::from_bytes(text.as_bytes().to_vec(), None);
            assert_eq!(
                RedactionPolicy::default().redact_body(&body, Some(ct)),
                MASK
            );
            assert_eq!(RedactionPolicy::none().redact_body(&body, Some(ct)), text);
        }
        let mut body = BodyData::from_bytes(br#"{"label":"unsafe"}"#.to_vec(), None);
        body.truncated = true;
        assert_eq!(RedactionPolicy::default().redact_body(&body, None), MASK);
    }
}
