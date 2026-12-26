use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Posix,
    Fish,
    PowerShell,
}

/// Generates a zero-global-pollution Targeted Capture environment snippet
/// that routes curl, Node.js, Python, Go, Rust, and Ruby clients through JetMan
/// while trusting the JetMan Root CA only inside that shell session.
pub fn targeted_capture_snippet(proxy_addr: &str, ca_cert_path: &Path, shell: ShellKind) -> String {
    let url = format!("http://{proxy_addr}");
    let ca = ca_cert_path.display();
    match shell {
        ShellKind::Posix => format!(
            "export HTTP_PROXY=\"{url}\" HTTPS_PROXY=\"{url}\" ALL_PROXY=\"{url}\" \\\n  SSL_CERT_FILE=\"{ca}\" NODE_EXTRA_CA_CERTS=\"{ca}\" REQUESTS_CA_BUNDLE=\"{ca}\" CURL_CA_BUNDLE=\"{ca}\""
        ),
        ShellKind::Fish => format!(
            "set -gx HTTP_PROXY \"{url}\"; set -gx HTTPS_PROXY \"{url}\"; set -gx SSL_CERT_FILE \"{ca}\"; set -gx NODE_EXTRA_CA_CERTS \"{ca}\"; set -gx REQUESTS_CA_BUNDLE \"{ca}\""
        ),
        ShellKind::PowerShell => format!(
            "$env:HTTP_PROXY=\"{url}\"; $env:HTTPS_PROXY=\"{url}\"; $env:SSL_CERT_FILE=\"{ca}\"; $env:NODE_EXTRA_CA_CERTS=\"{ca}\"; $env:REQUESTS_CA_BUNDLE=\"{ca}\""
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_targeted_capture_snippets_for_all_shells() {
        let ca = Path::new("/tmp/jetman-root-ca.pem");
        let posix = targeted_capture_snippet("127.0.0.1:8888", ca, ShellKind::Posix);
        assert!(posix.contains("export HTTP_PROXY=\"http://127.0.0.1:8888\""));
        assert!(posix.contains("NODE_EXTRA_CA_CERTS=\"/tmp/jetman-root-ca.pem\""));

        let fish = targeted_capture_snippet("127.0.0.1:8888", ca, ShellKind::Fish);
        assert!(fish.contains("set -gx HTTPS_PROXY"));

        let ps = targeted_capture_snippet("127.0.0.1:8888", ca, ShellKind::PowerShell);
        assert!(ps.contains("$env:SSL_CERT_FILE"));
    }
}
