# JetMan

[![CI](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml)
[![Release](https://github.com/ultimatevegance/jetman/actions/workflows/release.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/release.yml)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)

Native **Rust + GPUI** HTTP Debugger & Inspector with **HeroUI Workbench** design — built for developers who want **Proxyman's clarity**, **Charles's deep debugging power**, **HTTP Toolkit's zero-noise capture**, **Reqable's built-in composer**, and **Whistle's Rules-as-Code**, engineered natively at 120fps with modern **AI / LLM / GraphQL / gRPC** first-class support.

---

## Core Capabilities

### High-Performance Proxy & TLS Engine (`jetman-proxy`)
- **HTTP/1.1, HTTP/2 (ALPN `h2`), WebSocket (`WS`/`WSS`), and SSE MITM**: Powered by Tokio + Hyper v1 + `hyper-util` auto-protocol + `tokio-rustls` with persistent local Root CA and Apple/Android-compliant 365-day dynamic leaf certificates (`rcgen`).
- **Zero-OOM Streaming Passthrough**: Large downloads (> 8 MB) and audio/video streams bypass memory buffering via `StreamBody` chunked passthrough while capturing bounded previews and exact byte counts.
- **SSL Bypass & Pinning Detection**: Automatically surfaces TLS handshake rejections (SSL Pinning / untrusted CA) with one-click **Bypass SSL** per host and built-in Apple cert-pinned defaults (`*.apple.com`, `*.icloud.com`, `*.mzstatic.com`).
- **Upstream Proxy Chaining**: Chain outbound traffic through **HTTP/HTTPS** (with Basic Auth) or **SOCKS5 / SOCKS5h** (RFC 1928/1929 auth) proxies such as JetClash, Clash, or Surge with automatic conflict-free OS System Proxy snapshot & restore.
- **Network Conditioning (Throttling)**: Built-in `Wi-Fi`, `4G LTE`, `Fast 3G`, `Slow 3G`, `Edge 2G`, and `Lossy 10% Drop` profiles with real RTT latency, upload/download bandwidth pacing, and simulated packet loss.
- **Crash-Safe OS System Proxy**: Panic hook + startup recovery automatically restores macOS network proxy settings even after unclean termination.

### Developer-First Inspector & Protocols (`jetman-core`)
- **Multi-Column & Quick Sorting**: `Started` time column pinned on the far left, 1-click presets (`Time`, `Duration`, `Size`, `Errors`, `Host`, `App`, `Method`), plus `Shift+Click` multi-key stacking (`Host ↑ → Duration ↓`).
- **Rich Structured Parsers**:
  - **Foldable Syntax-Highlighted JSON (`Pretty` & 3-column `Table` + `Raw` + `Hex`)** synced across both Traffic Inspector and API Composer.
  - **JWT Auto-Inspector**: Automatically decodes `Authorization: Bearer` and Cookie JWTs with algorithm, `sub`/`iss`, expiry countdown, and foldable payload JSON.
  - **Query Parameters, Cookies, `Set-Cookie` Security Badges, & Form / Multipart Tables**.
  - **GraphQL Inspector**: Operation type (`QUERY`/`MUTATION`), operation name, query text, foldable variables, and response `data`/`errors`.
  - **gRPC & Schema-less Protobuf Wire Decoder**: Decodes 5-byte gRPC frames (including gzipped frames) and recursive Protobuf wire format without needing `.proto` files.
  - **LLM / SSE & MCP Inspector**: Reassembles OpenAI, Anthropic, and Gemini SSE streams into reasoning, output text, tool calls, TTFT, and token usage; inspects MCP JSON-RPC 2.0 traffic.
  - **Inline Image & Media Preview**: Native PNG/JPEG/GIF/WebP previews + PDF metadata + 1-click **Save Body to File**.

### Rules, Breakpoints, Replay & AI Integration (`jetman-rules`, `jetman-proxy`)
- **Live Request & Response Breakpoints**: Pause live traffic in-flight, edit status/headers/body, resume, pass through, or abort.
- **Rules-as-Code (`.jetman.toml`) + Mutation Trace**: Map Local, Map Remote, Request/Response Header Injection, Transparent Gzip/Deflate Response Body Rewrite, Block, Throttle, and Breakpoint — with exact **Before → After** diff traces on every hit.
- **Repeat (`⌘R`) & Repeat Advanced (`⌘⇧L`)**: Instant single replay or bounded-concurrency load/stress batches (up to 500 iterations × 50 concurrency) with live `Min / Avg / P50 / P95 / Max` latency stats.
- **Baseline & Schema Drift Diff**: Compare captured sessions to surface latency regressions, status flips, and recursive JSON schema drift.
- **Native Session Persistence & Export**: Auto-restores sessions & pinned bookmarks (`.jman`), opens/saves `.jman` and `.har` via native file dialogs, and copies redacted **cURL**, **JS `fetch()`**, **Python `requests`**, or **HAR 1.2**.
- **Mobile & Simulator CA Onboarding**: Built-in QR code portal (`http://jetman.local` / `http://chls.pro/ssl`), iOS `.mobileconfig` generator, Android `network_security_config.xml`, and automatic physical Wi-Fi LAN IP detection (skipping Clash TUN Fake-IP ranges).
- **Opt-In Local MCP Server**: Loopback-only (`127.0.0.1:8889/mcp`), secret-redacted JSON-RPC 2.0 MCP server for AI coding agents.

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `⌘ F` | Focus Traffic filter (`status:>=400 method:POST proto:graphql duration:>200ms`) |
| `⌘ R` | Repeat selected request immediately |
| `⌘ ⇧ L` | Open **Repeat Advanced** (concurrent replay & latency percentiles) |
| `⌘ ⇧ R` | Pause / Resume recording |
| `⌘ O` / `⌘ S` | Open / Save `.jman` or `.har` session via native file dialog |
| `⌘ ⇧ E` | Export session as HAR 1.2 |
| `⌘ E` | Open selected exchange in API Composer |
| `⌘ I` | Paste HAR 1.2 or cURL |
| `⌘ K` | Clear Traffic session |
| `⌘ B` | Toggle sidebar |
| `⌘ 1 – 6` | Switch workspace pages (`Traffic`, `Compose`, `Rules`, `Compare`, `Mobile & CA`, `Settings`) |

---

## Workspace Layout

```text
jetman/
├── src/                    # GPUI + gpui-kit HeroUI Workbench desktop app
├── crates/
│   ├── jetman-core/        # Models, multi-sort store, Query/Cookie/Form/JWT/GraphQL/gRPC/Protobuf decoders, SessionArchive, HAR/cURL/JS/Python export
│   ├── jetman-rules/       # Declarative Rules-as-Code (.jetman.toml) engine + MutationTrace
│   ├── jetman-proxy/       # HTTP/1.1 & HTTP/2 MITM proxy, persistent CA, mobile portal, WS/SSE, Network Conditioning, Repeat Advanced, local MCP server
│   └── jetman-os/          # macOS/OS System Proxy snapshot+restore, CA trust guides, LAN IP detection, PID attribution, Targeted Capture snippets
├── packaging/macos/        # macOS Info.plist bundle definition
├── scripts/                # One-click macOS .app & .dmg production bundler
└── .github/workflows/      # Cross-platform CI (macOS/Linux/Windows) & tagged Release pipeline
```

---

## Development & Release Packaging

Requires Rust `1.100+` (and Xcode Command Line Tools on macOS).

```bash
# Run formatting, Clippy (-D warnings), and full test suite
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run desktop app in development
cargo run

# Build signed macOS JetMan.app + DMG installer + SHA256SUMS
bash scripts/bundle-macos.sh
```

To cut an automated multi-platform GitHub Release, push a semver tag:

```bash
git tag v0.1.0 && git push origin v0.1.0
```
