//! HeroUI Workbench color and radius tokens, adapted from JetClash's native GPUI palette.
use super::blend;
use crate::config::{Appearance, DesignTheme, Preferences};
use gpui::{Hsla, Rgba, WindowAppearance, rgb, rgba};
use gpui_kit::component::{Colorize, oklch};

#[derive(Clone, Copy)]
pub struct Radius {
    pub card: f32,
    pub panel: f32,
    pub field: f32,
    pub row: f32,
    pub sm: f32,
    pub pill: f32,
}

#[derive(Clone, Copy)]
pub struct NavSelection {
    pub background: Rgba,
    pub foreground: Rgba,
    pub badge: Rgba,
}

impl Radius {
    fn new(theme: DesignTheme, dark: bool) -> Self {
        use DesignTheme::*;
        // Workbench radii stay tighter than dashboard cards so dense HTTP
        // tables and split inspectors keep crisp structure.
        let (row, field, panel, card, pill) = match theme {
            Brutalism => (0., 0., 0., 0., 0.),
            Netflix => (2., 4., 6., 8., 6.),
            Uber => (4., 6., 10., 12., 10.),
            Mouve if dark => (8., 12., 14., 18., 28.),
            Mouve => (7., 12., 14., 18., 28.),
            Glass => (6., 10., 12., 16., 24.),
            _ => (6., 10., 12., 16., 24.),
        };
        Self {
            card,
            panel,
            field,
            row,
            sm: (row * 0.65).round(),
            pill,
        }
    }
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct Palette {
    pub dark: bool,
    pub design: DesignTheme,
    pub radius: Radius,
    pub base: Rgba,
    pub sidebar: Rgba,
    pub main: Rgba,
    pub card: Rgba,
    pub panel: Rgba,
    pub surface_alt: Rgba,
    pub selection: Rgba,
    pub nav: NavSelection,
    pub ink: Rgba,
    pub dim: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub soft: Rgba,
    pub hover: Rgba,
    pub primary: Rgba,
    pub on_primary: Rgba,
    pub blue: Rgba,
    pub purple: Rgba,
    pub tint: Rgba,
    pub green: Rgba,
    pub red: Rgba,
    pub danger: Rgba,
    pub amber: Rgba,
    pub edge: Rgba,
    pub scrim: Rgba,
}

#[rustfmt::skip]
fn colors(theme: DesignTheme, dark: bool) -> [u32; 9] {
    use DesignTheme::*;
    match (theme, dark) {
        (Default, false)       => [0xf5f5f5, 0xffffff, 0xefeff0, 0xebebec, 0xdddee0, 0xe4e4e7, 0x18181b, 0x71717a, 0xfcfcfc],
        (Default, true)        => [0x09090b, 0x18181b, 0x202024, 0x27272a, 0x2a2a2f, 0x222226, 0xfcfcfc, 0x9f9fa9, 0xfcfcfc],
        (Sky, false)           => [0xecf7fe, 0xfaffff, 0xe1f3fc, 0xe2edf3, 0xd4e0e6, 0xdbe7ed, 0x111a1e, 0x617681, 0x030d12],
        (Sky, true)            => [0x040b0f, 0x0a1c26, 0x15242c, 0x1d2930, 0x222d34, 0x1a252b, 0xf2feff, 0x8ea4af, 0x030d12],
        (Lavender, false)      => [0xf7f3fe, 0xfffeff, 0xf3ecfc, 0xede9f3, 0xe0dce6, 0xe7e2ed, 0x1a171e, 0x766e80, 0xffffff],
        (Lavender, true)       => [0x09070d, 0x1b1523, 0x251f2d, 0x2a2530, 0x2e2836, 0x241f2b, 0xfefaff, 0xa49caf, 0x0e0815],
        (Mint, false)          => [0xeef8f1, 0xfbfffd, 0xe4f4e9, 0xe4eee7, 0xd7e1da, 0xdde8e0, 0x131a15, 0x65786a, 0xffffff],
        (Mint, true)           => [0x050a07, 0x0e1d14, 0x18271e, 0x202b24, 0x242f28, 0x1c261f, 0xf5fff8, 0x92a698, 0x030e06],
        (Netflix | Uber,false) => [0xf5f5f5, 0xffffff, 0xefefef, 0xebebeb, 0xdedede, 0xe4e4e4, 0x181818, 0x727272, 0xfcfcfc],
        (Netflix | Uber,true)  => [0x070707, 0x181818, 0x222222, 0x272727, 0x2a2a2a, 0x222222, 0xfcfcfc, 0xa0a0a0, if theme == Uber { 0 } else { 0xfcfcfc }],
        (Brutalism, false)     => [0xf5f5f5, 0xffffff, 0xefeff0, 0xebebec, 0x18181b, 0x71717a, 0x18181b, 0x62626a, 0xfcfcfc],
        (Brutalism, true)      => [0x060607, 0x18181b, 0x232325, 0x27272a, 0xfcfcfc, 0x71717a, 0xfcfcfc, 0x9f9fa9, 0x060607],
        (Glass, false)         => [0xf4f5f7, 0xffffff, 0xf0f1f4, 0xebecef, 0xd7d9df, 0xe8e9eb, 0x18181b, 0x676973, 0xfcfcfc],
        (Glass, true)          => [0x0a0b0d, 0x1c1d24, 0x23252d, 0x282931, 0x35353e, 0x262630, 0xfcfcfc, 0x9f9fa9, 0x0a0b0c],
        (Mouve, false)         => [0xf1eef7, 0xf7f6fc, 0xefedf6, 0xe5e3ec, 0xd9d5e0, 0xe5e3ea, 0x1d1924, 0x7d778a, 0xfcfcfc],
        (Mouve, true)          => [0x0f0b15, 0x17141e, 0x211d27, 0x25222c, 0x2f2c37, 0x2a2731, 0xfcfcfc, 0x918d9a, 0x0c0912],
    }
}

fn luminance(color: Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(color.r) * 0.2126 + linear(color.g) * 0.7152 + linear(color.b) * 0.0722
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn legible(color: Rgba, ink: Rgba, background: Rgba, minimum: f32) -> Rgba {
    if contrast(color, background) >= minimum {
        return color;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..8 {
        let f = (lo + hi) / 2.;
        if contrast(blend(color, ink, f), background) < minimum {
            lo = f;
        } else {
            hi = f;
        }
    }
    blend(color, ink, hi)
}

impl NavSelection {
    fn new(primary: Rgba, canvas: Rgba, ink: Rgba, dark: bool, glass: bool) -> Self {
        let tint = legible(primary, ink, canvas, 3.);
        let background = blend(canvas, tint, if dark { 0.17 } else { 0.14 }).alpha(if glass {
            0.84
        } else {
            1.
        });
        let backdrop = rgb(if dark { 0xffffff } else { 0x000000 });
        let worst = blend(backdrop, background, background.a);
        Self {
            background,
            foreground: legible(primary, ink, worst, 4.55),
            badge: canvas.alpha(0.58),
        }
    }
}

impl Palette {
    pub fn new(prefs: &Preferences, system: WindowAppearance) -> Self {
        let dark = match prefs.appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let design = prefs.design_theme;
        let glass = design == DesignTheme::Glass;
        let brutalist = design == DesignTheme::Brutalism;
        let alpha = f32::from(prefs.glass.min(60)) / 100.;
        let [
            canvas,
            paper,
            secondary,
            neutral,
            border,
            separator,
            ink,
            muted,
            label,
        ] = colors(design, dark).map(rgb);
        let hex = prefs.accent_hex(dark);
        let primary = rgb(u32::from_str_radix(hex, 16).unwrap_or(0x006fee));
        let on_primary = if luminance(primary) > 0.25 {
            rgb(0x09090b)
        } else {
            label
        };
        let vivid = prefs.vibrant_palette;
        let foreground = |color: Rgba, weight: f32| {
            let color = Hsla::from(color)
                .mix_oklab(ink.into(), if vivid { 0.92 } else { 1. - weight })
                .to_rgb();
            legible(color, ink, paper, if vivid { 3.1 } else { 4.5 })
        };
        let blue = foreground(primary, if dark { 0.24 } else { 0.14 });
        let purple = foreground(rgb(if dark { 0xa78bfa } else { 0x7c3aed }), 0.18);
        let danger = rgb(if dark { 0xf31260 } else { 0xc20e4d });
        let surface_alt = if glass {
            ink.alpha(if dark { 0.08 } else { 0.07 })
        } else {
            neutral
        };
        let selection = match (design, dark) {
            (DesignTheme::Mouve, true) => oklch(0.28, 0.025, 300.).to_rgb(),
            (DesignTheme::Glass, true) => ink.alpha(0.12),
            (_, true) => blend(secondary, ink, 0.07),
            (_, false) => rgb(0xffffff),
        };
        let base = canvas.alpha(1. - alpha);
        let main = canvas.alpha(if glass { 0.45 } else { 0.82 });
        let card = if glass {
            rgb(0xffffff).alpha(if dark { 0.05 } else { 0.82 })
        } else {
            paper.alpha(1. - alpha * 0.25)
        };
        let muted = if dark {
            muted
        } else {
            legible(muted, ink, canvas, 4.5)
        };

        Self {
            dark,
            design,
            primary,
            on_primary,
            blue,
            purple,
            ink,
            muted,
            surface_alt,
            danger,
            radius: Radius::new(design, dark),
            base,
            sidebar: canvas.alpha(if dark { 0.72 } else { 0.78 }),
            main,
            card,
            panel: paper,
            selection,
            nav: NavSelection::new(primary, canvas, ink, dark, glass),
            dim: blend(ink, muted, 0.34),
            line: if glass { ink.alpha(0.11) } else { separator },
            soft: if glass {
                ink.alpha(0.06)
            } else {
                secondary.alpha(0.88)
            },
            hover: ink.alpha(if dark { 0.085 } else { 0.06 }),
            edge: if brutalist {
                border
            } else if glass {
                ink.alpha(0.11)
            } else {
                border.alpha(0.65)
            },
            tint: primary.alpha(if dark { 0.16 } else { 0.12 }),
            green: foreground(rgb(0x17c964), if dark { 0.20 } else { 0.28 }),
            red: foreground(if dark { danger } else { rgb(0xe11d48) }, 0.20),
            amber: foreground(rgb(if dark { 0xf5a524 } else { 0xd97706 }), 0.16),
            scrim: rgba(if dark { 0x00000080 } else { 0x09090b50 }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_heroui_themes_maintain_readable_contrast() {
        let mut prefs = Preferences::default();
        for theme in DesignTheme::ALL {
            prefs.design_theme = theme;
            for mode in [WindowAppearance::Light, WindowAppearance::Dark] {
                let p = Palette::new(&prefs, mode);
                assert!(contrast(p.ink, p.panel) >= 7.0, "{theme:?} {mode:?}");
                assert!(contrast(p.blue, p.panel) >= 4.49, "{theme:?} {mode:?}");
                assert!(contrast(p.green, p.panel) >= 4.49, "{theme:?} {mode:?}");
                assert!(contrast(p.red, p.panel) >= 4.49, "{theme:?} {mode:?}");
            }
        }
    }
}
