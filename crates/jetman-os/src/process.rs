use std::net::SocketAddr;

/// Resolves the local process name owning `peer.port()` when connecting from loopback,
/// or produces a clean device label for LAN mobile/remote peers.
pub fn resolve_peer_app(peer: SocketAddr) -> Option<String> {
    if !peer.ip().is_loopback() {
        return Some(format!("LAN ({})", peer.ip()));
    }
    resolve_loopback_process(peer.port())
}

#[cfg(target_os = "macos")]
fn resolve_loopback_process(local_port: u16) -> Option<String> {
    use std::process::Command;
    let output = Command::new("/usr/sbin/lsof")
        .args([
            "-nP",
            &format!("-iTCP:{local_port}"),
            "-sTCP:ESTABLISHED",
            "-F",
            "pc",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let my_pid = std::process::id().to_string();
    let mut cur_pid = String::new();
    for line in text.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            cur_pid = pid.to_string();
        } else if let Some(cmd) = line.strip_prefix('c')
            && cur_pid != my_pid
            && !cmd.eq_ignore_ascii_case("jetman")
        {
            return Some(prettify_process_name(cmd));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn resolve_loopback_process(local_port: u16) -> Option<String> {
    use std::process::Command;
    let output = Command::new("ss")
        .args(["-tnp", "sport", "=", &format!(":{local_port}")])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let my_pid_token = format!("pid={},", std::process::id());
    for line in text.lines() {
        if let Some(idx) = line.find("users:((\"") {
            let rest = &line[idx + 9..];
            if rest.contains(&my_pid_token) {
                continue;
            }
            if let Some(end) = rest.find('"') {
                let name = &rest[..end];
                if !name.eq_ignore_ascii_case("jetman") {
                    return Some(prettify_process_name(name));
                }
            }
        }
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn resolve_loopback_process(_local_port: u16) -> Option<String> {
    None
}

fn prettify_process_name(raw: &str) -> String {
    let cleaned = raw.replace("\\x20", " ");
    match cleaned.as_str() {
        "Google\\x20" | "Google Chrome" | "Google Chrome Helper" => "Chrome".into(),
        "node" => "Node.js".into(),
        "python" | "python3" => "Python".into(),
        "ruby" => "Ruby".into(),
        "curl" => "curl".into(),
        other => other.trim().to_string(),
    }
}

/// Refines a peer label with User-Agent hints (especially useful for LAN mobile devices
/// where loopback PID lookup does not apply).
pub fn combine_peer_and_ua(peer_app: Option<&str>, user_agent: Option<&str>) -> Option<String> {
    let ua_hint = user_agent.and_then(guess_ua_app);
    match (peer_app, ua_hint) {
        (Some(peer), Some(ua)) if peer.starts_with("LAN (") => {
            let ip = peer.trim_start_matches("LAN (").trim_end_matches(')');
            Some(format!("{ua} ({ip})"))
        }
        (Some(peer), _) => Some(peer.to_string()),
        (None, Some(ua)) => Some(ua),
        (None, None) => None,
    }
}

fn guess_ua_app(ua: &str) -> Option<String> {
    let lower = ua.to_ascii_lowercase();
    if lower.contains("iphone") || lower.contains("cfnetwork") || lower.contains("darwin") {
        return Some("iOS App".into());
    }
    if lower.contains("ipad") {
        return Some("iPadOS App".into());
    }
    if lower.contains("android") || lower.contains("okhttp") || lower.contains("dalvik") {
        return Some("Android App".into());
    }
    let token = ua.split_whitespace().next()?;
    let app = token.split('/').next().unwrap_or(token);
    if app.eq_ignore_ascii_case("mozilla") {
        if ua.contains("Edg/") {
            Some("Edge".into())
        } else if ua.contains("Chrome/") {
            Some("Chrome".into())
        } else if ua.contains("Safari/") {
            Some("Safari".into())
        } else if ua.contains("Firefox/") {
            Some("Firefox".into())
        } else {
            Some("Browser".into())
        }
    } else if !app.is_empty() {
        Some(prettify_process_name(app))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_lan_device_and_user_agent() {
        assert_eq!(
            combine_peer_and_ua(
                Some("LAN (192.168.1.42)"),
                Some("MyShop/2.1 CFNetwork/1496 Darwin/23.5")
            )
            .as_deref(),
            Some("iOS App (192.168.1.42)")
        );
        assert_eq!(
            combine_peer_and_ua(Some("LAN (192.168.1.88)"), Some("okhttp/4.12.0")).as_deref(),
            Some("Android App (192.168.1.88)")
        );
        assert_eq!(
            combine_peer_and_ua(Some("Node.js"), Some("undici")).as_deref(),
            Some("Node.js")
        );
    }
}
