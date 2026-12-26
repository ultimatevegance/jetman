use super::*;
use gpui_kit::base::{TestSupportExt, motion::transition};
use gpui_kit::component::{input::Input, tooltip::Tooltip};

const EXPANDED_WIDTH: f32 = 204.;
const MAC_CONTROLS: f32 = 82.;

actions!(
    jetman,
    [
        Quit,
        Find,
        ToggleSidebar,
        ToggleRecord,
        RepeatSelected,
        OpenRepeatAdvanced,
        OpenSessionFile,
        SaveSessionFile,
        ExportHarFile,
        ClearTraffic,
        OpenCompose,
        OpenImport,
        ShowSettings,
        CloseWindow
    ]
);

pub fn install(prefs: &Preferences, cx: &mut App) {
    let key = |mac, other| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    cx.bind_keys([
        KeyBinding::new(key("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(key("cmd-f", "ctrl-f"), Find, None),
        KeyBinding::new(key("cmd-b", "ctrl-b"), ToggleSidebar, None),
        KeyBinding::new(key("cmd-o", "ctrl-o"), OpenSessionFile, None),
        KeyBinding::new(key("cmd-s", "ctrl-s"), SaveSessionFile, None),
        KeyBinding::new(key("cmd-shift-e", "ctrl-shift-e"), ExportHarFile, None),
        KeyBinding::new(key("cmd-e", "ctrl-e"), OpenCompose, None),
        KeyBinding::new(key("cmd-i", "ctrl-i"), OpenImport, None),
        KeyBinding::new(key("cmd-k", "ctrl-k"), ClearTraffic, None),
        KeyBinding::new(key("cmd-r", "ctrl-r"), RepeatSelected, None),
        KeyBinding::new(key("cmd-shift-l", "ctrl-shift-l"), OpenRepeatAdvanced, None),
        KeyBinding::new(key("cmd-shift-r", "ctrl-shift-r"), ToggleRecord, None),
        KeyBinding::new(key("cmd-,", "ctrl-,"), ShowSettings, None),
        KeyBinding::new(key("cmd-w", "ctrl-w"), CloseWindow, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus([
        Menu::new("JetMan").items([
            MenuItem::action("Settings…", ShowSettings),
            MenuItem::Separator,
            MenuItem::action("Quit JetMan", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open Session (.jman / .har)…", OpenSessionFile),
            MenuItem::action("Save Session (.jman)…", SaveSessionFile),
            MenuItem::action("Export Session as HAR 1.2…", ExportHarFile),
            MenuItem::Separator,
            MenuItem::action("Paste HAR / cURL…", OpenImport),
        ]),
        Menu::new("Debug").items([
            MenuItem::action("Repeat Selected Request", RepeatSelected),
            MenuItem::action("Repeat Advanced (Load Test)…", OpenRepeatAdvanced),
            MenuItem::action("Toggle Recording", ToggleRecord),
            MenuItem::action("Open Selected in Compose", OpenCompose),
            MenuItem::action("Clear Traffic", ClearTraffic),
            MenuItem::Separator,
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Close Window", CloseWindow),
        ]),
    ]);
    i18n::activate(&prefs.language, cx);
    theme::apply(Palette::new(prefs, cx.window_appearance()), cx);
}

impl JetMan {
    fn nav_button(
        &self,
        page: Page,
        compact: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> focus::Button {
        let selected = self.page == page;
        let fg = if selected { p.nav.foreground } else { p.dim };
        let label_color = if selected { p.nav.foreground } else { p.ink };
        let badge_bg = if selected {
            p.nav.badge
        } else {
            p.ink.alpha(0.06)
        };
        let count = match page {
            Page::Traffic => self.store.len(),
            Page::Rules => self.rules.rules.iter().filter(|r| r.enabled).count(),
            Page::Compare => self.store.baseline().len(),
            _ => 0,
        };

        p.hit(
            SharedString::from(format!("nav-{}", page.id())),
            page.label(),
        )
        .aria_selected(selected)
        .h(px(34.))
        .px(px(8.))
        .gap(px(10.))
        .rounded(px(p.radius.pill))
        .flex_shrink_0()
        .when(compact, |s| {
            s.justify_center()
                .px_0()
                .tooltip(move |w, cx| Tooltip::new(page.label()).build(w, cx))
        })
        .when(selected && page == Page::Settings, |s| {
            s.bg(p.nav.background)
        })
        .when(!selected, |s| s.hover(move |s| s.bg(p.hover)))
        .child(icon(page.icon(), 18., fg))
        .when(!compact, |s| {
            s.child(
                text(page.label(), 13.5, label_color)
                    .min_w_0()
                    .truncate()
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    }),
            )
            .when(count > 0, |s| {
                s.child(spacer()).child(
                    center()
                        .min_w(px(20.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(p.radius.pill))
                        .bg(badge_bg)
                        .child(mono(count.to_string(), 11., fg).font_weight(FontWeight::MEDIUM)),
                )
            })
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.page = page;
            cx.notify();
        }))
    }

    fn sidebar(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let compact = width < 140.;
        let selected_idx = Page::NAV.iter().position(|&pg| pg == self.page);
        let mut nav = motion::navigation(p, selected_idx).gap(px(2.));
        for page in Page::NAV {
            nav = nav.child(self.nav_button(page, compact, p, cx));
        }

        let top_bar = row()
            .h(px(46.))
            .mb(px(6.))
            .flex_shrink_0()
            .child(drag_bar().flex_1().h_full());

        let footer = col()
            .flex_shrink_0()
            .pb(px(10.))
            .gap(px(8.))
            .child(divider(p))
            .child(
                col()
                    .gap(px(2.))
                    .child(self.nav_button(Page::Settings, compact, p, cx))
                    .child(
                        row()
                            .h(px(34.))
                            .px(px(6.))
                            .gap(px(8.))
                            .when(compact, |s| s.justify_center().px_0())
                            .child(art(Art::Mark, 22.))
                            .when(!compact, |s| {
                                s.child(strong("JetMan", 13., p.ink))
                                    .child(spacer())
                                    .child(mono(
                                        format!("v{}", env!("CARGO_PKG_VERSION")),
                                        11.,
                                        p.muted,
                                    ))
                            }),
                    ),
            );

        col()
            .h_full()
            .w(px(width))
            .bg(p.sidebar)
            .flex_shrink_0()
            .px(px(10.))
            .border_r_1()
            .border_color(p.line)
            .overflow_hidden()
            .child(top_bar)
            .child(scroll("sidebar-nav").child(nav))
            .child(footer)
    }

    fn header(&self, side: f32, p: Palette, cx: &Context<Self>) -> Div {
        let recording = self.proxy_status.recording;
        let query = self.search.read(cx).value().to_string();
        let toggle_left = (-40_f32).max(MAC_CONTROLS + 6. - side);

        row()
            .relative()
            .h(px(46.))
            .px(px(14.))
            .when(cfg!(target_os = "macos"), |s| {
                s.pl(px((14_f32).max(toggle_left + 38.)))
            })
            .gap(px(10.))
            .border_b_1()
            .border_color(p.line)
            .flex_shrink_0()
            .when(cfg!(target_os = "macos"), |s| {
                s.child(
                    div()
                        .absolute()
                        .left(px(toggle_left))
                        .top(px(8.))
                        .occlude()
                        .child(
                            tool(
                                "toggle-sidebar",
                                i18n::t("header.sidebar"),
                                Icon::Collapse,
                                p,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.prefs.collapsed = !app.prefs.collapsed;
                                app.save_prefs();
                                cx.notify();
                            })),
                        ),
                )
            })
            .child(
                drag_bar()
                    .flex()
                    .items_center()
                    .h_full()
                    .flex_shrink_0()
                    .child(strong(self.page.label(), 14., p.ink)),
            )
            // Structured filter bar on Traffic page (shares a single flex_1 drag region so it never gets squeezed 50/50)
            .child(
                drag_bar()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(self.page == Page::Traffic, |s| {
                        s.child(
                            row()
                                .id("traffic-search")
                                .w_full()
                                .max_w(px(540.))
                                .min_w(px(160.))
                                .h(px(30.))
                                .px(px(10.))
                                .gap(px(6.))
                                .rounded(px(p.radius.pill))
                                .bg(p.soft)
                                .border_1()
                                .border_color(p.edge)
                                .overflow_hidden()
                                .occlude()
                                .child(icon(Icon::Search, 14., p.muted))
                                .child(
                                    div().flex_1().min_w_0().overflow_hidden().child(
                                        Input::new(&self.search)
                                            .aria_label(i18n::t("header.search_placeholder"))
                                            .appearance(false)
                                            .text_size(px(12.5)),
                                    ),
                                )
                                .when(!query.is_empty(), |s| {
                                    s.child(
                                        tool(
                                            "clear-search",
                                            i18n::t("filter.clear_search"),
                                            Icon::X,
                                            p,
                                        )
                                        .size(px(22.))
                                        .on_click(
                                            cx.listener(|app, _, w, cx| {
                                                app.search
                                                    .update(cx, |s, cx| s.set_value("", w, cx));
                                                app.filters_changed(cx);
                                            }),
                                        ),
                                    )
                                }),
                        )
                    }),
            )
            // Pending Breakpoint Indicator
            .when(!self.pending_breakpoints.is_empty(), |s| {
                let count = self.pending_breakpoints.len();
                s.child(
                    p.hit("bp-indicator", i18n::t("header.open_paused"))
                        .h(px(28.))
                        .px(px(10.))
                        .gap(px(6.))
                        .rounded(px(p.radius.pill))
                        .bg(p.amber.alpha(0.18))
                        .border_1()
                        .border_color(p.amber.alpha(0.6))
                        .child(icon(Icon::Pause, 12., p.amber))
                        .child(
                            text(
                                i18n::tf("header.bp_paused", &[("count", &count.to_string())]),
                                12.,
                                p.amber,
                            )
                            .font_weight(FontWeight::SEMIBOLD),
                        )
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.breakpoint_open = true;
                            app.sync_breakpoint_editor(w, cx);
                            cx.notify();
                        })),
                )
            })
            // Quick debugger toolbar
            .when(self.page == Page::Traffic, |s| {
                let is_right = self.split_layout == SplitLayout::Right;
                s.child(
                    p.hit(
                        "header-split-toggle",
                        if is_right {
                            i18n::t("header.to_bottom")
                        } else {
                            i18n::t("header.to_side")
                        },
                    )
                    .h(px(28.))
                    .px(px(9.))
                    .gap(px(5.))
                    .rounded(px(p.radius.pill))
                    .bg(p.soft)
                    .hover(move |s| s.bg(p.hover))
                    .child(icon(Icon::Collapse, 13., p.dim))
                    .child(text(
                        if is_right {
                            i18n::t("header.split_bottom")
                        } else {
                            i18n::t("header.split_side")
                        },
                        11.5,
                        p.ink,
                    ))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.split_layout = match app.split_layout {
                            SplitLayout::Bottom => SplitLayout::Right,
                            SplitLayout::Right => SplitLayout::Bottom,
                        };
                        app.persist_layout();
                        cx.notify();
                    })),
                )
            })
            .child(
                tool("open-import", i18n::t("header.import"), Icon::Paste, p)
                    .bg(p.soft)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.import_open = true;
                        cx.notify();
                    })),
            )
            .child(
                p.hit(
                    "record-toggle",
                    if recording {
                        i18n::t("header.recording")
                    } else {
                        i18n::t("header.paused")
                    },
                )
                .h(px(28.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(p.radius.pill))
                .bg(if recording {
                    p.red.alpha(0.14)
                } else {
                    p.surface_alt
                })
                .child(dot(if recording { p.red } else { p.muted }, 7.))
                .child(
                    text(
                        if recording {
                            i18n::t("header.recording")
                        } else {
                            i18n::t("header.paused")
                        },
                        12.,
                        if recording { p.red } else { p.dim },
                    )
                    .font_weight(FontWeight::MEDIUM),
                )
                .on_click(cx.listener(|app, _, _, cx| app.toggle_recording(cx))),
            )
            .child(
                tool("copy-env", i18n::t("header.copy_env"), Icon::Terminal, p)
                    .bg(p.soft)
                    .on_click(cx.listener(|app, _, _, cx| app.copy_targeted_shell_env(cx))),
            )
            .child(
                tool("clear-all", i18n::t("header.clear"), Icon::Trash, p)
                    .bg(p.soft)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.clear_traffic(cx);
                        app.notify_toast(i18n::t("header.cleared"), NoticeKind::Info, cx);
                    })),
            )
    }

    fn status_bar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let addr = self.proxy_status.addr.to_string();
        let count = i18n::tf(
            "status.reqs_count",
            &[
                ("shown", &self.filtered_ids.len().to_string()),
                ("total", &self.store.len().to_string()),
            ],
        );
        let addr_copy = addr.clone();
        let ssl_on = self.proxy_status.ssl_decrypt_all;
        let active_rules = self.rules.rules.iter().filter(|r| r.enabled).count();
        let upstream = self
            .proxy_status
            .upstream_proxy
            .as_deref()
            .unwrap_or_else(|| i18n::t("status.direct"));

        row()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(30.))
            .px(px(10.))
            .gap(px(8.))
            .border_t_1()
            .border_color(p.line)
            .bg(p.sidebar)
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(6.))
                    .child(dot(
                        if self.proxy_status.listening {
                            p.green
                        } else {
                            p.amber
                        },
                        7.,
                    ))
                    .child(
                        p.hit("copy-proxy-addr", i18n::t("status.copy_addr"))
                            .gap(px(4.))
                            .px(px(5.))
                            .h(px(22.))
                            .rounded(px(p.radius.sm))
                            .hover(move |s| s.bg(p.hover))
                            .child(mono(addr, 11.5, p.ink))
                            .child(icon(Icon::Copy, 12., p.muted))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(addr_copy.clone()));
                                app.notify_toast(
                                    i18n::tf("status.addr_copied", &[("addr", &addr_copy)]),
                                    NoticeKind::Success,
                                    cx,
                                );
                            })),
                    ),
            )
            .child(
                p.hit("status-ssl", i18n::t("status.toggle_tls"))
                    .gap(px(5.))
                    .px(px(6.))
                    .h(px(22.))
                    .rounded(px(p.radius.sm))
                    .hover(move |s| s.bg(p.hover))
                    .child(icon(
                        Icon::Shield,
                        13.,
                        if ssl_on { p.green } else { p.muted },
                    ))
                    .child(text(
                        if ssl_on {
                            i18n::t("status.tls_decrypt")
                        } else {
                            i18n::t("status.tls_tunnel")
                        },
                        11.5,
                        if ssl_on { p.ink } else { p.muted },
                    ))
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_ssl_decrypt(cx))),
            )
            .child(
                p.hit("status-sysproxy", i18n::t("status.toggle_proxy"))
                    .gap(px(5.))
                    .px(px(6.))
                    .h(px(22.))
                    .rounded(px(p.radius.sm))
                    .when(self.sys_proxy_active, |s| s.bg(p.green.alpha(0.14)))
                    .hover(move |s| s.bg(p.hover))
                    .child(dot(
                        if self.sys_proxy_active {
                            p.green
                        } else {
                            p.muted.alpha(0.5)
                        },
                        6.,
                    ))
                    .child(text(
                        if self.sys_proxy_active {
                            i18n::t("status.sys_proxy_on")
                        } else {
                            i18n::t("status.sys_proxy_off")
                        },
                        11.5,
                        if self.sys_proxy_active {
                            p.green
                        } else {
                            p.muted
                        },
                    ))
                    .on_click(cx.listener(|app, _, w, cx| app.toggle_system_proxy(w, cx))),
            )
            .when(self.mcp_status.running, |s| {
                let port = self.mcp_status.addr.port();
                s.child(
                    p.hit("status-mcp", i18n::t("status.mcp_running"))
                        .gap(px(4.))
                        .px(px(6.))
                        .h(px(22.))
                        .rounded(px(p.radius.sm))
                        .bg(p.purple.alpha(0.14))
                        .child(dot(p.purple, 6.))
                        .child(mono(format!("MCP :{port}"), 11., p.purple))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.page = Page::Settings;
                            cx.notify();
                        })),
                )
            })
            .child(
                p.hit("status-throttle", i18n::t("status.cycle_profile"))
                    .gap(px(5.))
                    .px(px(6.))
                    .h(px(22.))
                    .rounded(px(p.radius.sm))
                    .when(self.prefs.network_profile != NetworkProfile::Off, |s| {
                        s.bg(p.amber.alpha(0.16))
                    })
                    .hover(move |s| s.bg(p.hover))
                    .child(icon(
                        Icon::Clock,
                        12.5,
                        if self.prefs.network_profile != NetworkProfile::Off {
                            p.amber
                        } else {
                            p.muted
                        },
                    ))
                    .child(text(
                        i18n::tf(
                            "status.net",
                            &[("profile", profile_label(self.prefs.network_profile))],
                        ),
                        11.5,
                        if self.prefs.network_profile != NetworkProfile::Off {
                            p.amber
                        } else {
                            p.muted
                        },
                    ))
                    .on_click(cx.listener(|app, _, _, cx| app.cycle_network_profile(cx))),
            )
            .child(
                row()
                    .gap(px(4.))
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(icon(Icon::Network, 13., p.blue))
                    .child(
                        text(
                            i18n::tf("status.upstream", &[("upstream", upstream)]),
                            11.5,
                            p.muted,
                        )
                        .min_w_0()
                        .truncate(),
                    ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .child(mono(
                        i18n::tf(
                            "status.rules_active",
                            &[("count", &active_rules.to_string())],
                        ),
                        11.5,
                        if active_rules > 0 { p.amber } else { p.muted },
                    ))
                    .child(
                        mono(count.clone(), 11.5, p.muted)
                            .id("traffic-count")
                            .role(Role::Status)
                            .aria_label(count)
                            .test_support(),
                    ),
            )
    }

    fn toast(&self, p: Palette) -> Option<Div> {
        let notice = self.notice.as_ref()?;
        let (glyph, color) = match notice.kind {
            NoticeKind::Success => (Icon::CheckCircle, p.green),
            NoticeKind::Info => (Icon::Info, p.blue),
            NoticeKind::Error => (Icon::Warning, p.red),
        };
        Some(
            div()
                .absolute()
                .bottom(px(42.))
                .right(px(18.))
                .occlude()
                .child(
                    row()
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.edge)
                        .shadow(surface_shadows(p))
                        .rounded(px(p.radius.card))
                        .px(px(14.))
                        .py(px(8.))
                        .gap(px(8.))
                        .max_w(px(460.))
                        .child(icon(glyph, 16., color))
                        .child(text(notice.message.clone(), 12.5, p.ink)),
                ),
        )
    }
}

