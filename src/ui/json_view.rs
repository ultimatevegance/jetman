//! Interactive JSON Pretty (syntax-highlighted + collapsible) and Tree-Table viewer.
use super::*;
use serde_json::Value;
use std::collections::HashSet;
mod selection;
use selection::{Preview, PreviewLine};

pub(super) fn plain_preview(scope: &str, text: String, p: Palette) -> impl IntoElement {
    Preview::new(scope, vec![PreviewLine::new(div(), text, p.ink)], p, 11.5)
}

const MAX_RENDERED_LINES: usize = 600;

/// Collects every collapsible object/array JSONPath for "Collapse All".
pub fn collect_collapsible_paths(value: &Value, path: &str, out: &mut HashSet<String>) {
    match value {
        Value::Object(map) => {
            if !map.is_empty() && path != "$" {
                out.insert(path.to_string());
            }
            for (k, v) in map {
                let child = format!("{path}.{k}");
                collect_collapsible_paths(v, &child, out);
            }
        }
        Value::Array(arr) => {
            if !arr.is_empty() && path != "$" {
                out.insert(path.to_string());
            }
            for (i, v) in arr.iter().enumerate() {
                let child = format!("{path}[{i}]");
                collect_collapsible_paths(v, &child, out);
            }
        }
        _ => {}
    }
}

/// Renders a syntax-highlighted, line-numbered, foldable JSON Pretty view.
pub fn render_json_pretty(
    scope: &str,
    value: &Value,
    collapsed: &HashSet<String>,
    p: Palette,
    cx: &Context<JetMan>,
) -> Div {
    let mut rows = Vec::new();
    let truncated = emit_pretty_node(
        scope, None, value, "$", 0, false, collapsed, p, cx, &mut rows,
    );
    let mut container = col()
        .w_full()
        .gap(px(1.))
        .child(Preview::new(scope, rows, p, 12.));
    if truncated {
        container = container.child(row().px(px(8.)).py(px(4.)).child(text(
            i18n::t("inspector.json_limit"),
            11.,
            p.muted,
        )));
    }
    container
}

/// Returns true when a row (including a closing delimiter) didn't fit.
#[allow(clippy::too_many_arguments)]
fn emit_pretty_node(
    scope: &str,
    key: Option<&str>,
    value: &Value,
    path: &str,
    depth: usize,
    trailing_comma: bool,
    collapsed: &HashSet<String>,
    p: Palette,
    cx: &Context<JetMan>,
    out: &mut Vec<PreviewLine>,
) -> bool {
    debug_assert!(out.len() < MAX_RENDERED_LINES);
    let comma = if trailing_comma { "," } else { "" };
    let expandable = match value {
        Value::Object(map) => !map.is_empty(),
        Value::Array(arr) => !arr.is_empty(),
        _ => false,
    };
    let is_collapsed = expandable && collapsed.contains(path);
    let toggle = expandable.then(|| fold_button(scope, path, is_collapsed, p, cx));
    let mut line = pretty_line_shell(out.len() + 1, depth, toggle, p);
    if let Some(k) = key {
        line = append_key(line, k, p);
    }

    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push(line.push(&format!("{{}}{comma}"), p.muted));
                return false;
            }
            if is_collapsed {
                let n = map.len();
                out.push(
                    line.push("{ ", p.muted)
                        .fold(scope, path, n, p, cx)
                        .push(&format!(" }}{comma}"), p.muted),
                );
                return false;
            }
            out.push(line.push("{", p.muted));
            let len = map.len();
            for (idx, (k, v)) in map.iter().enumerate() {
                if out.len() >= MAX_RENDERED_LINES {
                    return true;
                }
                let child_path = format!("{path}.{k}");
                if emit_pretty_node(
                    scope,
                    Some(k),
                    v,
                    &child_path,
                    depth + 1,
                    idx + 1 < len,
                    collapsed,
                    p,
                    cx,
                    out,
                ) {
                    return true;
                }
            }
            if out.len() >= MAX_RENDERED_LINES {
                return true;
            }
            let close = pretty_line_shell(out.len() + 1, depth, None, p)
                .push(&format!("}}{comma}"), p.muted);
            out.push(close);
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                out.push(line.push(&format!("[]{comma}"), p.muted));
                return false;
            }
            if is_collapsed {
                let n = arr.len();
                out.push(
                    line.push("[ ", p.muted)
                        .fold(scope, path, n, p, cx)
                        .push(&format!(" ]{comma}"), p.muted),
                );
                return false;
            }
            out.push(line.push("[", p.muted));
            let len = arr.len();
            for (idx, v) in arr.iter().enumerate() {
                if out.len() >= MAX_RENDERED_LINES {
                    return true;
                }
                let child_path = format!("{path}[{idx}]");
                if emit_pretty_node(
                    scope,
                    None,
                    v,
                    &child_path,
                    depth + 1,
                    idx + 1 < len,
                    collapsed,
                    p,
                    cx,
                    out,
                ) {
                    return true;
                }
            }
            if out.len() >= MAX_RENDERED_LINES {
                return true;
            }
            let close = pretty_line_shell(out.len() + 1, depth, None, p)
                .push(&format!("]{comma}"), p.muted);
            out.push(close);
        }
        primitive => {
            let (rendered, color) = format_primitive(primitive, p);
            out.push(line.push(&rendered, color).push(comma, p.muted));
        }
    }
    false
}

