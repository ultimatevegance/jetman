//! Import HAR 1.2 archive or cURL command modal (`⌘I`).
use super::*;
use gpui_kit::component::input::Textarea;

impl JetMan {
    pub(super) fn render_import_overlay(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        if !self.import_open {
            return None;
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
                        .w(px(640.))
                        .max_w_full()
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
                                .gap(px(8.))
                                .border_b_1()
                                .border_color(p.line)
                                .bg(p.soft)
                                .child(icon(Icon::Paste, 16., p.blue))
                                .child(strong(i18n::t("modal.import.title"), 14., p.ink))
                                .child(spacer())
                                .child(tool("imp-close", "Close (Esc)", Icon::X, p).on_click(
                                    cx.listener(|app, _, _, cx| {
                                        app.import_open = false;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            col()
                                .p(px(16.))
                                .gap(px(10.))
                                .child(text(i18n::t("modal.import.desc"), 12., p.muted))
                                .child(
                                    div()
                                        .h(px(220.))
                                        .p(px(8.))
                                        .rounded(px(p.radius.field))
                                        .bg(p.soft)
                                        .border_1()
                                        .border_color(p.edge)
                                        .child(
                                            Textarea::new(&self.import_input)
                                                .aria_label("Paste HAR JSON or cURL command")
                                                .appearance(false)
                                                .text_size(px(12.)),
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
                                    action(
                                        "imp-clip",
                                        i18n::t("modal.import.paste_clip"),
                                        Some(Icon::Paste),
                                        false,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, w, cx| {
                                            if let Some(item) = cx.read_from_clipboard()
                                                && let Some(text) = item.text()
                                            {
                                                app.import_input.update(cx, |s, cx| {
                                                    s.set_value(text, w, cx);
                                                });
                                            }
                                        },
                                    )),
                                )
                                .child(spacer())
                                .child(
                                    action(
                                        "imp-cancel",
                                        i18n::t("modal.import.cancel"),
                                        None,
                                        false,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.import_open = false;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    action(
                                        "imp-go",
                                        i18n::t("modal.import.submit"),
                                        Some(Icon::Check),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, w, cx| {
                                            app.submit_import(w, cx);
                                        },
                                    )),
                                ),
                        ),
                ),
        )
    }
}
