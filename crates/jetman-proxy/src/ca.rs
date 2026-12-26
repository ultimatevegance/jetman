use anyhow::{Context, Result};
use base64::Engine;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use rustls::ServerConfig;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use time::{Duration as TimeDuration, OffsetDateTime};

const MAX_CERT_CACHE: usize = 512;

/// Persistent local Root CA + dynamic on-the-fly SNI leaf certificate generator.
///
/// Enforces Apple/iOS 13+ and Android TLS constraints:
/// - Root CA validity: 10 years
/// - Leaf certificate validity: 365 days (strictly <= 398 days required by iOS/macOS/Chrome)
/// - Leaf SAN matches DNS or IP target + ServerAuth EKU
pub struct CertificateAuthority {
    cert_path: PathBuf,
    ca_cert_pem: String,
    ca_cert_der: CertificateDer<'static>,
    fingerprint: String,
    issuer: Issuer<'static, KeyPair>,
    cache: RwLock<HashMap<String, Arc<ServerConfig>>>,
}

impl CertificateAuthority {
    pub fn load_or_create(dir: &Path) -> Result<Arc<Self>> {
        std::fs::create_dir_all(dir)?;
        let cert_path = dir.join("jetman-root-ca.pem");
        let key_path = dir.join("jetman-root-ca-key.pem");

        if cert_path.is_file() && key_path.is_file() {
            let cert_pem = std::fs::read_to_string(&cert_path)
                .with_context(|| format!("read {}", cert_path.display()))?;
            let key_pem = std::fs::read_to_string(&key_path)
                .with_context(|| format!("read {}", key_path.display()))?;
            if let Ok(ca) = Self::from_pem(&cert_pem, &key_pem, cert_path.clone()) {
                return Ok(Arc::new(ca));
            }
        }

        let now = OffsetDateTime::now_utc();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.not_before = now - TimeDuration::days(1);
        params.not_after = now + TimeDuration::days(3650);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "JetMan Local Root CA");
        dn.push(DnType::OrganizationName, "JetMan HTTP Debugger");
        params.distinguished_name = dn;

        let key_pair = KeyPair::generate().context("generate CA key pair")?;
        let cert = params
            .self_signed(&key_pair)
            .context("self-sign JetMan Root CA")?;
        let cert_pem = cert.pem();
        let key_pem = key_pair.serialize_pem();

        std::fs::write(&cert_path, &cert_pem)?;
        std::fs::write(&key_path, &key_pem)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
        }

        let ca_cert_der = cert.der().clone().into_owned();
        let fingerprint = sha256_colon_hex(ca_cert_der.as_ref());
        let issuer = Issuer::new(params, key_pair);
        Ok(Arc::new(Self {
            cert_path,
            ca_cert_pem: cert_pem,
            ca_cert_der,
            fingerprint,
            issuer,
            cache: RwLock::new(HashMap::new()),
        }))
    }

    fn from_pem(cert_pem: &str, key_pem: &str, cert_path: PathBuf) -> Result<Self> {
        let key_pair = KeyPair::from_pem(key_pem)?;
        let issuer = Issuer::from_ca_cert_pem(cert_pem, key_pair)?;
        let der = decode_pem_block(cert_pem)?;
        let fingerprint = sha256_colon_hex(&der);
        Ok(Self {
            cert_path,
            ca_cert_pem: cert_pem.to_string(),
            ca_cert_der: CertificateDer::from(der),
            fingerprint,
            issuer,
            cache: RwLock::new(HashMap::new()),
        })
    }

    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    pub fn cert_pem(&self) -> &str {
        &self.ca_cert_pem
    }

    pub fn cert_der(&self) -> &[u8] {
        self.ca_cert_der.as_ref()
    }

    pub fn fingerprint_sha256(&self) -> &str {
        &self.fingerprint
    }

    /// Builds an Apple `.mobileconfig` configuration profile so iOS/iPadOS Safari
    /// can install the JetMan Root CA in one tap.
    pub fn apple_mobileconfig(&self) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(self.ca_cert_der.as_ref());
        let cert_uuid = deterministic_uuid(self.ca_cert_der.as_ref(), b"rootca");
        let profile_uuid = deterministic_uuid(self.ca_cert_der.as_ref(), b"profile");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key>
      <string>JetMan-Root-CA.cer</string>
      <key>PayloadContent</key>
      <data>{b64}</data>
      <key>PayloadDescription</key>
      <string>Installs the local JetMan Root CA for HTTPS, WSS, and SSE debugging.</string>
      <key>PayloadDisplayName</key>
      <string>JetMan Local Root CA</string>
      <key>PayloadIdentifier</key>
      <string>app.justus.jetman.rootca</string>
      <key>PayloadType</key>
      <string>com.apple.security.root</string>
      <key>PayloadUUID</key>
      <string>{cert_uuid}</string>
      <key>PayloadVersion</key>
      <integer>1</integer>
    </dict>
  </array>
  <key>PayloadDescription</key>
  <string>JetMan HTTP Debugger Root Certificate. After installation, enable full trust under Settings &gt; General &gt; About &gt; Certificate Trust Settings.</string>
  <key>PayloadDisplayName</key>
  <string>JetMan Root CA</string>
  <key>PayloadIdentifier</key>
  <string>app.justus.jetman.profile</string>
  <key>PayloadOrganization</key>
  <string>JetMan HTTP Debugger</string>
  <key>PayloadRemovalDisallowed</key>
  <false/>
  <key>PayloadType</key>
  <string>Configuration</string>
  <key>PayloadUUID</key>
  <string>{profile_uuid}</string>
  <key>PayloadVersion</key>
  <integer>1</integer>
