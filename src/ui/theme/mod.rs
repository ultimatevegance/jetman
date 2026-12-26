pub(super) mod motion;
mod palette;
pub use palette::Palette;

use super::{focus::Button, i18n, icons::Icon};
use crate::config::{DesignTheme, Preferences};
use gpui::{prelude::*, *};
use gpui_kit::component::{Theme, ThemeMode, tooltip::Tooltip};
use jetman_core::{HttpExchange, ProtocolKind, StatusFilterBucket};
use std::{collections::HashMap, sync::Arc};

fn glass_colors(dark: bool) -> [u32; 3] {
    if dark {
        [0x155e7540, 0x3b82f638, 0x0a0b0d]
    } else {
        [0x14b8a624, 0x3b82f624, 0xf4f5f7]
    }
}

pub fn glass_tint(p: Palette) -> Div {
    let [cool, warm, shade] = glass_colors(p.dark);
    let fade = |angle, rgba_value, stop| {
        let color = rgba(rgba_value);
        div().absolute().inset_0().bg(linear_gradient(
            angle,
            linear_color_stop(color, 0.),
            linear_color_stop(color.alpha(0.), stop),
        ))
    };
    let band = |start, end| {
        div().flex_1().bg(linear_gradient(
            180.,
            linear_color_stop(rgb(shade).alpha(start), 0.),
            linear_color_stop(rgb(shade).alpha(end), 1.),
        ))
    };
    col()
        .absolute()
        .inset_0()
        .child(fade(230., cool, 1.))
        .child(fade(90., warm, 0.34))
        .child(band(0.75, 0.))
        .child(band(0., 0.78))
}

pub fn blend(a: Rgba, b: Rgba, f: f32) -> Rgba {
    Rgba {
        r: a.r + (b.r - a.r) * f,
        g: a.g + (b.g - a.g) * f,
        b: a.b + (b.b - a.b) * f,
        a: 1.,
    }
}

pub fn background(prefs: &Preferences) -> WindowBackgroundAppearance {
    match (prefs.glass, prefs.window_blur) {
        (0, _) => WindowBackgroundAppearance::Opaque,
        (_, true) => WindowBackgroundAppearance::Blurred,
        (_, false) => WindowBackgroundAppearance::Transparent,
    }
}

pub fn apply(p: Palette, cx: &mut App) {
    Theme::change(
        if p.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.tokens.background = transparent_black().into();
        theme.colors.foreground = p.ink.into();
        theme.colors.muted_foreground = p.muted.into();
        theme.colors.primary = p.primary.into();
        theme.colors.primary_foreground = p.on_primary.into();
        theme.colors.ring = p.blue.into();
        theme.colors.border = p.line.into();
        theme.colors.popover = p.panel.into();
        theme.colors.popover_foreground = p.ink.into();
        theme.colors.secondary = p.surface_alt.into();
        theme.radius = px(p.radius.field);
        theme.radius_lg = px(p.radius.card);
    });
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Art {
    Mark,
}

#[derive(Default)]
struct Images(HashMap<(Art, DevicePixels), Result<Arc<RenderImage>, ImageCacheError>>);
impl Global for Images {}

pub fn art(kind: Art, width: f32) -> impl IntoElement {
    let src: &'static [u8] = match kind {
        Art::Mark => include_bytes!("../../../assets/mark.svg"),
    };
    img(move |w: &mut Window, cx: &mut App| {
        let device = |x: f32| DevicePixels((x * w.scale_factor()).round() as i32);
        let size = size(device(width), device(width));
        let renderer = cx.svg_renderer();
        let cache = cx.default_global::<Images>();
        let image = cache.0.entry((kind, size.width)).or_insert_with(|| {
            let svg = renderer.parse_svg(src)?;
            Ok(renderer.render_parsed(&svg, SvgSize::ExactSize(size))?)
        });
        Some(image.clone())
    })
    .w(px(width))
    .h(px(width))
    .flex_shrink_0()
}

pub fn icon(glyph: Icon, size: f32, color: Rgba) -> Svg {
    svg()
        .path(glyph.path())
        .size(px(size))
        .text_color(color)
        .flex_shrink_0()
}

pub fn row() -> Div {
    div().flex().items_center()
}
pub fn center() -> Div {
    row().justify_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn spacer() -> Div {
    div().flex_1().min_w_0()
}
pub fn dot(color: Rgba, diameter: f32) -> Div {
    div()
        .size(px(diameter))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
}
pub fn divider(p: Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.line).flex_shrink_0()
}
pub fn text(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    div()
        .text_size(px(size))
        .line_height(px((size * 1.4).round()))
        .text_color(color)
        .child(value.into())
}
pub fn strong(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    text(value, size, color).font_weight(FontWeight::SEMIBOLD)
}
pub fn mono(value: impl Into<SharedString>, size: f32, color: Rgba) -> Div {
    text(value, size, color).font_family("Menlo")
}

