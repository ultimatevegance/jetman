use crate::ca::CertificateAuthority;
use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use url::Url;

pub type ProxyBody = BoxBody<Bytes, hyper::Error>;

pub fn full_body(data: impl Into<Bytes>) -> ProxyBody {
    Full::new(data.into())
        .map_err(|never| match never {})
        .boxed()
}

/// Checks whether an incoming HTTP request targets JetMan's built-in Certificate
/// & Mobile Onboarding Portal (`http://jetman.local/*`, `http://chls.pro/ssl`,
/// or a direct request to the proxy's own IP/port).
pub fn is_portal_request(url: &Url, proxy_port: u16, is_origin_form: bool) -> bool {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host == "jetman.local" || host == "jetman.ssl" || host == "chls.pro" {
        return true;
    }
    if is_origin_form {
        let port = url.port_or_known_default().unwrap_or(80);
        if port == proxy_port {
            return true;
        }
    }
    false
}

pub fn serve_portal(url: &Url, ca: &CertificateAuthority) -> Response<ProxyBody> {
    let path = url.path().to_ascii_lowercase();
    match path.as_str() {
        "/ca.mobileconfig" | "/ios" | "/profile" => {
            let xml = ca.apple_mobileconfig();
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/x-apple-aspen-config")
                .header(
                    "content-disposition",
                    "attachment; filename=\"JetMan-Root-CA.mobileconfig\"",
                )
                .header("cache-control", "no-store")
                .body(full_body(xml))
                .unwrap()
        }
        "/ca.crt" | "/ca.pem" | "/ssl" | "/cert" => {
            let pem = ca.cert_pem().to_string();
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/x-x509-ca-cert")
                .header(
                    "content-disposition",
                    "attachment; filename=\"JetMan-Root-CA.crt\"",
                )
                .header("cache-control", "no-store")
                .body(full_body(pem))
                .unwrap()
        }
        "/ca.der" | "/ca.cer" => Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/pkix-cert")
            .header(
                "content-disposition",
                "attachment; filename=\"JetMan-Root-CA.cer\"",
            )
            .header("cache-control", "no-store")
            .body(full_body(ca.cert_der().to_vec()))
            .unwrap(),
        _ => {
            let fp = ca.fingerprint_sha256();
            let html = format!(
                r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>JetMan — Mobile Certificate Setup</title>
  <style>
    :root {{ color-scheme: dark light; --bg:#09090b; --card:#18181b; --ink:#fafafa; --muted:#a1a1aa; --border:#27272a; --accent:#006fee; --green:#17c964; }}
    @media (prefers-color-scheme: light) {{ :root {{ --bg:#f5f5f5; --card:#ffffff; --ink:#18181b; --muted:#71717a; --border:#e4e4e7; }} }}
    body {{ margin:0; font-family:-apple-system,BlinkMacSystemFont,"SF Pro Text",system-ui,sans-serif; background:var(--bg); color:var(--ink); padding:24px 16px 48px; }}
    .wrap {{ max-width:540px; margin:0 auto; display:flex; flex-direction:column; gap:16px; }}
    .card {{ background:var(--card); border:1px solid var(--border); border-radius:16px; padding:18px; }}
    h1 {{ margin:0 0 6px; font-size:22px; }}
    h2 {{ margin:0 0 8px; font-size:15px; }}
    p, li {{ color:var(--muted); font-size:14px; line-height:1.55; }}
    .btns {{ display:flex; flex-direction:column; gap:10px; margin-top:14px; }}
    a.btn {{ display:block; text-align:center; padding:12px 16px; border-radius:999px; font-weight:600; font-size:14px; text-decoration:none; }}
    a.primary {{ background:var(--accent); color:#fff; }}
    a.secondary {{ background:transparent; color:var(--ink); border:1px solid var(--border); }}
    code {{ font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:12px; word-break:break-all; color:var(--ink); }}
    .fp {{ background:rgba(127,127,127,.12); padding:10px; border-radius:10px; margin-top:8px; }}
    ol {{ padding-left:20px; margin:6px 0 0; }}
  </style>
</head>
<body>
  <div class="wrap">
    <div class="card">
      <h1>JetMan Root CA</h1>
      <p>Install this local Root CA once to inspect <strong>HTTPS</strong>, <strong>WSS (WebSocket)</strong>, and <strong>SSE / LLM streams</strong> from your phone.</p>
      <div class="btns">
        <a class="btn primary" href="/ca.mobileconfig">Download iOS / iPadOS Profile (.mobileconfig)</a>
        <a class="btn secondary" href="/ca.crt">Download Android / Universal CA (.crt)</a>
      </div>
      <div class="fp"><strong>SHA-256 Fingerprint</strong><br/><code>{fp}</code></div>
    </div>
    <div class="card">
      <h2>iOS / iPadOS Steps</h2>
      <ol>
        <li>Tap <strong>Download iOS Profile</strong> in Safari and allow the profile download.</li>
        <li>Open <strong>Settings → Profile Downloaded</strong> and tap <strong>Install</strong>.</li>
        <li><strong>Important:</strong> Go to <strong>Settings → General → About → Certificate Trust Settings</strong> and turn ON full trust for <strong>JetMan Local Root CA</strong>.</li>
        <li>In Wi-Fi settings, set HTTP Proxy to Manual using your Mac/PC LAN IP and JetMan port.</li>
      </ol>
    </div>
    <div class="card">
      <h2>Android Steps</h2>
      <ol>
        <li>Tap <strong>Download Android CA (.crt)</strong>.</li>
        <li>Open <strong>Settings → Security → Encryption &amp; Credentials → Install a certificate → CA certificate</strong> and pick <code>JetMan-Root-CA.crt</code>.</li>
        <li>For Android 7+ debug apps, include <code>&lt;certificates src="user"/&gt;</code> in <code>network_security_config.xml</code>.</li>
      </ol>
    </div>
  </div>
</body>
</html>"#
            );
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "text/html; charset=utf-8")
                .header("cache-control", "no-store")
                .body(full_body(html))
                .unwrap()
        }
    }
}
