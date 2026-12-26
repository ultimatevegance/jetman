use crate::model::{BodyData, HeaderEntry};
use base64::Engine;
use jiff::Timestamp;
use serde_json::Value;
use url::form_urlencoded;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValue {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSetCookie {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub expires: Option<String>,
    pub max_age: Option<String>,
    pub same_site: Option<String>,
    pub http_only: bool,
    pub secure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    pub name: String,
    pub value: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub byte_len: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecodedJwt {
    pub source: String,
    pub algorithm: Option<String>,
    pub subject: Option<String>,
    pub issuer: Option<String>,
    pub expiry_label: Option<String>,
    pub is_expired: bool,
    pub header: Value,
    pub payload: Value,
}

/// Parses URL query parameters into ordered, URL-decoded key-value pairs.
pub fn parse_query_params(query: Option<&str>) -> Vec<KeyValue> {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let clean = q.strip_prefix('?').unwrap_or(q);
    form_urlencoded::parse(clean.as_bytes())
        .map(|(k, v)| KeyValue {
            name: k.into_owned(),
            value: v.into_owned(),
        })
        .collect()
}

/// Parses all `Cookie` request headers into individual key-value pairs.
pub fn parse_request_cookies(headers: &[HeaderEntry]) -> Vec<KeyValue> {
    let mut out = Vec::new();
    for h in headers {
        if !h.name.eq_ignore_ascii_case("cookie") {
            continue;
        }
        for part in h.value.split(';') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                out.push(KeyValue {
                    name: k.trim().to_string(),
                    value: v.trim().to_string(),
                });
            }
        }
    }
    out
}

/// Parses `Set-Cookie` response headers into structured cookie entries with security attributes.
pub fn parse_set_cookies(headers: &[HeaderEntry]) -> Vec<ParsedSetCookie> {
    let mut out = Vec::new();
    for h in headers {
        if !h.name.eq_ignore_ascii_case("set-cookie") {
            continue;
        }
        let mut parts = h.value.split(';').map(str::trim).filter(|s| !s.is_empty());
        let Some(first) = parts.next() else {
            continue;
        };
        let Some((name, value)) = first.split_once('=') else {
            continue;
        };
        let mut entry = ParsedSetCookie {
            name: name.trim().to_string(),
            value: value.trim().to_string(),
            domain: None,
            path: None,
            expires: None,
            max_age: None,
            same_site: None,
            http_only: false,
            secure: false,
        };
        for attr in parts {
            if attr.eq_ignore_ascii_case("httponly") {
                entry.http_only = true;
            } else if attr.eq_ignore_ascii_case("secure") {
                entry.secure = true;
            } else if let Some((k, v)) = attr.split_once('=') {
                let kl = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                match kl.as_str() {
                    "domain" => entry.domain = Some(val),
                    "path" => entry.path = Some(val),
                    "expires" => entry.expires = Some(val),
                    "max-age" => entry.max_age = Some(val),
                    "samesite" => entry.same_site = Some(val),
                    _ => {}
                }
            }
        }
        out.push(entry);
    }
    out
}

/// Parses `application/x-www-form-urlencoded` and `multipart/form-data` request bodies.
pub fn parse_form_body(content_type: Option<&str>, body: &BodyData) -> Vec<FormField> {
    let Some(ct) = content_type else {
        return Vec::new();
    };
    let ct_lower = ct.to_ascii_lowercase();
    if ct_lower.contains("application/x-www-form-urlencoded") {
        let Some(text) = body.decoded_text() else {
            return Vec::new();
        };
        return form_urlencoded::parse(text.as_bytes())
            .map(|(k, v)| {
                let value = v.into_owned();
                let byte_len = value.len();
                FormField {
                    name: k.into_owned(),
                    value,
                    filename: None,
                    content_type: None,
                    byte_len,
                }
            })
            .collect();
    }

    if ct_lower.contains("multipart/form-data") {
        let Some(boundary) = extract_multipart_boundary(ct) else {
            return Vec::new();
        };
        return parse_multipart(&body.bytes, &boundary);
    }

    Vec::new()
}

