use crate::schema::{Rule, RuleAction, RuleSet};
use jetman_core::{BodyData, HeaderEntry, MutationPhase, MutationStep};
use regex::Regex;
use url::Url;

#[derive(Debug, Clone)]
pub struct ShortCircuitResponse {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<HeaderEntry>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct RequestMutationResult {
    pub url: Url,
    pub headers: Vec<HeaderEntry>,
    pub short_circuit: Option<ShortCircuitResponse>,
    pub delay_ms: u64,
    pub mutations: Vec<MutationStep>,
}

#[derive(Debug, Clone)]
pub struct ResponseMutationResult {
    pub headers: Vec<HeaderEntry>,
    pub body: Vec<u8>,
    pub mutations: Vec<MutationStep>,
}

#[derive(Debug, Clone, Default)]
pub struct RuleEngine {
    ruleset: RuleSet,
}

impl RuleEngine {
    pub fn new(ruleset: RuleSet) -> Self {
        Self { ruleset }
    }

    pub fn ruleset(&self) -> &RuleSet {
        &self.ruleset
    }

    pub fn active_count(&self) -> usize {
        self.ruleset.rules.iter().filter(|r| r.enabled).count()
    }

    /// Returns true if any enabled rule matching `(method, url)` needs the full response body
    /// buffered (either `RewriteResponseBody` or a Response-phase `Breakpoint`).
    pub fn requires_response_buffering(&self, method: &str, url: &Url) -> bool {
        self.ruleset.rules.iter().any(|rule| {
            rule.enabled
                && matches_rule(rule, method, url)
                && matches!(
                    rule.action,
                    RuleAction::RewriteResponseBody { .. }
                        | RuleAction::Breakpoint { response: true, .. }
                )
        })
    }

    /// Applies response header rules without requiring the response body to be buffered
    /// (used for real-time SSE and large streaming passthrough responses).
    pub fn apply_response_headers(
        &self,
        method: &str,
        url: &Url,
        initial_headers: &[HeaderEntry],
    ) -> (Vec<HeaderEntry>, Vec<MutationStep>) {
        let mut headers = initial_headers.to_vec();
        let mut mutations = Vec::new();
        for rule in &self.ruleset.rules {
            if !rule.enabled || !matches_rule(rule, method, url) {
                continue;
            }
            if let RuleAction::SetResponseHeader { header, value } = &rule.action {
                let before = upsert_header(&mut headers, header, value);
                mutations.push(MutationStep {
                    rule_name: rule.name.clone(),
                    action: rule.action.kind_label().into(),
                    phase: MutationPhase::Response,
                    summary: format!("Set response header `{header}`"),
                    before,
                    after: Some(format!("{header}: {value}")),
                });
            }
        }
        (headers, mutations)
    }

    /// Returns the name of the first enabled `Breakpoint` rule matching the given phase.
    pub fn match_breakpoint(
        &self,
        method: &str,
        url: &Url,
        phase: MutationPhase,
    ) -> Option<String> {
        self.ruleset.rules.iter().find_map(|rule| {
            if !rule.enabled || !matches_rule(rule, method, url) {
                return None;
            }
            match rule.action {
                RuleAction::Breakpoint { request, response } => {
                    let hit = match phase {
                        MutationPhase::Request => request,
                        MutationPhase::Response => response,
                    };
                    hit.then(|| rule.name.clone())
                }
                _ => None,
            }
        })
    }

