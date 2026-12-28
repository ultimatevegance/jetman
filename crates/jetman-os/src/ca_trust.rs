use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::path::{Path, PathBuf};

/// Only consult the local trust store. Never import a certificate or fetch an issuer.
pub fn ca_is_trusted(cert: &Path) -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        let (status, _) = crate::bounded_command::run(
            std::process::Command::new("/usr/bin/security")
                .args(["verify-cert", "-L", "-p", "ssl", "-c"])
                .arg(cert),
        )
        .ok()?;
        status.code().map(|code| code == 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cert;
        None
    }
}

pub fn app_data_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("app", "justus", "JetMan")
        .context("Unable to determine JetMan application data directory")?;
    let path = dirs.data_local_dir().to_path_buf();
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[derive(Debug, Clone)]
pub struct CaTrustGuide {
    pub platform: &'static str,
    pub cert_path: PathBuf,
    pub install_command: String,
    pub notes: &'static str,
}

pub fn trust_guide(cert_path: &Path) -> CaTrustGuide {
    let quoted = cert_path.display();
    if cfg!(target_os = "macos") {
        CaTrustGuide {
            platform: "macOS",
            cert_path: cert_path.to_path_buf(),
            install_command: format!(
                "security add-trusted-cert -d -r trustRoot -k ~/Library/Keychains/login.keychain-db \"{quoted}\""
            ),
            notes: "Adds the JetMan Root CA to your login keychain only (reversible in Keychain Access). For zero-trust global impact, use Targeted Capture shell env instead.",
        }
    } else if cfg!(target_os = "windows") {
        CaTrustGuide {
            platform: "Windows",
            cert_path: cert_path.to_path_buf(),
            install_command: format!("certutil -user -addstore Root \"{quoted}\""),
            notes: "Installs the JetMan Root CA into Current User Trusted Root Certification Authorities.",
        }
    } else {
        CaTrustGuide {
            platform: "Linux",
            cert_path: cert_path.to_path_buf(),
            install_command: format!(
                "sudo cp \"{quoted}\" /usr/local/share/ca-certificates/jetman-ca.crt && sudo update-ca-certificates"
            ),
            notes: "Or use Targeted Capture env (`SSL_CERT_FILE`) to avoid modifying system CA stores.",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MobileGuide {
    pub portal_url: String,
    pub ios_profile_url: String,
    pub android_cert_url: String,
    pub ios_sim_cmd: String,
    pub android_adb_cmd: String,
    pub android_xml: &'static str,
}

pub fn mobile_guide(lan_host: &str, port: u16, cert_path: &Path) -> MobileGuide {
    let quoted = cert_path.display();
    MobileGuide {
        portal_url: format!("http://{lan_host}:{port}/"),
        ios_profile_url: format!("http://{lan_host}:{port}/ca.mobileconfig"),
        android_cert_url: format!("http://{lan_host}:{port}/ca.crt"),
        ios_sim_cmd: format!("xcrun simctl keychain booted add-root-cert \"{quoted}\""),
        android_adb_cmd: format!("adb reverse tcp:{port} tcp:{port}"),
        android_xml: r#"<!-- res/xml/network_security_config.xml (Android 7+ debug builds) -->
<network-security-config>
  <debug-overrides>
    <trust-anchors>
      <certificates src="system" />
      <certificates src="user" />
    </trust-anchors>
  </debug-overrides>
</network-security-config>"#,
    }
}
