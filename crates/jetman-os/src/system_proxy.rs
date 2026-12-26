#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyEndpoint {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemProxySnapshot {
    pub service: String,
    pub http: ProxyEndpoint,
    pub https: ProxyEndpoint,
}

#[derive(Debug, Clone, Default)]
pub struct SystemProxyStatus {
    pub active: bool,
    pub service: String,
    pub previous_upstream_hint: Option<String>,
}

/// Manages OS HTTP/HTTPS System Proxy configuration with snapshot-and-restore safety.
///
/// If another local proxy (such as JetClash) was already configured as the system proxy,
/// JetMan snapshots it so:
/// 1. You can auto-chain JetMan's upstream to it (zero conflict), and
/// 2. Disabling System Proxy or quitting JetMan restores the exact prior configuration.
#[derive(Debug, Default)]
pub struct SystemProxyManager {
    backup: Option<SystemProxySnapshot>,
    active: bool,
}

impl SystemProxyManager {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn active_service(&self) -> Option<&str> {
        self.backup.as_ref().map(|b| b.service.as_str())
    }

    pub fn enable(&mut self, data_dir: &Path, port: u16) -> Result<SystemProxyStatus> {
        let snap = snapshot_current_proxy()?;
        let previous_upstream_hint = if snap.http.enabled
            && !snap.http.host.is_empty()
            && snap.http.port != 0
            && !(snap.http.host == "127.0.0.1" && snap.http.port == port)
        {
            Some(format!("http://{}:{}", snap.http.host, snap.http.port))
        } else {
            None
        };

        let backup_file = data_dir.join("system_proxy_backup.json");
        if let Ok(bytes) = serde_json::to_vec_pretty(&snap) {
            let _ = std::fs::write(backup_file, bytes);
        }

        apply_proxy(
            &snap.service,
            &ProxyEndpoint {
                enabled: true,
                host: "127.0.0.1".into(),
                port,
            },
            &ProxyEndpoint {
                enabled: true,
                host: "127.0.0.1".into(),
                port,
            },
        )?;

        let service = snap.service.clone();
        self.backup = Some(snap);
        self.active = true;

        Ok(SystemProxyStatus {
            active: true,
            service,
            previous_upstream_hint,
        })
    }

    pub fn disable_and_restore(&mut self, data_dir: &Path) -> Result<()> {
        let backup_file = data_dir.join("system_proxy_backup.json");
        let snap = self.backup.take().or_else(|| {
            std::fs::read(&backup_file)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
        });
        if let Some(orig) = snap {
            apply_proxy(&orig.service, &orig.http, &orig.https)?;
        }
        let _ = std::fs::remove_file(backup_file);
        self.active = false;
        Ok(())
    }

    /// Restores any stale `system_proxy_backup.json` left behind by an unclean exit (e.g. SIGKILL),
    /// ensuring the host OS network configuration is never stranded pointing to a dead proxy port.
    pub fn recover_stale_backup(data_dir: &Path) -> Result<bool> {
        let backup_file = data_dir.join("system_proxy_backup.json");
        if !backup_file.is_file() {
            return Ok(false);
        }
        let mut restored = false;
        if let Ok(bytes) = std::fs::read(&backup_file)
            && let Ok(orig) = serde_json::from_slice::<SystemProxySnapshot>(&bytes)
        {
            apply_proxy(&orig.service, &orig.http, &orig.https)?;
            restored = true;
        }
        let _ = std::fs::remove_file(backup_file);
        Ok(restored)
    }
}

#[cfg(target_os = "macos")]
fn snapshot_current_proxy() -> Result<SystemProxySnapshot> {
    let service = detect_macos_primary_service()?;
    let http = read_macos_proxy(&service, "-getwebproxy")?;
    let https = read_macos_proxy(&service, "-getsecurewebproxy")?;
    Ok(SystemProxySnapshot {
        service,
        http,
        https,
    })
}

#[cfg(target_os = "macos")]
fn detect_macos_primary_service() -> Result<String> {
    use std::process::Command;
    // Try finding the default route interface first (e.g. en0)
    let default_iface = Command::new("/sbin/route")
        .args(["-n", "get", "default"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout).lines().find_map(|l| {
                l.trim()
                    .strip_prefix("interface:")
                    .map(|v| v.trim().to_string())
            })
        });

    let order = Command::new("/usr/sbin/networksetup")
        .arg("-listnetworkserviceorder")
        .output()
        .context("run networksetup -listnetworkserviceorder")?;
    let text = String::from_utf8_lossy(&order.stdout);
    let mut last_service: Option<String> = None;
    let mut first_active: Option<String> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('(')
            && let Some((_, name)) = rest.split_once(") ")
            && !name.starts_with('*')
        {
            let svc = name.trim().to_string();
            if first_active.is_none() {
                first_active = Some(svc.clone());
            }
            last_service = Some(svc);
        } else if let (Some(iface), Some(svc)) = (&default_iface, &last_service)
            && trimmed.contains(&format!("Device: {iface})"))
        {
            return Ok(svc.clone());
        }
    }

    first_active.ok_or_else(|| anyhow!("No active macOS network service found"))
}

#[cfg(target_os = "macos")]
fn read_macos_proxy(service: &str, flag: &str) -> Result<ProxyEndpoint> {
    use std::process::Command;
    let out = Command::new("/usr/sbin/networksetup")
        .args([flag, service])
        .output()
        .with_context(|| format!("networksetup {flag} {service}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut ep = ProxyEndpoint::default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Enabled:") {
            ep.enabled = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = line.strip_prefix("Server:") {
            ep.host = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Port:") {
            ep.port = v.trim().parse::<u16>().unwrap_or(0);
        }
    }
    Ok(ep)
}

#[cfg(target_os = "macos")]
fn apply_proxy(service: &str, http: &ProxyEndpoint, https: &ProxyEndpoint) -> Result<()> {
    use std::process::Command;
    let run = |args: &[&str]| -> Result<()> {
        let st = Command::new("/usr/sbin/networksetup")
            .args(args)
            .status()
            .with_context(|| format!("networksetup {args:?}"))?;
        if !st.success() {
            return Err(anyhow!("networksetup exited with {st}"));
        }
        Ok(())
    };

    if http.enabled && !http.host.is_empty() && http.port > 0 {
        let port_s = http.port.to_string();
        run(&["-setwebproxy", service, &http.host, &port_s])?;
        run(&["-setwebproxystate", service, "on"])?;
    } else {
        run(&["-setwebproxystate", service, "off"])?;
    }

    if https.enabled && !https.host.is_empty() && https.port > 0 {
        let port_s = https.port.to_string();
        run(&["-setsecurewebproxy", service, &https.host, &port_s])?;
        run(&["-setsecurewebproxystate", service, "on"])?;
    } else {
        run(&["-setsecurewebproxystate", service, "off"])?;
    }

    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn snapshot_current_proxy() -> Result<SystemProxySnapshot> {
    Ok(SystemProxySnapshot {
        service: "Default".into(),
        http: ProxyEndpoint::default(),
        https: ProxyEndpoint::default(),
    })
}

#[cfg(not(target_os = "macos"))]
fn apply_proxy(_service: &str, _http: &ProxyEndpoint, _https: &ProxyEndpoint) -> Result<()> {
    Err(anyhow!(
        "Automatic system proxy toggle is currently implemented for macOS; use Targeted Capture shell env on this OS."
    ))
}
