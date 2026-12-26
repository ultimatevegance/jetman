use crate::model::HttpExchange;
use anyhow::{Context, Result, anyhow};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub const SESSION_FORMAT: &str = "jetman-session";
pub const SESSION_VERSION: u32 = 1;

/// Full native JetMan session archive (`.jman`), preserving exchanges, pinned bookmarks,
/// rule mutation traces, WebSocket frames, timing waterfalls, and baseline snapshots.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionArchive {
    pub format: String,
    pub version: u32,
    pub saved_at: Timestamp,
    #[serde(default)]
    pub pinned_hosts: Vec<String>,
    #[serde(default)]
    pub pinned_apps: Vec<String>,
    #[serde(default)]
    pub exchanges: Vec<HttpExchange>,
    #[serde(default)]
    pub baseline: Vec<HttpExchange>,
}

impl SessionArchive {
    pub fn new(
        exchanges: Vec<HttpExchange>,
        pinned_hosts: Vec<String>,
        pinned_apps: Vec<String>,
        baseline: Vec<HttpExchange>,
    ) -> Self {
        Self {
            format: SESSION_FORMAT.into(),
            version: SESSION_VERSION,
            saved_at: Timestamp::now(),
            pinned_hosts,
            pinned_apps,
            exchanges,
            baseline,
        }
    }

    pub fn to_json_pretty(&self) -> Result<String> {
        serde_json::to_string_pretty(self).context("serialize .jman session archive")
    }

    pub fn from_json(raw: &str) -> Result<Self> {
        let archive: Self =
            serde_json::from_str(raw).context("parse .jman session archive JSON")?;
        if archive.format != SESSION_FORMAT {
            return Err(anyhow!(
                "unsupported session format `{}` (expected `{SESSION_FORMAT}`)",
                archive.format
            ));
        }
        Ok(archive)
    }

    /// Returns true if a JSON string looks like a native `.jman` session archive.
    pub fn looks_like_jman(raw: &str) -> bool {
        raw.contains("\"jetman-session\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BodyData, ProtocolKind, TimingMetrics};
    use uuid::Uuid;

    #[test]
    fn round_trips_jman_session_archive() {
        let ex = HttpExchange {
            id: 7,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::now(),
            client_app: Some("curl".into()),
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.jetman.dev".into(),
            port: 443,
            path: "/v1/health".into(),
            query: None,
            protocol: ProtocolKind::Http2,
            decrypted: true,
            status: Some(200),
            reason: Some("OK".into()),
            request_headers: vec![],
            response_headers: vec![],
            request_body: BodyData::default(),
            response_body: BodyData::from_bytes(br#"{"status":"ok"}"#.to_vec(), None),
            ws_frames: vec![],
            timing: TimingMetrics::default(),
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        };
        let archive = SessionArchive::new(
            vec![ex],
            vec!["api.jetman.dev".into()],
            vec!["curl".into()],
            vec![],
        );
        let json = archive.to_json_pretty().unwrap();
        assert!(SessionArchive::looks_like_jman(&json));
        let restored = SessionArchive::from_json(&json).unwrap();
        assert_eq!(restored.exchanges.len(), 1);
        assert_eq!(restored.exchanges[0].host, "api.jetman.dev");
        assert_eq!(restored.pinned_hosts, vec!["api.jetman.dev"]);
        assert_eq!(restored.pinned_apps, vec!["curl"]);
    }
}