    pub fn apply_request(
        &self,
        method: &str,
        initial_url: &Url,
        initial_headers: &[HeaderEntry],
    ) -> RequestMutationResult {
        let mut url = initial_url.clone();
        let mut headers = initial_headers.to_vec();
        let mut short_circuit = None;
        let mut delay_ms = 0u64;
        let mut mutations = Vec::new();

        for rule in &self.ruleset.rules {
            if !rule.enabled || !matches_rule(rule, method, &url) {
                continue;
            }
            match &rule.action {
                RuleAction::Throttle { delay_ms: ms } => {
                    delay_ms = delay_ms.saturating_add(*ms);
                    mutations.push(MutationStep {
                        rule_name: rule.name.clone(),
                        action: rule.action.kind_label().into(),
                        phase: MutationPhase::Request,
                        summary: format!("Added {ms} ms simulated network delay"),
                        before: None,
                        after: Some(format!("+{ms} ms")),
                    });
                }
                RuleAction::SetRequestHeader { header, value } => {
                    let before = upsert_header(&mut headers, header, value);
                    mutations.push(MutationStep {
                        rule_name: rule.name.clone(),
                        action: rule.action.kind_label().into(),
                        phase: MutationPhase::Request,
                        summary: format!("Set request header `{header}`"),
                        before,
                        after: Some(format!("{header}: {value}")),
                    });
                }
                RuleAction::MapRemote { target_base } => {
                    if let Ok(mut target) = Url::parse(target_base) {
                        let before = url.to_string();
                        target.set_path(url.path());
                        target.set_query(url.query());
                        url = target;
                        if let Some(host) = url.host_str() {
                            let host_val = match url.port() {
                                Some(p) => format!("{host}:{p}"),
                                None => host.to_string(),
                            };
                            upsert_header(&mut headers, "host", &host_val);
                        }
                        mutations.push(MutationStep {
                            rule_name: rule.name.clone(),
                            action: rule.action.kind_label().into(),
                            phase: MutationPhase::Request,
                            summary: format!("Mapped remote destination to {target_base}"),
                            before: Some(before),
                            after: Some(url.to_string()),
                        });
                    }
                }
                RuleAction::MapLocal {
                    status,
                    content_type,
                    body,
                    file_path,
                } => {
                    let payload = file_path
                        .as_deref()
                        .and_then(|p| std::fs::read(p).ok())
                        .unwrap_or_else(|| body.as_bytes().to_vec());
                    let resp_headers = vec![
                        HeaderEntry::new("content-type", content_type.clone()),
                        HeaderEntry::new("x-jetman-mock", rule.name.clone()),
                    ];
                    mutations.push(MutationStep {
                        rule_name: rule.name.clone(),
                        action: rule.action.kind_label().into(),
                        phase: MutationPhase::Request,
                        summary: format!(
                            "Short-circuited with local HTTP {status} ({} bytes)",
                            payload.len()
                        ),
                        before: Some(url.to_string()),
                        after: Some(format!("HTTP {status} ({content_type})")),
                    });
                    short_circuit = Some(ShortCircuitResponse {
                        status: *status,
                        reason: "OK (JetMan Map Local)".into(),
                        headers: resp_headers,
                        body: payload,
                    });
                    break;
                }
                RuleAction::Block { status, reason } => {
                    mutations.push(MutationStep {
                        rule_name: rule.name.clone(),
                        action: rule.action.kind_label().into(),
                        phase: MutationPhase::Request,
                        summary: format!("Blocked request with HTTP {status}"),
                        before: Some(url.to_string()),
                        after: Some(format!("HTTP {status} {reason}")),
                    });
                    short_circuit = Some(ShortCircuitResponse {
                        status: *status,
                        reason: reason.clone(),
                        headers: vec![
                            HeaderEntry::new("content-type", "text/plain; charset=utf-8"),
                            HeaderEntry::new("x-jetman-blocked", rule.name.clone()),
                        ],
                        body: reason.as_bytes().to_vec(),
                    });
                    break;
                }
                RuleAction::SetResponseHeader { .. }
                | RuleAction::RewriteResponseBody { .. }
                | RuleAction::Breakpoint { .. } => {}
            }
        }

        RequestMutationResult {
            url,
            headers,
            short_circuit,
            delay_ms,
            mutations,
        }
    }

