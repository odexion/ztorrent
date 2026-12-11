//! The palette, token for token with renderer/styles.css: `:root` is Classic
//! (light), `[data-theme="graphite"]` is Graphite (dark). Names are the CSS
//! custom properties in snake_case, so a comment or lesson written about the
//! stylesheet still points at the right colour here.
//!
//! Aliases stay aliases: the list's state icon colours are the state colours by
//! another name, computed from them rather than repeated.

use gpui::{App, FontFeatures, Global, Hsla, Pixels, Rgba, px};
use std::sync::Arc;

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a,
    }
    .into()
}

fn hex(v: u32) -> Hsla {
    c((v >> 16) as u8, (v >> 8) as u8, v as u8, 1.0)
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub bg: Hsla,
    pub chrome: Hsla,
    pub sidebar: Hsla,
    pub sunken: Hsla,
    pub raised: Hsla,

    pub line: Hsla,
    pub line_soft: Hsla,
    pub line_hard: Hsla,
    pub divider: Hsla,

    pub ink: Hsla,
    pub ink_dim: Hsla,
    pub ink_faint: Hsla,

    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub sel: Hsla,
    pub sel_blur: Hsla,
    pub sel_quiet: Hsla,

    pub bar_track: Hsla,
    pub bar: Hsla,
    pub bar_seed: Hsla,
    pub bar_fin: Hsla,
    pub bar_idle: Hsla,
    pub bar_err: Hsla,
    pub bar_label: Hsla,
    pub bar_label_on: Hsla,
    pub piece_partial: Hsla,

    pub ok: Hsla,
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub alt_wash: Hsla,
    pub alt_edge: Hsla,
    pub err: Hsla,
    pub down: Hsla,
    pub up: Hsla,
    /// Torrent-state icons in the sidebar and list -- macOS system colours.
    pub state_seed: Hsla,
    pub state_fin: Hsla,
    pub state_active: Hsla,
    pub state_idle: Hsla,

    pub tag_slate: Hsla,
    pub tag_blue: Hsla,
    pub tag_teal: Hsla,
    pub tag_green: Hsla,
    pub tag_amber: Hsla,
    pub tag_red: Hsla,
    pub tag_violet: Hsla,
    pub tag_pink: Hsla,

    pub chart_down_fill: Hsla,
    pub chart_up_fill: Hsla,

    pub overlay: Hsla,
    pub shadow: Hsla,
    pub scrollbar: Hsla,
}

impl Palette {
    pub fn classic() -> Palette {
        Palette {
            bg: hex(0xffffff),
            chrome: hex(0xffffff),
            sidebar: hex(0xffffff),
            sunken: hex(0xe4e4e8),
            raised: hex(0xffffff),
            line: c(0, 0, 0, 0.20),
            line_soft: c(0, 0, 0, 0.13),
            line_hard: c(0, 0, 0, 0.42),
            divider: c(0, 0, 0, 0.45),
            ink: hex(0x17181c),
            ink_dim: hex(0x3d4249),
            ink_faint: hex(0x5a5f67),
            accent: hex(0x5b5bd6),
            accent_hover: hex(0x4c4bc4),
            accent_soft: c(91, 91, 214, 0.12),
            hover: c(0, 0, 0, 0.075),
            pressed: c(0, 0, 0, 0.13),
            sel: c(91, 91, 214, 0.28),
            sel_blur: c(0, 0, 0, 0.05),
            sel_quiet: c(0, 0, 0, 0.10),
            bar_track: c(0, 0, 0, 0.16),
            bar: hex(0x2f7bf6),
            bar_seed: hex(0x28a745),
            bar_fin: hex(0x8e3fbf),
            bar_idle: hex(0x636369),
            bar_err: hex(0xe5484d),
            bar_label: hex(0x5f666e),
            bar_label_on: hex(0xffffff),
            piece_partial: hex(0xe8a317),
            ok: hex(0x1a8a5a),
            warn: hex(0xb07500),
            warn_soft: c(176, 117, 0, 0.13),
            alt_wash: c(214, 69, 69, 0.055),
            alt_edge: c(214, 69, 69, 0.34),
            err: hex(0xd64545),
            down: hex(0x2f7bf6),
            up: hex(0x22a06b),
            state_seed: hex(0x28a745),
            state_fin: hex(0x8e3fbf),
            state_active: hex(0xf08000),
            state_idle: hex(0x636369),
            tag_slate: hex(0x636369),
            tag_blue: hex(0x2f7bf6),
            tag_teal: hex(0x1fa5c0),
            tag_green: hex(0x28a745),
            tag_amber: hex(0xf08000),
            tag_red: hex(0xff3b30),
            tag_violet: hex(0xaf52de),
            tag_pink: hex(0xff2d55),
            chart_down_fill: c(47, 123, 246, 0.16),
            chart_up_fill: c(34, 160, 107, 0.16),
            overlay: c(0, 0, 0, 0.32),
            shadow: c(0, 0, 0, 0.22),
            scrollbar: c(0, 0, 0, 0.18),
        }
    }

