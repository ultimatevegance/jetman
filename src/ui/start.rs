//! Guided capture. The listener, OS proxy, and HTTPS trust are independent.
use super::i18n::{t, tf};
use super::*;
use crate::worker::SetupStatus;
use jetman_os::CaptureBrowser;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Local,
    Browser,
}

/// The worker result and proxy exchange are delivered on independent channels.
/// Require both for the same attempt, irrespective of arrival order.
struct CheckTicket {
    kind: Check,
    id: Uuid,
    verified: bool,
    exchange: Option<u64>,
}

impl CheckTicket {
    fn new(kind: Check) -> Self {
        Self {
            kind,
            id: Uuid::new_v4(),
            verified: false,
            exchange: None,
        }
    }

    fn observe(&mut self, ex: &HttpExchange) {
        if ex.completed
            && ex.status == Some(200)
            && ex.error.is_none()
            && ex.method == "GET"
            && ex.host == "jetman.test"
            && ex.url() == jetman_proxy::capture_check_url(self.id)
        {
            self.exchange = Some(ex.id);
        }
    }

    fn confirmed(&self) -> Option<u64> {
        self.exchange.filter(|_| self.verified)
    }
}

pub(super) struct StartState {
    pub(super) status: SetupStatus,
    browser: Option<CaptureBrowser>,
    action: Option<SetupAction>,
    generation: u64,
    refresh_pending: bool,
    quit_requested: Arc<AtomicBool>,
    check: Option<CheckTicket>,
    browser_open: bool,
    pub(super) tls_selected: bool,
    confirm_archive: bool,
    error: Option<String>,
}

impl Default for StartState {
    fn default() -> Self {
        Self {
            status: SetupStatus::default(),
            browser: CaptureBrowser::detect(),
            action: None,
            generation: 0,
            refresh_pending: false,
            quit_requested: Arc::default(),
            check: None,
            browser_open: false,
            tls_selected: false,
            confirm_archive: false,
            error: None,
        }
    }
}

impl StartState {
    fn waiting_to_quit(&self) -> bool {
        self.quit_requested.load(Ordering::Acquire)
    }

    fn needs_cleanup(&self) -> bool {
        self.status.owned_service.is_some()
            || matches!(
                self.action,
                Some(SetupAction::Enable | SetupAction::Restore | SetupAction::Recover)
            )
    }

    fn request_refresh(&mut self) -> bool {
        // A probe may be checking the old listener. Coalesce additional refreshes
        // into one follow-up without overwriting a pending system proxy action.
        if self.action == Some(SetupAction::Refresh) {
            self.refresh_pending = true;
        }
        self.action.is_none()
    }

    fn begin_action(&mut self, action: SetupAction, generation: u64) {
        self.action = Some(action);
        self.generation = generation;
        self.refresh_pending = false;
        self.confirm_archive = false;
        self.error = None;
    }

    pub(super) fn proxy_busy(&self) -> bool {
        self.action.is_some_and(|a| a != SetupAction::Refresh)
    }

    pub(super) fn browser_busy(&self) -> bool {
        self.browser_open
            || self
                .check
                .as_ref()
                .is_some_and(|c| c.kind == Check::Browser)
    }

    fn vpn_managed(&self) -> bool {
        self.status.vpn_managed
            && !self.status.pending_recovery
            && self.status.owned_service.is_none()
            && !self.status.effective
    }

    pub(super) fn proxy_label(&self) -> &'static str {
        t(if self.proxy_busy() {
            self.proxy_progress()
        } else if self.status.pending_recovery {
            "start.recovery"
        } else if self.status.effective {
            "status.sys_proxy_on"
        } else if self.status.owned_service.is_some() {
            "start.inactive"
        } else if self.vpn_managed() {
            "start.vpn"
        } else {
            "status.sys_proxy_off"
        })
    }

    fn proxy_progress(&self) -> &'static str {
        match self.action {
            Some(SetupAction::Enable | SetupAction::Restore | SetupAction::Recover) => {
                "start.authorizing"
            }
            _ => "start.checking",
        }
    }

    pub(super) fn trust_label(&self) -> &'static str {
        t(match self.status.trusted {
            Some(true) => "start.ca_trusted",
            Some(false) => "start.ca_untrusted",
            None => "start.ca_unknown",
        })
    }
}

