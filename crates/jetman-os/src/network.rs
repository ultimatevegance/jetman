use std::net::{IpAddr, Ipv4Addr, UdpSocket};

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_link_local() || ip.is_multicast() {
        return false;
    }
    let o = ip.octets();
    // Skip RFC 2544 / Clash & Mihomo TUN fake-IP range (198.18.0.0/15)
    if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        return false;
    }
    // Skip CGNAT / Tailscale / WireGuard overlay range (100.64.0.0/10) unless nothing else exists
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    true
}

/// Detects the machine's real Wi-Fi / Ethernet LAN IPv4 address for mobile devices,
/// intentionally avoiding Clash/Mihomo TUN (`198.18.0.0/15`) and virtual interfaces.
pub fn detect_lan_ipv4() -> Option<String> {
    // 1. Platform-native physical interface lookup first (immune to TUN default routes!)
    if let Some(ip) = detect_physical_lan_ipv4() {
        return Some(ip.to_string());
    }
    // 2. Fallback to UDP route probe if it yields a real LAN IP
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if is_usable_lan_ipv4(v4) => Some(v4.to_string()),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn detect_physical_lan_ipv4() -> Option<Ipv4Addr> {
    use std::process::Command;
    // Prefer standard macOS Wi-Fi / Ethernet interfaces en0..en5
    for iface in ["en0", "en1", "en2", "en3", "en4", "en5"] {
        if let Ok(out) = Command::new("/usr/sbin/ipconfig")
            .args(["getifaddr", iface])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(ip) = text.trim().parse::<Ipv4Addr>()
                && is_usable_lan_ipv4(ip)
            {
                return Some(ip);
            }
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn detect_physical_lan_ipv4() -> Option<Ipv4Addr> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_clash_tun_fake_ip_and_accepts_private_lan() {
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(198, 19, 255, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(169, 254, 1, 10)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 1, 42)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(10, 0, 0, 12)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(172, 16, 5, 9)));
    }
}
