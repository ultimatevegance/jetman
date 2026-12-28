mod breakpoint;
mod compare;
mod compose;
mod filters;
mod focus;
pub(crate) mod i18n;
pub(crate) mod icons;
mod import_modal;
mod json_view;
mod mobile;
mod repeat_modal;
mod rule_editor;
mod rules;
mod settings;
mod shell;
mod start;
pub(crate) mod theme;
mod traffic;

use crate::{
    capture::{append_har, merge_session},
    config::{
        Appearance, DesignTheme, Preferences, load_or_init_rules, rules_file_path, save_rules,
        session_file_path,
    },
    worker::{SetupAction, WorkerCommand, WorkerEvent, WorkerHandle},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{InputEvent, InputState, TextareaState},
    slider::{SliderEvent, SliderState},
};
use icons::Icon;
use jetman_core::{
    BodyData, ExchangeStore, FacetFilter, FilterQuery, HeaderEntry, HttpExchange, MutationPhase,
    MutationStep, ProtocolKind, RedactionPolicy, SessionArchive, SortColumn, SortOrder, SortSpec,
    StatusFilterBucket, WsDirection, parse_curl, to_curl, to_fetch_js, to_har, to_python_requests,
};
use jetman_os::{
    DetectedProxy, ShellKind, detect_lan_ipv4, detect_local_proxies, targeted_capture_snippet,
};
use jetman_proxy::{
    BreakpointDecision, ComposeRequest, McpSnapshot, McpStatus, NetworkProfile, PendingBreakpoint,
    ProxyCommand, ProxyStatus, RepeatBatchConfig, RepeatBatchStats,
};
use jetman_rules::{Rule, RuleAction, RuleSet};
use mobile::MobilePlatform;
use std::{
    collections::HashSet,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use theme::*;

pub use shell::install;

pub(super) fn display_home_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && let Some(rest) = raw.strip_prefix(&home)
    {
        return format!("~{rest}");
    }
    raw
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Start,
    Traffic,
    Compose,
    Rules,
    Compare,
    Mobile,
    Settings,
}

