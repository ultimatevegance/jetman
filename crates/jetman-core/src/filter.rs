use crate::model::{BodyData, HttpExchange, ProtocolKind};
use std::{borrow::Cow, cell::OnceCell, sync::OnceLock};

/// Quick status buckets and individual observed codes for the Traffic Filter Bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusFilterBucket {
    Info1xx,
    Ok2xx,
    Redirect3xx,
    ClientErr4xx,
    ServerErr5xx,
    Failed,
    Pending,
    Exact(u16),
}

impl StatusFilterBucket {
    pub const ALL: [Self; 7] = [
        Self::Info1xx,
        Self::Ok2xx,
        Self::Redirect3xx,
        Self::ClientErr4xx,
        Self::ServerErr5xx,
        Self::Failed,
        Self::Pending,
    ];

    pub fn code_label(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Info1xx => "1xx",
            Self::Ok2xx => "2xx",
            Self::Redirect3xx => "3xx",
            Self::ClientErr4xx => "4xx",
            Self::ServerErr5xx => "5xx",
            Self::Failed => "Err",
            Self::Pending => "Pending",
            Self::Exact(code) => return Cow::Owned(code.to_string()),
        })
    }

    pub fn matches(self, ex: &HttpExchange) -> bool {
        match self {
            Self::Info1xx => ex.status.is_some_and(|s| (100..200).contains(&s)),
            Self::Ok2xx => ex.status.is_some_and(|s| (200..300).contains(&s)),
            Self::Redirect3xx => ex.status.is_some_and(|s| (300..400).contains(&s)),
            Self::ClientErr4xx => ex.status.is_some_and(|s| (400..500).contains(&s)),
            Self::ServerErr5xx => ex.status.is_some_and(|s| (500..600).contains(&s)),
            Self::Failed => ex.error.is_some() || (ex.completed && ex.status.is_none()),
            Self::Pending => !ex.completed && ex.status.is_none() && ex.error.is_none(),
            Self::Exact(code) => ex.status == Some(code),
        }
    }
}

/// Multi-facet visual filter combining Protocol, Status, Method, and Host dimensions.
///
/// Semantics match Proxyman / Chrome DevTools:
/// - **OR** within the same dimension (e.g. `4xx` OR `5xx`, `GET` OR `POST`, `host A` OR `host B`)
/// - **AND** across non-empty dimensions (e.g. `HTTP/2` AND `2xx` AND `POST` AND `api.shop.dev`)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FacetFilter {
    pub protocols: Vec<ProtocolKind>,
    pub statuses: Vec<StatusFilterBucket>,
    pub methods: Vec<String>,
    pub hosts: Vec<String>,
}

impl FacetFilter {
    pub const ALL_PROTOCOLS: [ProtocolKind; 8] = [
        ProtocolKind::Http2,
        ProtocolKind::Http1,
        ProtocolKind::WebSocket,
        ProtocolKind::Sse,
        ProtocolKind::GraphQl,
        ProtocolKind::Grpc,
        ProtocolKind::Mcp,
        ProtocolKind::HttpsTunnel,
    ];

    pub const COMMON_METHODS: [&'static str; 6] =
        ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

    pub fn is_empty(&self) -> bool {
        self.protocols.is_empty()
            && self.statuses.is_empty()
            && self.methods.is_empty()
            && self.hosts.is_empty()
    }

    pub fn active_count(&self) -> usize {
        self.protocols.len() + self.statuses.len() + self.methods.len() + self.hosts.len()
    }

    pub fn clear(&mut self) {
        self.protocols.clear();
        self.statuses.clear();
        self.methods.clear();
        self.hosts.clear();
    }

    pub fn toggle_protocol(&mut self, proto: ProtocolKind) {
        if let Some(pos) = self.protocols.iter().position(|p| *p == proto) {
            self.protocols.remove(pos);
        } else {
            self.protocols.push(proto);
        }
    }

    pub fn has_protocol(&self, proto: ProtocolKind) -> bool {
        self.protocols.contains(&proto)
    }

    pub fn toggle_status(&mut self, bucket: StatusFilterBucket) {
        if let Some(pos) = self.statuses.iter().position(|s| *s == bucket) {
            self.statuses.remove(pos);
        } else {
            self.statuses.push(bucket);
        }
    }

    pub fn has_status(&self, bucket: StatusFilterBucket) -> bool {
        self.statuses.contains(&bucket)
    }

    pub fn toggle_method(&mut self, method: &str) {
        if let Some(pos) = self
            .methods
            .iter()
            .position(|m| m.eq_ignore_ascii_case(method))
        {
            self.methods.remove(pos);
        } else {
            self.methods.push(method.to_ascii_uppercase());
        }
    }

    pub fn has_method(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m.eq_ignore_ascii_case(method))
    }

