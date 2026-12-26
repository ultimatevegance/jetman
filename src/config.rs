use anyhow::Result;
use jetman_proxy::NetworkProfile;
use jetman_rules::RuleSet;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesignTheme {
    #[default]
    Default,
    Sky,
    Lavender,
    Mint,
    Netflix,
    Uber,
    Brutalism,
    Glass,
    Mouve,
}

impl DesignTheme {
    pub const ALL: [Self; 9] = [
        Self::Default,
        Self::Sky,
        Self::Lavender,
        Self::Mint,
        Self::Netflix,
        Self::Uber,
        Self::Brutalism,
        Self::Glass,
        Self::Mouve,
    ];

    pub fn accent(self, dark: bool) -> &'static str {
        match (self, dark) {
            (Self::Default, _) => "006FEE",
            (Self::Sky, false) => "0EA5E9",
            (Self::Sky, true) => "38BDF8",
            (Self::Lavender, false) => "7C3AED",
            (Self::Lavender, true) => "A78BFA",
            (Self::Mint, false) => "059669",
            (Self::Mint, true) => "34D399",
            (Self::Netflix, _) => "E50914",
            (Self::Uber, false) => "18181B",
            (Self::Uber, true) => "FAFAFA",
            (Self::Brutalism, false) => "18181B",
            (Self::Brutalism, true) => "FACC15",
            (Self::Glass, false) => "2563EB",
            (Self::Glass, true) => "60A5FA",
            (Self::Mouve, false) => "7E22CE",
            (Self::Mouve, true) => "C084FC",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub design_theme: DesignTheme,
    #[serde(default = "default_glass")]
    pub glass: u8,
    #[serde(default = "default_true")]
    pub window_blur: bool,
    #[serde(default)]
    pub vibrant_palette: bool,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default = "default_proxy_port")]
    pub proxy_port: u16,
    #[serde(default)]
    pub allow_lan: bool,
    #[serde(default = "default_true")]
    pub ssl_decrypt_all: bool,
    #[serde(default = "default_ssl_bypass")]
    pub ssl_bypass_hosts: Vec<String>,
    #[serde(default)]
    pub upstream_proxy: String,
    #[serde(default = "default_true")]
    pub redact_exports: bool,
    #[serde(default = "default_true")]
    pub restore_session: bool,
    #[serde(default)]
    pub network_profile: NetworkProfile,
    #[serde(default)]
    pub mcp_enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub mcp_port: u16,
    #[serde(default)]
    pub split_right: bool,
    #[serde(default = "default_tree_width")]
    pub tree_width: f32,
    #[serde(default = "default_inspector_height")]
    pub inspector_height: f32,
    #[serde(default = "default_inspector_width")]
    pub inspector_width: f32,
}

fn default_glass() -> u8 {
    18
}
fn default_true() -> bool {
    true
}
fn default_ssl_bypass() -> Vec<String> {
    vec![
        "*.apple.com".into(),
        "*.icloud.com".into(),
        "*.mzstatic.com".into(),
    ]
}
fn default_proxy_port() -> u16 {
    8888
}
fn default_mcp_port() -> u16 {
    8889
}
fn default_tree_width() -> f32 {
    220.
}
fn default_inspector_height() -> f32 {
    320.
}
fn default_inspector_width() -> f32 {
    480.
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            design_theme: DesignTheme::Default,
            glass: default_glass(),
            window_blur: true,
            vibrant_palette: false,
            collapsed: false,
            proxy_port: default_proxy_port(),
            allow_lan: false,
            ssl_decrypt_all: true,
            ssl_bypass_hosts: default_ssl_bypass(),
            upstream_proxy: String::new(),
            redact_exports: true,
            restore_session: true,
            network_profile: NetworkProfile::Off,
            mcp_enabled: false,
            mcp_port: default_mcp_port(),
            split_right: false,
            tree_width: default_tree_width(),
            inspector_height: default_inspector_height(),
            inspector_width: default_inspector_width(),
        }
    }
}

impl Preferences {
    pub fn accent_hex(&self, dark: bool) -> &str {
        self.design_theme.accent(dark)
    }

    pub fn load(root: &Path) -> Self {
        let path = root.join("preferences.json");
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        std::fs::create_dir_all(root)?;
        let path = root.join("preferences.json");
        let data = serde_json::to_vec_pretty(self)?;
        std::fs::write(path, data)?;
        Ok(())
    }
}

pub fn rules_file_path(root: &Path) -> PathBuf {
    root.join("rules.jetman.toml")
}

pub fn session_file_path(root: &Path) -> PathBuf {
    root.join("session.jman.json")
}

pub fn load_or_init_rules(root: &Path) -> RuleSet {
    let path = rules_file_path(root);
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(set) = RuleSet::from_toml(&text)
    {
        return set;
    }
    let starter = RuleSet::starter_examples();
    if let Ok(toml_text) = starter.to_toml_pretty() {
        let _ = std::fs::create_dir_all(root);
        let _ = std::fs::write(path, toml_text);
    }
    starter
}

pub fn save_rules(root: &Path, rules: &RuleSet) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let text = rules.to_toml_pretty()?;
    std::fs::write(rules_file_path(root), text)?;
    Ok(())
}
