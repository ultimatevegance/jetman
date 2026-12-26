//! Interactive in-flight Breakpoint editor overlay for live Request & Response mutation.
use super::*;
use gpui_kit::component::input::{Input, Textarea};
use jetman_core::MutationPhase;
use jetman_proxy::BreakpointDecision;

impl JetMan {
    pub(super) fn render_breakpoint_overlay(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        if !self.breakpoint_open || self.pending_breakpoints.is_empty() {
            return None;
        }
        let idx = self
            .active_bp_idx
            .min(self.pending_breakpoints.len().saturating_sub(1));
        let bp = &self.pending_breakpoints[idx];
        let bp_id = bp.id;
        let is_response = bp.phase == MutationPhase::Response;

        let mut queue_pills = row().gap(px(6.)).flex_wrap();
        if self.pending_breakpoints.len() > 1 {
            for (i, item) in self.pending_breakpoints.iter().enumerate() {
                let active = i == idx;
                let phase_tag = if item.phase == MutationPhase::Request {
                    "REQ"
                } else {
                    "RES"
                };
                queue_pills = queue_pills.child(
                    p.hit(SharedString::from(format!("bpq-{}", item.id)), &item.url)
                        .h(px(24.))
                        .px(px(8.))
                        .gap(px(5.))
                        .rounded(px(p.radius.pill))
                        .when(active, |s| {
                            s.bg(p.amber.alpha(0.20)).border_1().border_color(p.amber)
                        })
                        .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                        .child(mono(phase_tag, 10., p.amber).font_weight(FontWeight::SEMIBOLD))
                        .child(mono(format!("#{}", item.exchange_id), 11., p.ink))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.select_breakpoint_idx(i, w, cx);
                        })),
                );
            }
        }

        Some(
            center()
                .absolute()
                .inset_0()
                .occlude()
                .bg(p.scrim)
                .p(px(28.))
                .child(
                    col()
                        .w(px(760.))
                        .max_w_full()
                        .max_h_full()
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.amber.alpha(0.65))
                        .rounded(px(p.radius.card))
                        .shadow(surface_shadows(p))
                        .overflow_hidden()
                        .child(
                            row()
                                .px(px(16.))
                                .py(px(12.))
                                .gap(px(10.))
                                .bg(p.amber.alpha(if p.dark { 0.14 } else { 0.10 }))
                                .border_b_1()
                                .border_color(p.line)
                                .child(icon(Icon::Pause, 16., p.amber))
                                .child(
                                    col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(
                                            row()
                                                .gap(px(8.))
                                                .child(strong(
                                                    if is_response {
                                                        i18n::t("modal.bp.res_paused")
                                                    } else {
                                                        i18n::t("modal.bp.req_paused")
                                                    },
                                                    13.5,
                                                    p.ink,
                                                ))
                                                .child(badge(bp.rule_name.clone(), p.amber, p))
                                                .child(method_badge(&bp.method, p)),
                                        )
                                        .child(mono(bp.url.clone(), 11.5, p.dim).truncate()),
                                )
                                .child(
                                    tool("bp-hide", "Minimize (keep paused)", Icon::X, p).on_click(
                                        cx.listener(|app, _, _, cx| {
                                            app.breakpoint_open = false;
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        )
                        .when(self.pending_breakpoints.len() > 1, |s| {
                            s.child(
                                row()
                                    .px(px(16.))
                                    .py(px(8.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .child(queue_pills),
                            )
                        })
                        .child(
                            col()
                                .flex_1()
                                .min_h_0()
                                .p(px(16.))
                                .gap(px(10.))
                                .when(is_response, |s| {
                                    s.child(
                                        row()
                                            .gap(px(10.))
                                            .child(strong(i18n::t("modal.bp.status"), 12., p.muted))
                                            .child(
                                                row()
                                                    .w(px(100.))
                                                    .h(px(30.))
                                                    .px(px(8.))
                                                    .rounded(px(p.radius.field))
                                                    .bg(p.soft)
                                                    .border_1()
                                                    .border_color(p.edge)
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            Input::new(&self.bp_status_input)
                                                                .aria_label("HTTP Status Code")
                                                                .appearance(false)
                                                                .text_size(px(12.5)),
                                                        ),
                                                    ),
                                            )
                                            .child(text(
                                                i18n::t("modal.bp.status_hint"),
                                                11.5,
                                                p.muted,
                                            )),
                                    )
                                })
                                .child(
                                    col()
                                        .gap(px(5.))
                                        .child(strong(i18n::t("modal.bp.headers"), 12., p.muted))
                                        .child(
                                            div()
                                                .h(px(110.))
                                                .p(px(8.))
                                                .rounded(px(p.radius.field))
                                                .bg(p.soft)
                                                .border_1()
                                                .border_color(p.edge)
                                                .child(
                                                    Textarea::new(&self.bp_headers_input)
                                                        .aria_label("Breakpoint Headers")
                                                        .appearance(false)
                                                        .text_size(px(12.)),
                                                ),
                                        ),
                                )
                                .child(
                                    col()
                                        .flex_1()
                                        .min_h(px(140.))
                                        .gap(px(5.))
                                        .child(strong(i18n::t("modal.bp.body"), 12., p.muted))
                                        .child(
                                            div()
                                                .h(px(170.))
                                                .p(px(8.))
                                                .rounded(px(p.radius.field))
                                                .bg(p.soft)
                                                .border_1()
                                                .border_color(p.edge)
                                                .child(
                                                    Textarea::new(&self.bp_body_input)
                                                        .aria_label("Breakpoint Body")
                                                        .appearance(false)
                                                        .text_size(px(12.)),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            row()
                                .px(px(16.))
                                .py(px(12.))
                                .gap(px(8.))
                                .border_t_1()
                                .border_color(p.line)
                                .bg(p.soft)
                                .child(
                                    p.hit("bp-abort", "Abort request")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .gap(px(6.))
                                        .rounded(px(p.radius.pill))
                                        .bg(p.red.alpha(0.14))
                                        .hover(move |s| s.bg(p.red.alpha(0.24)))
                                        .child(icon(Icon::X, 13., p.red))
                                        .child(
                                            text(i18n::t("modal.bp.abort"), 12.5, p.red)
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .on_click(cx.listener(move |app, _, w, cx| {
                                            app.resolve_breakpoint(
                                                bp_id,
                                                BreakpointDecision::Abort,
                                                w,
                                                cx,
                                            );
                                        })),
                                )
                                .child(spacer())
                                .child(
                                    action("bp-pass", i18n::t("modal.bp.pass"), None, false, p)
                                        .on_click(cx.listener(move |app, _, w, cx| {
                                            app.resolve_breakpoint(
                                                bp_id,
                                                BreakpointDecision::PassThrough,
                                                w,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    action(
                                        "bp-exec",
                                        i18n::t("modal.bp.exec"),
                                        Some(Icon::Play),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        move |app, _, w, cx| {
                                            app.execute_edited_breakpoint(bp_id, w, cx);
                                        },
                                    )),
                                ),
                        ),
                ),
        )
    }
}
