#[cfg(any(target_os = "macos", all(test, unix)))]
mod bounded_command;
pub mod browser;
pub mod ca_trust;
pub mod network;
pub mod process;
pub mod system_proxy;
pub mod terminal;
pub mod upstream_detect;

pub use browser::{BrowserSession, CaptureBrowser};
pub use ca_trust::{
    CaTrustGuide, MobileGuide, app_data_dir, ca_is_trusted, mobile_guide, trust_guide,
};
pub use network::detect_lan_ipv4;
pub use process::{combine_peer_and_ua, resolve_peer_app};
pub use system_proxy::{SystemProxyManager, SystemProxyStatus};
pub use terminal::{ShellKind, targeted_capture_snippet};
pub use upstream_detect::{DetectedProxy, detect_local_proxies};
