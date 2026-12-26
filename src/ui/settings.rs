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
            Self::Proxy => "Proxy",
            Self::Certificates => "Certificates",
            Self::AgentMcp => "AI & MCP",
            Self::Appearance => "Appearance",
            Self::General => "General",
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
        let port = self.proxy_status.addr.port();
        let snippet = targeted_capture_snippet(
            &self.proxy_status.addr.to_string(),
            &self.ca_cert_path,
            self.shell_kind,
        );

        let sys_hint = if let Some(ref svc) = self.sys_proxy_service {
            format!(
                "Active on {svc} → 127.0.0.1:{port}. Restores original OS proxy automatically on disable or quit."
            )
        } else {
            "Applies to apps using OS proxy. Snapshots prior proxy (e.g. JetClash) and auto-chains it as Upstream."
                .into()
        };

        let lan_hint = if self.prefs.allow_lan {
            format!(
                "Listening on 0.0.0.0:{port} ({}). Mobile devices on the same Wi-Fi can connect.",
                self.lan_ip.as_deref().unwrap_or("LAN")
            )
        } else {
            format!("Loopback only (127.0.0.1:{port}). Enable to accept iOS/Android Wi-Fi traffic.")
        };

        let core_card = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-sys-proxy",
                Icon::Globe,
                if self.sys_proxy_active {
                    p.green
                } else {
                    p.ink
                },
                "System proxy",
                sys_hint,
                self.sys_proxy_active,
                p,
                |app, _, w, cx| app.toggle_system_proxy(w, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "set-ssl-decrypt",
                Icon::Shield,
                if self.prefs.ssl_decrypt_all {
                    p.green
                } else {
                    p.ink
                },
                "HTTPS / WSS / SSE TLS decryption",
                "Dynamically sign 365-day leaf certificates with JetMan Local Root CA.",
                self.prefs.ssl_decrypt_all,
                p,
                |app, _, _, cx| app.toggle_ssl_decrypt(cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_toggle_row(
                "set-allow-lan",
                Icon::Wifi,
                if self.prefs.allow_lan { p.blue } else { p.ink },
                "Allow LAN connections",
                lan_hint,
                self.prefs.allow_lan,
                p,
                |app, _, _, cx| app.toggle_allow_lan(cx),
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
                    .gap(px(10.))
                    .child(icon_plate(Icon::Network, p.blue, p))
                    .child(
                        col()
                            .flex_1()
                            .gap(px(2.))
                            .child(text("Upstream proxy chaining", 14., p.ink).font_weight(FontWeight::MEDIUM))
                            .child(text(
                                "Chain outbound traffic through HTTP/HTTPS or SOCKS5/SOCKS5h proxies (supports user:pass@host:port auth).",
                                12.,
                                p.muted,
                            )),
                    )
                    .child(
                        action("rescan-upstream", "Rescan", Some(Icon::Refresh), false, p)
                            .h(px(28.))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.detected_proxies = detect_local_proxies(app.prefs.proxy_port);
                                app.notify_toast(
                                    format!("Detected {} local proxy ports", app.detected_proxies.len()),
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
                                        .aria_label("Upstream proxy URL")
                                        .appearance(false)
                                        .text_size(px(13.)),
                                ),
                            ),
                    )
                    .child(
                        action("apply-upstream", "Apply", None, true, p).on_click(cx.listener(
                            |app, _, w, cx| {
                                let v = app.upstream_input.read(cx).value().to_string();
                                app.set_upstream_proxy(v, w, cx);
                            },
                        )),
                    )
                    .child(
                        action("clear-upstream", "Direct", None, false, p).on_click(cx.listener(
                            |app, _, w, cx| {
                                app.set_upstream_proxy(String::new(), w, cx);
                            },
                        )),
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
                    .gap(px(10.))
                    .child(icon_plate(Icon::Terminal, p.green, p))
                    .child(
                        col()
                            .flex_1()
                            .gap(px(2.))
                            .child(text("Targeted capture shell env", 14., p.ink).font_weight(FontWeight::MEDIUM))
                            .child(text(
                                "Zero global noise: route a single terminal session and trust JetMan Root CA only in that shell.",
                                12.,
                                p.muted,
                            )),
                    )
                    .child(shell_btn(ShellKind::Posix, "zsh / bash"))
                    .child(shell_btn(ShellKind::Fish, "fish"))
                    .child(shell_btn(ShellKind::PowerShell, "PowerShell")),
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
                    action("settings-copy-env", "Copy Shell Env", Some(Icon::Copy), true, p)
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
                    prof.label(),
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
                    prof.short_label(),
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
            format!(
                "Active: {} · Latency {} ms · Down {} KB/s · Up {} KB/s · Drop {}%",
                active_throttle.profile.label(),
                active_throttle.latency_ms,
                active_throttle.download_kbps,
                active_throttle.upload_kbps,
                active_throttle.drop_rate_pct
            )
        } else {
            "No bandwidth cap or artificial latency — traffic runs at full native speed.".into()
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
                                text("Network conditioning (Throttling)", 14., p.ink)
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
        let guide = trust_guide(&self.ca_cert_path);
        let install_cmd = guide.install_command.clone();
        let fp = self.ca_fingerprint.clone();
        let cert_path_str = self.ca_cert_path.display().to_string();

        let grouped = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_toggle_row(
                "set-redact-export",
                Icon::EyeOff,
                p.ink,
                "Redact secrets on export",
                "Mask Authorization, Cookie, Set-Cookie, and API key headers in cURL, HAR, and MCP.",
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
                "Mobile & Simulator certificate onboarding",
                "Scan QR code to install iOS .mobileconfig or Android .crt over Wi-Fi.",
                "Mobile & CA",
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
                "Root CA SHA-256 fingerprint",
                "Click to copy the local certificate thumbprint for verification.",
                fp.clone(),
                p,
                move |app, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fp.clone()));
                    app.notify_toast("Copied CA SHA-256 fingerprint", NoticeKind::Success, cx);
                },
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "set-reveal-ca",
                Icon::File,
                "Root CA file location",
                "Reveal JetMan-Root-CA.pem in Finder / File Explorer.",
                cert_path_str,
                p,
                |app, _, _, cx| cx.reveal_path(&app.ca_cert_path),
                cx,
            ));

        let trust_card = card(p)
            .p(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(icon_plate(Icon::Shield, p.amber, p))
                    .child(
                        col()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                text(format!("Install Root CA on {}", guide.platform), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(guide.notes, 12., p.muted)),
                    ),
            )
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .child(mono(install_cmd.clone(), 11.5, p.ink)),
            )
            .child(
                row().child(
                    action(
                        "copy-ca-cmd",
                        "Copy Trust Command",
                        Some(Icon::Copy),
                        true,
                        p,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(install_cmd.clone()));
                        app.notify_toast("Copied CA trust command", NoticeKind::Success, cx);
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
                                text("SSL Proxying Bypass List (Cert-Pinned Domains)", 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(
                                "Domains listed here bypass MITM decryption (raw TCP tunnel) so certificate-pinned apps like Apple iCloud or banking SDKs never break.",
                                12.,
                                p.muted,
                            )),
                    ),
            )
            .when(!self.prefs.ssl_bypass_hosts.is_empty(), |s| s.child(bypass_pills))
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
                        action("add-ssl-bypass", "Add Bypass", Some(Icon::Plus), true, p).on_click(
                            cx.listener(|app, _, w, cx| {
                                let v = app.ssl_bypass_input.read(cx).value().to_string();
                                app.add_ssl_bypass_host(v, cx);
                                app.ssl_bypass_input
                                    .update(cx, |s, cx| s.set_value("", w, cx));
                            }),
                        ),
                    ),
            );

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(grouped)
            .child(bypass_card)
            .child(trust_card)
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
                if self.mcp_status.running { p.purple } else { p.ink },
                "Enable local MCP Server",
                "Loopback-only (127.0.0.1). Exposes redacted traffic inspection & regression diff to AI coding agents.",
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
                                text("Vibrant palette", 14., p.ink).font_weight(FontWeight::MEDIUM),
                            )
                            .child(text("More saturated, less contrast", 12., p.muted)),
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
                segment(
                    ("app-mode", i),
                    mode.label(),
                    self.prefs.appearance == mode,
                    p,
                )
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
                            .child(text("Appearance", 14., p.ink).font_weight(FontWeight::MEDIUM)),
                    )
                    .child(modes),
            )
            .child(
                row()
                    .h(px(34.))
                    .px(px(4.))
                    .gap(px(8.))
                    .child(text("Theme accent", 14., p.ink).font_weight(FontWeight::MEDIUM))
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
                                text("Window transparency", 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(spacer())
                            .child(mono(format!("{}%", self.prefs.glass), 12.5, p.dim))
                            .child(tool("reset-glass", "Reset", Icon::Refresh, p).on_click(
                                cx.listener(|app, _, w, cx| {
                                    let def = Preferences::default().glass;
                                    app.prefs.glass = def;
                                    app.save_prefs();
                                    app.glass_slider.update(cx, |s, cx| {
                                        s.set_value(f32::from(def), w, cx);
                                    });
                                    w.set_background_appearance(theme::background(&app.prefs));
                                    theme::apply(Palette::new(&app.prefs, w.appearance()), cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div().mx(px(4.)).child(
                            Slider::new(&self.glass_slider)
                                .accessibility_label("Window transparency")
                                .bg(p.primary)
                                .text_color(p.on_primary),
                        ),
                    ),
            )
            .child(divider(p))
            .child(
                p.hit("window-blur", "Background blur")
                    .role(Role::Switch)
                    .aria_toggled(self.prefs.window_blur.into())
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                text("Background blur", 14., p.ink).font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(
                                "Use native blur when the window is translucent.",
                                12.,
                                p.muted,
                            )),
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
                "Side-by-side inspector layout",
                "Place the Inspector on the right of the Traffic table instead of the bottom.",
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
                "Collapse sidebar",
                "Keep navigation compact to maximize horizontal table width.",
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
                "Reset workbench panel & column sizes",
                "Restore default Domain/App tree width, Inspector size, and column widths.",
                "Reset",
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
        let root_str = self.root.display().to_string();
        let rules_path = rules_file_path(&self.root);
        let rules_str = rules_path.display().to_string();

        let grouped = card(p)
            .p(px(4.))
            .flex_shrink_0()
            .child(self.setting_detail_row(
                "gen-about",
                Icon::Info,
                "About JetMan",
                "Native Rust + GPUI HTTP Debugger & Inspector (HeroUI Workbench).",
                format!("v{}", env!("CARGO_PKG_VERSION")),
                p,
                |app, _, _, cx| {
                    app.notify_toast(
                        format!("JetMan v{} · Rust + GPUI + HeroUI", env!("CARGO_PKG_VERSION")),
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
                if self.prefs.restore_session { p.blue } else { p.ink },
                "Persist session & bookmarks across restarts",
                "Automatically saves recent captured traffic, pinned domains/apps, and baseline to session.jman.json.",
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
                "Open session file (.jman / .har)",
                "Load a saved JetMan session archive or standard HAR 1.2 recording from disk.",
                "⌘ O",
                p,
                |app, _, _, cx| app.open_session_file_dialog(cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-save-session",
                Icon::Export,
                "Save session archive (.jman)",
                "Export all captured exchanges, pins, mutation traces, and baseline to a .jman file.",
                "⌘ S",
                p,
                |app, _, _, cx| app.save_session_file_dialog(false, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-export-har",
                Icon::Export,
                "Export session as HAR 1.2 (.har)",
                "Save standard HAR 1.2 file for Chrome DevTools, Charles, or Proxyman interop.",
                "⌘ ⇧ E",
                p,
                |app, _, _, cx| app.save_session_file_dialog(true, cx),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-data-dir",
                Icon::File,
                "Show data folder",
                "Preferences, local Root CA, and system proxy backups.",
                root_str,
                p,
                |app, _, _, cx| cx.reveal_path(&app.root),
                cx,
            ))
            .child(inset_divider(p))
            .child(self.setting_detail_row(
                "gen-rules-file",
                Icon::Rules,
                "Show rules.jetman.toml",
                "Declarative Rules-as-Code file synced with the Rules view.",
                rules_str,
                p,
                move |_, _, _, cx| cx.reveal_path(&rules_path),
                cx,
            ));

        let shortcuts = card(p)
            .p(px(16.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(strong("Keyboard Shortcuts", 13.5, p.ink))
            .child(shortcut_row("⌘ F", "Focus Traffic filter query", p))
            .child(shortcut_row(
                "⌘ R",
                "Repeat selected request immediately",
                p,
            ))
            .child(shortcut_row(
                "⌘ ⇧ L",
                "Open Repeat Advanced (concurrent load replay)",
                p,
            ))
            .child(shortcut_row("⌘ ⇧ R", "Toggle Recording pause / resume", p))
            .child(shortcut_row(
                "⌘ O",
                "Open .jman or .har session file from disk",
                p,
            ))
            .child(shortcut_row(
                "⌘ S",
                "Save session archive (.jman) to disk",
                p,
            ))
            .child(shortcut_row("⌘ ⇧ E", "Export session as HAR 1.2 (.har)", p))
            .child(shortcut_row("⌘ E", "Open selected exchange in Compose", p))
            .child(shortcut_row("⌘ I", "Paste HAR 1.2 or cURL command", p))
            .child(shortcut_row("⌘ K", "Clear Traffic session", p))
            .child(shortcut_row("⌘ B", "Toggle navigation sidebar", p))
            .child(shortcut_row("⌘ 1 – 6", "Switch workspace pages", p));

        col()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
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