    pub fn toggle_host(&mut self, host: &str) {
        if let Some(pos) = self.hosts.iter().position(|h| h.eq_ignore_ascii_case(host)) {
            self.hosts.remove(pos);
        } else {
            self.hosts.push(host.to_string());
        }
    }

    pub fn set_single_or_toggle_host(&mut self, host: &str) {
        if self.hosts.len() == 1 && self.hosts[0].eq_ignore_ascii_case(host) {
            self.hosts.clear();
        } else {
            self.hosts.clear();
            self.hosts.push(host.to_string());
        }
    }

    pub fn has_host(&self, host: &str) -> bool {
        self.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    }

    pub fn matches(&self, ex: &HttpExchange) -> bool {
        self.matches_cached(ex, &MatchCache::new(&ProtocolCache::default()))
    }

    fn matches_cached<'a>(&self, ex: &'a HttpExchange, cache: &MatchCache<'a>) -> bool {
        (self.statuses.is_empty() || self.statuses.iter().any(|b| b.matches(ex)))
            && (self.methods.is_empty() || self.has_method(&ex.method))
            && (self.hosts.is_empty() || self.has_host(&ex.host))
            && (self.protocols.is_empty()
                || self.has_protocol(ex.protocol)
                || self
                    .protocols
                    .iter()
                    .any(|&p| cache.protocol_matches(p, ex)))
    }
}

// Only inference results survive a store search, never decoded bodies.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProtocolCache {
    graphql: OnceLock<bool>,
    mcp: OnceLock<bool>,
}

// One exchange per evaluation. Share decompression across protocol and body clauses.
struct MatchCache<'a> {
    request: OnceCell<Option<Cow<'a, str>>>,
    response: OnceCell<Option<Cow<'a, str>>>,
    protocols: &'a ProtocolCache,
}

#[cfg(test)]
thread_local! {
    pub(crate) static BODY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn body_text(body: &BodyData) -> Option<Cow<'_, str>> {
    #[cfg(test)]
    BODY_READS.set(BODY_READS.get() + 1);
    if body.content_encoding.is_none() {
        std::str::from_utf8(&body.bytes).ok().map(Cow::Borrowed)
    } else {
        body.decoded_text().map(Cow::Owned)
    }
}

impl<'a> MatchCache<'a> {
    fn new(protocols: &'a ProtocolCache) -> Self {
        Self {
            request: OnceCell::new(),
            response: OnceCell::new(),
            protocols,
        }
    }

    fn request_text(&self, ex: &'a HttpExchange) -> Option<&str> {
        self.request
            .get_or_init(|| body_text(&ex.request_body))
            .as_deref()
    }

    fn protocol_matches(&self, proto: ProtocolKind, ex: &'a HttpExchange) -> bool {
        if ex.protocol == proto {
            return true;
        }
        // HAR and older sessions may carry only the underlying HTTP version.
        match proto {
            ProtocolKind::Http1 | ProtocolKind::Http2 | ProtocolKind::HttpsTunnel => false,
            ProtocolKind::WebSocket => {
                !ex.ws_frames.is_empty()
                    || matches!(ex.scheme.as_str(), "ws" | "wss")
                    || [ex.request_header("upgrade"), ex.response_header("upgrade")]
                        .into_iter()
                        .flatten()
                        .any(|v| v.trim().eq_ignore_ascii_case("websocket"))
            }
            ProtocolKind::Sse => ex.is_sse(),
            ProtocolKind::Grpc => ex.is_grpc(),
            ProtocolKind::Mcp => *self
                .protocols
                .mcp
                .get_or_init(|| ex.is_mcp_with(|| self.request_text(ex))),
            ProtocolKind::GraphQl => *self.protocols.graphql.get_or_init(|| {
                self.request_text(ex).is_some_and(|text| {
                    crate::protocol_decoders::graphql_request(&ex.path, text).is_some()
                })
            }),
        }
    }
}