fn extract_multipart_boundary(ct: &str) -> Option<String> {
    for part in ct.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("boundary")
        {
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn parse_multipart(bytes: &[u8], boundary: &str) -> Vec<FormField> {
    let text = String::from_utf8_lossy(bytes);
    let delimiter = format!("--{boundary}");
    let mut fields = Vec::new();
    for section in text.split(&delimiter).skip(1) {
        let trimmed = section.trim_start_matches("\r\n").trim_start_matches('\n');
        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }
        let (head, raw_body) = if let Some((h, b)) = trimmed.split_once("\r\n\r\n") {
            (h, b.strip_suffix("\r\n").unwrap_or(b))
        } else if let Some((h, b)) = trimmed.split_once("\n\n") {
            (h, b.strip_suffix('\n').unwrap_or(b))
        } else {
            continue;
        };

        let mut name = None;
        let mut filename = None;
        let mut part_ct = None;
        for line in head.lines() {
            let line = line.trim();
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-disposition") {
                    for attr in v.split(';').map(str::trim) {
                        if let Some((ak, av)) = attr.split_once('=') {
                            let val = av.trim().trim_matches('"').to_string();
                            if ak.trim().eq_ignore_ascii_case("name") {
                                name = Some(val);
                            } else if ak.trim().eq_ignore_ascii_case("filename") {
                                filename = Some(val);
                            }
                        }
                    }
                } else if k.trim().eq_ignore_ascii_case("content-type") {
                    part_ct = Some(v.trim().to_string());
                }
            }
        }

        let Some(field_name) = name else {
            continue;
        };
        let byte_len = raw_body.len();
        let value = if filename.is_some() && byte_len > 256 {
            format!("<binary / file payload · {byte_len} bytes>")
        } else {
            raw_body.to_string()
        };
        fields.push(FormField {
            name: field_name,
            value,
            filename,
            content_type: part_ct,
            byte_len,
        });
    }
    fields
}

/// Scans request/response headers for valid 3-part JWT tokens (e.g. `Authorization: Bearer ...`
/// or JWT values inside cookies/custom auth headers) and decodes their header, payload, and expiry.
pub fn extract_jwts(headers: &[HeaderEntry]) -> Vec<DecodedJwt> {
    let mut found = Vec::new();
    let now_secs = Timestamp::now().as_second();

    for h in headers {
        if h.name.eq_ignore_ascii_case("cookie") {
            for cookie in parse_request_cookies(std::slice::from_ref(h)) {
                if let Some(jwt) =
                    try_decode_jwt(format!("Cookie: {}", cookie.name), &cookie.value, now_secs)
                {
                    found.push(jwt);
                }
            }
            continue;
        }
        let candidate = h
            .value
            .trim()
            .strip_prefix("Bearer ")
            .or_else(|| h.value.trim().strip_prefix("bearer "))
            .or_else(|| h.value.trim().strip_prefix("JWT "))
            .unwrap_or(h.value.trim());
        if let Some(jwt) = try_decode_jwt(h.name.clone(), candidate, now_secs) {
            found.push(jwt);
        }
    }
    found
}

fn try_decode_jwt(source: String, token: &str, now_secs: i64) -> Option<DecodedJwt> {
    let mut segs = token.trim().split('.');
    let h_b64 = segs.next()?;
    let p_b64 = segs.next()?;
    let sig_b64 = segs.next()?;
    if segs.next().is_some() || h_b64.len() < 4 || p_b64.len() < 4 || sig_b64.is_empty() {
        return None;
    }

    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let h_bytes = engine.decode(h_b64.trim_end_matches('=')).ok()?;
    let p_bytes = engine.decode(p_b64.trim_end_matches('=')).ok()?;
    let header: Value = serde_json::from_slice(&h_bytes).ok()?;
    let payload: Value = serde_json::from_slice(&p_bytes).ok()?;
    if !header.is_object() || !payload.is_object() {
        return None;
    }

    let algorithm = header
        .get("alg")
        .and_then(Value::as_str)
        .map(str::to_string);
    let subject = payload
        .get("sub")
        .and_then(Value::as_str)
        .map(str::to_string);
    let issuer = payload
        .get("iss")
        .and_then(Value::as_str)
        .map(str::to_string);

    let (expiry_label, is_expired) = match payload.get("exp").and_then(Value::as_i64) {
        Some(exp) => {
            let delta = exp - now_secs;
            if delta >= 0 {
                (
                    Some(format!("Valid · expires in {}", format_human_secs(delta))),
                    false,
                )
            } else {
                (
                    Some(format!("Expired {} ago", format_human_secs(-delta))),
                    true,
                )
            }
        }
        None => (None, false),
    };

    Some(DecodedJwt {
        source,
        algorithm,
        subject,
        issuer,
        expiry_label,
        is_expired,
        header,
        payload,
    })
}

