use serde::{Deserialize, Serialize};
use std::{
    net::{SocketAddr, TcpStream},
    time::Duration,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedProxy {
    pub name: String,
    pub address: String,
}

/// Probes common local HTTP proxy ports (including typical JetClash/Mihomo ports)
/// on loopback only with a short timeout so JetMan can offer 1-click upstream chaining.
pub fn detect_local_proxies(exclude_port: u16) -> Vec<DetectedProxy> {
    let candidates: &[(u16, &str)] = &[
        (7890, "Clash / Mihomo (7890)"),
        (7897, "Clash Verge / Mihomo (7897)"),
        (6152, "Surge (6152)"),
        (1087, "Local Proxy (1087)"),
        (10809, "V2Ray / Sing-box (10809)"),
    ];
    let mut found = Vec::new();
    for &(port, label) in candidates {
        if port == exclude_port {
            continue;
        }
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        if TcpStream::connect_timeout(&addr, Duration::from_millis(35)).is_ok() {
            found.push(DetectedProxy {
                name: label.into(),
                address: format!("http://127.0.0.1:{port}"),
            });
        }
    }
    found
}
