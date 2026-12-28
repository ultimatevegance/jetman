//! JetClash-aligned HeroUI Settings workbench:
//! Top animated section tabs + grouped inset row cards with 32px icon plates
//! + JetClash's side-by-side HeroUI Theme Orb Picker & Window Material studio.
use super::*;
use gpui_kit::{
    base::motion::transition,
    component::{input::Input, slider::Slider, tooltip::Tooltip},
};
use jetman_os::trust_guide;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsSection {
    #[default]
    Proxy,
    Certificates,
    AgentMcp,
    Appearance,
    General,
}

impl SettingsSection {
    pub const ALL: [Self; 5] = [
        Self::Proxy,
        Self::Certificates,
        Self::AgentMcp,
        Self::Appearance,
        Self::General,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Proxy => i18n::t("settings.tab.proxy"),
            Self::Certificates => i18n::t("settings.tab.certs"),
            Self::AgentMcp => i18n::t("settings.tab.mcp"),
            Self::Appearance => i18n::t("settings.tab.appearance"),
            Self::General => i18n::t("settings.tab.general"),
        }
    }
}

/// Exact HeroUI gradient stops matching JetClash's Appearance theme orbs.
fn swatch(design: DesignTheme) -> (&'static str, u32, u32) {
    use DesignTheme::*;
    match design {
        Default => ("Default", 0x5da1e8, 0x2437f6),
        Sky => ("Sky", 0x5dd5e7, 0x1f8af7),
        Lavender => ("Lavender", 0xee84f9, 0x9f2bfb),
        Mint => ("Mint", 0x53dfbd, 0x30a68e),
        Netflix => ("Netflix", 0xfd7475, 0xff2730),
        Uber => ("Uber", 0x7f7f7f, 0x3f3f3f),
        Brutalism => ("Brutalism", 0xc4c4c4, 0x8c8c8c),
        Glass => ("Glass", 0x8dbeee, 0x606ef6),
        Mouve => ("Mouve", 0xee84f9, 0x9f2bfb),
    }
}

#[derive(IntoElement)]
struct SwatchOrb {
    design: DesignTheme,
    selected: bool,
    p: Palette,
}

impl RenderOnce for SwatchOrb {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let (_, start, end) = swatch(self.design);
        let f = transition(
            "ring",
            f32::from(self.selected),
            motion::ease(p, 150),
            w,
            cx,
        );
        center()
            .size(px(48.))
            .rounded_full()
            .border_2()
            .border_color(p.primary.alpha(f))
            .child(div().size(px(40.)).rounded_full().bg(linear_gradient(
                135.,
                linear_color_stop(
                    rgb(start),
                    if self.design == DesignTheme::Glass {
                        0.21
                    } else {
                        0.44
                    },
                ),
                linear_color_stop(rgb(end), 0.81),
            )))
    }
}

fn inset_divider(p: Palette) -> Div {
    divider(p).ml(px(56.)).w_auto()
}

fn icon_plate(glyph: Icon, color: Rgba, p: Palette) -> Div {
    center()
        .size(px(32.))
        .rounded(px(p.radius.row.max(6.)))
        .bg(if color == p.ink {
            p.surface_alt
        } else {
            color.alpha(0.14)
        })
        .flex_shrink_0()
        .child(icon(glyph, 18., color))
}

