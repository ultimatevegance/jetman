use super::*;
use jetman_os::{detect_lan_ipv4, mobile_guide};
use qrcode::{Color as QrColor, QrCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobilePlatform {
    Ios,
    Android,
    IosSimulator,
    AndroidEmulator,
}

impl MobilePlatform {
    pub const ALL: [Self; 4] = [
        Self::Ios,
        Self::Android,
        Self::IosSimulator,
        Self::AndroidEmulator,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ios => "iOS / iPadOS",
            Self::Android => "Android",
            Self::IosSimulator => "iOS Simulator",
            Self::AndroidEmulator => "Android Emulator",
        }
    }
}

fn render_qr_card(url: &str, p: Palette) -> Div {
    let modules: Option<(usize, Vec<bool>)> = QrCode::new(url.as_bytes()).ok().map(|code| {
        let w = code.width();
        let bits = code
            .into_colors()
            .into_iter()
            .map(|c| matches!(c, QrColor::Dark))
            .collect();
        (w, bits)
    });

    let size_px = 168.0f32;
    let qr_canvas = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            w.paint_quad(fill(bounds, rgb(0xffffff)).corner_radii(px(10.)));
            let Some((width, ref bits)) = modules else {
                return;
            };
            let quiet = 2usize;
            let total = (width + quiet * 2) as f32;
            let cell = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) / total)
                .floor()
                .max(1.0);
            let drawn = cell * total;
            let ox =
                f32::from(bounds.origin.x) + ((f32::from(bounds.size.width) - drawn) * 0.5).floor();
            let oy = f32::from(bounds.origin.y)
                + ((f32::from(bounds.size.height) - drawn) * 0.5).floor();
            let dark = rgb(0x09090b);

            for y in 0..width {
                for x in 0..width {
                    if bits[y * width + x] {
                        let rect = Bounds::new(
                            point(
                                px(ox + (x + quiet) as f32 * cell),
                                px(oy + (y + quiet) as f32 * cell),
                            ),
                            size(px(cell), px(cell)),
                        );
                        w.paint_quad(fill(rect, dark));
                    }
                }
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0();

    col()
        .items_center()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(p.radius.panel))
        .bg(p.soft)
        .border_1()
        .border_color(p.edge)
        .child(qr_canvas)
        .child(text("Scan on iOS / Android", 11., p.muted))
}