fn format_human_secs(secs: i64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else {
        format!("{}d {}h", secs / 86400, (secs % 86400) / 3600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_params_and_cookies() {
        let params = parse_query_params(Some("expand=items&q=hello+world&tag=a%2Fb"));
        assert_eq!(params.len(), 3);
        assert_eq!(
            params[1],
            KeyValue {
                name: "q".into(),
                value: "hello world".into()
            }
        );
        assert_eq!(
            params[2],
            KeyValue {
                name: "tag".into(),
                value: "a/b".into()
            }
        );

        let req_cookies =
            parse_request_cookies(&[HeaderEntry::new("Cookie", "session_id=abc123; theme=dark")]);
        assert_eq!(req_cookies.len(), 2);
        assert_eq!(req_cookies[0].name, "session_id");
        assert_eq!(req_cookies[1].value, "dark");

        let set_cookies = parse_set_cookies(&[HeaderEntry::new(
            "Set-Cookie",
            "sid=xyz987; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=3600",
        )]);
        assert_eq!(set_cookies.len(), 1);
        assert!(set_cookies[0].http_only);
        assert!(set_cookies[0].secure);
        assert_eq!(set_cookies[0].same_site.as_deref(), Some("Lax"));
        assert_eq!(set_cookies[0].max_age.as_deref(), Some("3600"));
    }

    #[test]
    fn parses_urlencoded_and_multipart_forms() {
        let body = BodyData::from_bytes(
            b"grant_type=client_credentials&scope=read+write".to_vec(),
            None,
        );
        let form = parse_form_body(Some("application/x-www-form-urlencoded"), &body);
        assert_eq!(form.len(), 2);
        assert_eq!(form[1].name, "scope");
        assert_eq!(form[1].value, "read write");

        let mp_raw = concat!(
            "--jetman123\r\n",
            "Content-Disposition: form-data; name=\"title\"\r\n\r\n",
            "Invoice\r\n",
            "--jetman123\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"doc.txt\"\r\n",
            "Content-Type: text/plain\r\n\r\n",
            "hello\r\n",
            "--jetman123--\r\n"
        );
        let mp_body = BodyData::from_bytes(mp_raw.as_bytes().to_vec(), None);
        let mp = parse_form_body(Some("multipart/form-data; boundary=jetman123"), &mp_body);
        assert_eq!(mp.len(), 2);
        assert_eq!(mp[0].name, "title");
        assert_eq!(mp[0].value, "Invoice");
        assert_eq!(mp[1].filename.as_deref(), Some("doc.txt"));
        assert_eq!(mp[1].content_type.as_deref(), Some("text/plain"));
    }

    #[test]
    fn decodes_bearer_jwt_and_detects_expiry() {
        let eng = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let h = eng.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let exp = Timestamp::now().as_second() + 1800;
        let p = eng.encode(format!(
            r#"{{"sub":"usr_42","iss":"jetman.auth","exp":{exp}}}"#
        ));
        let token = format!("Bearer {h}.{p}.signature_placeholder");

        let jwts = extract_jwts(&[HeaderEntry::new("Authorization", token)]);
        assert_eq!(jwts.len(), 1);
        assert_eq!(jwts[0].algorithm.as_deref(), Some("RS256"));
        assert_eq!(jwts[0].subject.as_deref(), Some("usr_42"));
        assert!(!jwts[0].is_expired);
        assert!(
            jwts[0]
                .expiry_label
                .as_deref()
                .unwrap()
                .starts_with("Valid")
        );
    }
}
