//! Visual Rule Editor modal synced directly to `rules.jetman.toml` and live proxy engine.
use super::*;
use gpui_kit::component::input::{Input, Textarea};
use jetman_rules::{Rule, RuleAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleActionKind {
    MapLocal,
    MapRemote,
    SetRequestHeader,
    SetResponseHeader,
    RewriteResponseBody,
    Block,
    Throttle,
    Breakpoint,
}

impl RuleActionKind {
    pub const ALL: [Self; 8] = [
        Self::MapLocal,
        Self::MapRemote,
        Self::SetRequestHeader,
        Self::SetResponseHeader,
        Self::RewriteResponseBody,
        Self::Block,
        Self::Throttle,
        Self::Breakpoint,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MapLocal => "Map Local",
            Self::MapRemote => "Map Remote",
            Self::SetRequestHeader => "Req Header",
            Self::SetResponseHeader => "Res Header",
            Self::RewriteResponseBody => "Rewrite Body",
            Self::Block => "Block",
            Self::Throttle => "Throttle",
            Self::Breakpoint => "Breakpoint",
        }
    }

    pub fn from_action(action: &RuleAction) -> Self {
        match action {
            RuleAction::MapLocal { .. } => Self::MapLocal,
            RuleAction::MapRemote { .. } => Self::MapRemote,
            RuleAction::SetRequestHeader { .. } => Self::SetRequestHeader,
            RuleAction::SetResponseHeader { .. } => Self::SetResponseHeader,
            RuleAction::RewriteResponseBody { .. } => Self::RewriteResponseBody,
            RuleAction::Block { .. } => Self::Block,
            RuleAction::Throttle { .. } => Self::Throttle,
            RuleAction::Breakpoint { .. } => Self::Breakpoint,
        }
    }
}

pub struct RuleEditorState {
    pub editing_index: Option<usize>,
    pub enabled: bool,
    pub method: String,
    pub kind: RuleActionKind,
    pub bp_request: bool,
    pub bp_response: bool,
    pub name: Entity<InputState>,
    pub host: Entity<InputState>,
    pub path: Entity<InputState>,
    /// Shared parameter field A: Header Name / Target Base / Regex Pattern / Status / Delay ms
    pub param_a: Entity<InputState>,
    /// Shared parameter field B: Header Value / Replacement / Content-Type / Block Reason
    pub param_b: Entity<InputState>,
    /// Body payload (for Map Local)
    pub body: Entity<TextareaState>,
}

const RULE_METHODS: [&str; 6] = ["ANY", "GET", "POST", "PUT", "PATCH", "DELETE"];

impl RuleEditorState {
    pub fn from_rule(
        editing_index: Option<usize>,
        rule: &Rule,
        w: &mut Window,
        cx: &mut Context<JetMan>,
    ) -> Self {
        let kind = RuleActionKind::from_action(&rule.action);
        let (pa, pb, body_str, bp_req, bp_res) = match &rule.action {
            RuleAction::MapLocal {
                status,
                content_type,
                body,
                ..
            } => (
                status.to_string(),
                content_type.clone(),
                body.clone(),
                true,
                true,
            ),
            RuleAction::MapRemote { target_base } => (
                target_base.clone(),
                String::new(),
                String::new(),
                true,
                true,
            ),
            RuleAction::SetRequestHeader { header, value }
            | RuleAction::SetResponseHeader { header, value } => {
                (header.clone(), value.clone(), String::new(), true, true)
            }
            RuleAction::RewriteResponseBody {
                pattern,
                replacement,
            } => (
                pattern.clone(),
                replacement.clone(),
                String::new(),
                true,
                true,
            ),
            RuleAction::Block { status, reason } => (
                status.to_string(),
                reason.clone(),
                String::new(),
                true,
                true,
            ),
            RuleAction::Throttle { delay_ms } => (
                delay_ms.to_string(),
                String::new(),
                String::new(),
                true,
                true,
            ),
            RuleAction::Breakpoint { request, response } => (
                String::new(),
                String::new(),
                String::new(),
                *request,
                *response,
            ),
        };

        let make_input =
            |val: String, ph: &'static str, w: &mut Window, cx: &mut Context<JetMan>| {
                cx.new(|cx| {
                    let mut s = InputState::new(w, cx).placeholder(ph);
                    if !val.is_empty() {
                        s.set_value(val, w, cx);
                    }
                    s
                })
            };