fn pretty_line_shell(
    line_no: usize,
    depth: usize,
    toggle: Option<focus::Button>,
    p: Palette,
) -> PreviewLine {
    let shell = row()
        .w_full()
        .min_h(px(20.))
        .rounded(px(3.))
        .hover(move |s| s.bg(p.ink.alpha(if p.dark { 0.04 } else { 0.03 })))
        .child(
            row()
                .w(px(34.))
                .pr(px(8.))
                .justify_end()
                .flex_shrink_0()
                .child(mono(line_no.to_string(), 10.5, p.muted.alpha(0.65))),
        )
        .child(
            row()
                .w(px(16.))
                .justify_center()
                .flex_shrink_0()
                .children(toggle),
        );
    PreviewLine::new(shell, "  ".repeat(depth), p.muted)
}

fn fold_button(
    scope: &str,
    path: &str,
    collapsed: bool,
    p: Palette,
    cx: &Context<JetMan>,
) -> focus::Button {
    let toggle_path = path.to_string();
    p.hit(
        SharedString::from(format!("fold-{scope}-{path}")),
        i18n::t(if collapsed {
            "inspector.expand"
        } else {
            "inspector.collapse"
        }),
    )
    .size(px(16.))
    .justify_center()
    .rounded(px(3.))
    .hover(move |s| s.bg(p.hover))
    .child(icon(
        if collapsed { Icon::Right } else { Icon::Down },
        9.,
        p.muted,
    ))
    .on_click(cx.listener(move |app, _, _, cx| {
        app.toggle_json_fold(&toggle_path, cx);
    }))
}

fn append_key(line: PreviewLine, k: &str, p: Palette) -> PreviewLine {
    line.push(&serde_json::to_string(k).expect("JSON string key"), p.blue)
        .push(": ", p.muted)
}

fn format_primitive(value: &Value, p: Palette) -> (String, Rgba) {
    match value {
        Value::String(s) => {
            let escaped = serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""));
            (escaped, p.green)
        }
        Value::Number(n) => (n.to_string(), p.amber),
        Value::Bool(b) => (b.to_string(), p.purple),
        Value::Null => ("null".into(), p.red),
        _ => (value.to_string(), p.ink),
    }
}

/// Renders a Proxyman/Charles-style expandable JSON Tree-Table view
/// (`Key / Index` | `Type` | `Value`).
pub fn render_json_table(
    scope: &str,
    value: &Value,
    collapsed: &HashSet<String>,
    p: Palette,
    cx: &Context<JetMan>,
) -> Div {
    let header = row()
        .w_full()
        .h(px(24.))
        .px(px(8.))
        .gap(px(8.))
        .bg(p.soft)
        .border_b_1()
        .border_color(p.line)
        .child(div().w(px(220.)).flex_shrink_0().child(strong(
            i18n::t("inspector.json_key"),
            11.,
            p.muted,
        )))
        .child(div().w(px(74.)).flex_shrink_0().child(strong(
            i18n::t("inspector.json_type"),
            11.,
            p.muted,
        )))
        .child(div().flex_1().min_w_0().child(strong(
            i18n::t("inspector.json_value"),
            11.,
            p.muted,
        )));

    let mut rows = Vec::new();
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if rows.len() >= MAX_RENDERED_LINES {
                    break;
                }
                let child = format!("$.{k}");
                emit_table_row(scope, k, v, &child, 0, collapsed, p, cx, &mut rows);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                if rows.len() >= MAX_RENDERED_LINES {
                    break;
                }
                let child = format!("$[{i}]");
                emit_table_row(
                    scope,
                    &format!("[{i}]"),
                    v,
                    &child,
                    0,
                    collapsed,
                    p,
                    cx,
                    &mut rows,
                );
            }
        }
        other => {
            emit_table_row(scope, "$", other, "$", 0, collapsed, p, cx, &mut rows);
        }
    }

    let mut body = col()
        .w_full()
        .rounded(px(p.radius.row))
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
        .child(header);
    for r in rows {
        body = body.child(r);
    }
    body
}

