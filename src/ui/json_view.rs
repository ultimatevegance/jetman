//! Interactive JSON Pretty (syntax-highlighted + collapsible) and Tree-Table viewer.
use super::*;
use serde_json::Value;
use std::collections::HashSet;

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
    let mut line_no = 1usize;
    emit_pretty_node(
        scope,
        None,
        value,
        "$",
        0,
        false,
        collapsed,
        p,
        cx,
        &mut line_no,
        &mut rows,
    );
    let truncated = rows.len() >= MAX_RENDERED_LINES;
    let mut container = col().w_full().gap(px(1.));
    for r in rows {
        container = container.child(r);
    }
    if truncated {
        container = container.child(row().px(px(8.)).py(px(4.)).child(text(
            "… truncated preview (collapse branches or switch to Raw)",
            11.,
            p.muted,
        )));
    }
    container
}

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
    line_no: &mut usize,
    out: &mut Vec<Div>,
) {
    if out.len() >= MAX_RENDERED_LINES {
        return;
    }
    let indent = (depth as f32) * 16.0;
    let comma = if trailing_comma { "," } else { "" };

    match value {
        Value::Object(map) => {
            if map.is_empty() {
                let mut line = pretty_line_shell(*line_no, indent, None, p);
                *line_no += 1;
                if let Some(k) = key {
                    line = append_key(line, k, p);
                }
                out.push(line.child(mono(format!("{{}}{comma}"), 12., p.muted)));
                return;
            }
            let is_collapsed = collapsed.contains(path);
            let toggle_path = path.to_string();
            let toggle = fold_button(scope, &toggle_path, is_collapsed, p, cx);
            let mut line = pretty_line_shell(*line_no, indent, Some(toggle), p);
            *line_no += 1;
            if let Some(k) = key {
                line = append_key(line, k, p);
            }
            if is_collapsed {
                let n = map.len();
                let label = if n == 1 {
                    "1 key".into()
                } else {
                    format!("{n} keys")
                };
                let path_click = path.to_string();
                line = line
                    .child(mono("{ ", 12., p.muted))
                    .child(
                        p.hit(
                            SharedString::from(format!("pill-{scope}-{path_click}")),
                            "Expand object",
                        )
                        .h(px(17.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(p.ink.alpha(if p.dark { 0.08 } else { 0.06 }))
                        .hover(move |s| s.bg(p.tint))
                        .child(mono(format!("… {label}"), 10.5, p.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.toggle_json_fold(&path_click, cx);
                        })),
                    )
                    .child(mono(format!(" }}{comma}"), 12., p.muted));
                out.push(line);
                return;
            }
            out.push(line.child(mono("{", 12., p.muted)));
            let len = map.len();
            for (idx, (k, v)) in map.iter().enumerate() {
                let child_path = format!("{path}.{k}");
                emit_pretty_node(
                    scope,
                    Some(k),
                    v,
                    &child_path,
                    depth + 1,
                    idx + 1 < len,
                    collapsed,
                    p,
                    cx,
                    line_no,
                    out,
                );
            }
            if out.len() < MAX_RENDERED_LINES {
                let close = pretty_line_shell(*line_no, indent, None, p).child(mono(
                    format!("}}{comma}"),
                    12.,
                    p.muted,
                ));
                *line_no += 1;
                out.push(close);
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                let mut line = pretty_line_shell(*line_no, indent, None, p);
                *line_no += 1;
                if let Some(k) = key {
                    line = append_key(line, k, p);
                }
                out.push(line.child(mono(format!("[]{comma}"), 12., p.muted)));
                return;
            }
            let is_collapsed = collapsed.contains(path);
            let toggle_path = path.to_string();
            let toggle = fold_button(scope, &toggle_path, is_collapsed, p, cx);
            let mut line = pretty_line_shell(*line_no, indent, Some(toggle), p);
            *line_no += 1;
            if let Some(k) = key {
                line = append_key(line, k, p);
            }
            if is_collapsed {
                let n = arr.len();
                let label = if n == 1 {
                    "1 item".into()
                } else {
                    format!("{n} items")
                };
                let path_click = path.to_string();
                line = line
                    .child(mono("[ ", 12., p.muted))
                    .child(
                        p.hit(
                            SharedString::from(format!("pill-{scope}-{path_click}")),
                            "Expand array",
                        )
                        .h(px(17.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(p.ink.alpha(if p.dark { 0.08 } else { 0.06 }))
                        .hover(move |s| s.bg(p.tint))
                        .child(mono(format!("… {label}"), 10.5, p.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.toggle_json_fold(&path_click, cx);
                        })),
                    )
                    .child(mono(format!(" ]{comma}"), 12., p.muted));
                out.push(line);
                return;
            }
            out.push(line.child(mono("[", 12., p.muted)));
            let len = arr.len();
            for (idx, v) in arr.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                emit_pretty_node(
                    scope,
                    None,
                    v,
                    &child_path,
                    depth + 1,
                    idx + 1 < len,
                    collapsed,
                    p,
                    cx,
                    line_no,
                    out,
                );
            }
            if out.len() < MAX_RENDERED_LINES {
                let close = pretty_line_shell(*line_no, indent, None, p).child(mono(
                    format!("]{comma}"),
                    12.,
                    p.muted,
                ));
                *line_no += 1;
                out.push(close);
            }
        }
        primitive => {
            let mut line = pretty_line_shell(*line_no, indent, None, p);
            *line_no += 1;
            if let Some(k) = key {
                line = append_key(line, k, p);
            }
            let (rendered, color) = format_primitive(primitive, p);
            out.push(
                line.child(mono(rendered, 12., color))
                    .when(!comma.is_empty(), |s| s.child(mono(comma, 12., p.muted))),
            );
        }
    }
}

fn pretty_line_shell(
    line_no: usize,
    indent: f32,
    toggle: Option<focus::Button>,
    p: Palette,
) -> Div {
    row()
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
        )
        .when(indent > 0.0, |s| {
            s.child(div().w(px(indent)).flex_shrink_0())
        })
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
        if collapsed { "Expand" } else { "Collapse" },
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

fn append_key(line: Div, k: &str, p: Palette) -> Div {
    line.child(mono(format!("\"{k}\""), 12., p.blue).font_weight(FontWeight::MEDIUM))
        .child(mono(": ", 12., p.muted))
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
        .child(
            div()
                .w(px(220.))
                .flex_shrink_0()
                .child(strong("Key / Path", 11., p.muted)),
        )
        .child(
            div()
                .w(px(74.))
                .flex_shrink_0()
                .child(strong("Type", 11., p.muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(strong("Value", 11., p.muted)),
        );

    let mut rows = Vec::new();
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let child = format!("$.{k}");
                emit_table_row(scope, k, v, &child, 0, collapsed, p, cx, &mut rows);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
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
            format!("{{ {} keys }}", m.len()),
            p.muted,
            !m.is_empty(),
        ),
        Value::Array(a) => (
            "array",
            p.purple,
            format!("[ {} items ]", a.len()),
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
                format!("Copy {copy_path}"),
            )
            .flex_1()
            .min_w_0()
            .child(mono(value_text, 11.5, val_color).truncate().min_w_0())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                app.notify_toast(format!("Copied {copy_path}"), NoticeKind::Success, cx);
            })),
        );

    out.push(line);

    if expandable && !is_collapsed {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    let child = format!("{path}.{k}");
                    emit_table_row(scope, k, v, &child, depth + 1, collapsed, p, cx, out);
                }
            }
            Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate() {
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