fn shadow(color: u32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

pub fn surface_shadows(p: Palette) -> Vec<BoxShadow> {
    match p.design {
        DesignTheme::Glass | DesignTheme::Brutalism => vec![],
        _ => vec![shadow(
            if p.dark { 0x00000030 } else { 0x0000000b },
            1.,
            2.,
            0.,
        )],
    }
}

pub fn card(p: Palette) -> Div {
    col()
        .bg(p.card)
        .rounded(px(p.radius.panel))
        .border_1()
        .border_color(p.edge)
        .shadow(surface_shadows(p))
        .overflow_hidden()
        .min_w_0()
}

pub fn badge(value: impl Into<SharedString>, color: Rgba, p: Palette) -> Div {
    row()
        .px(px(6.))
        .h(px(18.))
        .rounded(px(p.radius.sm.max(4.)))
        .bg(color.alpha(if p.dark { 0.16 } else { 0.12 }))
        .flex_shrink_0()
        .child(
            mono(value, 10.5, color)
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap(),
        )
}

pub fn method_badge(method: &str, p: Palette) -> Div {
    let color = match method {
        "GET" => p.green,
        "POST" => p.blue,
        "PUT" | "PATCH" => p.amber,
        "DELETE" => p.red,
        "CONNECT" => p.purple,
        _ => p.dim,
    };
    badge(method.to_string(), color, p)
}

pub fn exchange_status_label(ex: &HttpExchange) -> String {
    match ex.status {
        Some(code) if ex.error.is_some() => format!("{code} · {}", i18n::t("filter.fail")),
        Some(code) => code.to_string(),
        None if StatusFilterBucket::Pending.matches(ex) => i18n::t("filter.pending").into(),
        None => i18n::t("filter.fail").into(),
    }
}

pub fn status_badge(ex: &HttpExchange, compact: bool, p: Palette) -> Div {
    // Streaming failures can arrive after the server has already sent a 2xx.
    // Preserve the code, and mark the failure even in the narrow status column.
    if StatusFilterBucket::Failed.matches(ex) {
        if compact {
            let code = ex.status.map(|c| c.to_string()).unwrap_or_default();
            return badge(format!("{code}!"), p.red, p).px(px(4.));
        }
        return badge(exchange_status_label(ex), p.red, p);
    }
    match ex.status {
        Some(code) => {
            let color = match code {
                100..=199 => p.blue,
                200..=299 => p.green,
                300..=399 => p.blue,
                400..=499 => p.amber,
                _ => p.red,
            };
            badge(code.to_string(), color, p)
        }
        None => badge(
            if compact {
                "…"
            } else {
                i18n::t("filter.pending")
            },
            p.blue,
            p,
        ),
    }
}

pub fn protocol_badge(proto: ProtocolKind, p: Palette) -> Div {
    let color = match proto {
        ProtocolKind::Sse | ProtocolKind::Mcp | ProtocolKind::GraphQl => p.purple,
        ProtocolKind::WebSocket | ProtocolKind::Grpc => p.blue,
        ProtocolKind::HttpsTunnel => p.muted,
        _ => p.dim,
    };
    badge(proto.label(), color, p)
}

impl Palette {
    pub fn hit(&self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
        let (ring, gap) = (self.blue, self.panel);
        Button::new(row().id(id))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .active(|s| s.opacity(0.76))
            .focus_visible(move |s| {
                s.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), ring.into()).spread_radius(px(3.)),
                    BoxShadow::new(px(0.), px(0.), gap.into()).spread_radius(px(1.5)),
                ])
            })
    }
}

pub fn tool(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Icon,
    p: Palette,
) -> Button {
    let label = label.into();
    motion::feedback(p.hit(id, label.clone()), rgba(0), p.hover, p)
        .size(px(30.))
        .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
        .flex_shrink_0()
        .rounded(px(p.radius.pill))
        .justify_center()
        .child(icon(glyph, 16., p.dim))
}

pub fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<Icon>,
    primary: bool,
    p: Palette,
) -> Button {
    let value = label.into();
    let (fg, bg, hover) = if primary {
        (
            p.on_primary,
            p.primary,
            blend(p.primary, p.on_primary, 0.12),
        )
    } else {
        (p.ink, p.surface_alt, p.surface_alt.blend(p.hover))
    };
    motion::feedback(p.hit(id, value.clone()), bg, hover, p)
        .px(px(12.))
        .h(px(30.))
        .gap(px(6.))
        .rounded(px(p.radius.pill))
        .justify_center()
        .flex_shrink_0()
        .when_some(glyph, |s, ic| s.child(icon(ic, 14., fg)))
        .child(
            text(value, 12.5, fg)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap(),
        )
}

pub fn switch(on: bool, p: Palette) -> Div {
    div()
        .w(px(38.))
        .h(px(20.))
        .flex_shrink_0()
        .child(motion::Switch { on, p })
}

pub fn segments(p: Palette) -> Div {
    row()
        .p(px(4.))
        .rounded(px(p.radius.pill))
        .bg(p.soft)
        .flex_shrink_0()
}

pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    p: Palette,
) -> Button {
    let value = label.into();
    p.hit(id, value.clone())
        .aria_selected(active)
        .justify_center()
        .h(px(32.))
        .rounded(px(p.radius.pill))
        .px(px(12.))
        .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
        .child(
            text(value, 13.5, if active { p.ink } else { p.muted })
                .font_weight(FontWeight::MEDIUM)
                .min_w_0()
                .truncate(),
        )
}

pub fn drag_bar() -> Div {
    div().on_mouse_down(MouseButton::Left, |event, window, _| {
        if event.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    })
}

pub fn empty_state(
    glyph: Icon,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    p: Palette,
) -> Div {
    col()
        .flex_1()
        .min_h(px(140.))
        .gap(px(6.))
        .items_center()
        .justify_center()
        .child(icon(glyph, 32., p.blue).mb(px(4.)))
        .child(strong(title, 15., p.ink))
        .child(text(detail, 12.5, p.muted).max_w(px(460.)).text_center())
}

pub fn scroll(id: impl Into<ElementId>) -> Stateful<Div> {
    col().id(id).flex_1().w_full().min_h_0().overflow_y_scroll()
}