impl Page {
    pub const NAV: [Self; 6] = [
        Self::Start,
        Self::Traffic,
        Self::Compose,
        Self::Rules,
        Self::Compare,
        Self::Mobile,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Traffic => "traffic",
            Self::Compose => "compose",
            Self::Rules => "rules",
            Self::Compare => "compare",
            Self::Mobile => "mobile",
            Self::Settings => "settings",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => i18n::t("start.nav"),
            Self::Traffic => i18n::t("nav.traffic"),
            Self::Compose => i18n::t("nav.compose"),
            Self::Rules => i18n::t("nav.rules"),
            Self::Compare => i18n::t("nav.compare"),
            Self::Mobile => i18n::t("nav.mobile"),
            Self::Settings => i18n::t("nav.settings"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Start => Icon::Rocket,
            Self::Traffic => Icon::Traffic,
            Self::Compose => Icon::Compose,
            Self::Rules => Icon::Rules,
            Self::Compare => Icon::Compare,
            Self::Mobile => Icon::Wifi,
            Self::Settings => Icon::Settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Overview,
    Request,
    Response,
    Stream,
    Trace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyMode {
    Pretty,
    Table,
    Raw,
    Hex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainFilter {
    All,
    Pinned,
    Mutated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeMode {
    Domains,
    Apps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizableCol {
    Method,
    Status,
    Host,
    Proto,
    Duration,
    Size,
    Started,
}

#[derive(Debug, Clone, Copy)]
pub struct ColumnWidths {
    pub method: f32,
    pub status: f32,
    pub host: f32,
    pub proto: f32,
    pub duration: f32,
    pub size: f32,
    pub started: f32,
}

impl Default for ColumnWidths {
    fn default() -> Self {
        Self {
            method: 62.,
            status: 52.,
            host: 156.,
            proto: 74.,
            duration: 74.,
            size: 66.,
            started: 86.,
        }
    }
}

impl ColumnWidths {
    pub fn get(&self, col: ResizableCol) -> f32 {
        match col {
            ResizableCol::Method => self.method,
            ResizableCol::Status => self.status,
            ResizableCol::Host => self.host,
            ResizableCol::Proto => self.proto,
            ResizableCol::Duration => self.duration,
            ResizableCol::Size => self.size,
            ResizableCol::Started => self.started,
        }
    }

    pub fn set(&mut self, col: ResizableCol, width: f32) {
        match col {
            ResizableCol::Method => self.method = width.clamp(48., 110.),
            ResizableCol::Status => self.status = width.clamp(44., 96.),
            ResizableCol::Host => self.host = width.clamp(96., 380.),
            ResizableCol::Proto => self.proto = width.clamp(56., 120.),
            ResizableCol::Duration => self.duration = width.clamp(56., 130.),
            ResizableCol::Size => self.size = width.clamp(52., 120.),
            ResizableCol::Started => self.started = width.clamp(64., 130.),
        }
    }

    pub fn reset(&mut self, col: ResizableCol) {
        let d = Self::default();
        self.set(col, d.get(col));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitLayout {
    Bottom,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub enum ActiveDrag {
    InspectorHeight {
        start_y: f32,
        start_height: f32,
    },
    InspectorWidth {
        start_x: f32,
        start_width: f32,
    },
    TreeWidth {
        start_x: f32,
        start_width: f32,
    },
    ColumnWidth {
        col: ResizableCol,
        start_x: f32,
        start_width: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Success,
    Info,
    Error,
}

pub struct Notice {
    pub message: String,
    pub kind: NoticeKind,
    pub until: Instant,
}

pub struct JetMan {
    pub root: PathBuf,
    pub prefs: Preferences,
    pub rules: RuleSet,
    pub worker_tx: async_channel::Sender<WorkerCommand>,
    recording: Arc<AtomicBool>,
    pub ca_cert_path: PathBuf,
    pub ca_fingerprint: String,
    pub lan_ip: Option<String>,
    pub mobile_tab: MobilePlatform,
    pub mobile_https: bool,
    pub proxy_status: ProxyStatus,
    pub store: ExchangeStore,
    pub filtered_ids: Arc<Vec<u64>>,
    pub selected_id: Option<u64>,
    pub domain_filter: DomainFilter,
    pub tree_mode: TreeMode,
    pub selected_app: Option<String>,
    pub facet_filter: FacetFilter,
    pub filter_bar_open: bool,
    host_search: Entity<InputState>,
    pub sort_keys: Vec<SortSpec>,
    pub inspector_tab: InspectorTab,
    pub body_mode: BodyMode,
    pub json_collapsed: HashSet<String>,
    // Resizable Workbench layout
    pub split_layout: SplitLayout,
    pub tree_width: f32,
    pub inspector_height: f32,
    pub inspector_width: f32,
    pub col_widths: ColumnWidths,
    pub active_drag: Option<ActiveDrag>,
    // Live Breakpoint Queue & Editor State
    pub pending_breakpoints: Vec<PendingBreakpoint>,
    pub active_bp_idx: usize,
    pub breakpoint_open: bool,
    pub bp_status_input: Entity<InputState>,
    pub bp_headers_input: Entity<TextareaState>,
    pub bp_body_input: Entity<TextareaState>,
    bp_loaded_id: Option<u64>,
    pub page: Page,
    pub focus: FocusHandle,
    pub traffic_scroll: UniformListScrollHandle,
    traffic_columns: ScrollHandle,
    pub search: Entity<InputState>,
    // Compose state
    pub compose_method: String,
    pub compose_url: Entity<InputState>,
    pub compose_headers: Entity<TextareaState>,
    pub compose_body: Entity<TextareaState>,
    pub compose_sending: bool,
    pub compose_last_id: Option<u64>,
    // Rules state
    pub rules_show_toml: bool,
    pub rule_editor: Option<rule_editor::RuleEditorState>,
    // Import HAR / cURL modal state
    pub import_open: bool,
    pub import_input: Entity<TextareaState>,
    // Repeat Advanced modal state
    // The repeat dialog must keep the original target while live filters change.
    repeat_request: Option<ComposeRequest>,
    pub repeat_iter_input: Entity<InputState>,
    pub repeat_conc_input: Entity<InputState>,
    pub repeat_delay_input: Entity<InputState>,
    pub repeat_stats: Option<RepeatBatchStats>,
    // System proxy & MCP state
    start: start::StartState,
    pub mcp_status: McpStatus,
    // Settings / OS state
    pub settings_tab: settings::SettingsSection,
    pub glass_slider: Entity<SliderState>,
    pub detected_proxies: Vec<DetectedProxy>,
    pub upstream_input: Entity<InputState>,
    pub ssl_bypass_input: Entity<InputState>,
    pub shell_kind: ShellKind,
    // Compare state
    pub compare_selected_idx: Option<usize>,
    // Toast notice
    pub notice: Option<Notice>,
    demo_breakpoint_seq: u64,
}

fn profile_label(profile: NetworkProfile) -> &'static str {
    i18n::t(match profile {
        NetworkProfile::Off => "network.full",
        NetworkProfile::Wifi => "network.wifi",
        NetworkProfile::Lte4g => "network.lte",
        NetworkProfile::Fast3g => "network.fast",
        NetworkProfile::Slow3g => "network.slow",
        NetworkProfile::Edge2g => "network.edge",
        NetworkProfile::Lossy3g => "network.lossy",
    })
}

fn profile_description(profile: NetworkProfile) -> String {
    let speed = match profile {
        NetworkProfile::Off => return i18n::t("network.full_detail").into(),
        NetworkProfile::Wifi => "30 Mbps",
        NetworkProfile::Lte4g => "12 Mbps",
        NetworkProfile::Fast3g => "1.6 Mbps",
        NetworkProfile::Slow3g => "400 Kbps",
        NetworkProfile::Edge2g => "240 Kbps",
        NetworkProfile::Lossy3g => "300 Kbps",
    };
    i18n::tf(
        "network.detail",
        &[
            ("profile", profile_label(profile)),
            ("speed", speed),
            ("latency", &profile.config().latency_ms.to_string()),
        ],
    )
}

impl JetMan {
    pub fn new(
        root: PathBuf,
        prefs: Preferences,
        rules: RuleSet,
        worker: &WorkerHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            view.update(cx, |app, cx| app.allow_close(cx))
                .unwrap_or(true)
        });
        let view = cx.weak_entity();
        App::on_action(cx, move |_: &shell::Quit, cx| {
            if view
                .update(cx, |app, cx| app.allow_close(cx))
                .unwrap_or(true)
            {
                cx.quit();
            }
        });
        let search =
            cx.new(|cx| InputState::new(w, cx).placeholder(i18n::t("header.search_placeholder")));
        let host_search =
            cx.new(|cx| InputState::new(w, cx).placeholder(i18n::t("filter.search_hosts")));
        cx.subscribe(&host_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let compose_url = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("https://httpbin.org/anything");
            s.set_value("https://httpbin.org/anything", w, cx);
            s
        });
        let compose_headers = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(5)
                .placeholder("Header-Name: value (one per line)")
                .default_value("Accept: application/json\nUser-Agent: JetMan/0.1")
        });
        let compose_body = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(5)
                .placeholder("{\"hello\": \"jetman\"}")
        });
        let initial_upstream = prefs.upstream_proxy.clone();
        let upstream_input = cx.new(|cx| {
            let mut s = InputState::new(w, cx)
                .placeholder("http://127.0.0.1:7890 or socks5://127.0.0.1:7890");
            if !initial_upstream.is_empty() {
                s.set_value(initial_upstream, w, cx);
            }
            s
        });
        let ssl_bypass_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("*.apple.com or pinned.example.com"));
        let bp_status_input = cx.new(|cx| InputState::new(w, cx).placeholder("200"));
        let bp_headers_input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(4)
                .placeholder("Header-Name: value")
        });
        let bp_body_input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(7)
                .placeholder("Response or request payload")
        });
        let import_input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(10)
                .placeholder("Paste HAR 1.2 JSON or `curl -X POST ...`")
        });
        let repeat_iter_input = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("10");
            s.set_value("10", w, cx);
            s
        });
        let repeat_conc_input = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("3");
            s.set_value("3", w, cx);
            s
        });
        let repeat_delay_input = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("0");
            s.set_value("0", w, cx);
            s
        });
        let initial_glass = f32::from(prefs.glass);
        let glass_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(60.)
                .step(1.)
                .default_value(initial_glass)
        });
        cx.subscribe_in(&glass_slider, w, |app, _, event: &SliderEvent, w, cx| {
            let val = match event {
                SliderEvent::Change(v) => v.end().round() as u8,
                SliderEvent::Release(v) => v.end().round() as u8,
            };
            if val != app.prefs.glass {
                app.prefs.glass = val;
                if matches!(event, SliderEvent::Release(_)) {
                    app.save_prefs();
                }
                w.set_background_appearance(theme::background(&app.prefs));
                theme::apply(Palette::new(&app.prefs, w.appearance()), cx);
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&search, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                app.filters_changed(cx);
            }
        })
        .detach();

        let rx = worker.rx.clone();
        cx.spawn(async move |entity, cx| {
            while let Ok(event) = rx.recv().await {
                let updated = entity.update(cx, |app, cx| {
                    // Re-filter and publish a single snapshot for each burst, while
                    // keeping status, breakpoint and check events in delivery order.
                    let mut traffic = false;
                    let queued = rx.len().min(127);
                    for event in
                        std::iter::once(event).chain((0..queued).map_while(|_| rx.try_recv().ok()))
                    {
                        if traffic && !matches!(event, WorkerEvent::Exchange(_)) {
                            app.flush_traffic(cx);
                        }
                        traffic = matches!(event, WorkerEvent::Exchange(_));
                        app.handle_worker_event(event, cx);
                    }
                    if traffic {
                        app.flush_traffic(cx);
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
                if !rx.is_empty() {
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                }
            }
        })
        .detach();

        let detected_proxies = detect_local_proxies(prefs.proxy_port);
        let lan_ip = detect_lan_ipv4();
        let default_status = ProxyStatus {
            listening: false,
            addr: SocketAddr::from(([127, 0, 0, 1], prefs.proxy_port)),
            allow_lan: prefs.allow_lan,
            recording: true,
            ssl_decrypt_all: prefs.ssl_decrypt_all,
            ssl_bypass_count: prefs.ssl_bypass_hosts.len(),
            upstream_proxy: (!prefs.upstream_proxy.is_empty())
                .then(|| prefs.upstream_proxy.clone()),
            throttle: prefs.network_profile.config(),
            ca_cert_path: worker.ca_cert_path.display().to_string(),
            ca_fingerprint: worker.ca_fingerprint.clone(),
            active_rules: rules.rules.iter().filter(|r| r.enabled).count(),
        };

        let mut initial_store = ExchangeStore::default();
        let demo_mode = std::env::var("JETMAN_DEMO").is_ok_and(|v| v == "1" || v == "true");
        let mut initial_compose_last = None;
        if demo_mode {
            let demo_items = crate::demo::build_sample_session();
            initial_compose_last = demo_items.get(1).map(|e| e.id);
            for ex in demo_items {
                initial_store.upsert(ex);
            }
        } else if prefs.restore_session
            && let Ok(raw) = std::fs::read_to_string(session_file_path(&root))
            && let Ok(archive) = SessionArchive::from_json(&raw)
        {
            merge_session(&mut initial_store, archive);
        }
        let initial_sort = vec![SortSpec::new(SortColumn::Started, SortOrder::Desc)];
        let initial_ids = initial_store.filtered_sorted_ids_multi(
            None,
            None,
            false,
            false,
            &FilterQuery::default(),
            &initial_sort,
        );
        let initial_selected = if demo_mode {
            initial_compose_last.or_else(|| initial_ids.first().copied())
        } else {
            initial_ids.first().copied()
        };
        let initial_page = match std::env::var("JETMAN_PAGE")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "start" => Page::Start,
            "compose" => Page::Compose,
            "rules" => Page::Rules,
            "compare" => Page::Compare,
            "mobile" => Page::Mobile,
            "settings" => Page::Settings,
            "" if initial_store.is_empty() => Page::Start,
            _ => Page::Traffic,
        };
        let initial_settings_tab = match std::env::var("JETMAN_SETTINGS_TAB")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "certs" => settings::SettingsSection::Certificates,
            "mcp" => settings::SettingsSection::AgentMcp,
            "appearance" => settings::SettingsSection::Appearance,
            "general" => settings::SettingsSection::General,
            _ => settings::SettingsSection::Proxy,
        };
        let initial_inspector_tab = match std::env::var("JETMAN_INSPECTOR_TAB")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "request" => InspectorTab::Request,
            "response" => InspectorTab::Response,
            "stream" => InspectorTab::Stream,
            "trace" => InspectorTab::Trace,
            "overview" => InspectorTab::Overview,
            _ if demo_mode => InspectorTab::Response,
            _ => InspectorTab::Overview,
        };

        let initial_split = if prefs.split_right {
            SplitLayout::Right
        } else {
            SplitLayout::Bottom
        };
        let initial_tree_w = prefs.tree_width.clamp(150., 380.);
        let initial_insp_h = prefs.inspector_height.clamp(160., 640.);
        let initial_insp_w = prefs.inspector_width.clamp(280., 760.);
        let initial_mcp = McpStatus {
            running: prefs.mcp_enabled,
            addr: SocketAddr::from(([127, 0, 0, 1], prefs.mcp_port)),
        };

        Self {
            root,
            prefs,
            rules,
            worker_tx: worker.tx.clone(),
            recording: worker.recording.clone(),
            ca_cert_path: worker.ca_cert_path.clone(),
            ca_fingerprint: worker.ca_fingerprint.clone(),
            lan_ip,
            mobile_tab: MobilePlatform::Ios,
            mobile_https: false,
            proxy_status: default_status,
            store: initial_store,
            filtered_ids: Arc::new(initial_ids),
            selected_id: initial_selected,
            domain_filter: DomainFilter::All,
            tree_mode: TreeMode::Domains,
            selected_app: None,
            facet_filter: FacetFilter::default(),
            filter_bar_open: true,
            host_search,
            sort_keys: initial_sort,
            inspector_tab: initial_inspector_tab,
            body_mode: BodyMode::Pretty,
            json_collapsed: HashSet::new(),
            split_layout: initial_split,
            tree_width: initial_tree_w,
            inspector_height: initial_insp_h,
            inspector_width: initial_insp_w,
            col_widths: ColumnWidths::default(),
            active_drag: None,
            pending_breakpoints: Vec::new(),
            active_bp_idx: 0,
            breakpoint_open: false,
            bp_status_input,
            bp_headers_input,
            bp_body_input,
            bp_loaded_id: None,
            page: initial_page,
            focus,
            traffic_scroll: UniformListScrollHandle::new(),
            traffic_columns: ScrollHandle::new(),
            search,
            compose_method: "GET".into(),
            compose_url,
            compose_headers,
            compose_body,
            compose_sending: false,
            compose_last_id: initial_compose_last,
            rules_show_toml: false,
            rule_editor: None,
            import_open: false,
            import_input,
            repeat_request: None,
            repeat_iter_input,
            repeat_conc_input,
            repeat_delay_input,
            repeat_stats: None,
            start: start::StartState::default(),
            mcp_status: initial_mcp,
            settings_tab: initial_settings_tab,
            glass_slider,
            detected_proxies,
            upstream_input,
            ssl_bypass_input,
            shell_kind: if cfg!(windows) {
                ShellKind::PowerShell
            } else {
                ShellKind::Posix
            },
            compare_selected_idx: None,
            notice: None,
            demo_breakpoint_seq: 9_000_000,
        }
    }

    fn flush_traffic(&mut self, cx: &mut Context<Self>) {
        if !self.finish_check(cx) {
            self.rebuild_filter(cx);
        }
        self.sync_mcp_snapshot();
    }

    fn handle_worker_event(&mut self, event: WorkerEvent, cx: &mut Context<Self>) {
        match event {
            WorkerEvent::RecoveryRequired => self.recover_on_launch(cx),
            WorkerEvent::Status(mut status) => {
                let changed = self.proxy_status.listening != status.listening
                    || self.proxy_status.addr != status.addr;
                // A status snapshot may predate the user's latest pause.
                status.recording = self.recording.load(std::sync::atomic::Ordering::Acquire);
                self.proxy_status = status;
                if changed {
                    self.start.status.effective = false;
                    self.refresh_setup(cx);
                }
            }
            WorkerEvent::Setup(action, status, error) => {
                self.setup_finished(action, status, error, cx)
            }
            WorkerEvent::CaptureChecked(attempt, result) => {
                self.capture_checked(attempt, result, cx)
            }
            WorkerEvent::BrowserState(open, error) => self.browser_state(open, error, cx),
            WorkerEvent::McpStatus(status) => {
                self.mcp_status = status;
                if self.mcp_status.running {
                    self.sync_mcp_snapshot();
                }
            }
            WorkerEvent::Exchange(ex) => {
                self.observe_capture(&ex);
                self.store.upsert(*ex);
            }
            WorkerEvent::ComposeResult(ex) => {
                let id = ex.id;
                let status_label = ex
                    .status
                    .map(|s| format!("HTTP {s}"))
                    .unwrap_or_else(|| i18n::t("compose.request_error").into());
                self.compose_sending = false;
                self.compose_last_id = Some(id);
                self.store.upsert(*ex);
                self.rebuild_filter(cx);
                self.sync_mcp_snapshot();
                self.notify_toast(
                    i18n::tf("compose.finished", &[("status", &status_label)]),
                    NoticeKind::Success,
                    cx,
                );
            }
            WorkerEvent::RepeatProgress(stats) => {
                let finished = stats.done;
                let summary = finished.then(|| {
                    i18n::tf(
                        "modal.repeat.summary",
                        &[
                            ("success", &stats.succeeded.to_string()),
                            ("total", &stats.total.to_string()),
                            ("avg", &jetman_core::format_duration(stats.avg_ms)),
                        ],
                    )
                });
                self.repeat_stats = Some(stats);
                if let Some(summary) = summary {
                    self.notify_toast(summary, NoticeKind::Success, cx);
                }
            }
            WorkerEvent::BreakpointHit(bp) => {
                let label = format!("Breakpoint hit: {} ({})", bp.rule_name, bp.url);
                self.pending_breakpoints.push(*bp);
                self.breakpoint_open = true;
                self.notify_toast(label, NoticeKind::Info, cx);
            }
            WorkerEvent::ProposedRule(rule) => {
                let name = rule.name.clone();
                self.rules.rules.insert(0, *rule);
                let _ = save_rules(&self.root, &self.rules);
                self.sync_mcp_snapshot();
                self.notify_toast(
                    format!("AI Agent proposed disabled mock rule `{name}` — review in Rules"),
                    NoticeKind::Info,
                    cx,
                );
            }
            WorkerEvent::Log(msg) => {
                self.notify_toast(msg, NoticeKind::Info, cx);
            }
            WorkerEvent::Error(err) => {
                self.notify_toast(err, NoticeKind::Error, cx);
            }
        }
    }

    pub fn rebuild_filter(&mut self, cx: &App) {
        let query = FilterQuery::parse(&self.search.read(cx).value());
        let ids = self.store.filtered_sorted_ids_with_facets(
            self.selected_app.as_deref(),
            self.domain_filter == DomainFilter::Pinned,
            self.domain_filter == DomainFilter::Mutated,
            &query,
            &self.facet_filter,
            &self.sort_keys,
        );
        // A new filter, a live status update, or eviction can all hide the
        // inspected exchange. Never let actions target an invisible request.
        let selection = filters::visible_selection(self.selected_id, &ids);
        if self.selected_id != selection {
            self.selected_id = selection;
            self.json_collapsed.clear();
        }
        self.filtered_ids = Arc::new(ids);
    }

    fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.rebuild_filter(cx);
        if let Some(row) = self
            .selected_id
            .and_then(|selected| self.filtered_ids.iter().position(|&id| id == selected))
        {
            self.traffic_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn clear_traffic(&mut self, cx: &mut Context<Self>) {
        self.repeat_request = None;
        self.store.clear();
        self.rebuild_filter(cx);
        self.sync_mcp_snapshot();
        cx.notify();
    }

    fn select_tree_host(&mut self, host: &str, multi: bool, cx: &mut Context<Self>) {
        if multi {
            self.facet_filter.toggle_host(host);
        } else {
            self.facet_filter.set_single_or_toggle_host(host);
        }
        self.filters_changed(cx);
    }

    fn clear_all_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.facet_filter.clear();
        self.selected_app = None;
        self.domain_filter = DomainFilter::All;
        self.search.update(cx, |s, cx| s.set_value("", w, cx));
        self.filters_changed(cx);
    }

    pub fn sync_breakpoint_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(bp) = self
            .pending_breakpoints
            .get(
                self.active_bp_idx
                    .min(self.pending_breakpoints.len().saturating_sub(1)),
            )
            .cloned()
        else {
            self.bp_loaded_id = None;
            return;
        };
        if self.bp_loaded_id == Some(bp.id) {
            return;
        }
        self.bp_loaded_id = Some(bp.id);
        let status_str = bp.status.map(|s| s.to_string()).unwrap_or_default();
        let headers_str = bp
            .headers
            .iter()
            .map(|h| format!("{}: {}", h.name, h.value))
            .collect::<Vec<_>>()
            .join("\n");
        self.bp_status_input
            .update(cx, |s, cx| s.set_value(status_str, w, cx));
        self.bp_headers_input
            .update(cx, |s, cx| s.set_value(headers_str, w, cx));
        self.bp_body_input
            .update(cx, |s, cx| s.set_value(bp.body, w, cx));
    }

    pub fn select_breakpoint_idx(&mut self, idx: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.active_bp_idx = idx;
        self.bp_loaded_id = None;
        self.sync_breakpoint_editor(w, cx);
        cx.notify();
    }

    pub fn resolve_breakpoint(
        &mut self,
        bp_id: u64,
        decision: BreakpointDecision,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_demo = bp_id >= 9_000_000;
        if let Some(pos) = self.pending_breakpoints.iter().position(|b| b.id == bp_id) {
            let bp = self.pending_breakpoints.remove(pos);
            if !is_demo {
                let _ = self.worker_tx.try_send(WorkerCommand::Proxy(
                    ProxyCommand::ResolveBreakpoint {
                        id: bp_id,
                        decision: decision.clone(),
                    },
                ));
            } else if let BreakpointDecision::Continue {
                status,
                headers,
                body,
            } = decision
                && let Some(mut ex) = self.store.get(bp.exchange_id).cloned()
            {
                let old_status = ex.status.unwrap_or(200);
                let new_status = status.unwrap_or(old_status);
                ex.status = Some(new_status);
                ex.response_headers = headers;
                ex.response_body = BodyData::from_bytes(body.as_bytes().to_vec(), None);
                ex.mutations.push(MutationStep {
                    rule_name: bp.rule_name,
                    action: "Breakpoint".into(),
                    phase: bp.phase,
                    summary: format!(
                        "Edited in-flight at Breakpoint (HTTP {old_status} → {new_status})"
                    ),
                    before: Some(bp.body),
                    after: Some(body),
                });
                self.store.upsert(ex);
                self.rebuild_filter(cx);
            }
        }
        if self.pending_breakpoints.is_empty() {
            self.breakpoint_open = false;
            self.bp_loaded_id = None;
        } else {
            self.active_bp_idx = self
                .active_bp_idx
                .min(self.pending_breakpoints.len().saturating_sub(1));
            self.bp_loaded_id = None;
            self.sync_breakpoint_editor(w, cx);
        }
        self.notify_toast("Breakpoint resumed", NoticeKind::Success, cx);
    }

    pub fn execute_edited_breakpoint(
        &mut self,
        bp_id: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = self
            .bp_status_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .ok();
        let raw_headers = self.bp_headers_input.read(cx).value().to_string();
        let headers: Vec<HeaderEntry> = raw_headers
            .lines()
            .filter_map(|line| {
                let (k, v) = line.split_once(':')?;
                let k = k.trim();
                if k.is_empty() {
                    None
                } else {
                    Some(HeaderEntry::new(k, v.trim()))
                }
            })
            .collect();
        let body = self.bp_body_input.read(cx).value().to_string();
        self.resolve_breakpoint(
            bp_id,
            BreakpointDecision::Continue {
                status,
                headers,
                body,
            },
            w,
            cx,
        );
    }

    pub fn add_breakpoint_for_selected(&mut self, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)).cloned() else {
            return;
        };
        let rule_name = format!("Breakpoint {} {}", ex.method, ex.path);
        self.rules.rules.insert(
            0,
            Rule {
                name: rule_name.clone(),
                enabled: true,
                host: Some(ex.host),
                path: Some(ex.path),
                method: Some(ex.method),
                action: RuleAction::Breakpoint {
                    request: true,
                    response: true,
                },
            },
        );
        let _ = save_rules(&self.root, &self.rules);
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::UpdateRules(
                self.rules.clone(),
            )));
        self.notify_toast(
            format!("Enabled live Breakpoint: {rule_name}"),
            NoticeKind::Success,
            cx,
        );
    }

    /// Triggers an interactive preview Breakpoint using the currently selected exchange
    /// (or a demo checkout payload) so you can try live Breakpoint editing immediately.
    pub fn trigger_demo_breakpoint(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.demo_breakpoint_seq += 1;
        let demo_bp_id = self.demo_breakpoint_seq;
        let selected = self.selected_id.and_then(|id| self.store.get(id)).cloned();
        let bp = if let Some(ex) = selected {
            PendingBreakpoint {
                id: demo_bp_id,
                exchange_id: ex.id,
                rule_name: format!("Breakpoint {}", ex.path),
                phase: MutationPhase::Response,
                method: ex.method.clone(),
                url: ex.url(),
                status: ex.status.or(Some(200)),
                headers: ex.response_headers.clone(),
                body: ex
                    .pretty_response_json()
                    .or_else(|| ex.response_body.decoded_text())
                    .unwrap_or_default(),
            }
        } else {
            PendingBreakpoint {
                id: demo_bp_id,
                exchange_id: 0,
                rule_name: "Breakpoint Checkout API".into(),
                phase: MutationPhase::Response,
                method: "POST".into(),
                url: "https://api.shop.dev/v1/checkout".into(),
                status: Some(200),
                headers: vec![HeaderEntry::new("content-type", "application/json")],
                body: "{\n  \"ok\": true,\n  \"total_cents\": 4900,\n  \"beta_checkout\": false\n}"
                    .into(),
            }
        };
        self.pending_breakpoints.push(bp);
        self.active_bp_idx = self.pending_breakpoints.len() - 1;
        self.breakpoint_open = true;
        self.bp_loaded_id = None;
        self.sync_breakpoint_editor(w, cx);
        cx.notify();
    }

    pub fn toggle_json_fold(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.json_collapsed.remove(path) {
            self.json_collapsed.insert(path.to_string());
        }
        cx.notify();
    }

    pub fn expand_all_json(&mut self, cx: &mut Context<Self>) {
        self.json_collapsed.clear();
        cx.notify();
    }

    pub fn collapse_all_json(&mut self, value: &serde_json::Value, cx: &mut Context<Self>) {
        self.json_collapsed.clear();
        json_view::collect_collapsible_paths(value, "$", &mut self.json_collapsed);
        cx.notify();
    }

    pub fn toggle_allow_lan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.start.browser_busy() {
            self.notify_toast(i18n::t("start.close_before_lan"), NoticeKind::Info, cx);
            return;
        }
        if self.start.proxy_busy()
            || self.start.status.owned_service.is_some()
            || self.start.status.pending_recovery
        {
            self.notify_toast(i18n::t("start.restore_before_lan"), NoticeKind::Info, cx);
            return;
        }
        let next = !self.prefs.allow_lan;
        if next {
            self.prepare_capture(w, cx);
        }
        self.prefs.allow_lan = next;
        self.save_prefs();
        self.lan_ip = detect_lan_ipv4();
        let _ = self.worker_tx.try_send(WorkerCommand::Rebind {
            port: self.prefs.proxy_port,
            allow_lan: next,
        });
        self.notify_toast(i18n::t("mobile.guide.requested"), NoticeKind::Info, cx);
    }

    pub fn toggle_sort(&mut self, col: SortColumn, multi: bool, cx: &mut Context<Self>) {
        if multi {
            if let Some(pos) = self.sort_keys.iter().position(|k| k.column == col) {
                self.sort_keys[pos].order = self.sort_keys[pos].order.flip();
            } else {
                if self.sort_keys.len() >= 3 {
                    self.sort_keys.pop();
                }
                self.sort_keys.push(SortSpec::new(col, col.default_order()));
            }
        } else if self.sort_keys.len() == 1 && self.sort_keys[0].column == col {
            self.sort_keys[0].order = self.sort_keys[0].order.flip();
        } else {
            self.sort_keys = vec![SortSpec::new(col, col.default_order())];
        }
        self.rebuild_filter(cx);
        cx.notify();
    }

    pub fn set_sort_preset(&mut self, primary: SortColumn, cx: &mut Context<Self>) {
        if self.sort_keys.first().is_some_and(|k| k.column == primary) {
            self.sort_keys[0].order = self.sort_keys[0].order.flip();
        } else {
            self.sort_keys = vec![SortSpec::new(primary, primary.default_order())];
        }
        self.rebuild_filter(cx);
        cx.notify();
    }

    pub fn reset_sort(&mut self, cx: &mut Context<Self>) {
        self.sort_keys = vec![SortSpec::new(SortColumn::Started, SortOrder::Desc)];
        self.rebuild_filter(cx);
        cx.notify();
    }

    pub fn notify_toast(
        &mut self,
        message: impl Into<String>,
        kind: NoticeKind,
        cx: &mut Context<Self>,
    ) {
        let dur = match kind {
            NoticeKind::Success => Duration::from_secs(3),
            NoticeKind::Info => Duration::from_secs(4),
            NoticeKind::Error => Duration::from_secs(6),
        };
        let until = Instant::now() + dur;
        self.notice = Some(Notice {
            message: message.into(),
            kind,
            until,
        });
        cx.notify();
        cx.spawn(async move |entity, cx| {
            cx.background_executor().timer(dur).await;
            let _ = entity.update(cx, |app, cx| {
                if app
                    .notice
                    .as_ref()
                    .is_some_and(|n| Instant::now() >= n.until)
                {
                    app.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_prefs(&self) {
        let _ = self.prefs.save(&self.root);
    }

    pub fn persist_layout(&mut self) {
        self.prefs.split_right = self.split_layout == SplitLayout::Right;
        self.prefs.tree_width = self.tree_width;
        self.prefs.inspector_height = self.inspector_height;
        self.prefs.inspector_width = self.inspector_width;
        self.save_prefs();
    }

    pub fn sync_mcp_snapshot(&self) {
        if !self.mcp_status.running {
            return;
        }
        let snap = McpSnapshot {
            exchanges: self.store.all().iter().cloned().collect(),
            baseline: self.store.baseline().to_vec(),
            rules: self.rules.clone(),
        };
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::SyncMcpSnapshot(snap));
    }

    pub fn toggle_mcp_server(&mut self, cx: &mut Context<Self>) {
        let next = !self.prefs.mcp_enabled;
        self.prefs.mcp_enabled = next;
        self.save_prefs();
        let _ = self.worker_tx.try_send(WorkerCommand::SetMcp {
            enabled: next,
            port: self.prefs.mcp_port,
        });
        self.notify_toast(
            if next {
                format!(
                    "Starting local redacted MCP Server on 127.0.0.1:{}/mcp",
                    self.prefs.mcp_port
                )
            } else {
                "Local MCP Server stopped".into()
            },
            NoticeKind::Info,
            cx,
        );
    }

    pub fn open_new_rule_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let blank = Rule {
            name: String::new(),
            enabled: true,
            host: None,
            path: None,
            method: None,
            action: RuleAction::MapLocal {
                status: 200,
                content_type: "application/json; charset=utf-8".into(),
                body: "{\n  \"ok\": true\n}".into(),
                file_path: None,
            },
        };
        self.rule_editor = Some(rule_editor::RuleEditorState::from_rule(None, &blank, w, cx));
        cx.notify();
    }

    pub fn open_edit_rule_editor(&mut self, idx: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(rule) = self.rules.rules.get(idx).cloned() {
            self.rule_editor = Some(rule_editor::RuleEditorState::from_rule(
                Some(idx),
                &rule,
                w,
                cx,
            ));
            cx.notify();
        }
    }

    pub fn open_map_local_for_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)).cloned() else {
            return;
        };
        let body = ex
            .pretty_response_json()
            .or_else(|| ex.response_body.decoded_text())
            .unwrap_or_else(|| "{}".into());
        let rule = Rule {
            name: format!("Mock {} {}", ex.method, ex.path),
            enabled: true,
            host: Some(ex.host.clone()),
            path: Some(ex.path.clone()),
            method: Some(ex.method.clone()),
            action: RuleAction::MapLocal {
                status: ex.status.unwrap_or(200),
                content_type: ex
                    .content_type()
                    .unwrap_or("application/json; charset=utf-8")
                    .to_string(),
                body,
                file_path: None,
            },
        };
        self.rule_editor = Some(rule_editor::RuleEditorState::from_rule(None, &rule, w, cx));
        cx.notify();
    }

    pub fn save_rule_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.rule_editor.take() else {
            return;
        };
        let rule = ed.build_rule(cx);
        let label = rule.name.clone();
        if let Some(idx) = ed.editing_index
            && idx < self.rules.rules.len()
        {
            self.rules.rules[idx] = rule;
        } else {
            self.rules.rules.insert(0, rule);
        }
        let _ = save_rules(&self.root, &self.rules);
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::UpdateRules(
                self.rules.clone(),
            )));
        self.sync_mcp_snapshot();
        self.notify_toast(format!("Saved rule `{label}`"), NoticeKind::Success, cx);
    }

    pub fn delete_rule(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.rules.rules.len() {
            let removed = self.rules.rules.remove(idx);
            let _ = save_rules(&self.root, &self.rules);
            let _ = self
                .worker_tx
                .try_send(WorkerCommand::Proxy(ProxyCommand::UpdateRules(
                    self.rules.clone(),
                )));
            self.sync_mcp_snapshot();
            self.notify_toast(
                format!("Deleted rule `{}`", removed.name),
                NoticeKind::Info,
                cx,
            );
        }
    }

    pub fn submit_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let raw = self.import_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            self.notify_toast(
                "Paste HAR 1.2 JSON or a cURL command first",
                NoticeKind::Error,
                cx,
            );
            return;
        }
        if raw.starts_with('{') {
            match append_har(&mut self.store, &raw) {
                Ok((count, first_id)) => {
                    if let Some(id) = first_id {
                        self.selected_id = Some(id);
                    }
                    self.import_open = false;
                    self.page = Page::Traffic;
                    self.rebuild_filter(cx);
                    self.sync_mcp_snapshot();
                    self.notify_toast(
                        format!("Imported {count} exchanges from HAR 1.2"),
                        NoticeKind::Success,
                        cx,
                    );
                }
                Err(err) => {
                    self.notify_toast(format!("HAR import error: {err}"), NoticeKind::Error, cx);
                }
            }
        } else {
            match parse_curl(&raw) {
                Ok(parsed) => {
                    self.compose_method = parsed.method;
                    let hdr_str = parsed
                        .headers
                        .iter()
                        .map(|h| format!("{}: {}", h.name, h.value))
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.compose_url
                        .update(cx, |s, cx| s.set_value(parsed.url, w, cx));
                    self.compose_headers
                        .update(cx, |s, cx| s.set_value(hdr_str, w, cx));
                    self.compose_body
                        .update(cx, |s, cx| s.set_value(parsed.body, w, cx));
                    self.import_open = false;
                    self.page = Page::Compose;
                    self.notify_toast(
                        "Imported cURL command into Compose — ready to send",
                        NoticeKind::Success,
                        cx,
                    );
                }
                Err(err) => {
                    self.notify_toast(format!("cURL parse error: {err}"), NoticeKind::Error, cx);
                }
            }
        }
    }

    pub fn apply_appearance(
        &mut self,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.appearance = appearance;
        self.save_prefs();
        theme::apply(Palette::new(&self.prefs, w.appearance()), cx);
        cx.notify();
    }

    pub fn apply_language(&mut self, tag: String, w: &mut Window, cx: &mut Context<Self>) {
        self.prefs.language = tag;
        self.save_prefs();
        i18n::activate(&self.prefs.language, cx);
        self.search.update(cx, |s, cx| {
            s.set_placeholder(i18n::t("header.search_placeholder"), w, cx)
        });
        self.host_search.update(cx, |s, cx| {
            s.set_placeholder(i18n::t("filter.search_hosts"), w, cx)
        });
        cx.notify();
    }

    pub fn apply_design_theme(
        &mut self,
        design: DesignTheme,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.design_theme = design;
        self.save_prefs();
        theme::apply(Palette::new(&self.prefs, w.appearance()), cx);
        cx.notify();
    }

    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let next = !self.proxy_status.recording;
        self.recording
            .store(next, std::sync::atomic::Ordering::Release);
        self.proxy_status.recording = next;
        self.notify_toast(
            if next {
                i18n::t("header.recording")
            } else {
                i18n::t("header.paused")
            },
            NoticeKind::Info,
            cx,
        );
    }

    pub fn toggle_ssl_decrypt(&mut self, cx: &mut Context<Self>) {
        let next = !self.proxy_status.ssl_decrypt_all;
        // A device or a dedicated browser can trust our CA independently of macOS.
        self.start.tls_selected = true;
        self.prefs.ssl_decrypt_all = next;
        self.proxy_status.ssl_decrypt_all = next;
        self.save_prefs();
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::SetSslDecryptAll(next)));
        self.notify_toast(
            if next {
                i18n::t("status.tls_decrypt")
            } else {
                i18n::t("status.tls_tunnel")
            },
            NoticeKind::Info,
            cx,
        );
    }

    pub fn set_upstream_proxy(&mut self, value: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.start.proxy_busy() || self.start.status.owned_service.is_some() {
            self.notify_toast(i18n::t("start.upstream_locked"), NoticeKind::Info, cx);
            return;
        }
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty()
            && jetman_proxy::ProxyEndpoint::for_listener(&trimmed, self.proxy_status.addr.port())
                .is_err()
        {
            self.notify_toast(i18n::t("settings.proxy.invalid"), NoticeKind::Error, cx);
            return;
        }
        self.prefs.upstream_proxy = trimmed.clone();
        self.save_prefs();
        self.upstream_input
            .update(cx, |s, cx| s.set_value(trimmed.clone(), w, cx));
        let opt = (!trimmed.is_empty()).then_some(trimmed.clone());
        self.proxy_status.upstream_proxy = opt.clone();
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::SetUpstream(opt)));
        let msg = i18n::t(if trimmed.is_empty() {
            "settings.proxy.direct"
        } else {
            "settings.proxy.upstream_applied"
        });
        self.notify_toast(msg, NoticeKind::Success, cx);
    }

    pub fn toggle_rule(&mut self, idx: usize, cx: &mut Context<Self>) {
        let info = self.rules.rules.get_mut(idx).map(|rule| {
            rule.enabled = !rule.enabled;
            (rule.name.clone(), rule.enabled)
        });
        if let Some((name, enabled)) = info {
            let _ = save_rules(&self.root, &self.rules);
            let _ = self
                .worker_tx
                .try_send(WorkerCommand::Proxy(ProxyCommand::UpdateRules(
                    self.rules.clone(),
                )));
            self.notify_toast(
                format!("{name}: {}", if enabled { "enabled" } else { "disabled" }),
                NoticeKind::Info,
                cx,
            );
        }
    }

    pub fn reload_rules_from_disk(&mut self, cx: &mut Context<Self>) {
        self.rules = load_or_init_rules(&self.root);
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::UpdateRules(
                self.rules.clone(),
            )));
        self.notify_toast(
            format!(
                "Loaded {} rules from {}",
                self.rules.rules.len(),
                rules_file_path(&self.root).display()
            ),
            NoticeKind::Success,
            cx,
        );
    }

    pub fn copy_targeted_shell_env(&mut self, cx: &mut Context<Self>) {
        let snippet =
            targeted_capture_snippet(&self.loopback_addr(), &self.ca_cert_path, self.shell_kind);
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        self.notify_toast(i18n::t("header.env_copied"), NoticeKind::Success, cx);
    }

    pub fn copy_selected_curl(&mut self, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            return;
        };
        let policy = if self.prefs.redact_exports {
            RedactionPolicy::default()
        } else {
            RedactionPolicy::none()
        };
        let curl = to_curl(ex, &policy);
        cx.write_to_clipboard(ClipboardItem::new_string(curl));
        self.notify_toast(
            if self.prefs.redact_exports {
                i18n::t("inspector.copied_redacted")
            } else {
                i18n::t("inspector.copied_raw")
            },
            NoticeKind::Success,
            cx,
        );
    }

    pub fn copy_session_har(&mut self, cx: &mut Context<Self>) {
        let list: Vec<HttpExchange> = self.store.all().iter().cloned().collect();
        if list.is_empty() {
            return;
        }
        let policy = if self.prefs.redact_exports {
            RedactionPolicy::default()
        } else {
            RedactionPolicy::none()
        };
        let har = to_har(&list, &policy);
        cx.write_to_clipboard(ClipboardItem::new_string(har));
        self.notify_toast(
            i18n::tf(
                "inspector.copied_har",
                &[("count", &list.len().to_string())],
            ),
            NoticeKind::Success,
            cx,
        );
    }

    pub fn copy_selected_fetch(&mut self, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            return;
        };
        let policy = if self.prefs.redact_exports {
            RedactionPolicy::default()
        } else {
            RedactionPolicy::none()
        };
        let snippet = to_fetch_js(ex, &policy);
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        self.notify_toast(i18n::t("inspector.copied_fetch"), NoticeKind::Success, cx);
    }

    pub fn copy_selected_python(&mut self, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            return;
        };
        let policy = if self.prefs.redact_exports {
            RedactionPolicy::default()
        } else {
            RedactionPolicy::none()
        };
        let snippet = to_python_requests(ex, &policy);
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        self.notify_toast(i18n::t("inspector.copied_python"), NoticeKind::Success, cx);
    }

    pub fn repeat_selected(&mut self, cx: &mut Context<Self>) {
        if self.repeat_request.is_some() {
            return;
        }
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            self.notify_toast(i18n::t("modal.repeat.select_first"), NoticeKind::Info, cx);
            return;
        };
        let Some(request) =
            repeat_modal::request_snapshot(ex, self.proxy_status.upstream_proxy.as_deref())
        else {
            self.notify_toast(i18n::t("modal.repeat.tunnel"), NoticeKind::Info, cx);
            return;
        };
        let label = i18n::tf(
            "modal.repeat.replaying",
            &[("method", &ex.method), ("path", &ex.path)],
        );
        let _ = self.worker_tx.try_send(WorkerCommand::SendCompose(request));
        self.notify_toast(label, NoticeKind::Info, cx);
    }

    pub fn is_host_ssl_bypassed(&self, host: &str) -> bool {
        let h = host.to_ascii_lowercase();
        self.prefs.ssl_bypass_hosts.iter().any(|p| {
            let pat = p.trim().to_ascii_lowercase();
            if let Some(suf) = pat.strip_prefix("*.") {
                h == suf || h.ends_with(&format!(".{suf}"))
            } else {
                h == pat
            }
        })
    }

    pub fn add_ssl_bypass_host(&mut self, pattern: String, cx: &mut Context<Self>) {
        let clean = pattern.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        if self
            .prefs
            .ssl_bypass_hosts
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&clean))
        {
            self.notify_toast(
                format!("`{clean}` is already in SSL Bypass"),
                NoticeKind::Info,
                cx,
            );
            return;
        }
        self.prefs.ssl_bypass_hosts.push(clean.clone());
        self.save_prefs();
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::SetSslBypassHosts(
                self.prefs.ssl_bypass_hosts.clone(),
            )));
        self.notify_toast(
            format!("Added `{clean}` to SSL Bypass (TLS passthrough)"),
            NoticeKind::Success,
            cx,
        );
    }

    pub fn remove_ssl_bypass_host(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.prefs.ssl_bypass_hosts.len() {
            let removed = self.prefs.ssl_bypass_hosts.remove(idx);
            self.save_prefs();
            let _ = self
                .worker_tx
                .try_send(WorkerCommand::Proxy(ProxyCommand::SetSslBypassHosts(
                    self.prefs.ssl_bypass_hosts.clone(),
                )));
            self.notify_toast(
                format!("Removed `{removed}` from SSL Bypass"),
                NoticeKind::Info,
                cx,
            );
        }
    }

    pub fn set_network_profile(&mut self, profile: NetworkProfile, cx: &mut Context<Self>) {
        self.prefs.network_profile = profile;
        let cfg = profile.config();
        self.proxy_status.throttle = cfg.clone();
        self.save_prefs();
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::Proxy(ProxyCommand::SetThrottle(cfg)));
        self.notify_toast(
            i18n::tf(
                "network.changed",
                &[("profile", &profile_description(profile))],
            ),
            NoticeKind::Info,
            cx,
        );
    }

    pub fn cycle_network_profile(&mut self, cx: &mut Context<Self>) {
        let next = self.prefs.network_profile.next();
        self.set_network_profile(next, cx);
    }

    pub fn open_repeat_advanced(&mut self, cx: &mut Context<Self>) {
        if self.repeat_request.is_some() {
            return;
        }
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            self.notify_toast(i18n::t("modal.repeat.select_first"), NoticeKind::Info, cx);
            return;
        };
        self.repeat_request =
            repeat_modal::request_snapshot(ex, self.proxy_status.upstream_proxy.as_deref());
        if self.repeat_request.is_none() {
            self.notify_toast(i18n::t("modal.repeat.tunnel"), NoticeKind::Info, cx);
            return;
        }
        self.repeat_stats = None;
        cx.notify();
    }

    pub fn start_repeat_batch(&mut self, cx: &mut Context<Self>) {
        if self.repeat_stats.as_ref().is_some_and(|s| !s.done) {
            return;
        }
        let Some(request) = self.repeat_request.clone() else {
            return;
        };
        let iterations = self
            .repeat_iter_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(10)
            .clamp(1, 500);
        let concurrency = self
            .repeat_conc_input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(3)
            .clamp(1, 50);
        let delay_ms = self
            .repeat_delay_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
            .unwrap_or(0)
            .min(5000);

        let _ = self
            .worker_tx
            .try_send(WorkerCommand::RunRepeatBatch(RepeatBatchConfig {
                request,
                iterations,
                concurrency,
                delay_ms,
            }));
        cx.notify();
    }

    pub fn auto_save_session(&self) {
        if !self.prefs.restore_session {
            return;
        }
        let archive = self.store.export_archive(500);
        if let Ok(json) = archive.to_json_pretty() {
            let _ = std::fs::create_dir_all(&self.root);
            let _ = std::fs::write(session_file_path(&self.root), json);
        }
    }

    pub fn open_session_file_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open JetMan Session (.jman) or HAR 1.2 (.har)".into()),
        });
        cx.spawn(async move |entity, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let content = std::fs::read_to_string(&path);
            let _ = entity.update(cx, |app, cx| match content {
                Ok(raw) => {
                    if SessionArchive::looks_like_jman(&raw) {
                        match SessionArchive::from_json(&raw) {
                            Ok(arch) => {
                                let count = merge_session(&mut app.store, arch);
                                app.page = Page::Traffic;
                                app.rebuild_filter(cx);
                                app.auto_save_session();
                                app.sync_mcp_snapshot();
                                app.notify_toast(
                                    format!("Loaded {count} exchanges from {}", path.display()),
                                    NoticeKind::Success,
                                    cx,
                                );
                            }
                            Err(err) => {
                                app.notify_toast(
                                    format!("Invalid .jman session: {err}"),
                                    NoticeKind::Error,
                                    cx,
                                );
                            }
                        }
                    } else {
                        match append_har(&mut app.store, &raw) {
                            Ok((count, _)) => {
                                app.page = Page::Traffic;
                                app.rebuild_filter(cx);
                                app.auto_save_session();
                                app.sync_mcp_snapshot();
                                app.notify_toast(
                                    format!(
                                        "Imported {count} exchanges from HAR {}",
                                        path.display()
                                    ),
                                    NoticeKind::Success,
                                    cx,
                                );
                            }
                            Err(err) => {
                                app.notify_toast(
                                    format!("Unsupported session file: {err}"),
                                    NoticeKind::Error,
                                    cx,
                                );
                            }
                        }
                    }
                }
                Err(err) => {
                    app.notify_toast(format!("Read error: {err}"), NoticeKind::Error, cx);
                }
            });
        })
        .detach();
    }

    pub fn save_session_file_dialog(&mut self, as_har: bool, cx: &mut Context<Self>) {
        let suggested = if as_har {
            "jetman-session.har"
        } else {
            "jetman-session.jman"
        };
        let payload = if as_har {
            let list: Vec<HttpExchange> = self.store.all().iter().cloned().collect();
            let policy = if self.prefs.redact_exports {
                RedactionPolicy::default()
            } else {
                RedactionPolicy::none()
            };
            to_har(&list, &policy)
        } else {
            match self.store.export_archive(10_000).to_json_pretty() {
                Ok(s) => s,
                Err(err) => {
                    self.notify_toast(format!("Serialize error: {err}"), NoticeKind::Error, cx);
                    return;
                }
            }
        };
        let dir = dirs_default_save_dir(&self.root);
        let rx = cx.prompt_for_new_path(&dir, Some(suggested));
        cx.spawn(async move |entity, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let res = std::fs::write(&path, payload);
            let _ = entity.update(cx, |app, cx| match res {
                Ok(()) => app.notify_toast(
                    format!("Saved session to {}", path.display()),
                    NoticeKind::Success,
                    cx,
                ),
                Err(err) => {
                    app.notify_toast(format!("Save failed: {err}"), NoticeKind::Error, cx);
                }
            });
        })
        .detach();
    }

    pub fn save_body_to_file_dialog(
        &mut self,
        bytes: Vec<u8>,
        suggested_name: String,
        cx: &mut Context<Self>,
    ) {
        let dir = dirs_default_save_dir(&self.root);
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested_name));
        cx.spawn(async move |entity, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let len = bytes.len();
            let res = std::fs::write(&path, bytes);
            let _ = entity.update(cx, |app, cx| match res {
                Ok(()) => app.notify_toast(
                    format!(
                        "Saved {} to {}",
                        jetman_core::format_bytes(len),
                        path.display()
                    ),
                    NoticeKind::Success,
                    cx,
                ),
                Err(err) => {
                    app.notify_toast(format!("Save body failed: {err}"), NoticeKind::Error, cx);
                }
            });
        })
        .detach();
    }

    pub fn open_selected_in_compose(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)).cloned() else {
            return;
        };
        self.compose_method = ex.method.clone();
        let url = ex.url();
        let headers_txt: String = ex
            .request_headers
            .iter()
            .filter(|h| {
                !h.name.eq_ignore_ascii_case("host")
                    && !h.name.eq_ignore_ascii_case("content-length")
            })
            .map(|h| format!("{}: {}", h.name, h.value))
            .collect::<Vec<_>>()
            .join("\n");
        let body_txt = ex.request_body.decoded_text().unwrap_or_default();

        self.compose_url.update(cx, |s, cx| s.set_value(url, w, cx));
        self.compose_headers
            .update(cx, |s, cx| s.set_value(headers_txt, w, cx));
        self.compose_body
            .update(cx, |s, cx| s.set_value(body_txt, w, cx));
        self.page = Page::Compose;
        cx.notify();
    }

    pub fn send_compose(&mut self, cx: &mut Context<Self>) {
        if self.compose_sending {
            return;
        }
        let url = self.compose_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.notify_toast("Enter a target URL first", NoticeKind::Error, cx);
            return;
        }
        let raw_headers = self.compose_headers.read(cx).value().to_string();
        let headers: Vec<HeaderEntry> = raw_headers
            .lines()
            .filter_map(|line| {
                let (k, v) = line.split_once(':')?;
                let k = k.trim();
                if k.is_empty() {
                    None
                } else {
                    Some(HeaderEntry::new(k, v.trim()))
                }
            })
            .collect();
        let body = self.compose_body.read(cx).value().to_string();
        self.compose_sending = true;
        let _ = self
            .worker_tx
            .try_send(WorkerCommand::SendCompose(ComposeRequest {
                method: self.compose_method.clone(),
                url,
                headers,
                body,
                upstream_proxy: self.proxy_status.upstream_proxy.clone(),
            }));
        cx.notify();
    }

    pub fn load_sample_session(&mut self, cx: &mut Context<Self>) {
        let samples = crate::demo::build_sample_session();
        let first_id = samples.get(1).map(|e| e.id);
        for ex in samples {
            self.store.upsert(ex);
        }
        self.selected_id = first_id;
        self.inspector_tab = InspectorTab::Response;
        self.json_collapsed.clear();
        self.rebuild_filter(cx);
        self.sync_mcp_snapshot();
        self.notify_toast(i18n::t("empty.load_sample"), NoticeKind::Success, cx);
    }
}

impl Drop for JetMan {
    fn drop(&mut self) {
        if std::env::var("JETMAN_DEMO").is_err() {
            self.auto_save_session();
        }
    }
}

fn dirs_default_save_dir(fallback: &std::path::Path) -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .or_else(|| u.document_dir())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| fallback.to_path_buf())
}
