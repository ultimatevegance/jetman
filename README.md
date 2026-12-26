<h1>
  <img src="docs/jetman.png" width="40" align="absmiddle" alt="">
  JetMan
</h1>

**English** · [简体中文](README.zh-CN.md) · [Website](https://ultimatevegance.github.io/jetman/) · [Releases](https://github.com/ultimatevegance/jetman/releases)

[![CI](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml)
[![Pages](https://github.com/ultimatevegance/jetman/actions/workflows/pages.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/pages.yml)
[![License: GPL-3.0-only](https://img.shields.io/badge/License-GPL--3.0--only-blue.svg)](LICENSE)

A native **Rust + GPUI** HTTP Debugger & Inspector crafted in a **HeroUI** aesthetic. Built for engineers who want **Proxyman** polish and **Charles** depth—HTTP/2 MITM, live Breakpoints, Map Local, GraphQL/gRPC/JWT decoders, AI SSE stream reassembly, and real iOS/Android onboarding—compiled to a fast, low-memory native desktop binary with first-class **Apple Silicon (`arm64`)** support.

<p align="center">
  <img src="docs/shots/traffic-dark-en.png" alt="JetMan traffic filters, request list and timing waterfall" width="100%">
</p>

## Highlights

- **Native GPU Performance (`Rust + GPUI`)**: Virtualized 120fps traffic table, zero Electron overhead, and zero-OOM streaming passthrough for large (>8 MB) media/binary transfers.
- **Full Modern Protocol Stack**: HTTP/1.1 & **HTTP/2 (ALPN)** TLS 1.3 MITM decryption, **WebSocket (WSS/WS)** frame inspection, **SSE / AI LLM streams** (OpenAI, Anthropic, Gemini token & tool-call reassembly + TTFT), **GraphQL**, schema-less **gRPC / Protobuf** wire decoding, and **MCP JSON-RPC 2.0**.
- **Deep Inspector & Multi-Sort Workbench**: Foldable syntax-highlighted JSON & Table body viewers, auto-decoded **JWT**, Query/Cookies/Set-Cookie/Form/Multipart cards, inline PNG/JPEG/GIF/WebP previews, multi-column `Shift+Click` sorting, and resizable Bottom / Side-by-Side split panes.
- **Rules-as-Code (`rules.jetman.toml`) & Live Breakpoints**: Map Local, Map Remote, gzip/deflate-transparent Regex Response Rewrite, Header Injection, Throttling, and interactive in-flight Request/Response Breakpoints with full Before → After mutation traces.
- **Network Conditioning & Proxy Chaining**: Global throttling profiles (Wi-Fi, 4G LTE, Fast/Slow 3G, Edge 2G, Lossy 10%), HTTP/HTTPS & **SOCKS5/SOCKS5h (with auth)** upstream chaining, SSL Pinning bypass lists, and panic-safe OS System Proxy restore.
- **Mobile & Simulator CA Onboarding**: Built-in LAN portal + QR code serving Apple `.mobileconfig` and Android `.crt` certificates with 365-day SAN leaf signing.
- **Portability, Load Replay & Multi-Language**: `.jman` session archives, HAR 1.2 import/export, cURL / JS `fetch()` / Python `requests` copy, concurrent **Repeat Advanced** load benchmarks (`Min/Avg/P50/P95/Max`), Baseline Schema Drift Diff, built-in redacted **AI MCP Server**, and instant **5-language UI** (`English`, `简体中文`, `繁體中文`, `日本語`, `한국어`).

### Filter traffic

In **Traffic**, use the four menus below **Sort**. The **Filters** button shows or hides the menus. Each supports multiple selections:

- **Protocol**: Choose HTTP/1.1, HTTP/2, WebSocket, SSE, GraphQL, gRPC, MCP, or HTTPS tunnels.
- **Status**: Choose 1xx–5xx groups, exact codes seen in the capture, or requests that are pending or failed (`status:pending`, `status:failed`).
- **Method**: Choose common methods or custom methods seen in the capture.
- **Host**: Search and select exact hostnames, or `Shift+Click` hosts in **Domains**.

Selections match **any** value within a field (OR) and **all** selected fields (AND). For example, select `POST` and `PUT`, choose `4xx`, then enter `path:/v1` to find client errors for either method under `/v1`. **Clear filters** keeps captured traffic and the current sort order.

**Pending** means no response status has arrived yet. **Failed** includes connection and transfer errors. A stream that breaks after HTTP `200` shows `200!` and matches both **Failed** and **2xx**.

<table>
  <tr>
    <td><img src="docs/shots/compose-dark-en.png" alt="Compose & Replay" width="100%"></td>
    <td><img src="docs/shots/mobile-dark-en.png" alt="Mobile & CA Onboarding" width="100%"></td>
    <td><img src="docs/shots/settings-dark-en.png" alt="HeroUI Themes & Settings" width="100%"></td>
  </tr>
  <tr>
    <td align="center"><b>Compose & Concurrent Replay</b></td>
    <td align="center"><b>Mobile & CA QR Onboarding</b></td>
    <td align="center"><b>9 HeroUI Themes & 5 Languages</b></td>
  </tr>
</table>

## Download

Check [GitHub Releases](https://github.com/ultimatevegance/jetman/releases) for tagged builds and `SHA256SUMS.txt`. To try unreleased changes, [build from source](#build-from-source).

| Platform | Architecture | Package |
|---|---|---|
| **macOS (Apple Silicon)** | `arm64` (M1 / M2 / M3 / M4) | `JetMan-v*-macos-arm64.dmg` / `.app.tar.gz` |
| **macOS (Intel)** | `x86_64` | `JetMan-v*-macos-x64.dmg` / `.app.tar.gz` |
| **Windows** | `x86_64` | `JetMan-v*-windows-x64.zip` |
| **Linux** | `x86_64` | `JetMan-v*-linux-x64.tar.gz` |

## Targeted Shell Capture

Avoid global proxy noise—click the terminal icon in JetMan's header (or `Settings → Proxy`) to copy a scoped shell snippet for `zsh`/`bash`, `fish`, or `PowerShell`:

```bash
export HTTP_PROXY="http://127.0.0.1:8888" HTTPS_PROXY="http://127.0.0.1:8888" \
  SSL_CERT_FILE="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem" \
  NODE_EXTRA_CA_CERTS="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem" \
  REQUESTS_CA_BUNDLE="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem"
```

## Build from Source

Requires Rust `1.100+` (edition 2024).

```bash
git clone https://github.com/ultimatevegance/jetman.git
cd jetman
cargo test --workspace
cargo run --release
```

Build a native Apple Silicon `.app` + `.dmg` bundle on macOS:

```bash
bash scripts/bundle-macos.sh
```

Run the native Traffic smoke test on macOS with Python 3. It uses a temporary profile and local HTTP server, leaving your saved sessions and system proxy settings untouched.

```bash
cargo build --locked --features gpui-kit/driver
python3 scripts/smoke-traffic.py
```

## Workspace Architecture

| Crate | Responsibility |
|---|---|
| `crates/jetman-core` | Exchange model, structured filter DSL, 10-column multi-sort store, JWT/GraphQL/gRPC/Media/SSE decoders, HAR/cURL/JS/Python exporters, `.jman` archive, JSON schema drift diff |
| `crates/jetman-proxy` | Async HTTP/1.1 + HTTP/2 MITM proxy, local Root CA & `.mobileconfig` generator, zero-OOM streaming, WebSocket parser, SOCKS5/HTTP upstream, throttling, concurrent Repeat Advanced, loopback MCP server |
| `crates/jetman-rules` | Declarative `rules.jetman.toml` engine (`MapLocal`, `MapRemote`, `RewriteResponseBody`, Header injection, `Block`, `Throttle`, `Breakpoint`) with mutation tracing |
| `crates/jetman-os` | Panic-safe macOS System Proxy manager with auto-chaining, LAN IP discovery, process attribution, targeted shell snippets |
| `crates/jetman-i18n` | Data-driven multi-language catalog loader (`en`, `zh-CN`, `zh-TW`, `ja`, `ko`) with automated 100% key & placeholder parity tests |
| `src/` | GPUI + HeroUI desktop workbench (`Traffic`, `Compose`, `Rules`, `Compare`, `Mobile & CA`, `Settings`) |

## License

[GPL-3.0-only](LICENSE)
