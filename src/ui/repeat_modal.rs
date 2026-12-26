use super::*;
use gpui_kit::component::input::Input;
use jetman_core::format_duration;

impl JetMan {
    pub(super) fn render_repeat_overlay(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        if !self.repeat_open {
            return None;
        }
        let ex = self.selected_id.and_then(|id| self.store.get(id));
        let running = self.repeat_stats.as_ref().is_some_and(|s| !s.done);

        let target_banner = if let Some(ex) = ex {
            row()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(p.radius.row))
                .bg(p.soft)
                .border_1()
                .border_color(p.line)
                .child(method_badge(&ex.method, p))
                .child(mono(ex.url(), 12., p.ink).min_w_0().flex_1().truncate())
        } else {
            row()
                .p(px(10.))
                .rounded(px(p.radius.row))
                .bg(p.amber.alpha(0.10))
                .child(text(i18n::t("modal.repeat.select_first"), 12., p.amber))
        };

        let field_box = |label: &'static str, state: &Entity<InputState>| {
            col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(strong(label, 11.5, p.muted))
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
                                Input::new(state)
                                    .aria_label(label)
                                    .appearance(false)
                                    .text_size(px(13.)),
                            ),
                        ),
                )
        };

        let preset_btn =
            |id: &'static str, label: &'static str, it: &'static str, conc: &'static str| {
                p.hit(id, label)
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(p.radius.pill))
                    .bg(p.soft)
                    .border_1()
                    .border_color(p.edge)
                    .hover(move |s| s.bg(p.hover))
                    .child(mono(label, 11., p.dim))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.repeat_iter_input
                            .update(cx, |s, cx| s.set_value(it, w, cx));
                        app.repeat_conc_input
                            .update(cx, |s, cx| s.set_value(conc, w, cx));
                        cx.notify();
                    }))
            };

        let stats_card = self.repeat_stats.as_ref().map(|st| {
            let pct = if st.total == 0 {
                0.0
            } else {
                (st.completed as f32 / st.total as f32).clamp(0.0, 1.0)
            };
            let metric = |label: &'static str, val: String, color: Rgba| {
                col()
                    .flex_1()
                    .p(px(8.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .gap(px(2.))
                    .child(text(label, 10.5, p.muted))
                    .child(mono(val, 13., color).font_weight(FontWeight::SEMIBOLD))
            };
            card(p)
                .p(px(12.))
                .gap(px(10.))
                .flex_shrink_0()
                .child(
                    row()
                        .gap(px(8.))
                        .child(strong(
                            if st.done {
                                i18n::t("modal.repeat.batch_done")
                            } else {
                                i18n::t("modal.repeat.batch_running")
                            },
                            12.5,
                            p.ink,
                        ))
                        .child(badge(format!("{} / {}", st.completed, st.total), p.blue, p))
                        .child(badge(format!("{} OK", st.succeeded), p.green, p))
                        .when(st.failed > 0, |s| {
                            s.child(badge(format!("{} Err", st.failed), p.red, p))
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(p.ink.alpha(0.08))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(pct))
                                .rounded(px(3.))
                                .bg(if st.failed > 0 { p.amber } else { p.green }),
                        ),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .child(metric("Min", format_duration(st.min_ms), p.ink))
                        .child(metric("Avg", format_duration(st.avg_ms), p.blue))
                        .child(metric("P50", format_duration(st.p50_ms), p.ink))
                        .child(metric("P95", format_duration(st.p95_ms), p.amber))
                        .child(metric("Max", format_duration(st.max_ms), p.red)),
                )
        });

        Some(
            div()
                .absolute()
                .inset_0()
                .bg(rgba(0x00000088))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .child(
                    col()
                        .w(px(580.))
                        .max_w(relative(0.92))
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.edge)
                        .rounded(px(p.radius.card))
                        .shadow(surface_shadows(p))
                        .overflow_hidden()
                        .child(
                            row()
                                .px(px(16.))
                                .py(px(12.))
                                .border_b_1()
                                .border_color(p.line)
                                .gap(px(8.))
                                .child(icon(Icon::Bolt, 16., p.blue))
                                .child(strong(i18n::t("modal.repeat.title"), 14., p.ink))
                                .child(spacer())
                                .child(
                                    tool("repeat-close", i18n::t("modal.repeat.close"), Icon::X, p)
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.repeat_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            col()
                                .p(px(16.))
                                .gap(px(12.))
                                .child(target_banner)
                                .child(
                                    row()
                                        .gap(px(10.))
                                        .child(field_box(
                                            i18n::t("modal.repeat.iterations"),
                                            &self.repeat_iter_input,
                                        ))
                                        .child(field_box(
                                            i18n::t("modal.repeat.concurrency"),
                                            &self.repeat_conc_input,
                                        ))
                                        .child(field_box(
                                            i18n::t("modal.repeat.delay"),
                                            &self.repeat_delay_input,
                                        )),
                                )
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .child(text(i18n::t("modal.repeat.presets"), 11.5, p.muted))
                                        .child(preset_btn("rp-10-3", "10 × 3", "10", "3"))
                                        .child(preset_btn("rp-25-5", "25 × 5", "25", "5"))
                                        .child(preset_btn("rp-50-10", "50 × 10", "50", "10"))
                                        .child(preset_btn("rp-100-10", "100 × 10", "100", "10")),
                                )
                                .children(stats_card),
                        )
                        .child(
                            row()
                                .px(px(16.))
                                .py(px(10.))
                                .border_t_1()
                                .border_color(p.line)
                                .bg(p.soft)
                                .gap(px(8.))
                                .child(text(i18n::t("modal.repeat.hint"), 11.5, p.muted))
                                .child(spacer())
                                .child(
                                    action(
                                        "repeat-cancel",
                                        i18n::t("modal.repeat.close"),
                                        None,
                                        false,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.repeat_open = false;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    action(
                                        "repeat-start",
                                        if running {
                                            i18n::t("modal.repeat.running")
                                        } else {
                                            i18n::t("modal.repeat.run")
                                        },
                                        Some(Icon::Play),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.start_repeat_batch(cx);
                                        },
                                    )),
                                ),
                        ),
                ),
        )
    }
}