    pub fn graphite() -> Palette {
        let ink = hex(0xe6e8ec);
        let ink_dim = hex(0xc6ccd3);
        Palette {
            bg: hex(0x1b1d21),
            chrome: hex(0x1b1d21),
            sidebar: hex(0x1b1d21),
            sunken: hex(0x16181b),
            raised: hex(0x24262b),
            line: c(255, 255, 255, 0.19),
            line_soft: c(255, 255, 255, 0.12),
            line_hard: c(255, 255, 255, 0.38),
            divider: c(255, 255, 255, 0.40),
            ink,
            ink_dim,
            ink_faint: hex(0xa0a6ae),
            accent: hex(0x7c7cf0),
            accent_hover: hex(0x9191f5),
            accent_soft: c(124, 124, 240, 0.18),
            hover: c(255, 255, 255, 0.055),
            pressed: c(255, 255, 255, 0.10),
            sel: c(124, 124, 240, 0.36),
            sel_blur: c(255, 255, 255, 0.07),
            sel_quiet: c(255, 255, 255, 0.11),
            bar_track: c(255, 255, 255, 0.10),
            bar: hex(0x4b90ff),
            bar_seed: hex(0x30d158),
            bar_fin: hex(0xa55bd6),
            bar_idle: hex(0x98989d),
            bar_err: hex(0xe5484d),
            bar_label: ink_dim,
            bar_label_on: hex(0xffffff),
            piece_partial: hex(0xe0aa3c),
            ok: hex(0x3fc38a),
            warn: hex(0xe0aa3c),
            warn_soft: c(224, 170, 60, 0.17),
            alt_wash: c(240, 104, 95, 0.075),
            alt_edge: c(240, 104, 95, 0.30),
            err: hex(0xf0685f),
            down: hex(0x4b90ff),
            up: hex(0x3fc38a),
            state_seed: hex(0x30d158),
            state_fin: hex(0xa55bd6),
            state_active: hex(0xff9f0a),
            state_idle: hex(0x98989d),
            tag_slate: hex(0x98989d),
            tag_blue: hex(0x4b90ff),
            tag_teal: hex(0x40c8e0),
            tag_green: hex(0x30d158),
            tag_amber: hex(0xff9f0a),
            tag_red: hex(0xff453a),
            tag_violet: hex(0xbf5af2),
            tag_pink: hex(0xff375f),
            chart_down_fill: c(75, 144, 255, 0.20),
            chart_up_fill: c(47, 189, 130, 0.20),
            overlay: c(0, 0, 0, 0.32),
            shadow: c(0, 0, 0, 0.55),
            scrollbar: c(255, 255, 255, 0.18),
        }
    }

    // State icon colours, as the list draws them.
    pub fn ic_seeding(&self) -> Hsla {
        self.state_seed
    }
    pub fn ic_completed(&self) -> Hsla {
        self.state_fin
    }

    /// The text colour of each theme, light first: what an "ink" label wears.
    pub fn ink_pair() -> (Hsla, Hsla) {
        (Palette::classic().ink, Palette::graphite().ink)
    }

    pub fn tag(&self, name: &str) -> Hsla {
        match name {
            "ink" => self.ink,
            "blue" => self.tag_blue,
            "teal" => self.tag_teal,
            "green" => self.tag_green,
            "amber" => self.tag_amber,
            "red" => self.tag_red,
            "violet" => self.tag_violet,
            "pink" => self.tag_pink,
            _ => self.tag_slate,
        }
    }
}

