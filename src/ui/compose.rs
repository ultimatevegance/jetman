use super::*;
use gpui_kit::component::input::{Input, Textarea};
use jetman_core::{format_bytes, format_duration};

const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

impl JetMan {
    pub(super) fn render_compose(&self, p: Palette, cx: &Context<Self>) -> Div {
        let mut method_bar = row().gap(px(4.));
        for m in METHODS {
            let active = self.compose_method == m;
            method_bar = method_bar.child(
                p.hit(SharedString::from(format!("cmethod-{m}")), m)
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(p.radius.pill))
                    .when(active, |s| s.bg(p.tint).border_1().border_color(p.blue))
                    .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                    .child(
                        mono(m, 11.5, if active { p.blue } else { p.dim })
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.compose_method = m.to_string();
                        cx.notify();
                    })),
            );
        }

        let last_resp = self
            .compose_last_id
            .and_then(|id| self.store.get(id))
            .map(|ex| {
                let ex_id = ex.id;
                col()
                    .w_full()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .child(
                        card(p).p(px(12.)).flex_shrink_0().child(
                            row()
                                .gap(px(8.))
                                .flex_wrap()
                                .child(strong(i18n::t("compose.latest_response"), 13., p.ink))
                                .child(status_badge(ex, false, p))
                                .child(mono(format_duration(ex.timing.total_ms), 11.5, p.blue))
                                .child(mono(
                                    format_bytes(ex.response_body.total_len),
                                    11.5,
                                    p.muted,
                                ))
                                .when_some(ex.timing.ttfb_ms, |s, ttfb| {
                                    s.child(mono(
                                        format!("TTFB {}", format_duration(Some(ttfb))),
                                        11.,
                                        p.muted,
                                    ))
                                })
                                .child(spacer())
                                .when_some(ex.error.clone(), |s, err| {
                                    s.child(text(err, 12., p.red))
                                })
                                .child(
                                    action(
                                        "compose-open-traffic",
                                        i18n::t("compose.inspect_in_traffic"),
                                        Some(Icon::Eye),
                                        false,
                                        p,
                                    )
                                    .h(px(24.))
                                    .px(px(9.))
                                    .on_click(cx.listener(
                                        move |app, _, w, cx| {
                                            if !app.filtered_ids.contains(&ex_id) {
                                                app.clear_all_filters(w, cx);
                                            }
                                            if let Some(row) =
                                                app.filtered_ids.iter().position(|&id| id == ex_id)
                                            {
                                                app.traffic_scroll
                                                    .scroll_to_item(row, ScrollStrategy::Nearest);
                                            }
                                            app.selected_id = Some(ex_id);
                                            app.json_collapsed.clear();
                                            app.inspector_tab = InspectorTab::Response;
                                            app.page = Page::Traffic;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                    )
                    .child(
                        self.render_body_viewer(
                            "compose-res",
                            i18n::t("inspector.res_body"),
                            &ex.response_body,
                            ex.content_type(),
                            &ex.path,
                            p,
                            cx,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        traffic::headers_card(
                            "compose",
                            i18n::t("inspector.res_headers"),
                            &ex.response_headers,
                            p,
                            cx,
                        )
                        .flex_shrink_0(),
                    )
            });

        col().flex_1().min_h_0().child(
            scroll("compose-page")
                .p(px(16.))
                .pb(px(24.))
                .gap(px(12.))
                .child(
                    card(p)
                        .p(px(14.))
                        .gap(px(10.))
                        .flex_shrink_0()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(method_bar)
                                .child(spacer())
                                .child(
                                    action(
                                        "compose-import",
                                        i18n::t("compose.import_curl"),
                                        Some(Icon::Paste),
                                        false,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.import_open = true;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    action(
                                        "compose-send",
                                        if self.compose_sending {
                                            i18n::t("compose.sending")
                                        } else {
                                            i18n::t("compose.send")
                                        },
                                        Some(Icon::Compose),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| app.send_compose(cx))),
                                ),
                        )
                        .child(
                            row()
                                .h(px(34.))
                                .px(px(10.))
                                .rounded(px(p.radius.field))
                                .bg(p.soft)
                                .border_1()
                                .border_color(p.edge)
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.compose_url)
                                            .aria_label("Request URL")
                                            .appearance(false)
                                            .text_size(px(13.)),
                                    ),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(12.))
                                .items_start()
                                .child(
                                    col()
                                        .flex_1()
                                        .gap(px(6.))
                                        .child(strong(i18n::t("compose.headers"), 12., p.muted))
                                        .child(
                                            div()
                                                .h(px(130.))
                                                .p(px(8.))
                                                .rounded(px(p.radius.field))
                                                .bg(p.soft)
                                                .border_1()
                                                .border_color(p.edge)
                                                .child(
                                                    Textarea::new(&self.compose_headers)
                                                        .aria_label("Headers")
                                                        .appearance(false)
                                                        .text_size(px(12.)),
                                                ),
                                        ),
                                )
                                .child(
                                    col()
                                        .flex_1()
                                        .gap(px(6.))
                                        .child(strong(i18n::t("compose.body"), 12., p.muted))
                                        .child(
                                            div()
                                                .h(px(130.))
                                                .p(px(8.))
                                                .rounded(px(p.radius.field))
                                                .bg(p.soft)
                                                .border_1()
                                                .border_color(p.edge)
                                                .child(
                                                    Textarea::new(&self.compose_body)
                                                        .aria_label("Request Body")
                                                        .appearance(false)
                                                        .text_size(px(12.)),
                                                ),
                                        ),
                                ),
                        ),
                )
                .children(last_resp),
        )
    }
}
