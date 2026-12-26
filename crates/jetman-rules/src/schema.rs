use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    MapLocal {
        #[serde(default = "default_ok_status")]
        status: u16,
        #[serde(default = "default_json_ct")]
        content_type: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        file_path: Option<String>,
    },
    MapRemote {
        target_base: String,
    },
    SetRequestHeader {
        header: String,
        value: String,
    },
    SetResponseHeader {
        header: String,
        value: String,
    },
    RewriteResponseBody {
        pattern: String,
        replacement: String,
    },
    Block {
        #[serde(default = "default_block_status")]
        status: u16,
        #[serde(default = "default_block_reason")]
        reason: String,
    },
    Throttle {
        delay_ms: u64,
    },
    Breakpoint {
        #[serde(default = "default_true_flag")]
        request: bool,
        #[serde(default = "default_true_flag")]
        response: bool,
    },
}

fn default_true_flag() -> bool {
    true
}

fn default_ok_status() -> u16 {
    200
}
fn default_json_ct() -> String {
    "application/json; charset=utf-8".into()
}
fn default_block_status() -> u16 {
    403
}
fn default_block_reason() -> String {
    "Blocked by JetMan rule".into()
}

impl RuleAction {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::MapLocal { .. } => "Map Local",
            Self::MapRemote { .. } => "Map Remote",
            Self::SetRequestHeader { .. } => "Req Header",
            Self::SetResponseHeader { .. } => "Res Header",
            Self::RewriteResponseBody { .. } => "Rewrite Body",
            Self::Block { .. } => "Block",
            Self::Throttle { .. } => "Throttle",
            Self::Breakpoint { .. } => "Breakpoint",
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::MapLocal {
                status,
                file_path: Some(path),
                ..
            } => format!("HTTP {status} ← {path}"),
            Self::MapLocal { status, .. } => format!("HTTP {status} inline mock"),
            Self::MapRemote { target_base } => format!("→ {target_base}"),
            Self::SetRequestHeader { header, value } => format!("{header}: {value}"),
            Self::SetResponseHeader { header, value } => format!("{header}: {value}"),
            Self::RewriteResponseBody {
                pattern,
                replacement,
            } => format!("s/{pattern}/{replacement}/g"),
            Self::Block { status, .. } => format!("Reject HTTP {status}"),
            Self::Throttle { delay_ms } => format!("+{delay_ms} ms latency"),
            Self::Breakpoint { request, response } => match (request, response) {
                (true, true) => "Pause Request & Response".into(),
                (true, false) => "Pause Request".into(),
                (false, true) => "Pause Response".into(),
                (false, false) => "Breakpoint (no phase)".into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
    pub action: RuleAction,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSet {
    #[serde(default)]
    pub rules: Vec<Rule>,
}

impl RuleSet {
    pub fn from_toml(src: &str) -> Result<Self> {
        Ok(toml::from_str(src)?)
    }

    pub fn to_toml_pretty(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Starter Rules-as-Code examples (disabled by default so live traffic is untouched).
    pub fn starter_examples() -> Self {
        Self {
            rules: vec![
                Rule {
                    name: "Inject Debug Header".into(),
                    enabled: false,
                    host: Some("httpbin.org".into()),
                    path: Some("/".into()),
                    method: None,
                    action: RuleAction::SetRequestHeader {
                        header: "X-JetMan-Debug".into(),
                        value: "1".into(),
                    },
                },
                Rule {
                    name: "Mock Feature Flags".into(),
                    enabled: false,
                    host: Some("api.example.com".into()),
                    path: Some("/v1/flags".into()),
                    method: Some("GET".into()),
                    action: RuleAction::MapLocal {
                        status: 200,
                        content_type: "application/json; charset=utf-8".into(),
                        body: r#"{"new_checkout":true,"source":"jetman-mock"}"#.into(),
                        file_path: None,
                    },
                },
                Rule {
                    name: "Simulate 3G Latency".into(),
                    enabled: false,
                    host: Some("api.example.com".into()),
                    path: None,
                    method: None,
                    action: RuleAction::Throttle { delay_ms: 450 },
                },
                Rule {
                    name: "CORS Allow Dev Origin".into(),
                    enabled: false,
                    host: Some("api.staging.local".into()),
                    path: None,
                    method: None,
                    action: RuleAction::SetResponseHeader {
                        header: "Access-Control-Allow-Origin".into(),
                        value: "*".into(),
                    },
                },
                Rule {
                    name: "Breakpoint Checkout API".into(),
                    enabled: false,
                    host: Some("httpbin.org".into()),
                    path: Some("/anything".into()),
                    method: None,
                    action: RuleAction::Breakpoint {
                        request: true,
                        response: true,
                    },
                },
            ],
        }
    }
}
