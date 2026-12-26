# JetMan Architecture & Feature Matrix

## Core Design Principles

1. **HTTP Debugger & Inspector (not just a passive sniffer)**: Complete loop — Capture → Inspect → Mutate → Compose/Replay → Baseline Diff → Agent-Assisted Debugging.
2. **Engine/UI Decoupling**: `jetman-core`, `jetman-rules`, `jetman-proxy`, and `jetman-os` have zero dependency on GPUI, powering both the desktop workbench and the opt-in local MCP Server.
3. **Explicit State & Zero Global Conflict**:
   - Targeted Capture shell environments (`HTTP_PROXY` + `SSL_CERT_FILE` / `NODE_EXTRA_CA_CERTS`) for zero global noise.
   - One-click System Proxy snapshots any prior OS proxy (e.g., JetClash), auto-chains it as Upstream to avoid losing connectivity, and always restores on disable or quit.
4. **HeroUI Workbench**: Inherits JetClash's 9 HeroUI themes, OKLCH contrast legibility, and frosted surfaces while optimizing interior density (`28px` virtual rows, draggable splitters, Side/Bottom split toggle, resizable columns, and foldable syntax-highlighted JSON/Table views).

## Implemented Capabilities

### Capture & Protocol Engine (`jetman-proxy` + `jetman-os`)
- HTTP/1.1 & HTTPS `CONNECT` MITM + transparent passthrough toggle
- Apple/Android-compliant persistent Root CA (365-day dynamic SNI leaf certs, SHA-256 fingerprint, `.mobileconfig` generator)
- Built-in Mobile Certificate Setup Portal (`http://<LAN_IP>:<port>/`, `http://jetman.local`, `http://chls.pro/ssl`) + scannable QR code + Allow LAN live rebind
- Real-time chunk-by-chunk SSE (`text/event-stream`) streaming pass-through & incremental UI inspection
- Live WebSocket (`WS` & decrypted `WSS`) upgrade tunnel with passive RFC 6455 frame parser & timeline
- Local loopback process attribution + LAN mobile device attribution (`Domains | Apps` dual tree)
- Upstream Proxy Chaining (auto-detects local Clash/JetClash/Surge ports) + One-Click System Proxy with snapshot & auto-restore

### Inspection, Mutation & Diff (`jetman-core` + `jetman-rules`)
- IDE structured filter bar (`status:>=400 method:POST host:api duration:>200ms proto:sse mutated:true`) + multi-column sorting (`Started`, `Duration`, `Size`, `Status`, etc.)
- Interactive JSON **Pretty** (line-numbered, syntax-highlighted, foldable per object/array) and **Table** (expandable 3-column tree-table) + **Raw** / **Hex**
- **Stream / AI** inspector for OpenAI / Anthropic / Gemini SSE (reassembled text, reasoning, tool calls, TTFT, token usage), MCP JSON-RPC 2.0, and WSS frames
- Visual Rule Editor modal synced to `.jetman.toml` (`MapLocal`, `MapRemote`, `SetRequestHeader`, `SetResponseHeader`, `RewriteResponseBody`, `Block`, `Throttle`, `Breakpoint`) + 1-click `+ Map Local` & `+ Breakpoint` from any captured request
- Live async **Breakpoint** pause / live edit (Status, Headers, Body) / resume / abort with automatic Before → After **Rule Trace** recording
- Built-in API **Compose** (`⌘E`), **HAR 1.2 & cURL** import (`⌘I`) & redacted export, and **Baseline & JSON Schema Drift** regression diff
- Opt-in, loopback-only, secret-redacted **Local MCP Server** (`POST http://127.0.0.1:8889/mcp`) for AI coding agents (`list_exchanges`, `inspect_exchange`, `compare_baseline`, `list_rules`, `propose_mock_rule`)

## Next Milestones
- HTTP/2 MITM multiplexing & Protobuf/gRPC schema decoding
- Disk-spilled body storage (`mmap` / SQLite) for multi-GB sessions
- Embedded QuickJS (`rquickjs`) request/response scripting
- SSE / LLM stream mock replay & `.chls` import