#[allow(clippy::too_many_arguments)]
fn emit_table_row(
    scope: &str,
    label: &str,
    value: &Value,
    path: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    p: Palette,
    cx: &Context<JetMan>,
    out: &mut Vec<Div>,
) {
    if out.len() >= MAX_RENDERED_LINES {
        return;
    }
    let idx = out.len();
    let zebra = idx % 2 == 1;
    let row_bg = if zebra {
        p.ink.alpha(if p.dark { 0.025 } else { 0.02 })
    } else {
        rgba(0)
    };
    let indent = (depth as f32) * 14.0;

    let (type_label, type_color, value_text, val_color, expandable) = match value {
        Value::Object(m) => (
            "object",
            p.blue,
            format!(
                "{{ {} }}",
                i18n::tf("inspector.json_keys", &[("count", &m.len().to_string())])
            ),
            p.muted,
            !m.is_empty(),
        ),
        Value::Array(a) => (
            "array",
            p.purple,
            format!(
                "[ {} ]",
                i18n::tf("inspector.json_items", &[("count", &a.len().to_string())])
            ),
            p.muted,
            !a.is_empty(),
        ),
        Value::String(s) => ("string", p.green, s.clone(), p.green, false),
        Value::Number(n) => ("number", p.amber, n.to_string(), p.amber, false),
        Value::Bool(b) => ("bool", p.purple, b.to_string(), p.purple, false),
        Value::Null => ("null", p.red, "null".into(), p.red, false),
    };

    let is_collapsed = collapsed.contains(path);
    let copy_val = value_text.clone();
    let copy_path = path.to_string();

    let key_cell = row()
        .w(px(220.))
        .flex_shrink_0()
        .min_w_0()
        .gap(px(4.))
        .when(indent > 0.0, |s| {
            s.child(div().w(px(indent)).flex_shrink_0())
        })
        .child(
            row()
                .w(px(16.))
                .justify_center()
                .flex_shrink_0()
                .when(expandable, |s| {
                    s.child(fold_button(scope, path, is_collapsed, p, cx))
                }),
        )
        .child(
            mono(label.to_string(), 11.5, p.ink)
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .min_w_0(),
        );

    let line = row()
        .w_full()
        .min_h(px(26.))
        .px(px(8.))
        .py(px(3.))
        .gap(px(8.))
        .bg(row_bg)
        .border_b_1()
        .border_color(p.line.alpha(0.4))
        .hover(move |s| s.bg(p.hover))
        .child(key_cell)
        .child(
            row()
                .w(px(74.))
                .flex_shrink_0()
                .child(badge(type_label, type_color, p)),
        )
        .child(
            p.hit(
                SharedString::from(format!("tval-{scope}-{copy_path}")),
                i18n::tf("inspector.copy_path", &[("path", &copy_path)]),
            )
            .flex_1()
            .min_w_0()
            .child(mono(value_text, 11.5, val_color).truncate().min_w_0())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                app.notify_toast(i18n::t("common.copied"), NoticeKind::Success, cx);
            })),
        );

    out.push(line);

    if expandable && !is_collapsed {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    if out.len() >= MAX_RENDERED_LINES {
                        break;
                    }
                    let child = format!("{path}.{k}");
                    emit_table_row(scope, k, v, &child, depth + 1, collapsed, p, cx, out);
                }
            }
            Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate() {
                    if out.len() >= MAX_RENDERED_LINES {
                        break;
                    }
                    let child = format!("{path}[{i}]");
                    emit_table_row(
                        scope,
                        &format!("[{i}]"),
                        v,
                        &child,
                        depth + 1,
                        collapsed,
                        p,
                        cx,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}
