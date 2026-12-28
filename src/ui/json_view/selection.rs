use super::*;
use gpui_kit::base::TestSupportExt;
use std::{ops::Range, rc::Rc};

pub(super) struct PreviewLine {
    shell: Div,
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    fold: Option<Fold>,
}

struct Fold {
    range: Range<usize>,
    id: SharedString,
    app: WeakEntity<JetMan>,
    path: String,
}

impl PreviewLine {
    pub(super) fn new(shell: Div, text: String, color: Rgba) -> Self {
        let mut line = Self {
            shell,
            text,
            styles: vec![],
            fold: None,
        };
        line.style_from(0, color);
        line
    }

    pub(super) fn push(mut self, token: &str, color: Rgba) -> Self {
        let start = self.text.len();
        self.text.push_str(token);
        self.style_from(start, color);
        self
    }

    fn style_from(&mut self, start: usize, color: Rgba) {
        if start < self.text.len() {
            self.styles.push((
                start..self.text.len(),
                HighlightStyle {
                    color: Some(color.into()),
                    ..Default::default()
                },
            ));
        }
    }

    pub(super) fn fold(
        mut self,
        scope: &str,
        path: &str,
        n: usize,
        p: Palette,
        cx: &Context<JetMan>,
    ) -> Self {
        let start = self.text.len();
        self = self.push(&format!(" … {n} "), p.muted);
        self.styles.last_mut().unwrap().1.background_color = Some(p.tint.into());
        self.fold = Some(Fold {
            range: start..self.text.len(),
            id: format!("pill-{scope}-{path}").into(),
            app: cx.weak_entity(),
            path: path.to_owned(),
        });
        self
    }
}

#[derive(IntoElement)]
pub(super) struct Preview {
    id: SharedString,
    lines: Vec<PreviewLine>,
    palette: Palette,
    size: f32,
}

impl Preview {
    pub(super) fn new(scope: &str, lines: Vec<PreviewLine>, palette: Palette, size: f32) -> Self {
        Self {
            id: format!("pretty-text-{scope}").into(),
            lines,
            palette,
            size,
        }
    }
}

#[derive(Default)]
struct Selection {
    anchor: usize,
    head: usize,
    dragging: bool,
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn copy_text<'a>(&self, text: &'a str) -> Option<&'a str> {
        text.get(self.range()).filter(|s| !s.is_empty())
    }

    fn press(&mut self, text: &str, at: usize, count: usize) {
        self.anchor = at;
        self.head = at;
        self.dragging = count == 1;
        if count >= 3 {
            self.anchor = text[..at].rfind('\n').map_or(0, |i| i + 1);
            self.head = text[at..].find('\n').map_or(text.len(), |i| at + i);
        } else if count == 2
            && let Some(ch) = text[at..].chars().next()
        {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            if word(ch) {
                self.anchor = text[..at].trim_end_matches(word).len();
                self.head = text.len() - text[at..].trim_start_matches(word).len();
            } else {
                self.head += ch.len_utf8();
            }
        }
    }
}

struct State {
    text: String,
    focus: FocusHandle,
    selection: Selection,
}

// Each row has its own wrapped GPUI layout. Offsets refer to the combined
// UTF-8 document; the gutter and fold arrows never occupy bytes in it.
struct HitMap(Vec<(usize, TextLayout)>);

impl HitMap {
    fn index(&self, position: Point<Pixels>, text: &str) -> usize {
        let row = self
            .0
            .partition_point(|(_, layout)| layout.bounds().bottom() <= position.y);
        let Some((start, layout)) = self.0.get(row) else {
            return text.len();
        };
        let position = point(position.x, position.y.max(layout.bounds().top()));
        let local = layout.index_for_position(position).unwrap_or_else(|i| i);
        text.floor_char_boundary((start + local).min(text.len()))
    }
}