/// The accent colours on offer: name, label, then the light and dark shades.
/// The dark shade is lighter, so it holds up on the dark background.
pub const ACCENTS: [(&str, &str, u32, u32); 8] = [
    ("indigo", "Indigo", 0x5b5bd6, 0x7c7cf0),
    ("blue", "Blue", 0x0a6cff, 0x4c9aff),
    ("teal", "Teal", 0x0f8f8a, 0x2fc4bd),
    ("green", "Green", 0x2f9e44, 0x4cc767),
    ("orange", "Orange", 0xe8590c, 0xff8a3d),
    ("red", "Red", 0xe03131, 0xff6b6b),
    ("pink", "Pink", 0xd6336c, 0xf06595),
    ("graphite", "Graphite", 0x495057, 0x9aa3ad),
];

/// A colour part way from `a` to `b`.
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }.into()
}

impl Palette {
    /// This palette wearing the named accent; an unknown name keeps indigo.
    pub fn with_accent(mut self, name: &str, dark: bool) -> Palette {
        let Some(&(_, _, light, darkv)) = ACCENTS.iter().find(|a| a.0 == name) else {
            return self;
        };
        let a = hex(if dark { darkv } else { light });
        self.accent = a;
        // Hover goes towards the background's opposite, as indigo's did.
        self.accent_hover = mix(a, if dark { hex(0xffffff) } else { hex(0x000000) }, 0.15);
        self.accent_soft = a.opacity(if dark { 0.18 } else { 0.12 });
        self.sel = a.opacity(if dark { 0.36 } else { 0.28 });
        self
    }
}

/// The active palette, as a GPUI global every view reads.
#[derive(Clone)]
pub struct Theme {
    pub dark: bool,
    pub p: Palette,
}

impl Global for Theme {}

impl Theme {
    pub fn for_setting(theme: &str, accent: &str) -> Theme {
        let dark = theme == "graphite";
        let p = if dark {
            Palette::graphite()
        } else {
            Palette::classic()
        };
        Theme { dark, p: p.with_accent(accent, dark) }
    }

    pub fn get(cx: &App) -> &Palette {
        &cx.global::<Theme>().p
    }
}

// ------------------------------------------------------------------ metrics

// Five text roles, and nothing in between: captions (hints, the legal
// note), meta (seeds, sizes, counts), body (rows, fields, buttons; names in
// MEDIUM weight), and titles.
pub const TEXT_CAPTION: Pixels = px(11.);
pub const TEXT_META: Pixels = px(12.);
pub const FONT_SIZE: Pixels = px(13.);
pub const TEXT_TITLE: Pixels = px(15.);

// One height for every control that sits in a row, so buttons, fields and
// menus line up; a smaller one for buttons inside list rows and bars.
pub const CONTROL_H: Pixels = px(30.);
pub const CONTROL_SM_H: Pixels = px(26.);
pub const CHIP_H: Pixels = px(24.);
pub const NAV_ROW_H: Pixels = px(28.);

pub const ROW_H: Pixels = px(26.);
pub const RADIUS: Pixels = px(6.);
pub const RADIUS_LG: Pixels = px(10.);

/// The typefaces, carried in the binary so every platform looks the same.
pub const SANS: &str = "Inter";
pub const MONO: &str = "JetBrains Mono";

/// The font files behind [`SANS`] and [`MONO`], for the text system.
pub fn fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    macro_rules! font {
        ($file:literal) => {
            std::borrow::Cow::Borrowed(
                &include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/", $file))[..],
            )
        };
    }
    vec![
        font!("Inter-Regular.ttf"),
        font!("Inter-Medium.ttf"),
        font!("Inter-SemiBold.ttf"),
        font!("Inter-Bold.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
    ]
}

/// Monospaced text as typed: JetBrains Mono's coding ligatures would draw
/// `://` in a tracker address as one joined glyph.
pub fn plain_mono() -> FontFeatures {
    FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 0)]))
}

/// Digits that line up in columns.
pub fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}