// Query needles are already ASCII-lowercased. Bound the allocation-free window
// scan to short needles; repeated prefixes otherwise make it quadratic.
fn contains_ascii(text: &str, needle: &str) -> bool {
    if needle.len() > text.len() {
        return false;
    }
    if needle.len() > 16 {
        return if text.bytes().any(|b| b.is_ascii_uppercase()) {
            text.to_ascii_lowercase().contains(needle)
        } else {
            text.contains(needle)
        };
    }
    needle.is_empty()
        || text
            .as_bytes()
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn protocol_alias(name: &str) -> Option<ProtocolKind> {
    Some(match name {
        "h1" | "http1" | "http/1" | "http1.1" | "http/1.1" => ProtocolKind::Http1,
        "h2" | "http2" | "http/2" => ProtocolKind::Http2,
        "tunnel" | "httpstunnel" | "https-tunnel" => ProtocolKind::HttpsTunnel,
        "ws" | "wss" | "websocket" => ProtocolKind::WebSocket,
        "sse" => ProtocolKind::Sse,
        "graphql" | "gql" => ProtocolKind::GraphQl,
        "grpc" | "proto" | "protobuf" => ProtocolKind::Grpc,
        "mcp" => ProtocolKind::Mcp,
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
enum Clause {
    Status(StatusFilterBucket),
    StatusClass(u16), // 2 for 2xx, 4 for 4xx, etc.
    StatusGte(u16),
    StatusLte(u16),
    Method(String),
    Host(String),
    Path(String),
    Protocol(ProtocolKind),
    ProtocolLabel(String),
    DurationGtMs(f64),
    DurationLtMs(f64),
    Mutated(bool),
    BodyContains(String),
    Text(String),
}

/// IDE-style structured filter query.
///
/// Examples:
/// - `status:>=400 method:POST host:api.openai.com`
/// - `status:2xx duration:>300ms proto:sse`
/// - `mutated:true /v1/chat`
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilterQuery {
    clauses: Vec<Clause>,
}

impl FilterQuery {
    pub fn parse(raw: &str) -> Self {
        let mut clauses = Vec::new();
        for token in raw.split_whitespace() {
            if let Some((key, val)) = token.split_once(':') {
                let key_l = key.to_ascii_lowercase();
                let val_trimmed = val.trim_matches('"');
                match key_l.as_str() {
                    "status" | "s" => {
                        if let Some(rest) = val_trimmed.strip_prefix(">=")
                            && let Ok(code) = rest.parse::<u16>()
                        {
                            clauses.push(Clause::StatusGte(code));
                        } else if let Some(rest) = val_trimmed.strip_prefix("<=")
                            && let Ok(code) = rest.parse::<u16>()
                        {
                            clauses.push(Clause::StatusLte(code));
                        } else if let Some(rest) = val_trimmed.strip_prefix('>')
                            && let Ok(code) = rest.parse::<u16>()
                        {
                            clauses.push(Clause::StatusGte(code.saturating_add(1)));
                        } else if let Some(rest) = val_trimmed.strip_prefix('<')
                            && let Ok(code) = rest.parse::<u16>()
                        {
                            clauses.push(Clause::StatusLte(code.saturating_sub(1)));
                        } else if val_trimmed.len() == 3
                            && val_trimmed.to_ascii_lowercase().ends_with("xx")
                            && let Some(d) = val_trimmed.chars().next().and_then(|c| c.to_digit(10))
                        {
                            clauses.push(Clause::StatusClass(d as u16));
                        } else if let Ok(code) = val_trimmed.parse::<u16>() {
                            clauses.push(Clause::Status(StatusFilterBucket::Exact(code)));
                        } else if val_trimmed.eq_ignore_ascii_case("failed") {
                            clauses.push(Clause::Status(StatusFilterBucket::Failed));
                        } else if val_trimmed.eq_ignore_ascii_case("pending") {
                            clauses.push(Clause::Status(StatusFilterBucket::Pending));
                        } else {
                            clauses.push(Clause::Text(token.to_ascii_lowercase()));
                        }
                    }
                    "method" | "m" => {
                        clauses.push(Clause::Method(val_trimmed.to_ascii_uppercase()))
                    }
                    "host" | "h" => clauses.push(Clause::Host(val_trimmed.to_ascii_lowercase())),
                    "path" | "p" => clauses.push(Clause::Path(val_trimmed.to_ascii_lowercase())),
                    "proto" | "protocol" => {
                        let name = val_trimmed.to_ascii_lowercase();
                        clauses.push(match protocol_alias(&name) {
                            Some(kind) => Clause::Protocol(kind),
                            None => Clause::ProtocolLabel(name),
                        })
                    }
                    "duration" | "dur" | "ms" => {
                        if let Some(ms) = parse_ms(val_trimmed.strip_prefix('>').unwrap_or("")) {
                            clauses.push(Clause::DurationGtMs(ms));
                        } else if let Some(ms) =
                            parse_ms(val_trimmed.strip_prefix('<').unwrap_or(""))
                        {
                            clauses.push(Clause::DurationLtMs(ms));
                        } else {
                            clauses.push(Clause::Text(token.to_ascii_lowercase()));
                        }
                    }
                    "mutated" | "rule" => {
                        let flag = matches!(
                            val_trimmed.to_ascii_lowercase().as_str(),
                            "true" | "1" | "yes"
                        );
                        clauses.push(Clause::Mutated(flag));
                    }
                    "body" | "b" => {
                        clauses.push(Clause::BodyContains(val_trimmed.to_ascii_lowercase()))
                    }
                    _ => clauses.push(Clause::Text(token.to_ascii_lowercase())),
                }
            } else {
                clauses.push(Clause::Text(token.to_ascii_lowercase()));
            }
        }
        Self { clauses }
    }

    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    pub fn matches(&self, ex: &HttpExchange) -> bool {
        self.matches_cached(ex, &MatchCache::new(&ProtocolCache::default()))
    }

    pub(crate) fn matches_with_facets(
        &self,
        ex: &HttpExchange,
        facets: Option<&FacetFilter>,
        protocols: &ProtocolCache,
    ) -> bool {
        if self.is_empty() && facets.is_none_or(FacetFilter::is_empty) {
            return true;
        }
        let cache = MatchCache::new(protocols);
        facets.is_none_or(|f| f.matches_cached(ex, &cache)) && self.matches_cached(ex, &cache)
    }

    fn matches_cached<'a>(&self, ex: &'a HttpExchange, cache: &MatchCache<'a>) -> bool {
        self.clauses.iter().all(|c| match c {
            Clause::Status(bucket) => bucket.matches(ex),
            Clause::StatusClass(cls) => ex.status.is_some_and(|s| s / 100 == *cls),
            Clause::StatusGte(code) => ex.status.is_some_and(|s| s >= *code),
            Clause::StatusLte(code) => ex.status.is_some_and(|s| s <= *code),
            Clause::Method(m) => ex.method.eq_ignore_ascii_case(m),
            Clause::Host(h) => contains_ascii(&ex.host, h),
            Clause::Path(p) => ex.path_and_query().to_ascii_lowercase().contains(p),
            Clause::Protocol(proto) => cache.protocol_matches(*proto, ex),
            Clause::ProtocolLabel(label) => contains_ascii(ex.protocol.label(), label),
            Clause::DurationGtMs(ms) => ex.timing.total_ms.is_some_and(|d| d > *ms),
            Clause::DurationLtMs(ms) => ex.timing.total_ms.is_some_and(|d| d < *ms),
            Clause::Mutated(flag) => ex.is_mutated() == *flag,
            Clause::BodyContains(needle) => {
                cache
                    .response
                    .get_or_init(|| body_text(&ex.response_body))
                    .as_deref()
                    .is_some_and(|t| contains_ascii(t, needle))
                    || cache
                        .request_text(ex)
                        .is_some_and(|t| contains_ascii(t, needle))
            }
            Clause::Text(needle) => {
                ex.host.to_ascii_lowercase().contains(needle)
                    || ex.path_and_query().to_ascii_lowercase().contains(needle)
                    || ex.method.to_ascii_lowercase().contains(needle)
                    || contains_ascii(ex.app_label(), needle)
                    || ex
                        .status
                        .is_some_and(|s| s.to_string().contains(needle.as_str()))
            }
        })
    }
}

fn parse_ms(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(v) = lower.strip_suffix("ms") {
        v.parse::<f64>().ok()
    } else if let Some(v) = lower.strip_suffix('s') {
        v.parse::<f64>().ok().map(|sec| sec * 1000.0)
    } else {
        lower.parse::<f64>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BodyData, ProtocolKind, TimingMetrics};
    use jiff::Timestamp;
    use uuid::Uuid;

    fn sample() -> HttpExchange {
        HttpExchange {
            id: 1,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: Some("curl".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.openai.com".into(),
            port: 443,
            path: "/v1/chat/completions".into(),
            query: None,
            protocol: ProtocolKind::Sse,
            decrypted: true,
            status: Some(429),
            reason: Some("Too Many Requests".into()),
            request_headers: vec![],
            response_headers: vec![],
            request_body: BodyData::default(),
            response_body: BodyData::from_bytes(b"rate_limit_exceeded".to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                total_ms: Some(640.0),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        }
    }

    #[test]
    fn matches_structured_filter_expressions() {
        let ex = sample();
        assert!(
            FilterQuery::parse("status:>=400 method:post host:openai duration:>500ms").matches(&ex)
        );
        assert!(FilterQuery::parse("status:4xx proto:sse body:rate_limit").matches(&ex));
        assert!(!FilterQuery::parse("status:2xx").matches(&ex));
        assert!(!FilterQuery::parse("duration:<200ms").matches(&ex));
    }

    #[test]
    fn exact_status_combines_with_quick_buckets() {
        let mut ex = sample();
        let mut facets = FacetFilter::default();
        let exact = StatusFilterBucket::Exact(429);
        assert_eq!(exact.code_label(), "429");
        assert_eq!(StatusFilterBucket::Ok2xx.code_label(), "2xx");
        facets.toggle_status(exact);
        facets.toggle_status(StatusFilterBucket::Ok2xx);
        assert!(facets.matches(&ex));
        ex.status = Some(404);
        assert!(!facets.matches(&ex));
        ex.status = Some(204);
        assert!(facets.matches(&ex));
        ex.status = None;
        assert!(!facets.matches(&ex));
        facets.toggle_status(exact);
        assert!(!facets.has_status(exact));
    }

    #[test]
    fn long_body_search_handles_repeated_prefixes_and_ascii_case() {
        let mut ex = sample();
        let prefix = "a".repeat(4096);
        let query = FilterQuery::parse(&format!("body:{prefix}B"));
        ex.response_body = BodyData::from_bytes(vec![b'a'; 65536], None);
        assert!(!query.matches(&ex));
        ex.request_body = BodyData::from_bytes(format!("é{prefix}B").into_bytes(), None);
        assert!(query.matches(&ex));
    }

    #[test]
    fn status_classes_exclude_pending_and_out_of_range_codes() {
        let mut ex = sample();
        for code in 99..=600 {
            ex.status = Some(code);
            for (index, bucket) in StatusFilterBucket::ALL.into_iter().enumerate() {
                let expected = index < 5 && usize::from(code / 100) == index + 1;
                assert_eq!(bucket.matches(&ex), expected, "{bucket:?} {code}");
            }
        }
        ex.status = None;
        ex.completed = false;
        assert!(StatusFilterBucket::Pending.matches(&ex));
        assert!(!StatusFilterBucket::Failed.matches(&ex));
        assert!(FilterQuery::parse("status:PENDING").matches(&ex));
        assert!(!FilterQuery::parse("status:failed").matches(&ex));
        ex.completed = true;
        assert!(StatusFilterBucket::Failed.matches(&ex));
        assert!(!StatusFilterBucket::Pending.matches(&ex));
        assert!(FilterQuery::parse("s:failed").matches(&ex));
        ex.completed = false;
        ex.error = Some("connection reset".into());
        assert!(StatusFilterBucket::Failed.matches(&ex));
        assert!(!StatusFilterBucket::Pending.matches(&ex));
        ex.status = Some(200);
        assert!(StatusFilterBucket::Failed.matches(&ex));
        assert!(StatusFilterBucket::Ok2xx.matches(&ex));
    }

    #[test]
    fn host_selection_is_exact_and_methods_are_open_ended() {
        let mut ex = sample();
        let mut f = FacetFilter::default();
        f.toggle_host("openai.com");
        assert!(!f.matches(&ex));
        f.toggle_host("API.OPENAI.COM");
        assert!(f.matches(&ex));
        f.set_single_or_toggle_host("api.openai.com");
        assert_eq!(f.active_count(), 1);
        f.set_single_or_toggle_host("API.OPENAI.COM");
        assert!(f.is_empty());
        f.toggle_host("Example.org");
        f.toggle_host("example.ORG");
        for method in ["HEAD", "CONNECT", "TRACE", "PROPFIND", "X-CUSTOM"] {
            ex.method = method.into();
            f.toggle_method(&method.to_ascii_lowercase());
            assert!(f.matches(&ex));
            assert!(f.has_method(method));
            f.toggle_method(method);
            assert!(f.is_empty());
        }
    }

    #[test]
    fn protocol_chips_and_aliases_match_recorded_and_inferred_protocols() {
        use crate::HeaderEntry;
        let mut ex = sample();
        for (kind, name) in [
            (ProtocolKind::Http1, "h1"),
            (ProtocolKind::Http2, "http2"),
            (ProtocolKind::HttpsTunnel, "tunnel"),
            (ProtocolKind::WebSocket, "websocket"),
            (ProtocolKind::Sse, "sse"),
            (ProtocolKind::Mcp, "mcp"),
            (ProtocolKind::GraphQl, "graphql"),
            (ProtocolKind::Grpc, "protobuf"),
        ] {
            assert!(FacetFilter::ALL_PROTOCOLS.contains(&kind));
            ex.protocol = kind;
            let mut f = FacetFilter::default();
            f.toggle_protocol(kind);
            let q = FilterQuery::parse(&format!("proto:{name} protocol:{}", kind.label()));
            assert!(q.matches_with_facets(&ex, Some(&f), &ProtocolCache::default()));
            ex.protocol = ProtocolKind::Http1;
            if kind != ProtocolKind::Http1 {
                assert!(!f.matches(&ex));
                assert!(!q.matches(&ex));
            }
        }
        for (kind, query, header, body) in [
            (
                ProtocolKind::WebSocket,
                "proto:ws",
                ("Upgrade", "WebSocket"),
                "",
            ),
            (
                ProtocolKind::Sse,
                "proto:sse",
                ("Content-Type", "text/event-stream"),
                "",
            ),
            (
                ProtocolKind::Grpc,
                "proto:proto",
                ("Content-Type", "application/grpc"),
                "",
            ),
            (
                ProtocolKind::GraphQl,
                "proto:gql body:User",
                ("Content-Type", "application/json"),
                r#"{"query":"{user}"}"#,
            ),
            (
                ProtocolKind::Mcp,
                "proto:mcp body:JSONRPC",
                ("Content-Type", "application/json"),
                r#"{"jsonrpc":"2.0"}"#,
            ),
        ] {
            ex.response_headers = vec![HeaderEntry::new(header.0, header.1)];
            ex.request_body = BodyData::from_bytes(body.as_bytes().to_vec(), None);
            let mut f = FacetFilter::default();
            f.toggle_protocol(kind);
            assert!(
                FilterQuery::parse(query).matches_with_facets(
                    &ex,
                    Some(&f),
                    &ProtocolCache::default()
                ),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn matches_multi_facet_protocol_status_method_and_host_filters() {
        let ex = sample(); // POST 429 SSE api.openai.com
        let mut f = FacetFilter::default();
        assert!(f.is_empty());
        assert!(f.matches(&ex));

        // OR within same facet: HTTP/2 or SSE -> matches
        f.toggle_protocol(ProtocolKind::Http2);
        assert!(!f.matches(&ex));
        f.toggle_protocol(ProtocolKind::Sse);
        assert!(f.matches(&ex));

        // AND across facets: Status 4xx or 5xx
        f.toggle_status(StatusFilterBucket::ServerErr5xx);
        assert!(!f.matches(&ex));
        f.toggle_status(StatusFilterBucket::ClientErr4xx);
        assert!(f.matches(&ex));

        // Method + Host combined
        f.toggle_method("GET");
        assert!(!f.matches(&ex));
        f.toggle_method("POST");
        assert!(f.matches(&ex));

        f.toggle_host("api.github.com");
        assert!(!f.matches(&ex));
        f.toggle_host("api.openai.com");
        assert!(f.matches(&ex));
        assert_eq!(f.active_count(), 8);

        // Toggle off & clear
        f.toggle_host("api.openai.com");
        assert!(!f.matches(&ex));
        f.clear();
        assert!(f.is_empty());
        assert!(f.matches(&ex));
    }
}
