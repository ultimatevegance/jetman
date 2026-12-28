# Changelog

All notable changes to **JetMan** will be documented in this file.

## [Unreleased]

## [0.2.0](https://github.com/ultimatevegance/jetman/releases/tag/v0.2.0) - 2026-12-28

### Added
- **Start capture**: Choose this computer or a mobile device. Capture a temporary browser window, verify a local HTTP request, or follow separate device and simulator instructions. HTTPS decryption is optional and off by default for new profiles.
- **Inspector**: Double-click a header name or value to copy it. Select text across lines in Pretty, Raw and Hex. Copy full JSON includes folded sections when the captured body is complete.
- **Traffic**: Pinned domains and apps share a dedicated section above the two lists.

### Fixed
- **macOS**: Detect when a VPN controls the system proxy and offer browser or per-app capture. Verify both HTTP and HTTPS routes, restore saved inactive addresses without enabling them, and preserve changes made by other apps during recovery.
- **macOS**: Keep the existing HTTP upstream when HTTP, HTTPS and SOCKS share one unauthenticated loopback port. Leave SOCKS unchanged and verify that system traffic has moved off JetMan before releasing the upstream.
- **Settings**: Language changes take effect immediately even when a launch language was specified.
- **MCP**: Redact sensitive query parameters and request and response body fields in inspection results.
- **Proxy**: Route ordinary HTTP requests through existing forward proxies, reject listener port conflicts, and show HTTPS tunnels while they are open.

## [0.1.0](https://github.com/ultimatevegance/jetman/releases/tag/v0.1.0) - 2026-12-27

### Added
- **Proxy Core (`jetman-proxy`)**:
  - HTTP/1.1, HTTP/2 (`h2` ALPN), WebSocket (`WS`/`WSS`), and real-time chunked SSE MITM proxy.
  - Persistent local Root CA with Apple/Android-compliant 365-day SNI leaf certificates and built-in mobile certificate onboarding portal (`.mobileconfig` & `.crt` + QR code).
  - Zero-OOM streaming passthrough for large downloads/media and bounded SSE capture with throttled UI updates.
  - Per-host SSL Bypass wildcard list with TLS Pinning failure detection and one-click recovery.
  - Upstream proxy chaining supporting HTTP/HTTPS Basic Auth and SOCKS5/SOCKS5h (RFC 1928/1929).
  - Global Network Conditioning presets (`Wi-Fi`, `4G LTE`, `Fast 3G`, `Slow 3G`, `Edge 2G`, `Lossy 10%`).
  - Interactive live Request & Response Breakpoints with in-flight editing.
  - Opt-in loopback-only secret-redacted local MCP Server (`127.0.0.1:8889/mcp`).
- **Developer Inspector (`jetman-core` + GPUI UI)**:
  - HeroUI Workbench with 9 themes, live window transparency slider, background blur, resizable panels/columns, and Side/Bottom split modes.
  - Left-pinned `Started` column, 1-click quick sort presets, and `Shift+Click` multi-column sorting.
  - Multi-select filters for protocol, status, method, and host work alongside text queries and multi-column sorting. `Shift+Click` hosts in **Domains** to select several at once.
  - `status:pending` finds requests awaiting a status code. `status:failed` finds connection and transfer errors, including streams interrupted after a successful HTTP status.
  - Syntax-highlighted foldable JSON **Pretty** & **Table** views synced across Traffic and Compose.
  - Auto-decoders for JWTs, Query Params, Cookies, `Set-Cookie` attributes, Form/Multipart data, GraphQL operations, schema-less gRPC/Protobuf wire format, LLM SSE streams, MCP JSON-RPC, and inline Image/PDF previews.
  - One-click Repeat (`⌘R`), Repeat Advanced concurrent load replay (`⌘⇧L`), and redacted export to cURL, JS `fetch()`, Python `requests`, and HAR 1.2.
  - Native `.jman` & `.har` session open/save dialogs, auto-restore across restarts, and Save Body to File.
- **OS Safety, Multi-Language & Distribution (`jetman-os`, `jetman-i18n`, `packaging/`, `website/`, `.github/`)**:
  - Data-driven 5-language localization (`English`, `简体中文`, `繁體中文`, `日本語`, `한국어`) with 100% key & placeholder parity tests.
  - Native Apple Silicon (`arm64`) `JetMan.app` + `.dmg` bundler (`scripts/bundle-macos.sh`) with transparent squircle prism icon (`AppIcon.icns`).
  - Conflict-free macOS System Proxy with automatic prior-proxy upstream chaining, panic-hook restore, and stale backup recovery.
  - Physical Wi-Fi LAN IP detection skipping Clash TUN fake-IP ranges.
  - Cross-platform GitHub Actions CI (`macOS Apple Silicon`, `Linux`, `Windows`), Release pipeline, and multi-language HeroUI GitHub Pages website.

### Fixed
- **Traffic**: Keep the inspector on a visible request, honor secondary sort columns for equal timestamps, and allow horizontal scrolling in narrow split views.
- **Domains and Apps**: Render only visible sidebar rows so large captures stay responsive when filtering.
- **Repeat Advanced**: Keep the confirmed request even when a live update removes it from the filtered list.
- **Sessions**: New captures and HAR imports keep their own rows when a saved session contains the same numeric IDs. Importing a later snapshot can complete a pending request.
- **Proxy**: Finish requests already in progress when recording is paused. Mark incomplete responses and interrupted downloads as failed.