        Self {
            editing_index,
            enabled: rule.enabled,
            method: rule
                .method
                .clone()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "ANY".into()),
            kind,
            bp_request: bp_req,
            bp_response: bp_res,
            name: make_input(rule.name.clone(), "Rule name", w, cx),
            host: make_input(
                rule.host.clone().unwrap_or_default(),
                "api.example.com or *.example.com (blank = any)",
                w,
                cx,
            ),
            path: make_input(
                rule.path.clone().unwrap_or_default(),
                "/v1/checkout (blank = any)",
                w,
                cx,
            ),
            param_a: make_input(pa, "Parameter", w, cx),
            param_b: make_input(pb, "Value", w, cx),
            body: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(6)
                    .placeholder("{\"mock\": true}")
                    .default_value(body_str)
            }),
        }
    }

    pub fn build_rule(&self, cx: &App) -> Rule {
        let name = {
            let v = self.name.read(cx).value().trim().to_string();
            if v.is_empty() {
                format!("{} Rule", self.kind.label())
            } else {
                v
            }
        };
        let host = {
            let v = self.host.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        let path = {
            let v = self.path.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        let method = (self.method != "ANY").then(|| self.method.clone());
        let pa = self.param_a.read(cx).value().trim().to_string();
        let pb = self.param_b.read(cx).value().trim().to_string();
        let body = self.body.read(cx).value().to_string();

        let action = match self.kind {
            RuleActionKind::MapLocal => RuleAction::MapLocal {
                status: pa.parse::<u16>().unwrap_or(200),
                content_type: if pb.is_empty() {
                    "application/json; charset=utf-8".into()
                } else {
                    pb
                },
                body,
                file_path: None,
            },
            RuleActionKind::MapRemote => RuleAction::MapRemote {
                target_base: if pa.is_empty() {
                    "http://127.0.0.1:3000".into()
                } else {
                    pa
                },
            },
            RuleActionKind::SetRequestHeader => RuleAction::SetRequestHeader {
                header: if pa.is_empty() { "X-JetMan".into() } else { pa },
                value: pb,
            },
            RuleActionKind::SetResponseHeader => RuleAction::SetResponseHeader {
                header: if pa.is_empty() {
                    "Access-Control-Allow-Origin".into()
                } else {
                    pa
                },
                value: if pb.is_empty() { "*".into() } else { pb },
            },
            RuleActionKind::RewriteResponseBody => RuleAction::RewriteResponseBody {
                pattern: pa,
                replacement: pb,
            },
            RuleActionKind::Block => RuleAction::Block {
                status: pa.parse::<u16>().unwrap_or(403),
                reason: if pb.is_empty() {
                    "Blocked by JetMan rule".into()
                } else {
                    pb
                },
            },
            RuleActionKind::Throttle => RuleAction::Throttle {
                delay_ms: pa.parse::<u64>().unwrap_or(450),
            },
            RuleActionKind::Breakpoint => RuleAction::Breakpoint {
                request: self.bp_request,
                response: self.bp_response,
            },
        };

        Rule {
            name,
            enabled: self.enabled,
            host,
            path,
            method,
            action,
        }
    }
}

impl JetMan {
    pub(super) fn render_rule_editor_overlay(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let ed = self.rule_editor.as_ref()?;
        let is_edit = ed.editing_index.is_some();

        let mut kind_pills = row().gap(px(4.)).flex_wrap();
        for kind in RuleActionKind::ALL {
            let active = ed.kind == kind;
            kind_pills = kind_pills.child(
                p.hit(
                    SharedString::from(format!("rkind-{}", kind.label())),
                    kind.label(),
                )
                .h(px(26.))
                .px(px(9.))
                .rounded(px(p.radius.pill))
                .when(active, |s| s.bg(p.primary))
                .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                .child(text(
                    kind.label(),
                    11.5,
                    if active { p.on_primary } else { p.ink },
                ))
                .on_click(cx.listener(move |app, _, w, cx| {
                    if let Some(ref mut e) = app.rule_editor {
                        e.kind = kind;
                        match kind {
                            RuleActionKind::MapLocal => {
                                e.param_a.update(cx, |s, cx| s.set_value("200", w, cx));
                                e.param_b.update(cx, |s, cx| {
                                    s.set_value("application/json; charset=utf-8", w, cx)
                                });
                            }
                            RuleActionKind::Block => {
                                e.param_a.update(cx, |s, cx| s.set_value("403", w, cx));
                                e.param_b.update(cx, |s, cx| {
                                    s.set_value("Blocked by JetMan rule", w, cx)
                                });
                            }
                            RuleActionKind::Throttle => {
                                e.param_a.update(cx, |s, cx| s.set_value("450", w, cx));
                            }
                            _ => {}
                        }
                        cx.notify();
                    }
                })),
            );
        }

        let mut method_pills = row().gap(px(4.));
        for m in RULE_METHODS {
            let active = ed.method == m;
            method_pills = method_pills.child(
                p.hit(SharedString::from(format!("rmeth-{m}")), m)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(p.radius.pill))
                    .when(active, |s| s.bg(p.tint).border_1().border_color(p.blue))
                    .when(!active, |s| s.bg(p.soft).hover(move |s| s.bg(p.hover)))
                    .child(mono(m, 11., if active { p.blue } else { p.muted }))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(ref mut e) = app.rule_editor {
                            e.method = m.to_string();
                            cx.notify();
                        }
                    })),
            );
        }

        let field = |label: &'static str, input: &Entity<InputState>| {
            col()
                .flex_1()
                .gap(px(4.))
                .child(strong(label, 11.5, p.muted))
                .child(
                    row()
                        .h(px(32.))
                        .px(px(9.))
                        .rounded(px(p.radius.field))
                        .bg(p.soft)
                        .border_1()
                        .border_color(p.edge)
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(input)
                                    .aria_label(label)
                                    .appearance(false)
                                    .text_size(px(12.5)),
                            ),
                        ),
                )
        };

        let action_fields = match ed.kind {
            RuleActionKind::MapLocal => col()
                .gap(px(8.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(field("HTTP Status", &ed.param_a))
                        .child(field("Content-Type", &ed.param_b)),
                )
                .child(
                    col()
                        .gap(px(4.))
                        .child(strong("Mock Response Body", 11.5, p.muted))
                        .child(
                            div()
                                .h(px(140.))
                                .p(px(8.))
                                .rounded(px(p.radius.field))
                                .bg(p.soft)
                                .border_1()
                                .border_color(p.edge)
                                .child(
                                    Textarea::new(&ed.body)
                                        .aria_label("Mock Response Body")
                                        .appearance(false)
                                        .text_size(px(12.)),
                                ),
                        ),
                ),
            RuleActionKind::MapRemote => col().child(field(
                "Target Base URL (e.g. https://staging.api.dev)",
                &ed.param_a,
            )),
            RuleActionKind::SetRequestHeader | RuleActionKind::SetResponseHeader => row()
                .gap(px(10.))
                .child(field("Header Name", &ed.param_a))
                .child(field("Header Value", &ed.param_b)),
            RuleActionKind::RewriteResponseBody => row()
                .gap(px(10.))
                .child(field("Regex Pattern", &ed.param_a))
                .child(field("Replacement", &ed.param_b)),
            RuleActionKind::Block => row()
                .gap(px(10.))
                .child(field("HTTP Status", &ed.param_a))
                .child(field("Reason", &ed.param_b)),
            RuleActionKind::Throttle => col().child(field("Simulated Latency (ms)", &ed.param_a)),
            RuleActionKind::Breakpoint => row()
                .gap(px(16.))
                .p(px(10.))
                .rounded(px(p.radius.row))
                .bg(p.soft)
                .child(
                    p.hit("re-bp-req", "Pause Request")
                        .gap(px(8.))
                        .child(text("Pause on Request", 12.5, p.ink))
                        .child(switch(ed.bp_request, p))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(ref mut e) = app.rule_editor {
                                e.bp_request = !e.bp_request;
                                cx.notify();
                            }
                        })),
                )
                .child(
                    p.hit("re-bp-res", "Pause Response")
                        .gap(px(8.))
                        .child(text("Pause on Response", 12.5, p.ink))
                        .child(switch(ed.bp_response, p))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(ref mut e) = app.rule_editor {
                                e.bp_response = !e.bp_response;
                                cx.notify();
                            }
                        })),
                ),
        };

        Some(
            center()
                .absolute()
                .inset_0()
                .occlude()
                .bg(p.scrim)
                .p(px(28.))
                .child(
                    col()
                        .w(px(680.))
                        .max_w_full()
                        .max_h_full()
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
                                .bg(p.soft)
                                .child(strong(
                                    if is_edit {
                                        i18n::t("modal.rule.edit_title")
                                    } else {
                                        i18n::t("modal.rule.new_title")
                                    },
                                    14.,
                                    p.ink,
                                ))
                                .child(spacer())
                                .child(
                                    p.hit("re-enabled", i18n::t("modal.rule.enabled"))
                                        .gap(px(8.))
                                        .child(text(i18n::t("modal.rule.enabled"), 12., p.dim))
                                        .child(switch(ed.enabled, p))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            if let Some(ref mut e) = app.rule_editor {
                                                e.enabled = !e.enabled;
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(tool("re-close", "Close (Esc)", Icon::X, p).on_click(
                                    cx.listener(|app, _, _, cx| {
                                        app.rule_editor = None;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            col()
                                .p(px(16.))
                                .gap(px(12.))
                                .child(field(i18n::t("modal.rule.name"), &ed.name))
                                .child(
                                    col()
                                        .gap(px(5.))
                                        .child(strong(
                                            i18n::t("modal.rule.action_type"),
                                            11.5,
                                            p.muted,
                                        ))
                                        .child(kind_pills),
                                )
                                .child(
                                    col()
                                        .gap(px(5.))
                                        .child(strong(
                                            i18n::t("modal.rule.match_method"),
                                            11.5,
                                            p.muted,
                                        ))
                                        .child(method_pills),
                                )
                                .child(
                                    row()
                                        .gap(px(10.))
                                        .child(field(i18n::t("modal.rule.match_host"), &ed.host))
                                        .child(field(i18n::t("modal.rule.match_path"), &ed.path)),
                                )
                                .child(divider(p))
                                .child(action_fields),
                        )
                        .child(
                            row()
                                .px(px(16.))
                                .py(px(12.))
                                .gap(px(8.))
                                .border_t_1()
                                .border_color(p.line)
                                .bg(p.soft)
                                .child(text(i18n::t("modal.rule.saved_hint"), 11.5, p.muted))
                                .child(spacer())
                                .child(
                                    action(
                                        "re-cancel",
                                        i18n::t("modal.rule.cancel"),
                                        None,
                                        false,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.rule_editor = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    action(
                                        "re-save",
                                        i18n::t("modal.rule.save"),
                                        Some(Icon::Check),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.save_rule_editor(cx);
                                        },
                                    )),
                                ),
                        ),
                ),
        )
    }
}
