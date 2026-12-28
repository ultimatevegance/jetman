use super::i18n::t;
use super::*;
use jetman_os::{detect_lan_ipv4, mobile_guide};
use jetman_proxy::CAPTURE_CHECK_URL;
use qrcode::{Color as QrColor, QrCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobilePlatform {
    Ios,
    Android,
    IosSimulator,
    AndroidEmulator,
}

impl MobilePlatform {
    fn from_choices(physical: bool, ios: bool) -> Self {
        match (physical, ios) {
            (true, true) => Self::Ios,
            (true, false) => Self::Android,
            (false, true) => Self::IosSimulator,
            (false, false) => Self::AndroidEmulator,
        }
    }
}

fn render_qr_card(url: &str, caption: &'static str, p: Palette) -> Div {
    let modules = QrCode::new(url.as_bytes())
        .ok()
        .map(|code| (code.width(), code.into_colors()));
    let qr_canvas = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            w.paint_quad(fill(bounds, rgb(0xffffff)).corner_radii(px(10.)));
            let Some((width, ref bits)) = modules else {
                return;
            };
            // Leave four clear modules around the code for phone cameras.
            let total = (width + 8) as f32;
            let cell = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) / total)
                .floor()
                .max(1.0);
            let drawn = cell * width as f32;
            let ox =
                f32::from(bounds.origin.x) + ((f32::from(bounds.size.width) - drawn) * 0.5).floor();
            let oy = f32::from(bounds.origin.y)
                + ((f32::from(bounds.size.height) - drawn) * 0.5).floor();
            for y in 0..width {
                for x in 0..width {
                    if matches!(bits[y * width + x], QrColor::Dark) {
                        let rect = Bounds::new(
                            point(px(ox + x as f32 * cell), px(oy + y as f32 * cell)),
                            size(px(cell), px(cell)),
                        );
                        w.paint_quad(fill(rect, rgb(0x09090b)));
                    }
                }
            }
        },
    )
    .size(px(152.))
    .flex_shrink_0();

    col()
        .items_center()
        .gap(px(6.))
        .flex_shrink_0()
        .child(qr_canvas)
        .child(text(caption, 11.5, p.muted))
}

