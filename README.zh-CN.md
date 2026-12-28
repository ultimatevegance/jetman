<h1>
  <img src="docs/jetman.png" width="40" align="absmiddle" alt="">
  JetMan
</h1>

[English](README.md) · **简体中文** · [官方网站](https://ultimatevegance.github.io/jetman/zh-CN/) · [版本下载](https://github.com/ultimatevegance/jetman/releases)

[![CI](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/ci.yml)
[![Pages](https://github.com/ultimatevegance/jetman/actions/workflows/pages.yml/badge.svg)](https://github.com/ultimatevegance/jetman/actions/workflows/pages.yml)
[![License: GPL-3.0-only](https://img.shields.io/badge/License-GPL--3.0--only-blue.svg)](LICENSE)

一款基于 **Rust + GPUI**、采用 **HeroUI** 设计风格打造的原生高性能 **HTTP 调试与抓包工具**。全面吸收 **Proxyman** 的现代交互体验与 **Charles** 的深度调试能力，支持 HTTP/2 中间人解密、实时断点改包、Map Local、GraphQL / gRPC / JWT 自动解码、AI SSE 流式解析以及 iOS/Android 真机一键配证，并原生优化支持 **Apple Silicon (`arm64`)**。

<p align="center">
  <img src="docs/shots/traffic-dark-zh.png" alt="JetMan 流量筛选栏、请求列表与耗时瀑布图" width="100%">
</p>

## 核心特性

- **原生 GPU 极致性能（`Rust + GPUI`）**：120fps 虚拟滚动流量列表，彻底告别 Electron 内存膨胀；大于 8MB 的大文件与媒体流自动走零 OOM 流式直通转发。
- **全现代协议栈覆盖**：HTTP/1.1 与 **HTTP/2 (ALPN)** TLS 1.3 MITM 解密、**WebSocket (WSS/WS)** 双向帧时间线、**SSE / AI 大模型流**（OpenAI / Anthropic / Gemini 文本拼装、工具调用与 TTFT 耗时）、**GraphQL**、无需 `.proto` 的 **gRPC / Protobuf** 线缆解码及 **MCP JSON-RPC 2.0**。
- **深度检查器与多列排序工作台**：可折叠语法高亮 JSON 与 Table 双模视图、自动解码 **JWT**、Query/Cookie/Set-Cookie/Form/Multipart 表格、图片内联预览、支持 `Shift+Click` 多列组合排序与上下/左右自由拖拽分栏。
- **代码化规则引擎（`rules.jetman.toml`）与实时断点**：支持 Map Local、Map Remote、透明解压的正则响应体改写、请求/响应头注入、延迟限速以及实时拦截编辑的交互式断点，完整记录 Before → After 变更 Diff。
- **弱网模拟与上游代理级联**：支持 Wi-Fi、4G、3G、2G 和 10% 丢包模拟，可连接 HTTP、HTTPS 或 SOCKS5/SOCKS5h 上游代理，支持认证和按域名设置 TLS 透传。
- **iOS / Android 真机一键配证**：内置局域网配证门户与二维码，一键下载安装 Apple `.mobileconfig` 与 Android `.crt` 根证书，动态签发 365 天规范叶子证书。
- **会话归档、并发重放与多语言**：支持 `.jman` 会话归档、HAR 1.2 导入导出、复制为 cURL / JS `fetch()` / Python `requests`、高并发 **Repeat Advanced** 压测统计（`Min/Avg/P50/P95/Max`）、接口基准 Schema 漂移对比、内置脱敏本地 **AI MCP Server**，以及 5 国语言即时热切换（`English`、`简体中文`、`繁體中文`、`日本語`、`한국어`）。

### 第一次抓包

打开 **开始抓包**，选择设备：

- **本机**：在 Mac 上确认网络名称，点 **开启系统代理**，按 macOS 提示授权，再刷新应用。用完点 **还原系统代理**。暂停录制时代理仍然开启。
- **只抓网页**：在 **本机** 下点 **打开 Chrome**，用新窗口访问网站。无需更改系统代理。
- **移动设备**：选 **真机** 或 **模拟器**，再选 iOS 或 Android。真机连接同一可信 Wi-Fi，按提示设置代理后扫码验证。用完关掉手机代理和局域网访问。

如果 HTTP、HTTPS 和 SOCKS 共用 `127.0.0.1` 的同一个免认证端口，JetMan 会通过原代理转发网页流量，保留 SOCKS 设置。

看到 **VPN 管理系统代理** 时，可以保持 VPN 连接，用 JetMan 打开浏览器，或将显示的地址填入应用的 HTTP 和 HTTPS 代理设置。切换网络后点 **重新检测**。

点 **发送测试请求**，`jetman.test/jetman-check` 返回 `200` 表示本机代理正常。刷新目标应用，在 **流量抓包** 中确认它的请求。要读 HTTPS 正文，按 **设置 HTTPS** 的提示操作。

双击请求头或响应头的字段名、值即可复制。在 **Pretty** 中拖选文字，按 `⌘C` 或 `Ctrl+C` 复制。要包含折叠内容，点 **复制完整 JSON**。

### 筛选流量

在 **流量抓包** 页面的 **排序** 下方，有四个支持多选的菜单。点击 **筛选** 可收起或展开它们：

- **协议**：支持 HTTP/1.1、HTTP/2、WebSocket、SSE、GraphQL、gRPC、MCP 和 HTTPS 隧道。
- **状态**：按状态码分组（1xx–5xx）、已捕获的具体状态码、等待中（`status:pending`）或失败（`status:failed`）筛选。
- **方法**：选择常用请求方法或已捕获的自定义方法。
- **域名**：搜索并选择要精确匹配的域名，也可在 **按域名** 列表中按住 `Shift` 点击多个域名。

同一字段内匹配任一选项即可（或），不同字段的条件须同时满足（且）。例如，同时勾选 `POST` 和 `PUT`，选择 `4xx`，再输入 `path:/v1`，即可查看这两种方法在 `/v1` 路径下的客户端错误。点击 **清除筛选** 会保留已捕获的流量和当前排序。

**等待中** 表示尚未收到响应状态码。**失败** 包含连接失败和传输中断。如果收到 HTTP `200` 后流式传输中断，列表会显示 `200!`，这条记录同时匹配 **失败** 和 **2xx**。

<table>
  <tr>
    <td><img src="docs/shots/compose-dark-zh.png" alt="请求构建与重放" width="100%"></td>
    <td><img src="docs/shots/mobile-dark-zh.png" alt="移动端扫码配证" width="100%"></td>
    <td><img src="docs/shots/settings-dark-zh.png" alt="HeroUI 主题与多语言设置" width="100%"></td>
  </tr>
  <tr>
    <td align="center"><b>请求构建器与并发压测</b></td>
    <td align="center"><b>iOS / Android 扫码配证</b></td>
    <td align="center"><b>9 套 HeroUI 主题与 5 国语言</b></td>
  </tr>
</table>

## 下载安装

已发布版本的安装包和 `SHA256SUMS.txt` 校验文件见 [GitHub Releases](https://github.com/ultimatevegance/jetman/releases)。如需体验尚未发布的功能，可[从源码构建](#从源码构建)。

| 平台 | 架构 | 安装包 |
|---|---|---|
| **macOS (Apple Silicon)** | `arm64` (M1 / M2 / M3 / M4) | `JetMan-v*-macos-arm64.dmg` / `.app.tar.gz` |
| **macOS (Intel)** | `x86_64` | `JetMan-v*-macos-x64.dmg` / `.app.tar.gz` |
| **Windows** | `x86_64` | `JetMan-v*-windows-x64.zip` |
| **Linux** | `x86_64` | `JetMan-v*-linux-x64.tar.gz` |

## 定向终端精准抓包

不想开启全局代理引入干扰流量？点击 JetMan 顶部工具栏的终端图标（或 `设置 → 代理`），即可一键复制适配 `zsh`/`bash`、`fish`、`PowerShell` 的作用域抓包命令：

```bash
export HTTP_PROXY="http://127.0.0.1:8888" HTTPS_PROXY="http://127.0.0.1:8888" \
  SSL_CERT_FILE="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem" \
  NODE_EXTRA_CA_CERTS="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem" \
  REQUESTS_CA_BUNDLE="$HOME/Library/Application Support/app.justus.JetMan/ca/jetman-root-ca.pem"
```

## 从源码构建

需要 Rust `1.100+`（2024 edition）。

```bash
git clone https://github.com/ultimatevegance/jetman.git
cd jetman
cargo test --workspace
cargo run --release
```

在 macOS 上构建原生 Apple Silicon `.app` 与 `.dmg` 安装包：

```bash
bash scripts/bundle-macos.sh
```

在 macOS 上使用 Python 3 验证原生流量界面。测试使用临时配置和本机 HTTP 服务，保留已有会话和系统代理设置。

```bash
cargo build --locked --features gpui-kit/driver
python3 scripts/smoke-traffic.py
```

## Workspace 架构

| Crate | 职责 |
|---|---|
| `crates/jetman-core` | 请求/响应数据模型、结构化过滤 DSL、10 维度多列排序存储、JWT/GraphQL/gRPC/媒体/SSE 解码器、HAR/cURL/JS/Python 导出、`.jman` 会话归档、JSON Schema 漂移对比 |
| `crates/jetman-proxy` | 异步 HTTP/1.1 + HTTP/2 MITM 代理、本地根 CA 与 `.mobileconfig` 生成、零 OOM 流式直通、WebSocket 解析、SOCKS5/HTTP 上游级联、弱网限速、并发重放与本地 MCP 服务 |
| `crates/jetman-rules` | 声明式 `rules.jetman.toml` 引擎（Map Local/Remote、响应体改写、Header 注入、阻断、限速、交互式断点）与变更追踪 |
| `crates/jetman-os` | 崩溃安全的 macOS 系统代理管理与自动级联、局域网 IP 检测、客户端进程归属与定向抓包命令生成 |
| `crates/jetman-i18n` | 数据驱动的多语言词条引擎（`en`、`zh-CN`、`zh-TW`、`ja`、`ko`），单元测试强制校验 100% 键名与占位符一致性 |
| `src/` | GPUI + HeroUI 桌面端工作台（流量、构建器、规则、对比、移动端与证书、设置） |

## 开源协议

[GPL-3.0-only](LICENSE)