impl JetMan {
    pub(super) fn render_mobile(&self, p: Palette, cx: &Context<Self>) -> Div {
        let port = self.proxy_status.addr.port();
        let lan_ip = self
            .lan_ip
            .clone()
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let guide = mobile_guide(&lan_ip, port, &self.ca_cert_path);
        let allow_lan = self.prefs.allow_lan;
        let lan_proxy_addr = format!("{lan_ip}:{port}");
        let lan_proxy_copy = lan_proxy_addr.clone();
        let portal_url_copy = guide.portal_url.clone();

        let plat_tabs = motion::track(p, "mobile-platform", Some(self.mobile_tab as usize))
            .children(
                MobilePlatform::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(i, plat)| {
                        segment(("mplat", i), plat.label(), self.mobile_tab == plat, p)
                            .flex_1()
                            .min_w_0()
                            .px(px(6.))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.mobile_tab = plat;
                                cx.notify();
                            }))
                    }),
            );

        let platform_detail = match self.mobile_tab {
            MobilePlatform::Ios => {
                let profile_url = guide.ios_profile_url.clone();
                card(p)
                    .p(px(14.))
                    .gap(px(8.))
                    .child(strong("iOS / iPadOS HTTPS + WSS + SSE Setup", 13., p.ink))
                    .child(step_row("1", "Enable 'Allow LAN Connections' above so your iPhone/iPad can reach JetMan over Wi-Fi.", p))
                    .child(step_row("2", &format!("Scan the QR code with Camera (or open {} in Safari) and tap 'Download iOS Profile (.mobileconfig)'.", guide.portal_url), p))
                    .child(step_row("3", "Open Settings → Profile Downloaded → Install JetMan Local Root CA.", p))
                    .child(step_row("4", "CRITICAL: Open Settings → General → About → Certificate Trust Settings and toggle ON full trust for JetMan Local Root CA (required for HTTPS, WSS, and SSE).", p))
                    .child(step_row("5", &format!("In Wi-Fi Settings → Configure Proxy → Manual, enter Server = {lan_ip}, Port = {port}."), p))
                    .child(
                        row()
                            .pt(px(4.))
                            .gap(px(8.))
                            .child(
                                action("copy-ios-profile", "Copy .mobileconfig URL", Some(Icon::Copy), false, p)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(profile_url.clone()));
                                        app.notify_toast("Copied iOS profile URL", NoticeKind::Success, cx);
                                    })),
                            ),
                    )
            }
            MobilePlatform::Android => {
                let cert_url = guide.android_cert_url.clone();
                let xml = guide.android_xml.to_string();
                let xml_copy = xml.clone();
                card(p)
                    .p(px(14.))
                    .gap(px(8.))
                    .child(strong("Android HTTPS + WSS + SSE Setup", 13., p.ink))
                    .child(step_row("1", "Enable 'Allow LAN Connections' and scan the QR code to download JetMan-Root-CA.crt.", p))
                    .child(step_row("2", "Go to Settings → Security → Encryption & Credentials → Install a certificate → CA certificate and select JetMan-Root-CA.crt.", p))
                    .child(step_row("3", &format!("Configure Wi-Fi HTTP Proxy to {lan_ip}:{port}."), p))
                    .child(step_row("4", "Android 7+ apps ignore user CAs by default for HTTPS/WSS/SSE unless your debug build includes network_security_config.xml:", p))
                    .child(
                        div()
                            .p(px(10.))
                            .rounded(px(p.radius.row))
                            .bg(p.soft)
                            .child(mono(xml, 11.5, p.ink)),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                action("copy-android-xml", "Copy network_security_config.xml", Some(Icon::Copy), true, p)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(xml_copy.clone()));
                                        app.notify_toast("Copied Android network_security_config.xml", NoticeKind::Success, cx);
                                    })),
                            )
                            .child(
                                action("copy-android-cert", "Copy .crt URL", Some(Icon::Copy), false, p)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(cert_url.clone()));
                                        app.notify_toast("Copied Android CA URL", NoticeKind::Success, cx);
                                    })),
                            ),
                    )
            }
            MobilePlatform::IosSimulator => {
                let cmd = guide.ios_sim_cmd.clone();
                let cmd_copy = cmd.clone();
                card(p)
                    .p(px(14.))
                    .gap(px(8.))
                    .child(strong("iOS Simulator (One Command)", 13., p.ink))
                    .child(text(
                        "Boot an Xcode iOS Simulator and install the JetMan Root CA directly into the simulator trust store (works for HTTPS, WSS, and SSE):",
                        12.,
                        p.muted,
                    ))
                    .child(
                        div()
                            .p(px(10.))
                            .rounded(px(p.radius.row))
                            .bg(p.soft)
                            .child(mono(cmd, 11.5, p.ink)),
                    )
                    .child(
                        row().child(
                            action("copy-sim-cmd", "Copy xcrun simctl Command", Some(Icon::Terminal), true, p)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(cmd_copy.clone()));
                                    app.notify_toast("Copied iOS Simulator CA command", NoticeKind::Success, cx);
                                })),
                        ),
                    )
            }
            MobilePlatform::AndroidEmulator => {
                let adb = guide.android_adb_cmd.clone();
                let adb_copy = adb.clone();
                let emu_cmd =
                    format!("emulator -avd <AVD_NAME> -http-proxy http://127.0.0.1:{port}");
                card(p)
                    .p(px(14.))
                    .gap(px(8.))
                    .child(strong("Android Emulator (ADB Reverse + Proxy)", 13., p.ink))
                    .child(text(
                        "Forward localhost port into the emulator via ADB, or launch the AVD with -http-proxy:",
                        12.,
                        p.muted,
                    ))
                    .child(
                        div()
                            .p(px(10.))
                            .rounded(px(p.radius.row))
                            .bg(p.soft)
                            .child(mono(format!("{adb}\n{emu_cmd}"), 11.5, p.ink)),
                    )
                    .child(
                        row().child(
                            action("copy-adb-cmd", "Copy adb reverse Command", Some(Icon::Terminal), true, p)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(adb_copy.clone()));
                                    app.notify_toast("Copied adb reverse command", NoticeKind::Success, cx);
                                })),
                        ),
                    )
            }
        };

        col().flex_1().min_h_0().child(
            scroll("mobile-page")
                .p(px(20.))
                .pb(px(24.))
                .gap(px(12.))
                .child(
                    card(p).p(px(14.)).flex_shrink_0().child(
                        row()
                            .w_full()
                            .min_w_0()
                            .gap(px(12.))
                            .child(
                                center()
                                    .size(px(34.))
                                    .rounded(px(p.radius.row.max(6.)))
                                    .bg(p.green.alpha(0.14))
                                    .flex_shrink_0()
                                    .child(icon(Icon::Shield, 18., p.green)),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(strong(i18n::t("mobile.banner_title"), 13.5, p.ink))
                                    .child(text(i18n::t("mobile.banner_desc"), 12., p.muted)),
                            )
                            .child(badge(i18n::t("mobile.leaf_badge"), p.green, p)),
                    ),
                )
                .child(
                    card(p).p(px(16.)).flex_shrink_0().child(
                        row()
                            .w_full()
                            .min_w_0()
                            .gap(px(16.))
                            .items_start()
                            .child(render_qr_card(&guide.portal_url, p))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.))
                                    .child(
                                        row()
                                            .gap(px(10.))
                                            .child(
                                                col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(strong(
                                                        i18n::t("mobile.allow_lan_title"),
                                                        13.5,
                                                        p.ink,
                                                    ))
                                                    .child(text(
                                                        if allow_lan {
                                                            i18n::t("mobile.allow_lan_on")
                                                        } else {
                                                            i18n::t("mobile.allow_lan_off")
                                                        },
                                                        12.,
                                                        if allow_lan { p.green } else { p.amber },
                                                    )),
                                            )
                                            .child(
                                                p.hit(
                                                    "toggle-allow-lan",
                                                    "Toggle Allow LAN Connections",
                                                )
                                                .child(switch(allow_lan, p))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.toggle_allow_lan(cx);
                                                })),
                                            ),
                                    )
                                    .child(divider(p))
                                    .child(info_pair("LAN Proxy", &lan_proxy_addr, p))
                                    .child(info_pair("Cert Portal", &guide.portal_url, p))
                                    .child(info_pair(
                                        "Short Aliases",
                                        "http://jetman.local  ·  http://chls.pro/ssl",
                                        p,
                                    ))
                                    .child(info_pair("SHA-256", &self.ca_fingerprint, p))
                                    .child(
                                        row()
                                            .pt(px(2.))
                                            .gap(px(8.))
                                            .flex_wrap()
                                            .child(
                                                action(
                                                    "copy-lan-proxy",
                                                    i18n::t("mobile.copy_lan"),
                                                    Some(Icon::Copy),
                                                    true,
                                                    p,
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            lan_proxy_copy.clone(),
                                                        ),
                                                    );
                                                    app.notify_toast(
                                                        format!(
                                                            "Copied LAN proxy {lan_proxy_copy}"
                                                        ),
                                                        NoticeKind::Success,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                action(
                                                    "copy-portal-url",
                                                    i18n::t("mobile.copy_portal"),
                                                    Some(Icon::Globe),
                                                    false,
                                                    p,
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            portal_url_copy.clone(),
                                                        ),
                                                    );
                                                    app.notify_toast(
                                                        "Copied cert portal URL",
                                                        NoticeKind::Success,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                action(
                                                    "refresh-lan-ip",
                                                    i18n::t("mobile.refresh_ip"),
                                                    Some(Icon::Refresh),
                                                    false,
                                                    p,
                                                )
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.lan_ip = detect_lan_ipv4();
                                                    app.notify_toast(
                                                        "Refreshed LAN IP",
                                                        NoticeKind::Info,
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    ),
                            ),
                    ),
                )
                .child(plat_tabs)
                .child(platform_detail.flex_shrink_0()),
        )
    }
}

fn info_pair(label: &'static str, value: &str, p: Palette) -> Div {
    row()
        .gap(px(8.))
        .child(
            div()
                .w(px(94.))
                .flex_shrink_0()
                .child(text(label, 12., p.muted)),
        )
        .child(
            mono(value.to_string(), 11.5, p.ink)
                .min_w_0()
                .flex_1()
                .truncate(),
        )
}

fn step_row(num: &'static str, body: &str, p: Palette) -> Div {
    row()
        .items_start()
        .gap(px(8.))
        .child(
            center()
                .size(px(20.))
                .rounded_full()
                .bg(p.tint)
                .flex_shrink_0()
                .child(mono(num, 11., p.blue).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(text(body.to_string(), 12.5, p.dim).flex_1().min_w_0())
}