impl JetMan {
    pub(super) fn render_mobile(&self, p: Palette, cx: &Context<Self>) -> Div {
        let status = &self.proxy_status;
        let port = status.addr.port();
        let lan = self.lan_ip.as_deref().filter(|host| {
            host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
                !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_link_local()
                    && !ip.is_multicast()
                    && !ip.is_broadcast()
            })
        });
        let listening = status.listening && status.allow_lan && port != 0;
        let ready = listening && lan.is_some();
        let ios = matches!(
            self.mobile_tab,
            MobilePlatform::Ios | MobilePlatform::IosSimulator
        );
        let phone = matches!(
            self.mobile_tab,
            MobilePlatform::Ios | MobilePlatform::Android
        );
        let https = self.mobile_https;
        let copy = |id: &'static str, label: &'static str, value: String| {
            action(id, label, Some(Icon::Copy), false, p).on_click(cx.listener(
                move |app, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    app.notify_toast(t("common.copied"), NoticeKind::Success, cx);
                },
            ))
        };
        let fingerprint =
            || {
                col()
                    .gap(px(3.))
                    .child(text("SHA-256", 12., p.muted))
                    .children(self.ca_fingerprint.as_bytes().chunks(48).map(|chunk| {
                        mono(String::from_utf8_lossy(chunk).into_owned(), 11.5, p.ink)
                    }))
            };
        let android_debug = |xml: &'static str| {
            col()
                .gap(px(8.))
                .child(text(t("mobile.guide.xml"), 12.5, p.dim))
                .child(code_block(xml.into(), p))
                .child(row().child(copy(
                    "copy-android-xml",
                    t("mobile.guide.copy_xml"),
                    xml.into(),
                )))
        };
        let choice = |id: &'static str, label: &'static str, physical, apple| {
            let target = MobilePlatform::from_choices(physical, apple);
            segment(id, label, self.mobile_tab == target, p)
                .flex_1()
                .min_w_0()
                .px(px(6.))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if app.mobile_tab != target {
                        app.mobile_tab = target;
                        app.mobile_https = false;
                        cx.notify();
                    }
                }))
        };
        let tabs = row()
            .gap(px(12.))
            .flex_wrap()
            .flex_shrink_0()
            .child(
                motion::track(p, "mobile-device", Some(usize::from(!phone)))
                    .flex_1()
                    .min_w(px(260.))
                    .child(choice(
                        "mobile-physical",
                        t("mobile.guide.physical"),
                        true,
                        ios,
                    ))
                    .child(choice(
                        "mobile-simulator",
                        t("mobile.guide.simulator"),
                        false,
                        ios,
                    )),
            )
            .child(
                motion::track(p, "mobile-platform", Some(usize::from(!ios)))
                    .flex_1()
                    .min_w(px(244.))
                    .child(choice(
                        "mobile-ios",
                        if phone { "iOS / iPadOS" } else { "iOS" },
                        phone,
                        true,
                    ))
                    .child(choice("mobile-android", "Android", phone, false)),
            );
        let page = scroll("mobile-page")
            .p(px(16.))
            .pb(px(24.))
            .gap(px(12.))
            .child(tabs)
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .flex_shrink_0()
                    .child(
                        strong(
                            if https {
                                t("mobile.guide.https")
                            } else {
                                t("mobile.guide.http")
                            },
                            14.,
                            p.ink,
                        )
                        .flex_1()
                        .min_w(px(180.)),
                    )
                    .child(
                        action(
                            "mobile-https",
                            if https {
                                t("mobile.guide.back")
                            } else {
                                t("mobile.guide.setup_https")
                            },
                            (!https).then_some(Icon::Shield),
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.mobile_https = !app.mobile_https;
                            cx.notify();
                        })),
                    )
                    .when(!status.recording, |r| {
                        r.child(
                            action("mobile-record", t("mobile.guide.resume"), None, true, p)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if !app.proxy_status.recording {
                                        app.toggle_recording(cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        action("mobile-traffic", t("nav.traffic"), None, false, p).on_click(
                            cx.listener(|app, _, w, cx| {
                                app.prepare_capture(w, cx);
                                app.navigate(Page::Traffic, cx);
                            }),
                        ),
                    ),
            );

        if !phone {
            // Only the simulator commands use the desktop's loopback interface.
            let guide = mobile_guide("127.0.0.1", port, &self.ca_cert_path);
            if https {
                let details = section(p)
                    .when(ios, |c| {
                        c.child(text(t("mobile.guide.sim_ca"), 12.5, p.dim))
                            .child(code_block(guide.ios_sim_cmd.clone(), p))
                            .child(row().child(copy(
                                "copy-sim-cmd",
                                t("mobile.guide.xcrun"),
                                guide.ios_sim_cmd,
                            )))
                    })
                    .when(!ios, |c| {
                        c.child(step("1", t("mobile.guide.emu_ca"), p))
                            .child(mono(guide.android_cert_url.clone(), 12.5, p.ink))
                            .child(row().child(copy(
                                "copy-download",
                                t("mobile.guide.download"),
                                guide.android_cert_url,
                            )))
                            .child(fingerprint())
                            .child(step("2", t("mobile.guide.android_trust"), p))
                            .child(text(t("mobile.guide.trust"), 12.5, p.dim))
                            .child(divider(p))
                            .child(android_debug(guide.android_xml))
                    });
                return col().flex_1().min_h_0().child(page.child(details));
            }
            let details = section(p)
                .child(step(
                    "1",
                    if ios {
                        t("mobile.guide.sim_proxy")
                    } else {
                        t("mobile.guide.emu_proxy")
                    },
                    p,
                ))
                .child(mono(format!("127.0.0.1:{port}"), 14., p.ink))
                .when(!ios, |c| {
                    c.child(code_block(guide.android_adb_cmd.clone(), p))
                        .child(row().child(copy(
                            "copy-adb-cmd",
                            t("mobile.guide.adb"),
                            guide.android_adb_cmd,
                        )))
                        .child(text(t("mobile.guide.avd"), 12.5, p.dim))
                        .child(code_block(
                            format!("emulator -avd <AVD_NAME> -http-proxy http://127.0.0.1:{port}"),
                            p,
                        ))
                })
                .child(divider(p))
                .child(step("2", t("mobile.guide.virtual_check"), p))
                .child(mono(CAPTURE_CHECK_URL, 13., p.ink))
                .child(row().child(copy(
                    "copy-virtual-check",
                    t("mobile.guide.copy_check"),
                    CAPTURE_CHECK_URL.into(),
                )));
            return col().flex_1().min_h_0().child(page.child(details));
        }

        if !https {
            // Preferences express intent. The worker may still be rebinding or have failed.
            let state = if !status.listening || port == 0 {
                t("mobile.guide.stopped")
            } else if listening {
                t("mobile.guide.on")
            } else if self.prefs.allow_lan {
                t("mobile.guide.pending")
            } else {
                t("mobile.guide.off")
            };
            let network = section(p)
                .child(
                    row()
                        .gap(px(10.))
                        .child(step("1", t("mobile.guide.desktop"), p).flex_1())
                        .child(badge(state, if listening { p.green } else { p.amber }, p))
                        .child(
                            p.hit("toggle-allow-lan", t("mobile.allow_lan_title"))
                                .child(switch(self.prefs.allow_lan, p))
                                .on_click(cx.listener(|app, _, w, cx| {
                                    app.toggle_allow_lan(w, cx);
                                })),
                        ),
                )
                .child(text(t("mobile.guide.network"), 12.5, p.dim))
                .when(lan.is_none(), |c| {
                    c.child(text(t("mobile.guide.missing"), 12.5, p.amber))
                });
            let manual = network
                .child(divider(p))
                .child(step("2", t("mobile.guide.phone"), p))
                .child(text(
                    if ios {
                        t("mobile.guide.ios_wifi")
                    } else {
                        t("mobile.guide.android_wifi")
                    },
                    12.5,
                    p.dim,
                ))
                .child(
                    row()
                        .gap(px(10.))
                        .flex_wrap()
                        .child(field(
                            t("mobile.guide.server"),
                            lan.unwrap_or("—").into(),
                            p,
                        ))
                        .child(field(
                            t("mobile.guide.port"),
                            if port == 0 {
                                "—".into()
                            } else {
                                port.to_string()
                            },
                            p,
                        ))
                        .when_some(lan.filter(|_| ready), |r, host| {
                            r.child(copy(
                                "copy-lan-proxy",
                                t("mobile.copy_lan"),
                                format!("{host}:{port}"),
                            ))
                        })
                        .child(
                            action(
                                "refresh-lan-ip",
                                t("mobile.refresh_ip"),
                                Some(Icon::Refresh),
                                false,
                                p,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.lan_ip = detect_lan_ipv4();
                                cx.notify();
                            })),
                        ),
                );
            let check = col()
                .flex_1()
                .min_w(px(260.))
                .gap(px(8.))
                .child(step(
                    "3",
                    if ready {
                        t("mobile.guide.browser")
                    } else {
                        t("mobile.guide.check")
                    },
                    p,
                ))
                .child(mono(CAPTURE_CHECK_URL, 13., p.ink))
                .child(text(t("mobile.guide.result"), 12.5, p.dim))
                .when(ready, |c| {
                    c.child(row().child(copy(
                        "copy-check",
                        t("mobile.guide.copy_check"),
                        CAPTURE_CHECK_URL.into(),
                    )))
                });
            let details =
                manual
                    .child(divider(p))
                    .child(
                        row()
                            .gap(px(18.))
                            .flex_wrap()
                            .child(check)
                            .when(ready, |r| {
                                r.child(render_qr_card(
                                    CAPTURE_CHECK_URL,
                                    t("mobile.guide.check"),
                                    p,
                                ))
                            }),
                    );
            return col().flex_1().min_h_0().child(page.child(details));
        }
        let guide = mobile_guide(lan.unwrap_or("jetman.local"), port, &self.ca_cert_path);
        let xml = guide.android_xml;
        let details = section(p)
            .child(text(t("mobile.guide.trust"), 12.5, p.dim))
            .when(!ready, |c| {
                c.child(text(t("mobile.guide.wait"), 12.5, p.amber))
            })
            .when(ready, |c| {
                let download = if ios {
                    guide.ios_profile_url
                } else {
                    guide.android_cert_url
                };
                c.child(
                    row()
                        .gap(px(18.))
                        .flex_wrap()
                        .child(render_qr_card(
                            &download,
                            if ios { ".mobileconfig" } else { ".crt" },
                            p,
                        ))
                        .child(
                            col()
                                .flex_1()
                                .min_w(px(260.))
                                .gap(px(8.))
                                .child(step(
                                    "1",
                                    if ios {
                                        t("mobile.guide.ios_install")
                                    } else {
                                        t("mobile.guide.android_install")
                                    },
                                    p,
                                ))
                                .child(mono(download.clone(), 12., p.ink))
                                .child(step(
                                    "2",
                                    if ios {
                                        t("mobile.guide.ios_trust")
                                    } else {
                                        t("mobile.guide.android_trust")
                                    },
                                    p,
                                ))
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .flex_wrap()
                                        .child(copy(
                                            "copy-download",
                                            t("mobile.guide.download"),
                                            download,
                                        ))
                                        .child(copy(
                                            "copy-portal-url",
                                            t("mobile.copy_portal"),
                                            guide.portal_url,
                                        )),
                                ),
                        ),
                )
                .child(divider(p))
                .child(fingerprint())
            })
            .when(!ios, |c| c.child(divider(p)).child(android_debug(xml)));
        col().flex_1().min_h_0().child(page.child(details))
    }
}

fn section(p: Palette) -> Div {
    card(p).p(px(14.)).gap(px(10.)).flex_shrink_0()
}

fn field(label: &'static str, value: String, p: Palette) -> Div {
    col()
        .gap(px(2.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(p.radius.row))
        .bg(p.soft)
        .child(text(label, 11.5, p.muted))
        .child(mono(value, 15., p.ink).font_weight(FontWeight::SEMIBOLD))
}

fn code_block(value: String, p: Palette) -> Div {
    div()
        .p(px(10.))
        .rounded(px(p.radius.row))
        .bg(p.soft)
        .child(mono(value, 11.5, p.ink))
}

fn step(num: &'static str, body: &'static str, p: Palette) -> Div {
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
        .child(strong(body, 13., p.ink).flex_1().min_w_0())
}