</dict>
</plist>
"#
        )
    }

    pub fn server_config_for_host(&self, host: &str) -> Result<Arc<ServerConfig>> {
        let key = host.to_ascii_lowercase();
        if let Ok(guard) = self.cache.read()
            && let Some(cfg) = guard.get(&key)
        {
            return Ok(cfg.clone());
        }

        let now = OffsetDateTime::now_utc();
        let mut params = CertificateParams::new(vec![host.to_string()])
            .with_context(|| format!("invalid SAN host `{host}`"))?;
        params.not_before = now - TimeDuration::days(1);
        // Strictly <= 398 days to satisfy iOS 13+, macOS, Chrome, and Android policies
        params.not_after = now + TimeDuration::days(365);
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, host);
        params.distinguished_name = dn;
        params.is_ca = IsCa::NoCa;
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

        let leaf_key = KeyPair::generate().context("generate leaf key")?;
        let leaf_cert = params
            .signed_by(&leaf_key, &self.issuer)
            .with_context(|| format!("sign leaf cert for {host}"))?;

        let cert_chain = vec![
            leaf_cert.der().clone().into_owned(),
            self.ca_cert_der.clone(),
        ];
        let priv_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));

        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .context("TLS protocol versions")?
            .with_no_client_auth()
            .with_single_cert(cert_chain, priv_key)
            .context("build rustls ServerConfig")?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let config = Arc::new(config);

        if let Ok(mut guard) = self.cache.write() {
            if guard.len() >= MAX_CERT_CACHE {
                guard.clear();
            }
            guard.insert(key, config.clone());
        }

        Ok(config)
    }
}

fn deterministic_uuid(seed: &[u8], tag: &[u8]) -> uuid::Uuid {
    let mut hasher = Sha256::new();
    hasher.update(seed);
    hasher.update(tag);
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

fn sha256_colon_hex(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn decode_pem_block(pem_text: &str) -> Result<Vec<u8>> {
    let body: String = pem_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----"))
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(body)
        .context("decode PEM base64")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_reloads_signs_leaf_and_builds_mobileconfig() {
        let dir = tempfile::tempdir().unwrap();
        let ca1 = CertificateAuthority::load_or_create(dir.path()).unwrap();
        assert!(ca1.cert_path().is_file());
        assert_eq!(ca1.fingerprint_sha256().split(':').count(), 32);

        let profile = ca1.apple_mobileconfig();
        assert!(profile.contains("com.apple.security.root"));
        assert!(profile.contains("JetMan-Root-CA.cer"));

        let _cfg1 = ca1.server_config_for_host("api.example.com").unwrap();

        let ca2 = CertificateAuthority::load_or_create(dir.path()).unwrap();
        assert_eq!(ca1.fingerprint_sha256(), ca2.fingerprint_sha256());
        let _cfg2 = ca2.server_config_for_host("192.168.1.10").unwrap();
    }
}