impl JetMan {
    pub(super) fn render_settings(&self, p: Palette, cx: &Context<Self>) -> Div {
        let tab = self.settings_tab;
        let menu = motion::track(p, "settings-tabs", Some(tab as usize)).children(
            SettingsSection::ALL
                .into_iter()
                .enumerate()
                .map(|(i, part)| {
                    segment(("settings-sec", i), part.title(), tab == part, p)
                        .flex_1()
                        .min_w_0()
                        .px(px(6.))
                        .tooltip(move |w, cx| Tooltip::new(part.title()).build(w, cx))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.settings_tab = part;
                            cx.notify();
                        }))
                }),
        );

        let content: Div = match tab {
            SettingsSection::Proxy => self.settings_proxy_section(p, cx),
            SettingsSection::Certificates => self.settings_certs_section(p, cx),
            SettingsSection::AgentMcp => self.settings_mcp_section(p, cx),
            SettingsSection::Appearance => self.settings_appearance_section(p, cx),
            SettingsSection::General => self.settings_general_section(p, cx),
        };

        col()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(20.))
            .pt(px(14.))
            .gap(px(14.))
            .child(menu)
            .child(
                scroll(("settings-scroll", tab as usize))
                    .pb(px(24.))
                    .gap(px(12.))
                    .child(content),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn setting_toggle_row(
        &self,
        id: &'static str,
        glyph: Icon,
        icon_color: Rgba,
        title: &'static str,
        hint: impl Into<SharedString>,
        on: bool,
        p: Palette,
        on_toggle: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> focus::Button {
        let hint = hint.into();
        p.hit(id, title)
            .role(Role::Switch)
            .aria_toggled(on.into())
            .min_h(px(60.))
            .w_full()
            .flex_shrink_0()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(p.radius.row))
            .hover(move |s| s.bg(p.soft))
            .child(icon_plate(glyph, icon_color, p))
            .child(
                col()
                    .gap(px(2.))
                    .min_w_0()
                    .flex_1()
                    .child(text(title, 14., p.ink).font_weight(FontWeight::MEDIUM))
                    .when(!hint.is_empty(), |s| s.child(text(hint, 12., p.muted))),
            )
            .child(switch(on, p))
            .on_click(cx.listener(on_toggle))
    }

    #[allow(clippy::too_many_arguments)]
    fn setting_detail_row(
        &self,
        id: &'static str,
        glyph: Icon,
        title: &'static str,
        hint: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        p: Palette,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> focus::Button {
        let hint = hint.into();
        let detail = detail.into();
        p.hit(id, title)
            .min_h(px(58.))
            .w_full()
            .flex_shrink_0()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(p.radius.row))
            .hover(move |s| s.bg(p.soft))
            .child(icon_plate(glyph, p.ink, p))
            .child(
                col()
                    .gap(px(2.))
                    .min_w_0()
                    .flex_1()
                    .child(text(title, 14., p.ink).font_weight(FontWeight::MEDIUM))
                    .when(!hint.is_empty(), |s| s.child(text(hint, 12., p.muted))),
            )
            .when(!detail.is_empty(), |s| {
                s.child(mono(detail, 12.5, p.muted).max_w(px(260.)).truncate())
            })
            .child(icon(Icon::Right, 13., p.muted))
            .on_click(cx.listener(on_click))
    }

    fn settings_proxy_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        let addr = self.loopback_addr();
        let snippet = targeted_capture_snippet(&addr, &self.ca_cert_path, self.shell_kind);
        let lan = self.proxy_status.listening && self.proxy_status.addr.ip().is_unspecified();
        let lan_hint = if lan {
            let address = format!(
                "{}:{}",
                self.lan_ip.as_deref().unwrap_or("0.0.0.0"),
                self.proxy_status.addr.port()
            );
            i18n::tf("start.lan_on", &[("addr", &address)])
        } else if !self.proxy_status.listening {
            i18n::t("mobile.guide.stopped").to_owned()
        } else {
            i18n::tf("start.lan_off", &[("addr", &addr)])
        };
        let effective = self.start.status.effective;
        let decrypt = self.proxy_status.ssl_decrypt_all;
        let core_card = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-sys-proxy",
                Icon::Globe,
                if effective { p.green } else { p.ink },
                i18n::t("settings.proxy.system_proxy"),
                self.system_proxy_hint(),
                effective,
                p,
                |app, _, w, cx| app.toggle_system_proxy(w, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "set-ssl-decrypt",
                Icon::Shield,
                if decrypt { p.green } else { p.ink },
                i18n::t("settings.proxy.ssl_decrypt"),
                i18n::t("settings.proxy.ssl_decrypt_hint"),
                decrypt,
                p,
                |app, _, _, cx| app.toggle_ssl_decrypt(cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "set-allow-lan",
                Icon::Wifi,
                if lan { p.blue } else { p.ink },
                i18n::t("settings.proxy.allow_lan"),
                lan_hint,
                self.prefs.allow_lan,
                p,
                |app, _, w, cx| app.toggle_allow_lan(w, cx),
                cx,
            ));

        // Upstream Proxy Chaining card
        let mut detected_row = row().gap(px(6.)).flex_wrap();
        for dp in &self.detected_proxies {
            let addr = dp.address.clone();
            let active = self.prefs.upstream_proxy == addr;
            detected_row = detected_row.child(
                p.hit(
                    SharedString::from(format!("det-up-{}", dp.name)),
                    dp.name.clone(),
                )
                .h(px(28.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(p.radius.pill))
                .border_1()
                .border_color(if active { p.green } else { p.edge })
                .when(active, |s| s.bg(p.green.alpha(0.14)))
                .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                .child(dot(p.green, 6.))
                .child(text(dp.name.clone(), 12., p.ink))
                .on_click(cx.listener(move |app, _, w, cx| {
                    app.set_upstream_proxy(addr.clone(), w, cx);
                })),
            );
        }

        let upstream_card = card(p)
            .p(px(16.))
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.))
                    .child(icon_plate(Icon::Network, p.blue, p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.proxy.upstream"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(i18n::t("settings.proxy.upstream_hint"), 12., p.muted)),
                    )
                    .child(
                        action(
                            "rescan-upstream",
                            i18n::t("settings.proxy.rescan"),
                            Some(Icon::Refresh),
                            false,
                            p,
                        )
                        .h(px(28.))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.detected_proxies =
                                detect_local_proxies(app.proxy_status.addr.port());
                            app.notify_toast(
                                i18n::tf(
                                    "settings.proxy.detected",
                                    &[("count", &app.detected_proxies.len().to_string())],
                                ),
                                NoticeKind::Info,
                                cx,
                            );
                        })),
                    ),
            )
            .when(!self.detected_proxies.is_empty(), |s| s.child(detected_row))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        row()
                            .flex_1()
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(p.radius.field))
                            .bg(p.soft)
                            .border_1()
                            .border_color(p.edge)
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.upstream_input)
                                        .aria_label(i18n::t("settings.proxy.upstream"))
                                        .appearance(false)
                                        .text_size(px(13.)),
                                ),
                            ),
                    )
                    .child(
                        action(
                            "apply-upstream",
                            i18n::t("settings.proxy.apply"),
                            None,
                            true,
                            p,
                        )
                        .on_click(cx.listener(|app, _, w, cx| {
                            let v = app.upstream_input.read(cx).value().to_string();
                            app.set_upstream_proxy(v, w, cx);
                        })),
                    )
                    .child(
                        action(
                            "clear-upstream",
                            i18n::t("settings.proxy.direct"),
                            None,
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.set_upstream_proxy(String::new(), w, cx);
                        })),
                    ),
            );

        // Targeted Capture card
        let shell_btn = |kind: ShellKind, label: &'static str| {
            let active = self.shell_kind == kind;
            p.hit(SharedString::from(format!("shell-kind-{label}")), label)
                .h(px(24.))
                .px(px(9.))
                .rounded(px(p.radius.pill))
                .when(active, |s| s.bg(p.tint))
                .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                .child(text(label, 11.5, if active { p.blue } else { p.muted }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.shell_kind = kind;
                    cx.notify();
                }))
        };

        let targeted_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(icon_plate(Icon::Terminal, p.green, p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.proxy.targeted"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(i18n::t("settings.proxy.targeted_hint"), 12., p.muted)),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .child(shell_btn(ShellKind::Posix, "zsh / bash"))
                            .child(shell_btn(ShellKind::Fish, "fish"))
                            .child(shell_btn(ShellKind::PowerShell, "PowerShell")),
                    ),
            )
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .child(mono(snippet, 11.5, p.ink)),
            )
            .child(
                row().child(
                    action(
                        "settings-copy-env",
                        "Copy Shell Env",
                        Some(Icon::Copy),
                        true,
                        p,
                    )
                    .on_click(cx.listener(|app, _, _, cx| app.copy_targeted_shell_env(cx))),
                ),
            );

        // Network Conditioning card
        let mut net_pills = row().gap(px(6.)).flex_wrap();
        for prof in NetworkProfile::ALL {
            let active = self.prefs.network_profile == prof;
            let color = if prof == NetworkProfile::Off {
                p.green
            } else {
                p.amber
            };
            net_pills = net_pills.child(
                p.hit(
                    SharedString::from(format!("net-prof-{}", prof.short_label())),
                    profile_description(prof),
                )
                .h(px(28.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(p.radius.pill))
                .border_1()
                .border_color(if active { color } else { p.edge })
                .when(active, |s| s.bg(color.alpha(0.14)))
                .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                .child(dot(if active { color } else { p.muted.alpha(0.45) }, 6.))
                .child(text(
                    profile_label(prof),
                    12.,
                    if active { p.ink } else { p.muted },
                ))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.set_network_profile(prof, cx);
                })),
            );
        }
        let active_throttle = self.prefs.network_profile.config();
        let throttle_summary = if active_throttle.is_active() {
            i18n::tf(
                "network.active",
                &[
                    ("profile", profile_label(active_throttle.profile)),
                    ("latency", &active_throttle.latency_ms.to_string()),
                    ("down", &active_throttle.download_kbps.to_string()),
                    ("up", &active_throttle.upload_kbps.to_string()),
                    ("drop", &active_throttle.drop_rate_pct.to_string()),
                ],
            )
        } else {
            i18n::t("settings.proxy.conditioning_off").into()
        };

        let conditioning_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(icon_plate(
                        Icon::Clock,
                        if active_throttle.is_active() {
                            p.amber
                        } else {
                            p.ink
                        },
                        p,
                    ))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.proxy.conditioning"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(throttle_summary, 12., p.muted)),
                    ),
            )
            .child(net_pills);

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(core_card)
            .child(conditioning_card)
            .child(upstream_card)
            .child(targeted_card)
    }

    fn settings_certs_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        let install_cmd = trust_guide(&self.ca_cert_path).install_command;
        let fp = self.ca_fingerprint.clone();
        let cert_path_str = display_home_path(&self.ca_cert_path);

        let grouped = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-redact-export",
                Icon::EyeOff,
                p.ink,
                i18n::t("settings.certs.redact"),
                i18n::t("settings.certs.redact_hint"),
                self.prefs.redact_exports,
                p,
                |app, _, _, cx| {
                    app.prefs.redact_exports = !app.prefs.redact_exports;
                    app.save_prefs();
                    cx.notify();
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-open-mobile",
                Icon::Wifi,
                i18n::t("settings.certs.mobile"),
                i18n::t("settings.certs.mobile_hint"),
                i18n::t("nav.mobile"),
                p,
                |app, _, _, cx| {
                    app.page = Page::Mobile;
                    cx.notify();
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-copy-fp",
                Icon::Key,
                i18n::t("settings.certs.fingerprint"),
                i18n::t("settings.certs.fingerprint_hint"),
                fp.clone(),
                p,
                move |app, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fp.clone()));
                    app.notify_toast(i18n::t("start.ca_copied"), NoticeKind::Success, cx);
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-reveal-ca",
                Icon::File,
                i18n::t("settings.certs.location"),
                i18n::t("settings.certs.location_hint"),
                cert_path_str,
                p,
                |app, _, _, cx| cx.reveal_path(&app.ca_cert_path),
                cx,
            ));

        let trusted = self.start.status.trusted == Some(true);
        let decrypt = self.proxy_status.ssl_decrypt_all;
        let trust_color = if trusted { p.green } else { p.amber };
        let trust_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(icon_plate(Icon::Shield, trust_color, p))
                    .child(strong(i18n::t("start.ca_title"), 15., p.ink))
                    .child(badge(self.start.trust_label(), trust_color, p)),
            )
            .child(text(i18n::t("start.tls_hint"), 12.5, p.dim))
            .when(!trusted, |s| {
                s.child(text(
                    i18n::t(if cfg!(target_os = "macos") {
                        "start.ca_mac"
                    } else {
                        "start.ca_other"
                    }),
                    12.5,
                    p.ink,
                ))
            })
            .child(text(
                i18n::t(if decrypt {
                    "start.tls_on"
                } else {
                    "start.ca_next"
                }),
                12.5,
                p.dim,
            ))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        action(
                            "open-ca",
                            i18n::t("start.ca_open"),
                            Some(Icon::File),
                            !trusted,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            // Only open the public CA. Import and trust always require user action.
                            #[cfg(target_os = "macos")]
                            if std::process::Command::new("/usr/bin/open")
                                .args(["-b", "com.apple.keychainaccess"])
                                .arg(&app.ca_cert_path)
                                .status()
                                .is_ok_and(|status| status.success())
                            {
                                return;
                            }
                            cx.reveal_path(&app.ca_cert_path);
                        })),
                    )
                    .when(cfg!(target_os = "macos"), |s| {
                        s.child(
                            action(
                                "check-ca",
                                i18n::t("start.ca_check"),
                                Some(Icon::Refresh),
                                false,
                                p,
                            )
                            .on_click(cx.listener(|app, _, _, cx| app.refresh_setup(cx))),
                        )
                    })
                    .child(
                        action(
                            "ca-toggle-tls",
                            i18n::t(if decrypt {
                                "start.ca_disable"
                            } else {
                                "start.ca_enable"
                            }),
                            Some(Icon::Shield),
                            trusted && !decrypt,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_ssl_decrypt(cx))),
                    ),
            )
            .child(
                row().child(
                    action(
                        "copy-ca-cmd",
                        i18n::t("settings.certs.copy_trust"),
                        Some(Icon::Copy),
                        false,
                        p,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(install_cmd.clone()));
                        app.notify_toast(
                            i18n::t("start.ca_command_copied"),
                            NoticeKind::Success,
                            cx,
                        );
                    })),
                ),
            );

        let mut bypass_pills = row().gap(px(6.)).flex_wrap();
        for (idx, host_pat) in self.prefs.ssl_bypass_hosts.iter().enumerate() {
            bypass_pills = bypass_pills.child(
                row()
                    .h(px(26.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .gap(px(4.))
                    .rounded(px(p.radius.pill))
                    .bg(p.soft)
                    .border_1()
                    .border_color(p.edge)
                    .child(mono(host_pat.clone(), 11.5, p.ink))
                    .child(
                        p.hit(
                            SharedString::from(format!("rm-bypass-{idx}")),
                            format!("Remove {host_pat}"),
                        )
                        .size(px(20.))
                        .justify_center()
                        .rounded(px(p.radius.pill))
                        .hover(move |s| s.bg(p.hover))
                        .child(icon(Icon::X, 11., p.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.remove_ssl_bypass_host(idx, cx);
                        })),
                    ),
            );
        }

        let bypass_card = card(p)
            .p(px(16.))
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(icon_plate(Icon::Shield, p.blue, p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.certs.bypass_title"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(i18n::t("settings.certs.bypass_hint"), 12., p.muted)),
                    ),
            )
            .when(!self.prefs.ssl_bypass_hosts.is_empty(), |s| {
                s.child(bypass_pills)
            })
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        row()
                            .flex_1()
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(p.radius.field))
                            .bg(p.soft)
                            .border_1()
                            .border_color(p.edge)
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.ssl_bypass_input)
                                        .aria_label("Bypass host or wildcard")
                                        .appearance(false)
                                        .text_size(px(13.)),
                                ),
                            ),
                    )
                    .child(
                        action(
                            "add-ssl-bypass",
                            i18n::t("settings.certs.add_bypass"),
                            Some(Icon::Plus),
                            true,
                            p,
                        )
                        .on_click(cx.listener(|app, _, w, cx| {
                            let v = app.ssl_bypass_input.read(cx).value().to_string();
                            app.add_ssl_bypass_host(v, cx);
                            app.ssl_bypass_input
                                .update(cx, |s, cx| s.set_value("", w, cx));
                        })),
                    ),
            );

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(trust_card)
            .child(grouped)
            .child(bypass_card)
    }

    fn settings_mcp_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        let mcp_url = format!("http://{}/mcp", self.mcp_status.addr);
        let mcp_json = format!(
            "{{\n  \"mcpServers\": {{\n    \"jetman\": {{\n      \"serverUrl\": \"{mcp_url}\"\n    }}\n  }}\n}}"
        );
        let mcp_json_copy = mcp_json.clone();

        let toggle_card = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-mcp-on",
                Icon::Bolt,
                if self.mcp_status.running {
                    p.purple
                } else {
                    p.ink
                },
                i18n::t("settings.mcp.enable"),
                i18n::t("settings.mcp.enable_hint"),
                self.mcp_status.running,
                p,
                |app, _, _, cx| app.toggle_mcp_server(cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-mcp-url",
                Icon::Globe,
                "MCP Streamable HTTP endpoint",
                "Click to copy endpoint URL.",
                mcp_url.clone(),
                p,
                move |app, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(mcp_url.clone()));
                    app.notify_toast("Copied MCP endpoint URL", NoticeKind::Success, cx);
                },
                cx,
            ));

        let config_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(8.))
                    .child(strong("Client Configuration (Antigravity / Claude Code / Cursor)", 13.5, p.ink))
                    .child(spacer())
                    .child(badge("Redacted by default", p.purple, p)),
            )
            .child(text(
                "Tools exposed: list_exchanges · inspect_exchange · compare_baseline · list_rules · propose_mock_rule (disabled until approved).",
                12.,
                p.muted,
            ))
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .child(mono(mcp_json, 11.5, p.ink)),
            )
            .child(
                row().child(
                    action("copy-mcp-cfg", "Copy MCP Config JSON", Some(Icon::Copy), true, p)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(mcp_json_copy.clone()));
                            app.notify_toast("Copied JetMan MCP config JSON", NoticeKind::Success, cx);
                        })),
                ),
            );

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(toggle_card)
            .child(config_card)
    }

    fn settings_appearance_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        // Left card: JetClash's exact 4-column circular gradient HeroUI Theme Orb Picker + Vibrant toggle
        let mut picker = col().gap(px(8.)).flex_shrink_0();
        for designs in DesignTheme::ALL.chunks(4) {
            let mut line = row().w_full();
            for design in designs.iter().copied() {
                let name = swatch(design).0;
                let selected = self.prefs.design_theme == design;
                line = line.child(
                    p.hit(("theme-orb", design as usize), name)
                        .aria_selected(selected)
                        .w(relative(0.25))
                        .flex_col()
                        .py(px(4.))
                        .gap(px(6.))
                        .rounded(px(p.radius.row))
                        .when(!selected, |s| s.hover(move |s| s.bg(p.hover)))
                        .child(SwatchOrb {
                            design,
                            selected,
                            p,
                        })
                        .child(
                            text(name, 12., if selected { p.ink } else { p.muted })
                                .font_weight(FontWeight::MEDIUM)
                                .whitespace_nowrap(),
                        )
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.apply_design_theme(design, w, cx);
                        })),
                );
            }
            picker = picker.child(line);
        }

        let colors_card = card(p)
            .w(px(320.))
            .flex_shrink_0()
            .p(px(16.))
            .gap(px(14.))
            .justify_between()
            .child(picker)
            .child(divider(p))
            .child(
                p.hit("vibrant-palette", "Vibrant palette")
                    .role(Role::Switch)
                    .aria_toggled(self.prefs.vibrant_palette.into())
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.appearance.vibrant"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(
                                i18n::t("settings.appearance.vibrant_hint"),
                                12.,
                                p.muted,
                            )),
                    )
                    .child(switch(self.prefs.vibrant_palette, p))
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.prefs.vibrant_palette = !app.prefs.vibrant_palette;
                        app.save_prefs();
                        theme::apply(Palette::new(&app.prefs, w.appearance()), cx);
                        cx.notify();
                    })),
            );

        // Right card: Appearance segmented track + Accent hex + Window Transparency Slider + Blur switch
        let modes = motion::track(p, "appearance-mode", Some(self.prefs.appearance as usize))
            .children(Appearance::ALL.into_iter().enumerate().map(|(i, mode)| {
                let lbl = match mode {
                    Appearance::System => i18n::t("settings.appearance.system"),
                    Appearance::Light => i18n::t("settings.appearance.light"),
                    Appearance::Dark => i18n::t("settings.appearance.dark"),
                };
                segment(("app-mode", i), lbl, self.prefs.appearance == mode, p)
                    .flex_1()
                    .min_w_0()
                    .px(px(4.))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.apply_appearance(mode, w, cx);
                    }))
            }));

        let appearance_icon = match self.prefs.appearance {
            Appearance::System => Icon::Monitor,
            Appearance::Light => Icon::Sun,
            Appearance::Dark => Icon::Moon,
        };

        let material_card = card(p)
            .flex_1()
            .p(px(16.))
            .gap(px(12.))
            .justify_between()
            .child(
                col()
                    .gap(px(8.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon(appearance_icon, 17., p.dim))
                            .child(
                                text(i18n::t("settings.appearance.title"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            ),
                    )
                    .child(modes),
            )
            .child(
                row()
                    .h(px(34.))
                    .px(px(4.))
                    .gap(px(8.))
                    .child(
                        text(i18n::t("settings.appearance.accent"), 14., p.ink)
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(spacer())
                    .child(dot(p.primary, 14.))
                    .child(mono(
                        format!("#{}", self.prefs.accent_hex(p.dark)),
                        12.5,
                        p.dim,
                    )),
            )
            .child(divider(p))
            .child(
                col()
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                text(i18n::t("settings.appearance.transparency"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(spacer())
                            .child(mono(format!("{}%", self.prefs.glass), 12.5, p.dim))
                            .child(
                                tool(
                                    "reset-glass",
                                    i18n::t("settings.appearance.reset_btn"),
                                    Icon::Refresh,
                                    p,
                                )
                                .on_click(cx.listener(
                                    |app, _, w, cx| {
                                        let def = Preferences::default().glass;
                                        app.prefs.glass = def;
                                        app.save_prefs();
                                        app.glass_slider.update(cx, |s, cx| {
                                            s.set_value(f32::from(def), w, cx);
                                        });
                                        w.set_background_appearance(theme::background(&app.prefs));
                                        theme::apply(Palette::new(&app.prefs, w.appearance()), cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div().mx(px(4.)).child(
                            Slider::new(&self.glass_slider)
                                .accessibility_label(i18n::t("settings.appearance.transparency"))
                                .bg(p.primary)
                                .text_color(p.on_primary),
                        ),
                    ),
            )
            .child(divider(p))
            .child(
                p.hit("window-blur", i18n::t("settings.appearance.blur"))
                    .role(Role::Switch)
                    .aria_toggled(self.prefs.window_blur.into())
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.appearance.blur"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(i18n::t("settings.appearance.blur_hint"), 12., p.muted)),
                    )
                    .child(switch(self.prefs.window_blur, p))
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.prefs.window_blur = !app.prefs.window_blur;
                        app.save_prefs();
                        w.set_background_appearance(theme::background(&app.prefs));
                        cx.notify();
                    })),
            );

        let studio = row()
            .items_stretch()
            .gap(px(12.))
            .flex_shrink_0()
            .child(colors_card)
            .child(material_card);

        let layout_card = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-split-right",
                Icon::Collapse,
                p.ink,
                i18n::t("settings.appearance.split_right"),
                i18n::t("settings.appearance.split_right_hint"),
                self.split_layout == SplitLayout::Right,
                p,
                |app, _, _, cx| {
                    app.split_layout = match app.split_layout {
                        SplitLayout::Bottom => SplitLayout::Right,
                        SplitLayout::Right => SplitLayout::Bottom,
                    };
                    app.persist_layout();
                    cx.notify();
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "set-sidebar-collapsed",
                Icon::List,
                p.ink,
                i18n::t("settings.appearance.collapse_sidebar"),
                i18n::t("settings.appearance.collapse_sidebar_hint"),
                self.prefs.collapsed,
                p,
                |app, _, _, cx| {
                    app.prefs.collapsed = !app.prefs.collapsed;
                    app.save_prefs();
                    cx.notify();
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-reset-layout",
                Icon::Refresh,
                i18n::t("settings.appearance.reset_layout"),
                i18n::t("settings.appearance.reset_layout_hint"),
                i18n::t("settings.appearance.reset_btn"),
                p,
                |app, _, _, cx| {
                    app.tree_width = 220.;
                    app.inspector_height = 320.;
                    app.inspector_width = 480.;
                    app.col_widths = ColumnWidths::default();
                    app.persist_layout();
                    app.notify_toast("Reset workbench layout sizes", NoticeKind::Info, cx);
                },
                cx,
            ));

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(studio)
            .child(layout_card)
    }

    fn settings_general_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        let root_str = display_home_path(&self.root);
        let rules_path = rules_file_path(&self.root);
        let rules_str = display_home_path(&rules_path);

        let mut lang_pills = row().gap(px(6.)).flex_wrap();
        let sys_selected = self.prefs.language.eq_ignore_ascii_case("system");
        lang_pills = lang_pills.child(
            p.hit("lang-system", i18n::t("settings.general.language_system"))
                .aria_selected(sys_selected)
                .h(px(28.))
                .px(px(11.))
                .rounded(px(p.radius.pill))
                .border_1()
                .border_color(if sys_selected { p.primary } else { p.edge })
                .when(sys_selected, |s| s.bg(p.tint))
                .when(!sys_selected, |s| {
                    s.bg(p.soft).hover(move |s| s.bg(p.hover))
                })
                .child(text(
                    i18n::t("settings.general.language_system"),
                    12.,
                    if sys_selected { p.blue } else { p.ink },
                ))
                .on_click(cx.listener(|app, _, w, cx| {
                    app.apply_language("system".into(), w, cx);
                })),
        );
        for lang in i18n::languages() {
            let tag = lang.tag;
            let selected = !sys_selected && i18n::active_tag() == tag;
            lang_pills = lang_pills.child(
                p.hit(SharedString::from(format!("lang-{tag}")), lang.native_name)
                    .aria_selected(selected)
                    .h(px(28.))
                    .px(px(11.))
                    .rounded(px(p.radius.pill))
                    .border_1()
                    .border_color(if selected { p.primary } else { p.edge })
                    .when(selected, |s| s.bg(p.tint))
                    .when(!selected, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                    .child(text(
                        lang.native_name,
                        12.,
                        if selected { p.blue } else { p.ink },
                    ))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.apply_language(tag.to_string(), w, cx);
                    })),
            );
        }

        let language_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.))
                    .child(icon_plate(Icon::Globe, p.blue, p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text(i18n::t("settings.general.language"), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(
                                i18n::t("settings.general.language_hint"),
                                12.,
                                p.muted,
                            )),
                    ),
            )
            .child(lang_pills);

        let grouped = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_detail_row(
                "gen-about",
                Icon::Info,
                i18n::t("settings.general.about"),
                i18n::t("app.tagline"),
                format!("v{}", env!("CARGO_PKG_VERSION")),
                p,
                |app, _, _, cx| {
                    app.notify_toast(
                        format!(
                            "JetMan v{} · Rust + GPUI + HeroUI",
                            env!("CARGO_PKG_VERSION")
                        ),
                        NoticeKind::Info,
                        cx,
                    );
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "gen-restore-session",
                Icon::Clock,
                if self.prefs.restore_session {
                    p.blue
                } else {
                    p.ink
                },
                i18n::t("settings.general.restore_session"),
                i18n::t("settings.general.restore_session_hint"),
                self.prefs.restore_session,
                p,
                |app, _, _, cx| {
                    app.prefs.restore_session = !app.prefs.restore_session;
                    app.save_prefs();
                    if app.prefs.restore_session {
                        app.auto_save_session();
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-open-session",
                Icon::File,
                i18n::t("settings.general.open_session"),
                i18n::t("settings.general.open_session_hint"),
                "⌘ O",
                p,
                |app, _, _, cx| app.open_session_file_dialog(cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-save-session",
                Icon::Export,
                i18n::t("settings.general.save_session"),
                i18n::t("settings.general.save_session_hint"),
                "⌘ S",
                p,
                |app, _, _, cx| app.save_session_file_dialog(false, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-export-har",
                Icon::Export,
                i18n::t("settings.general.export_har"),
                i18n::t("settings.general.export_har_hint"),
                "⌘ ⇧ E",
                p,
                |app, _, _, cx| app.save_session_file_dialog(true, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-data-dir",
                Icon::File,
                i18n::t("settings.general.data_dir"),
                i18n::t("settings.general.data_dir_hint"),
                root_str,
                p,
                |app, _, _, cx| cx.reveal_path(&app.root),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-rules-file",
                Icon::Rules,
                i18n::t("settings.general.rules_file"),
                i18n::t("settings.general.rules_file_hint"),
                rules_str,
                p,
                move |_, _, _, cx| cx.reveal_path(&rules_path),
                cx,
            ));

        let shortcuts = card(p)
            .p(px(16.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(strong(i18n::t("settings.general.shortcuts"), 13.5, p.ink))
            .child(shortcut_row("⌘ F", i18n::t("header.search_placeholder"), p))
            .child(shortcut_row("⌘ R", i18n::t("nav.traffic"), p))
            .child(shortcut_row("⌘ ⇧ L", i18n::t("modal.repeat.title"), p))
            .child(shortcut_row("⌘ ⇧ R", i18n::t("header.recording"), p))
            .child(shortcut_row(
                "⌘ O",
                i18n::t("settings.general.open_session"),
                p,
            ))
            .child(shortcut_row(
                "⌘ S",
                i18n::t("settings.general.save_session"),
                p,
            ))
            .child(shortcut_row(
                "⌘ ⇧ E",
                i18n::t("settings.general.export_har"),
                p,
            ))
            .child(shortcut_row("⌘ E", i18n::t("inspector.compose"), p))
            .child(shortcut_row("⌘ I", i18n::t("header.import"), p))
            .child(shortcut_row("⌘ K", i18n::t("header.clear"), p));

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(language_card)
            .child(grouped)
            .child(shortcuts)
    }
}

fn shortcut_row(keys: &'static str, desc: &'static str, p: Palette) -> Div {
    row()
        .gap(px(10.))
        .child(
            center()
                .min_w(px(64.))
                .h(px(22.))
                .px(px(6.))
                .rounded(px(p.radius.sm))
                .bg(p.soft)
                .border_1()
                .border_color(p.line)
                .child(mono(keys, 11., p.ink)),
        )
        .child(text(desc, 12.5, p.dim))
}