impl RenderOnce for Preview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| State {
            text: String::new(),
            focus: cx.focus_handle(),
            selection: Selection::default(),
        });
        let (focus, selected) = state.update(cx, |state, _| {
            // Plain previews can contain embedded newlines. Pretty rows contain
            // escaped JSON and are joined only when the document changes.
            let rows = self.lines.iter().map(|line| line.text.as_str());
            let unchanged = match self.lines.as_slice() {
                [line] => state.text == line.text,
                _ => state.text.split('\n').eq(rows.clone()),
            };
            if !unchanged {
                state.text = rows.collect::<Vec<_>>().join("\n");
            }
            if !unchanged || !state.focus.is_focused(window) {
                state.selection = Selection::default();
            }
            (state.focus.clone(), state.selection.range())
        });
        let mut body = col()
            .id(self.id.clone())
            .accessibility_id(self.id)
            .role(Role::Document)
            .aria_label(i18n::t("compose.body"))
            // Report only the selected byte count, never captured body data.
            .aria_value(selected.len().to_string())
            .w_full()
            .flex_shrink_0()
            .gap(px(1.));
        let mut layouts = Vec::with_capacity(self.lines.len());
        let mut start = 0;
        for line in self.lines {
            let len = line.text.len();
            let range = selected.start.saturating_sub(start).min(len)
                ..selected.end.saturating_sub(start).min(len);
            let highlight = HighlightStyle {
                background_color: Some(self.palette.blue.alpha(0.32).into()),
                ..Default::default()
            };
            let styled = StyledText::new(line.text);
            let styled = if range.is_empty() {
                styled.with_highlights(line.styles)
            } else {
                styled.with_highlights(combine_highlights(line.styles, [(range, highlight)]))
            };
            layouts.push((start, styled.layout().clone()));
            start += len + 1;
            let mut content = div()
                .flex_1()
                .min_w_0()
                .cursor_text()
                .font_family("Menlo")
                .text_size(px(self.size))
                .line_height(px((self.size * 1.4).round()));
            if let Some(Fold {
                range,
                id,
                app,
                path,
            }) = line.fold
            {
                let state = state.clone();
                content = content.child(InteractiveText::new(id, styled).on_click(
                    vec![range],
                    move |_, _, cx| {
                        if state.read(cx).selection.range().is_empty() {
                            let _ = app.update(cx, |app, cx| app.toggle_json_fold(&path, cx));
                        }
                    },
                ));
            } else {
                content = content.child(styled);
            }
            body = body.child(line.shell.child(content));
        }
        let map = Rc::new(HitMap(layouts));
        let down = state.clone();
        let down_map = map.clone();
        let moving = state.clone();
        let up = state.clone();
        let outside = state.clone();
        body.test_support()
            .track_focus(&focus)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                if down_map
                    .0
                    .first()
                    .is_none_or(|(_, layout)| event.position.x < layout.bounds().left())
                {
                    return;
                }
                focus.focus(window, cx);
                down.update(cx, |s, cx| {
                    let at = down_map.index(event.position, &s.text);
                    s.selection.press(&s.text, at, event.click_count);
                    cx.notify();
                });
            })
            .on_mouse_move(move |event, _, cx| {
                if event.pressed_button == Some(MouseButton::Left)
                    && moving.read(cx).selection.dragging
                {
                    moving.update(cx, |s, cx| {
                        let at = map.index(event.position, &s.text);
                        if at != s.selection.head {
                            s.selection.head = at;
                            cx.notify();
                        }
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                if up.read(cx).selection.dragging {
                    up.update(cx, |s, _| s.selection.dragging = false);
                }
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                if outside.read(cx).selection.dragging {
                    outside.update(cx, |s, _| s.selection.dragging = false);
                }
            })
            .on_key_down(move |event, window, cx| {
                let key = &event.keystroke;
                let mods = &key.modifiers;
                if !(mods.platform || mods.control)
                    || mods.alt
                    || mods.shift
                    || !state.read(cx).focus.is_focused(window)
                {
                    return;
                }
                match key.key.as_str() {
                    "a" => state.update(cx, |s, cx| {
                        s.selection = Selection {
                            head: s.text.len(),
                            ..Default::default()
                        };
                        cx.notify();
                    }),
                    "c" => {
                        let s = state.read(cx);
                        if let Some(selected) = s.selection.copy_text(&s.text) {
                            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;

    #[test]
    fn reverse_selection_preserves_json_indentation_and_utf8() {
        let text = "{\n  \"名字\": \"猫🐈\",\n  \"ok\": true\n}";
        let mut selection = Selection::default();
        selection.press(text, text.find("true").unwrap(), 1);
        assert!(selection.dragging);
        selection.head = text.find('猫').unwrap();
        assert_eq!(selection.copy_text(text), Some("猫🐈\",\n  \"ok\": "));
        selection.press(text, 0, 1);
        assert_eq!(selection.copy_text(text), None);
    }

    #[test]
    fn copy_preserves_plain_line_endings_and_only_complete_utf8() {
        let text = "ab\r\n🐈\n\n末";
        let mut selection = Selection::default();
        selection.press(text, 1, 1);
        selection.head = text.len();
        assert_eq!(selection.copy_text(text), Some("b\r\n🐈\n\n末"));
        assert_eq!(selection.range().len(), "b\r\n🐈\n\n末".len());
        selection.head = text.find('🐈').unwrap() + 1;
        assert_eq!(selection.copy_text(text), None);
    }

    #[test]
    fn multi_click_selects_words_symbols_and_lines() {
        let text = "名字_42: 🐈\n  second\n";
        let mut selection = Selection::default();
        for (at, clicks, expected) in [('字', 2, "名字_42"), ('🐈', 2, "🐈"), ('s', 3, "  second")]
        {
            selection.press(text, text.find(at).unwrap(), clicks);
            assert_eq!(&text[selection.range()], expected);
            assert!(!selection.dragging);
        }
        selection.press(text, text.len(), 2);
        assert!(selection.range().is_empty());
    }
}
