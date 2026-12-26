use super::*;
use crate::config::rules_file_path;

impl JetMan {
    pub(super) fn render_rules(&self, p: Palette, cx: &Context<Self>) -> Div {
        let rules_path = rules_file_path(&self.root);
        let rules_path_display = display_home_path(&rules_path);
        let toml_text = self
            .rules
            .to_toml_pretty()
            .unwrap_or_else(|e| format!("# Serialization error: {e}"));

        let toolbar = col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                col()
                    .w_full()
                    .min_w_0()
                    .gap(px(2.))
                    .child(strong(i18n::t("nav.rules"), 14., p.ink))
                    .child(mono(rules_path_display, 11., p.muted).truncate()),
            )
            .child(
                row()
                    .w_full()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        action(
                            "rules-new",
                            i18n::t("rules.new_rule"),
                            Some(Icon::Plus),
                            true,
                            p,
                        )
                        .on_click(cx.listener(|app, _, w, cx| app.open_new_rule_editor(w, cx))),
                    )
                    .child(
                        action(
                            "rules-test-bp",
                            i18n::t("rules.demo_bp"),
                            Some(Icon::Pause),
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, w, cx| app.trigger_demo_breakpoint(w, cx))),
                    )
                    .child(
                        action(
                            "rules-toggle-view",
                            if self.rules_show_toml {
                                i18n::t("rules.view_list")
                            } else {
                                i18n::t("rules.view_toml")
                            },
                            Some(Icon::Code),
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.rules_show_toml = !app.rules_show_toml;
                            cx.notify();
                        })),
                    )
                    .child(
                        action(
                            "rules-reload",
                            i18n::t("rules.reload"),
                            Some(Icon::Refresh),
                            false,
                            p,
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.reload_rules_from_disk(cx))),
                    )
                    .child(
                        action(
                            "rules-copy-toml",
                            i18n::t("rules.copy_toml"),
                            Some(Icon::Copy),
                            false,
                            p,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let text = app.rules.to_toml_pretty().unwrap_or_default();
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            app.notify_toast(
                                "Copied rules.jetman.toml to clipboard",
                                NoticeKind::Success,
                                cx,
                            );
                        })),
                    ),
            );

        let body = if self.rules_show_toml {
            card(p).p(px(14.)).child(mono(toml_text, 12., p.ink))
        } else {
            let mut list = col().gap(px(8.));
            for (idx, rule) in self.rules.rules.iter().enumerate() {
                let scope = format!(
                    "{} {}{}",
                    rule.method.as_deref().unwrap_or("ANY"),
                    rule.host.as_deref().unwrap_or("*"),
                    rule.path.as_deref().unwrap_or("")
                );
                list = list.child(
                    card(p).p(px(12.)).child(
                        row()
                            .gap(px(12.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        row()
                                            .gap(px(8.))
                                            .child(strong(rule.name.clone(), 13., p.ink))
                                            .child(badge(rule.action.kind_label(), p.blue, p)),
                                    )
                                    .child(
                                        row()
                                            .gap(px(10.))
                                            .child(mono(scope, 11.5, p.muted))
                                            .child(text("·", 11.5, p.muted))
                                            .child(mono(rule.action.summary(), 11.5, p.dim)),
                                    ),
                            )
                            .child(
                                tool(("rule-edit", idx), "Edit rule", Icon::Edit, p)
                                    .size(px(28.))
                                    .on_click(cx.listener(move |app, _, w, cx| {
                                        app.open_edit_rule_editor(idx, w, cx);
                                    })),
                            )
                            .child(
                                tool(("rule-del", idx), "Delete rule", Icon::Trash, p)
                                    .size(px(28.))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.delete_rule(idx, cx);
                                    })),
                            )
                            .child(
                                p.hit(("rule-sw", idx), format!("Toggle {}", rule.name))
                                    .child(switch(rule.enabled, p))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.toggle_rule(idx, cx);
                                    })),
                            ),
                    ),
                );
            }
            list
        };

        col().flex_1().min_h_0().child(
            scroll("rules-page")
                .p(px(16.))
                .gap(px(12.))
                .child(toolbar)
                .child(body),
        )
    }
}
