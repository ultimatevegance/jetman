use crate::model::{HeaderEntry, HttpExchange};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaChangeKind {
    Added,
    Removed,
    TypeChanged,
    ValueChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonDrift {
    pub path: String,
    pub kind: SchemaChangeKind,
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderDiff {
    pub name: String,
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExchangeDiff {
    pub left_id: u64,
    pub right_id: u64,
    pub endpoint: String,
    pub status_left: Option<u16>,
    pub status_right: Option<u16>,
    pub duration_delta_ms: Option<f64>,
    pub size_delta_bytes: isize,
    pub response_header_diffs: Vec<HeaderDiff>,
    pub json_drifts: Vec<JsonDrift>,
}

impl ExchangeDiff {
    pub fn has_breaking_drift(&self) -> bool {
        self.status_left != self.status_right
            || self.json_drifts.iter().any(|d| {
                matches!(
                    d.kind,
                    SchemaChangeKind::Removed | SchemaChangeKind::TypeChanged
                )
            })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRegressionReport {
    pub matched: Vec<ExchangeDiff>,
    pub missing_in_candidate: Vec<String>,
    pub new_in_candidate: Vec<String>,
}

pub fn compare_exchanges(left: &HttpExchange, right: &HttpExchange) -> ExchangeDiff {
    let duration_delta_ms = match (left.timing.total_ms, right.timing.total_ms) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };
    let size_delta_bytes =
        right.response_body.total_len as isize - left.response_body.total_len as isize;
    let response_header_diffs = diff_headers(&left.response_headers, &right.response_headers);

    let mut json_drifts = Vec::new();
    if let (Some(lt), Some(rt)) = (
        left.response_body.decoded_text(),
        right.response_body.decoded_text(),
    ) && let (Ok(lv), Ok(rv)) = (
        serde_json::from_str::<Value>(&lt),
        serde_json::from_str::<Value>(&rt),
    ) {
        diff_json_values("$", &lv, &rv, &mut json_drifts);
    }

    ExchangeDiff {
        left_id: left.id,
        right_id: right.id,
        endpoint: format!("{} {}{}", right.method, right.host, right.normalized_path()),
        status_left: left.status,
        status_right: right.status,
        duration_delta_ms,
        size_delta_bytes,
        response_header_diffs,
        json_drifts,
    }
}

pub fn compare_sessions(
    baseline: &[HttpExchange],
    candidate: &[HttpExchange],
) -> SessionRegressionReport {
    let key = |ex: &HttpExchange| format!("{} {}{}", ex.method, ex.host, ex.normalized_path());
    let mut base_map: BTreeMap<String, &HttpExchange> = BTreeMap::new();
    for ex in baseline {
        base_map.insert(key(ex), ex);
    }
    let mut cand_map: BTreeMap<String, &HttpExchange> = BTreeMap::new();
    for ex in candidate {
        cand_map.insert(key(ex), ex);
    }

    let mut report = SessionRegressionReport::default();
    for (k, base_ex) in &base_map {
        if let Some(cand_ex) = cand_map.get(k) {
            report.matched.push(compare_exchanges(base_ex, cand_ex));
        } else {
            report.missing_in_candidate.push(k.clone());
        }
    }
    for k in cand_map.keys() {
        if !base_map.contains_key(k) {
            report.new_in_candidate.push(k.clone());
        }
    }
    report
}

fn diff_headers(left: &[HeaderEntry], right: &[HeaderEntry]) -> Vec<HeaderDiff> {
    let mut lmap: BTreeMap<String, String> = BTreeMap::new();
    let mut rmap: BTreeMap<String, String> = BTreeMap::new();
    for h in left {
        lmap.insert(h.name.to_ascii_lowercase(), h.value.clone());
    }
    for h in right {
        rmap.insert(h.name.to_ascii_lowercase(), h.value.clone());
    }
    let keys: BTreeSet<String> = lmap.keys().chain(rmap.keys()).cloned().collect();
    keys.into_iter()
        .filter_map(|name| {
            let l = lmap.get(&name).cloned();
            let r = rmap.get(&name).cloned();
            (l != r).then_some(HeaderDiff {
                name,
                left: l,
                right: r,
            })
        })
        .collect()
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn diff_json_values(path: &str, left: &Value, right: &Value, out: &mut Vec<JsonDrift>) {
    if out.len() >= 200 {
        return;
    }
    match (left, right) {
        (Value::Object(lo), Value::Object(ro)) => {
            let keys: BTreeSet<&String> = lo.keys().chain(ro.keys()).collect();
            for k in keys {
                let child_path = format!("{path}.{k}");
                match (lo.get(k), ro.get(k)) {
                    (Some(lv), None) => out.push(JsonDrift {
                        path: child_path,
                        kind: SchemaChangeKind::Removed,
                        left: Some(compact(lv)),
                        right: None,
                    }),
                    (None, Some(rv)) => out.push(JsonDrift {
                        path: child_path,
                        kind: SchemaChangeKind::Added,
                        left: None,
                        right: Some(compact(rv)),
                    }),
                    (Some(lv), Some(rv)) => diff_json_values(&child_path, lv, rv, out),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(la), Value::Array(ra)) => {
            let shared = la.len().min(ra.len()).min(20);
            for i in 0..shared {
                diff_json_values(&format!("{path}[{i}]"), &la[i], &ra[i], out);
            }
            if la.len() != ra.len() {
                out.push(JsonDrift {
                    path: format!("{path}.length"),
                    kind: SchemaChangeKind::ValueChanged,
                    left: Some(la.len().to_string()),
                    right: Some(ra.len().to_string()),
                });
            }
        }
        (l, r) if json_type_name(l) != json_type_name(r) => {
            out.push(JsonDrift {
                path: path.to_string(),
                kind: SchemaChangeKind::TypeChanged,
                left: Some(format!("{} ({})", json_type_name(l), compact(l))),
                right: Some(format!("{} ({})", json_type_name(r), compact(r))),
            });
        }
        (l, r) if l != r => {
            out.push(JsonDrift {
                path: path.to_string(),
                kind: SchemaChangeKind::ValueChanged,
                left: Some(compact(l)),
                right: Some(compact(r)),
            });
        }
        _ => {}
    }
}

fn compact(v: &Value) -> String {
    let raw = v.to_string();
    if raw.len() > 64 {
        format!("{}…", &raw[..63])
    } else {
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BodyData, ProtocolKind, TimingMetrics};
    use jiff::Timestamp;
    use uuid::Uuid;

    fn make_ex(id: u64, status: u16, json: &str, ms: f64) -> HttpExchange {
        HttpExchange {
            id,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: None,
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.jetman.dev".into(),
            port: 443,
            path: "/v1/users/42".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(status),
            reason: None,
            request_headers: vec![],
            response_headers: vec![HeaderEntry::new("content-type", "application/json")],
            request_body: BodyData::default(),
            response_body: BodyData::from_bytes(json.as_bytes().to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics {
                total_ms: Some(ms),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        }
    }

    #[test]
    fn detects_schema_type_drift_and_removed_fields() {
        let a = make_ex(1, 200, r#"{"id":42,"plan":"pro","legacy":true}"#, 80.0);
        let b = make_ex(2, 200, r#"{"id":"42","plan":"team","beta":1}"#, 210.0);
        let diff = compare_exchanges(&a, &b);
        assert!(diff.has_breaking_drift());
        assert_eq!(diff.duration_delta_ms, Some(130.0));
        assert!(
            diff.json_drifts
                .iter()
                .any(|d| d.path == "$.id" && d.kind == SchemaChangeKind::TypeChanged)
        );
        assert!(
            diff.json_drifts
                .iter()
                .any(|d| d.path == "$.legacy" && d.kind == SchemaChangeKind::Removed)
        );
        assert!(
            diff.json_drifts
                .iter()
                .any(|d| d.path == "$.beta" && d.kind == SchemaChangeKind::Added)
        );
    }
}