    pub fn apply_response(
        &self,
        method: &str,
        url: &Url,
        initial_headers: &[HeaderEntry],
        initial_body: &[u8],
    ) -> ResponseMutationResult {
        let mut headers = initial_headers.to_vec();
        let mut body = initial_body.to_vec();
        let mut mutations = Vec::new();

        for rule in &self.ruleset.rules {
            if !rule.enabled || !matches_rule(rule, method, url) {
                continue;
            }
            match &rule.action {
                RuleAction::SetResponseHeader { header, value } => {
                    let before = upsert_header(&mut headers, header, value);
                    mutations.push(MutationStep {
                        rule_name: rule.name.clone(),
                        action: rule.action.kind_label().into(),
                        phase: MutationPhase::Response,
                        summary: format!("Set response header `{header}`"),
                        before,
                        after: Some(format!("{header}: {value}")),
                    });
                }
                RuleAction::RewriteResponseBody {
                    pattern,
                    replacement,
                } => {
                    if let Ok(re) = Regex::new(pattern) {
                        let enc = headers
                            .iter()
                            .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                            .map(|h| h.value.clone());
                        let decoded =
                            BodyData::from_bytes(body.clone(), enc.clone()).decoded_text();
                        if let Some(text) = decoded
                            && re.is_match(&text)
                        {
                            let replaced = re.replace_all(&text, replacement.as_str()).into_owned();
                            let preview_before = snippet(&text);
                            let preview_after = snippet(&replaced);
                            body = replaced.into_bytes();
                            if enc.is_some() {
                                headers
                                    .retain(|h| !h.name.eq_ignore_ascii_case("content-encoding"));
                            }
                            mutations.push(MutationStep {
                                rule_name: rule.name.clone(),
                                action: rule.action.kind_label().into(),
                                phase: MutationPhase::Response,
                                summary: format!("Rewrote response body matching /{pattern}/"),
                                before: Some(preview_before),
                                after: Some(preview_after),
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        ResponseMutationResult {
            headers,
            body,
            mutations,
        }
    }
}

fn matches_rule(rule: &Rule, method: &str, url: &Url) -> bool {
    if let Some(m) = &rule.method
        && !m.trim().is_empty()
        && !m.eq_ignore_ascii_case(method)
    {
        return false;
    }
    if let Some(h) = &rule.host
        && !h.trim().is_empty()
    {
        let host = url.host_str().unwrap_or("");
        if !wildcard_match(&h.to_ascii_lowercase(), &host.to_ascii_lowercase()) {
            return false;
        }
    }
    if let Some(p) = &rule.path
        && !p.trim().is_empty()
    {
        let full = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        if !full.contains(p.as_str()) {
            return false;
        }
    }
    true
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        text == suffix || text.ends_with(&format!(".{suffix}"))
    } else if pattern == "*" {
        true
    } else {
        text == pattern || text.contains(pattern)
    }
}

fn upsert_header(headers: &mut Vec<HeaderEntry>, name: &str, value: &str) -> Option<String> {
    if let Some(existing) = headers
        .iter_mut()
        .find(|h| h.name.eq_ignore_ascii_case(name))
    {
        let prev = format!("{}: {}", existing.name, existing.value);
        existing.value = value.to_string();
        Some(prev)
    } else {
        headers.push(HeaderEntry::new(name, value));
        None
    }
}

fn snippet(s: &str) -> String {
    if s.len() > 120 {
        format!("{}…", &s[..120])
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_mutation_trace_for_header_and_rewrite_rules() {
        let toml_src = r#"
[[rules]]
name = "Inject Trace Header"
enabled = true
host = "*.example.com"
path = "/v1/"
[rules.action]
type = "set_request_header"
header = "X-Trace"
value = "jetman-42"

[[rules]]
name = "Patch Flag"
enabled = true
host = "api.example.com"
[rules.action]
type = "rewrite_response_body"
pattern = '"beta":\s*false'
replacement = '"beta":true'
"#;
        let ruleset = RuleSet::from_toml(toml_src).unwrap();
        let engine = RuleEngine::new(ruleset);
        let url = Url::parse("https://api.example.com/v1/profile").unwrap();

        let req_res = engine.apply_request("GET", &url, &[]);
        assert_eq!(req_res.mutations.len(), 1);
        assert_eq!(req_res.mutations[0].rule_name, "Inject Trace Header");
        assert!(
            req_res
                .headers
                .iter()
                .any(|h| h.name == "X-Trace" && h.value == "jetman-42")
        );

        let res_res = engine.apply_response("GET", &url, &[], br#"{"beta": false}"#);
        assert_eq!(res_res.mutations.len(), 1);
        assert_eq!(String::from_utf8(res_res.body).unwrap(), r#"{"beta":true}"#);
    }
}
