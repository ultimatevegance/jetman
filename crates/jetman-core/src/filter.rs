use crate::model::HttpExchange;

#[derive(Debug, Clone, PartialEq)]
enum Clause {
    StatusExact(u16),
    StatusClass(u16), // 2 for 2xx, 4 for 4xx, etc.
    StatusGte(u16),
    StatusLte(u16),
    Method(String),
    Host(String),
    Path(String),
    Protocol(String),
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
                            clauses.push(Clause::StatusExact(code));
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
                        clauses.push(Clause::Protocol(val_trimmed.to_ascii_lowercase()))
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
        self.clauses.iter().all(|c| match c {
            Clause::StatusExact(code) => ex.status == Some(*code),
            Clause::StatusClass(cls) => ex.status.is_some_and(|s| s / 100 == *cls),
            Clause::StatusGte(code) => ex.status.is_some_and(|s| s >= *code),
            Clause::StatusLte(code) => ex.status.is_some_and(|s| s <= *code),
            Clause::Method(m) => ex.method.eq_ignore_ascii_case(m),
            Clause::Host(h) => ex.host.to_ascii_lowercase().contains(h),
            Clause::Path(p) => ex.path_and_query().to_ascii_lowercase().contains(p),
            Clause::Protocol(proto) => {
                ex.protocol.label().to_ascii_lowercase().contains(proto)
                    || (proto == "sse" && ex.is_sse())
                    || (proto == "mcp" && ex.is_mcp())
                    || ((proto == "graphql" || proto == "gql") && ex.is_graphql())
                    || ((proto == "grpc" || proto == "proto" || proto == "protobuf")
                        && ex.is_grpc())
            }
            Clause::DurationGtMs(ms) => ex.timing.total_ms.is_some_and(|d| d > *ms),
            Clause::DurationLtMs(ms) => ex.timing.total_ms.is_some_and(|d| d < *ms),
            Clause::Mutated(flag) => ex.is_mutated() == *flag,
            Clause::BodyContains(needle) => {
                ex.response_body
                    .decoded_text()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(needle))
                    || ex
                        .request_body
                        .decoded_text()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(needle))
            }
            Clause::Text(needle) => {
                ex.host.to_ascii_lowercase().contains(needle)
                    || ex.path_and_query().to_ascii_lowercase().contains(needle)
                    || ex.method.to_ascii_lowercase().contains(needle)
                    || ex
                        .client_app
                        .as_deref()
                        .is_some_and(|a| a.to_ascii_lowercase().contains(needle))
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
}