impl JetMan {
    pub(super) fn recover_on_launch(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Start;
        self.start.status.pending_recovery = true;
        self.setup_action(SetupAction::Recover, cx);
    }

    /// Leave the UI and listener running until restoration has been verified.
    /// The user can cancel a pending quit or retry a failed restore in place.
    pub(super) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.start.needs_cleanup() {
            return true;
        }
        self.page = Page::Start;
        self.start.quit_requested.store(true, Ordering::Release);
        if !self.start.proxy_busy() {
            self.setup_action(SetupAction::Restore, cx);
        }
        cx.notify();
        false
    }

    pub(super) fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.start.confirm_archive = false;
        if matches!(page, Page::Start | Page::Settings) {
            self.refresh_setup(cx);
        }
        cx.notify();
    }

    pub(super) fn loopback_addr(&self) -> String {
        format!("127.0.0.1:{}", self.proxy_status.addr.port())
    }

    pub(super) fn refresh_setup(&mut self, cx: &mut Context<Self>) {
        if self.start.request_refresh() {
            self.start.browser = CaptureBrowser::detect();
            self.setup_action(SetupAction::Refresh, cx);
        }
    }

    fn setup_action(&mut self, action: SetupAction, cx: &mut Context<Self>) {
        if self.start.proxy_busy() {
            return;
        }
        let generation = self.start.generation.wrapping_add(1);
        if self
            .worker_tx
            .try_send(WorkerCommand::Setup(
                action,
                generation,
                self.start.quit_requested.clone(),
            ))
            .is_ok()
        {
            self.start.begin_action(action, generation);
            cx.notify();
        } else {
            self.start.quit_requested.store(false, Ordering::Release);
            self.notify_toast(t("start.unavailable"), NoticeKind::Error, cx);
        }
    }

    pub(super) fn setup_finished(
        &mut self,
        action: SetupAction,
        status: SetupStatus,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.start.generation != status.generation || self.start.action != Some(action) {
            return;
        }
        self.start.action = None;
        if self.start.refresh_pending {
            self.refresh_setup(cx);
            return;
        }
        self.start.status = status;
        if self.start.waiting_to_quit() {
            // An enable can have committed just before the close request.
            // Restore it while the listener is still available.
            if action == SetupAction::Enable && self.start.status.owned_service.is_some() {
                self.setup_action(SetupAction::Restore, cx);
                return;
            }
            if !self.start.needs_cleanup()
                && !self.start.status.pending_recovery
                && (error.is_none() || action == SetupAction::Enable)
            {
                cx.quit();
                return;
            }
            self.start.quit_requested.store(false, Ordering::Release);
        }
        // Cancel Quit can arrive after recovery skipped the bind, but before
        // its read-only status probe completed. Resume through the same guard.
        if self.start.status.listener_deferred {
            self.refresh_setup(cx);
            return;
        }
        if let Some(detail) = error {
            eprintln!("JetMan system proxy: {detail}");
            if action == SetupAction::Enable && self.start.vpn_managed() {
                // A tunnel may have become primary during authorization.
                // Show the current alternatives instead of a generic conflict.
                self.page = Page::Start;
                cx.notify();
                return;
            }
            let message = t(match action {
                _ if self.start.status.authorization_denied => "start.authorization_denied",
                SetupAction::Recover | SetupAction::Archive => "start.recovery_error",
                SetupAction::Restore => "start.restore_error",
                _ if self.start.status.conflict => "start.apps_conflict",
                _ => "start.apps_error",
            });
            self.start.error = Some(message.to_owned());
            if self.page != Page::Start {
                self.notify_toast(message, NoticeKind::Error, cx);
            }
        } else {
            match action {
                SetupAction::Refresh => {}
                SetupAction::Enable if self.start.status.effective => {
                    self.notify_toast(self.system_proxy_hint(), NoticeKind::Success, cx);
                }
                SetupAction::Enable => {
                    self.notify_toast(t("start.apps_error"), NoticeKind::Error, cx);
                }
                SetupAction::Restore => {
                    self.notify_toast(t("start.apps_restored"), NoticeKind::Success, cx);
                }
                SetupAction::Recover | SetupAction::Archive => {
                    self.notify_toast(t("start.recovery_done"), NoticeKind::Success, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn system_proxy_hint(&self) -> String {
        let status = &self.start.status;
        if status.pending_recovery {
            return t("start.recovery_detail").to_owned();
        }
        if let Some(service) = &status.owned_service {
            tf(
                if status.effective {
                    "start.apps_on"
                } else {
                    "start.apps_mismatch"
                },
                &[("service", service)],
            )
        } else if status.effective {
            t("start.apps_external").to_owned()
        } else if self.start.vpn_managed() {
            tf("start.vpn_hint", &[("addr", &self.loopback_addr())])
        } else if let Some(service) = &status.network {
            tf(
                "start.apps_detail",
                &[("service", service), ("addr", &self.loopback_addr())],
            )
        } else {
            tf("start.apps_manual", &[("addr", &self.loopback_addr())])
        }
    }

    // Quick capture must work before importing a CA, including on upgrades
    // with the old decrypt-by-default preference. Leave saved TLS choices alone.
    pub(super) fn prepare_capture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_all_filters(w, cx);
        if !self.proxy_status.recording {
            self.toggle_recording(cx);
        }
        if self.proxy_status.ssl_decrypt_all
            && !self.start.tls_selected
            && self.start.status.trusted != Some(true)
        {
            let _ = self
                .worker_tx
                .try_send(WorkerCommand::Proxy(ProxyCommand::SetSslDecryptAll(false)));
            self.proxy_status.ssl_decrypt_all = false;
            self.notify_toast(t("start.tls_tunnel"), NoticeKind::Info, cx);
        }
    }

    pub(super) fn toggle_system_proxy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.start.proxy_busy() {
            return;
        }
        if self.start.status.owned_service.is_some() {
            self.setup_action(SetupAction::Restore, cx);
        } else if self.start.status.pending_recovery {
            self.navigate(Page::Start, cx);
        } else if !self.proxy_status.listening {
            self.notify_toast(t("start.unavailable"), NoticeKind::Error, cx);
        } else if self.start.status.effective
            || self.start.vpn_managed()
            || self.start.status.network.is_none()
        {
            self.navigate(Page::Start, cx);
        } else {
            self.prepare_capture(w, cx);
            self.setup_action(SetupAction::Enable, cx);
        }
    }

    pub(super) fn test_capture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run_check(Check::Local, w, cx);
    }

    fn run_check(&mut self, kind: Check, w: &mut Window, cx: &mut Context<Self>) {
        if self.start.check.is_some() {
            return;
        }
        if !self.proxy_status.listening {
            self.notify_toast(t("start.unavailable"), NoticeKind::Error, cx);
            return;
        }
        let ticket = CheckTicket::new(kind);
        let attempt = ticket.id;
        let command = match kind {
            Check::Browser => {
                if self.start.browser_open {
                    return;
                }
                let Some(browser) = self.start.browser.clone() else {
                    return;
                };
                self.prepare_capture(w, cx);
                WorkerCommand::LaunchBrowser(browser, attempt, Instant::now() + CHECK_TIMEOUT)
            }
            Check::Local => {
                self.clear_all_filters(w, cx);
                if !self.proxy_status.recording {
                    self.toggle_recording(cx);
                }
                WorkerCommand::CheckCapture(attempt)
            }
        };
        self.start.check = Some(ticket);
        if self.worker_tx.try_send(command).is_err() {
            self.capture_failed(String::new(), cx);
            return;
        }
        cx.notify();
        cx.spawn(async move |entity, cx| {
            cx.background_executor().timer(CHECK_TIMEOUT).await;
            let _ = entity.update(cx, |app, cx| {
                if app.start.check.as_ref().is_some_and(|c| c.id == attempt) {
                    app.capture_failed(String::new(), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn browser_state(
        &mut self,
        open: bool,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.start.browser_open = open;
        if let Some(detail) = error {
            eprintln!("JetMan browser: {detail}");
            self.notify_toast(t("start.browser_quit_error"), NoticeKind::Error, cx);
        } else if !open && self.start.browser_busy() {
            self.capture_failed(String::new(), cx);
        }
    }

    pub(super) fn capture_checked(
        &mut self,
        id: Uuid,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(check) = &mut self.start.check
            && check.id == id
        {
            if let Err(error) = result {
                self.capture_failed(error, cx);
                return;
            }
            check.verified = true;
            self.finish_check(cx);
        }
    }

    pub(super) fn observe_capture(&mut self, ex: &HttpExchange) {
        if let Some(ticket) = &mut self.start.check {
            ticket.observe(ex);
        }
    }

    pub(super) fn finish_check(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.start.check.as_ref().and_then(CheckTicket::confirmed) else {
            return false;
        };
        if self.store.get(id).is_none() {
            self.capture_failed(String::new(), cx);
            return false;
        }
        let browser = self
            .start
            .check
            .take()
            .is_some_and(|c| c.kind == Check::Browser);
        if matches!(self.page, Page::Start | Page::Traffic) {
            self.page = Page::Traffic;
            self.selected_id = Some(id);
            self.json_collapsed.clear();
            self.inspector_tab = InspectorTab::Response;
            self.body_mode = BodyMode::Pretty;
        }
        self.filters_changed(cx);
        self.notify_toast(
            t(if browser {
                "start.browser_ok"
            } else {
                "start.test_ok"
            }),
            NoticeKind::Success,
            cx,
        );
        true
    }

    pub(super) fn capture_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(ticket) = self.start.check.take()
            && ticket.kind == Check::Browser
        {
            let _ = self
                .worker_tx
                .try_send(WorkerCommand::CancelBrowser(ticket.id));
        }
        if !error.is_empty() {
            eprintln!("JetMan capture check: {error}");
        }
        self.notify_toast(t("start.test_error"), NoticeKind::Error, cx);
    }

    pub(super) fn render_start(&self, p: Palette, cx: &Context<Self>) -> Div {
        let ready = self.proxy_status.listening;
        let active = self.start.status.effective;
        let vpn = self.start.vpn_managed();
        let prefer_browser = vpn && self.start.browser.is_some();
        let mut sources = row().w_full().gap(px(10.)).flex_shrink_0();
        for (id, label, glyph, selected) in [
            ("start-desktop", "start.desktop", Icon::Monitor, true),
            ("start-mobile", "start.mobile", Icon::Wifi, false),
        ] {
            let color = if selected { p.primary } else { p.dim };
            sources = sources.child(
                p.hit(id, t(label))
                    .aria_selected(selected)
                    .flex_1()
                    .min_w_0()
                    .gap(px(9.))
                    .px(px(14.))
                    .h(px(58.))
                    .border_1()
                    .border_color(if selected { color } else { p.edge })
                    .rounded(px(p.radius.card))
                    .bg(if selected {
                        p.primary.alpha(0.08)
                    } else {
                        p.panel
                    })
                    .when(!selected, |s| s.hover(move |s| s.bg(p.hover)))
                    .child(icon(glyph, 22., color))
                    .child(strong(t(label), 13.5, if selected { color } else { p.ink }))
                    .child(spacer())
                    .when(selected, |s| s.child(icon(Icon::CheckCircle, 17., color)))
                    .when(id == "start-mobile", |s| {
                        s.child(icon(Icon::Right, 14., p.muted))
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if id == "start-mobile" {
                            app.mobile_https = false;
                            app.navigate(Page::Mobile, cx);
                        } else {
                            app.start.confirm_archive = false;
                            app.refresh_setup(cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let browser_detail = if self.start.browser_open {
            t("start.browser_open").to_owned()
        } else if self.start.browser.is_some() {
            t("start.browser_detail").to_owned()
        } else {
            tf("start.browser_missing", &[("addr", &self.loopback_addr())])
        };
        let mut buttons = row().flex_wrap().gap(px(8.));
        if self.start.check.is_some() || self.start.proxy_busy() {
            buttons = buttons.child(badge(
                t(if self.start.proxy_busy() {
                    self.start.proxy_progress()
                } else {
                    "start.wait"
                }),
                p.blue,
                p,
            ));
            if self.start.waiting_to_quit() {
                buttons = buttons.child(
                    action("start-cancel-quit", t("start.cancel_quit"), None, false, p).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.start.quit_requested.store(false, Ordering::Release);
                            cx.notify();
                        }),
                    ),
                );
            }
        } else {
            let owned = self.start.status.owned_service.is_some();
            if self.start.status.pending_recovery {
                buttons = buttons
                    .child(
                        action(
                            "start-recover",
                            t("start.recover"),
                            Some(Icon::Refresh),
                            true,
                            p,
                        )
                        .on_click(
                            cx.listener(|app, _, _, cx| app.setup_action(SetupAction::Recover, cx)),
                        ),
                    )
                    .child(
                        action(
                            "start-archive",
                            t(if self.start.confirm_archive {
                                "start.archive_confirm"
                            } else {
                                "start.archive"
                            }),
                            None,
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.start.confirm_archive {
                                app.setup_action(SetupAction::Archive, cx);
                            } else {
                                app.start.confirm_archive = true;
                                cx.notify();
                            }
                        })),
                    );
            } else if owned || (ready && !active && !vpn && self.start.status.network.is_some()) {
                buttons = buttons.child(
                    action(
                        "start-system",
                        t(if owned {
                            "start.restore"
                        } else {
                            "start.enable"
                        }),
                        Some(Icon::Network),
                        !active,
                        p,
                    )
                    .on_click(cx.listener(|app, _, w, cx| app.toggle_system_proxy(w, cx))),
                );
            } else if ready && !active {
                buttons = buttons.child(
                    action(
                        "start-copy",
                        t("start.copy_addr"),
                        Some(Icon::Copy),
                        !prefer_browser,
                        p,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        let addr = app.loopback_addr();
                        cx.write_to_clipboard(ClipboardItem::new_string(addr.clone()));
                        app.notify_toast(
                            tf("status.addr_copied", &[("addr", &addr)]),
                            NoticeKind::Success,
                            cx,
                        );
                    })),
                );
                if vpn {
                    buttons = buttons.child(
                        action(
                            "start-recheck",
                            t("start.recheck"),
                            Some(Icon::Refresh),
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.refresh_setup(cx))),
                    );
                }
            }
            if active || self.start.browser_open {
                buttons = buttons.child(
                    action("start-view", t("start.view"), Some(Icon::Traffic), true, p).on_click(
                        cx.listener(|app, _, w, cx| {
                            app.prepare_capture(w, cx);
                            app.navigate(Page::Traffic, cx);
                        }),
                    ),
                );
            }
            if ready {
                buttons = buttons.child(
                    action("start-test", t("start.test"), Some(Icon::Bolt), false, p)
                        .on_click(cx.listener(|app, _, w, cx| app.test_capture(w, cx))),
                );
            }
        }
        let source = card(p)
            .flex_shrink_0()
            .p(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .child(strong(t("start.apps_title"), 16., p.ink))
                    .child(badge(
                        self.start.proxy_label(),
                        if active {
                            p.green
                        } else if vpn {
                            p.amber
                        } else {
                            p.muted
                        },
                        p,
                    )),
            )
            .child(text(self.system_proxy_hint(), 13., p.dim))
            .when(self.start.confirm_archive, |s| {
                s.child(text(t("start.archive_detail"), 12., p.amber))
            })
            .when_some(self.start.error.clone(), |s, detail| {
                s.child(text(detail, 12., p.red))
            })
            .child(buttons)
            .when(ready, |s| {
                s.child(text(t("start.test_detail"), 12., p.muted))
            });
        let mut browser = row()
            .gap(px(14.))
            .flex_shrink_0()
            .child(icon(
                Icon::Globe,
                23.,
                if self.start.browser_open {
                    p.green
                } else {
                    p.muted
                },
            ))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(strong(t("start.browser_title"), 13.5, p.ink))
                    .child(text(browser_detail, 12.5, p.dim)),
            );
        if self.start.browser_open {
            browser = browser.child(
                action(
                    "start-close-browser",
                    t("start.browser_close"),
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(|app, _, _, _| {
                    let _ = app.worker_tx.try_send(WorkerCommand::CloseBrowser);
                })),
            );
        } else if let Some(capture_browser) = &self.start.browser
            && ready
            && self.start.check.is_none()
            && !self.start.proxy_busy()
        {
            browser = browser.child(
                action(
                    "start-launch",
                    tf("start.launch", &[("browser", capture_browser.name)]),
                    Some(Icon::Right),
                    prefer_browser,
                    p,
                )
                .on_click(cx.listener(|app, _, w, cx| app.run_check(Check::Browser, w, cx))),
            );
        }
        let tls = self.proxy_status.ssl_decrypt_all;
        let certificate = row()
            .gap(px(14.))
            .flex_shrink_0()
            .child(icon(Icon::Shield, 23., if tls { p.green } else { p.muted }))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(strong(t("start.tls"), 13.5, p.ink))
                    .child(text(
                        t(if tls {
                            "start.tls_on"
                        } else {
                            "start.tls_hint"
                        }),
                        12.5,
                        p.dim,
                    )),
            )
            .child(
                action(
                    "start-tls",
                    t("start.tls_setup"),
                    Some(Icon::Right),
                    false,
                    p,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.settings_tab = settings::SettingsSection::Certificates;
                    app.navigate(Page::Settings, cx);
                })),
            );
        col().size_full().child(
            scroll("start-scroll")
                .items_center()
                .px(px(24.))
                .py(px(28.))
                .child(
                    col()
                        .w_full()
                        .max_w(px(760.))
                        .flex_shrink_0()
                        .gap(px(16.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(dot(if ready { p.green } else { p.red }, 7.))
                                .child(text(
                                    t(if ready {
                                        "start.ready"
                                    } else {
                                        "start.unavailable"
                                    }),
                                    12.,
                                    p.dim,
                                ))
                                .child(mono(self.loopback_addr(), 12., p.ink))
                                .child(spacer())
                                .child(
                                    tool("start-refresh", t("start.refresh"), Icon::Refresh, p)
                                        .on_click(
                                            cx.listener(|app, _, _, cx| app.refresh_setup(cx)),
                                        ),
                                ),
                        )
                        .child(strong(t("start.title"), 23., p.ink))
                        .child(sources)
                        .child(source)
                        .child(browser)
                        .child(divider(p))
                        .child(certificate),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Ordering, SetupAction, StartState};

    #[test]
    fn vpn_guidance_never_hides_restore_recovery_or_an_effective_proxy() {
        let mut state = StartState::default();
        assert!(!state.vpn_managed());
        state.status.vpn_managed = true;
        assert!(state.vpn_managed());
        state.status.owned_service = Some("Wi-Fi".into());
        assert!(!state.vpn_managed());
        state.status.owned_service = None;
        state.status.pending_recovery = true;
        assert!(!state.vpn_managed());
        state.status.pending_recovery = false;
        state.status.effective = true;
        assert!(!state.vpn_managed());
    }

    #[test]
    fn coalesces_refreshes_and_preserves_the_latest_system_action() {
        let mut state = StartState::default();
        assert!(state.request_refresh());
        state.begin_action(SetupAction::Refresh, 1);
        assert!(!state.request_refresh());
        assert!(!state.request_refresh());
        assert!(state.refresh_pending);
        assert_eq!(state.generation, 1);
        state.action = None;
        assert!(state.request_refresh());
        state.begin_action(SetupAction::Refresh, 2);
        assert!(!state.refresh_pending);
        assert!(!state.request_refresh());
        state.begin_action(SetupAction::Enable, 3);
        assert!(!state.request_refresh());
        assert!(!state.refresh_pending);
        assert_eq!(state.action, Some(SetupAction::Enable));
        assert_eq!(state.generation, 3);
    }

    #[test]
    fn closing_only_waits_for_owned_or_in_flight_proxy_changes() {
        let mut state = StartState::default();
        state.status.effective = true; // An external proxy must not be restored.
        assert!(!state.needs_cleanup());
        for action in [SetupAction::Refresh, SetupAction::Archive] {
            state.begin_action(action, 1);
            assert!(!state.needs_cleanup());
        }
        for action in [
            SetupAction::Enable,
            SetupAction::Recover,
            SetupAction::Restore,
        ] {
            state.begin_action(action, 2);
            assert!(state.needs_cleanup());
            assert_eq!(state.proxy_progress(), "start.authorizing");
        }
        state.status.effective = false;
        state.status.owned_service = Some("Wi-Fi".into());
        state.begin_action(SetupAction::Refresh, 3);
        assert!(state.needs_cleanup());
        let worker_flag = state.quit_requested.clone();
        state.quit_requested.store(true, Ordering::Release);
        state.begin_action(SetupAction::Restore, 4);
        assert!(state.waiting_to_quit() && worker_flag.load(Ordering::Acquire));
        state.quit_requested.store(false, Ordering::Release);
        assert!(!worker_flag.load(Ordering::Acquire));
        assert!(state.needs_cleanup());
    }
}