impl Render for JetMan {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_breakpoint_editor(w, cx);
        let p = Palette::new(&self.prefs, w.appearance());
        let vp_w = f32::from(w.viewport_size().width);
        let vp_h = f32::from(w.viewport_size().height);
        let folded = transition(
            "sidebar",
            f32::from(self.prefs.collapsed),
            motion::glide(p, 220),
            w,
            cx,
        );
        let compact = if cfg!(target_os = "macos") {
            MAC_CONTROLS
        } else {
            62.
        };
        let side = (EXPANDED_WIDTH + (compact - EXPANDED_WIDTH) * folded).round();

        let body = match self.page {
            Page::Traffic => self.render_traffic(vp_w - side, p, cx),
            Page::Compose => self.render_compose(p, cx),
            Page::Rules => self.render_rules(p, cx),
            Page::Compare => self.render_compare(p, cx),
            Page::Mobile => self.render_mobile(p, cx),
            Page::Settings => self.render_settings(p, cx),
        };

        row()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.base)
            .when(p.design == DesignTheme::Glass, |s| {
                s.child(theme::glass_tint(p))
            })
            .text_color(p.ink)
            .text_size(px(13.))
            .on_action(cx.listener(|app, _: &ToggleSidebar, _, cx| {
                app.prefs.collapsed = !app.prefs.collapsed;
                app.save_prefs();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &ToggleRecord, _, cx| app.toggle_recording(cx)))
            .on_action(cx.listener(|app, _: &RepeatSelected, _, cx| app.repeat_selected(cx)))
            .on_action(cx.listener(|app, _: &OpenRepeatAdvanced, _, cx| {
                app.open_repeat_advanced(cx);
            }))
            .on_action(cx.listener(|app, _: &OpenSessionFile, _, cx| {
                app.open_session_file_dialog(cx);
            }))
            .on_action(cx.listener(|app, _: &SaveSessionFile, _, cx| {
                app.save_session_file_dialog(false, cx);
            }))
            .on_action(cx.listener(|app, _: &ExportHarFile, _, cx| {
                app.save_session_file_dialog(true, cx);
            }))
            .on_action(cx.listener(|app, _: &ClearTraffic, _, cx| {
                app.clear_traffic(cx);
            }))
            .on_action(cx.listener(|app, _: &OpenCompose, w, cx| {
                app.open_selected_in_compose(w, cx);
            }))
            .on_action(cx.listener(|app, _: &OpenImport, _, cx| {
                app.import_open = true;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &ShowSettings, _, cx| {
                app.page = Page::Settings;
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &CloseWindow, w, _| w.remove_window()))
            .on_action(cx.listener(|app, _: &Find, w, cx| {
                app.page = Page::Traffic;
                app.search.update(cx, |s, cx| s.focus(w, cx));
                cx.notify();
            }))
            .capture_key_down(cx.listener(|app, e: &KeyDownEvent, _, cx| {
                let key = &e.keystroke;
                if key.key == "escape"
                    && (app.rule_editor.take().is_some()
                        || std::mem::take(&mut app.import_open)
                        || std::mem::take(&mut app.breakpoint_open)
                        || app.repeat_request.take().is_some())
                {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if key.modifiers.platform || key.modifiers.control {
                    let target = match key.key.as_str() {
                        "1" => Some(Page::Traffic),
                        "2" => Some(Page::Compose),
                        "3" => Some(Page::Rules),
                        "4" => Some(Page::Compare),
                        "5" => Some(Page::Mobile),
                        "6" => Some(Page::Settings),
                        _ => None,
                    };
                    if let Some(pg) = target {
                        app.page = pg;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_mouse_move(cx.listener(move |app, e: &MouseMoveEvent, _, cx| {
                let Some(drag) = app.active_drag else {
                    return;
                };
                match drag {
                    ActiveDrag::InspectorHeight {
                        start_y,
                        start_height,
                    } => {
                        let dy = f32::from(e.position.y) - start_y;
                        let max_h = (vp_h - 270.).max(160.);
                        app.inspector_height = (start_height - dy).clamp(160., max_h);
                        cx.notify();
                    }
                    ActiveDrag::InspectorWidth {
                        start_x,
                        start_width,
                    } => {
                        let dx = f32::from(e.position.x) - start_x;
                        app.inspector_width = traffic::TrafficLayout::new(
                            vp_w - side,
                            app.split_layout,
                            app.tree_width,
                            start_width - dx,
                        )
                        .inspector;
                        cx.notify();
                    }
                    ActiveDrag::TreeWidth {
                        start_x,
                        start_width,
                    } => {
                        let dx = f32::from(e.position.x) - start_x;
                        app.tree_width = traffic::TrafficLayout::new(
                            vp_w - side,
                            app.split_layout,
                            start_width + dx,
                            app.inspector_width,
                        )
                        .tree;
                        cx.notify();
                    }
                    ActiveDrag::ColumnWidth {
                        col,
                        start_x,
                        start_width,
                    } => {
                        let dx = f32::from(e.position.x) - start_x;
                        app.col_widths.set(col, start_width + dx);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    if app.active_drag.take().is_some() {
                        app.persist_layout();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    if app.active_drag.take().is_some() {
                        app.persist_layout();
                        cx.notify();
                    }
                }),
            )
            .child(self.sidebar(side, p, cx))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(p.main)
                    .child(self.header(side, p, cx))
                    .child(col().flex_1().min_h_0().child(body))
                    .child(self.status_bar(p, cx)),
            )
            .children(self.render_rule_editor_overlay(p, cx))
            .children(self.render_import_overlay(p, cx))
            .children(self.render_breakpoint_overlay(p, cx))
            .children(self.render_repeat_overlay(p, cx))
            .children(self.toast(p))
    }
}
