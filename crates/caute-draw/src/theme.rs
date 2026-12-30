//! Colours and themes as plain data.

/// An opaque sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u8, pub u8, pub u8);

impl Color {
    pub const BLACK: Color = Color(0, 0, 0);
    pub const WHITE: Color = Color(255, 255, 255);

    /// From `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Color {
        Color((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    /// Pack as `0x00RRGGBB`, the pixel format of the canvas.
    pub const fn to_pixel(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    /// Linear blend towards `other`; `amount` 0 keeps `self`, 255 gives `other`.
    pub const fn mix(self, other: Color, amount: u8) -> Color {
        const fn channel(a: u8, b: u8, t: u8) -> u8 {
            ((a as u32 * (255 - t as u32) + b as u32 * t as u32 + 127) / 255) as u8
        }
        Color(
            channel(self.0, other.0, amount),
            channel(self.1, other.1, amount),
            channel(self.2, other.2, amount),
        )
    }

    /// Perceived brightness, 0..=255.
    pub const fn luma(self) -> u8 {
        ((self.0 as u32 * 54 + self.1 as u32 * 183 + self.2 as u32 * 19) / 256) as u8
    }
}

/// A family of looks the interface can take. Each has a light and a dark
/// palette ([`Theme::of`]); widgets read the palette, never the family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Look {
    /// Rounded panels, the sans-serif face: the toolkit's own look (the
    /// tray menu, the examples).
    #[default]
    Classic,
    /// A soft terminal: flat, the sans-serif face, small radii, a band
    /// for the current line.
    Soft,
    /// A terminal: one monospace face on a character grid, square
    /// corners, one-pixel rules.
    Terminal,
}

/// The colours and sizes of the interface.
///
/// Sizes that widgets use are in logical pixels; [`Theme::px`] converts
/// them with the display's scale factor, so one number scales everything.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Physical pixels per logical pixel (1.0 on ordinary displays).
    pub scale: f32,
    /// Size of ordinary interface text, in logical pixels.
    pub font_size: f32,
    /// Window background (the conversation area).
    pub background: Color,
    /// Panels, bars, menus, dialogs, input fields.
    pub surface: Color,
    /// A surface under the pointer or otherwise raised.
    pub surface_hover: Color,
    pub text: Color,
    /// Secondary text: times, previews, placeholders.
    pub muted: Color,
    pub accent: Color,
    /// Text and icons on top of `accent`.
    pub on_accent: Color,
    pub link: Color,
    /// Background of selected text and of the selected row in a list.
    pub selection: Color,
    pub border: Color,
    pub danger: Color,
    pub success: Color,
    /// Something partly working: some servers answering, not all.
    pub warning: Color,
    /// The wavy line under marked text (a misspelled word). Red, as
    /// everywhere, where the look has a red for warnings. In the terminal
    /// look the dim colour: its orange is kept for failures, its hues for
    /// people and its green for what can be done, so there the shape of
    /// the line says it and not its colour.
    pub mark: Color,
    /// Background of inline code and code blocks.
    pub code_background: Color,
    /// Drawn translucently over the window under a modal dialog.
    pub scrim: Color,
    /// A faint band behind the current line of a list and the status line.
    pub band: Color,
    /// One-pixel rules between panes and around boxes.
    pub rule: Color,
    /// A small palette for telling people apart (their names, avatars).
    /// The classic and soft looks use the first four; the terminal look
    /// all six.
    pub people: [Color; 6],
    /// Corner radii are multiplied by this (0: square corners).
    pub corners: f32,
    /// All interface text in the monospace face, on a character grid.
    pub grid: bool,
    pub look: Look,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            dark: false,
            scale: 1.0,
            font_size: 14.0,
            background: Color::hex(0xFFFFFF),
            surface: Color::hex(0xF4F5F7),
            surface_hover: Color::hex(0xE6E9EE),
            text: Color::hex(0x1B1D21),
            // 4.5:1 or more (WCAG AA, small text) on the background, and the surfaces.
            muted: Color::hex(0x5F6672),
            accent: Color::hex(0x0A6CFF),
            on_accent: Color::hex(0xFFFFFF),
            link: Color::hex(0x0B5ED7),
            selection: Color::hex(0xB5D2FB),
            border: Color::hex(0xD5D9DF),
            danger: Color::hex(0xD23B3B),
            success: Color::hex(0x2E9D57),
            warning: Color::hex(0xD9A021),
            mark: Color::hex(0xD23B3B),
            code_background: Color::hex(0xE4E7EC),
            scrim: Color::hex(0x000000),
            band: Color::hex(0xE6E9EE),
            rule: Color::hex(0xD5D9DF),
            people: [
                Color::hex(0x0969DA),
                Color::hex(0x8250DF),
                Color::hex(0x9A6700),
                Color::hex(0xCF222E),
                Color::hex(0x0F6A70),
                Color::hex(0x99286E),
            ],
            corners: 1.0,
            grid: false,
            look: Look::Classic,
        }
    }

    pub fn dark() -> Theme {
        Theme {
            dark: true,
            scale: 1.0,
            font_size: 14.0,
            background: Color::hex(0x16181C),
            surface: Color::hex(0x1F2227),
            surface_hover: Color::hex(0x2B2F36),
            text: Color::hex(0xE3E5E8),
            // 4.5:1 or more (WCAG AA, small text) on the background, and the surfaces.
            muted: Color::hex(0xA0A7B2),
            accent: Color::hex(0x3D8BFF),
            on_accent: Color::hex(0xFFFFFF),
            link: Color::hex(0x7FB4F8),
            selection: Color::hex(0x2F4F7C),
            border: Color::hex(0x353A42),
            danger: Color::hex(0xEF6464),
            success: Color::hex(0x4CC27A),
            warning: Color::hex(0xE3B341),
            mark: Color::hex(0xEF6464),
            code_background: Color::hex(0x30353D),
            scrim: Color::hex(0x000000),
            band: Color::hex(0x2B2F36),
            rule: Color::hex(0x353A42),
            people: [
                Color::hex(0x79C0FF),
                Color::hex(0xD2A8FF),
                Color::hex(0xE3B341),
                Color::hex(0xFFA198),
                Color::hex(0x56D4DD),
                Color::hex(0xF778BA),
            ],
            corners: 1.0,
            grid: false,
            look: Look::Classic,
        }
    }

    /// The palette of `look`, light or dark.
    pub fn of(look: Look, dark: bool) -> Theme {
        match (look, dark) {
            (Look::Classic, false) => Theme::light(),
            (Look::Classic, true) => Theme::dark(),
            (Look::Soft, false) => Theme::flat(Look::Soft, FLAT_PALETTES[2]),
            (Look::Soft, true) => Theme::flat(Look::Soft, FLAT_PALETTES[3]),
            (Look::Terminal, false) => Theme::flat(Look::Terminal, FLAT_PALETTES[0]),
            (Look::Terminal, true) => Theme::flat(Look::Terminal, FLAT_PALETTES[1]),
        }
    }

    fn flat(look: Look, p: FlatPalette) -> Theme {
        let terminal = look == Look::Terminal;
        Theme {
            dark: p.dark,
            scale: 1.0,
            font_size: 14.0,
            background: p.background,
            surface: p.background,
            surface_hover: p.band,
            text: p.text,
            muted: p.dim,
            accent: p.accent,
            on_accent: p.background,
            link: p.people[0],
            selection: p.background.mix(p.accent, if p.dark { 70 } else { 60 }),
            border: p.rule,
            danger: p.warn.unwrap_or(p.people[3]),
            success: p.accent,
            warning: p.warn.unwrap_or(p.people[2]),
            mark: if terminal { p.dim } else { p.people[3] },
            code_background: p.band,
            scrim: Color::hex(0x000000),
            band: p.band,
            rule: p.rule,
            people: p.people,
            corners: if terminal { 0.0 } else { 0.6 },
            grid: terminal,
            look,
        }
    }

    pub fn with_scale(mut self, scale: f32) -> Theme {
        self.scale = if scale.is_finite() { scale.clamp(0.5, 8.0) } else { 1.0 };
        self
    }

    /// Logical pixels to physical pixels, rounded; never 0 for a positive size.
    pub fn px(&self, logical: f32) -> i32 {
        let scaled = (logical * self.scale).round() as i32;
        if logical > 0.0 {
            scaled.max(1)
        } else {
            scaled
        }
    }

    /// A corner radius in logical pixels to physical ones, after the
    /// look's [`Theme::corners`] (0 for square corners).
    pub fn radius(&self, logical: f32) -> f32 {
        logical * self.corners * self.scale
    }

    /// Logical to physical without rounding (font sizes).
    pub fn pxf(&self, logical: f32) -> f32 {
        logical * self.scale
    }

    /// Size of ordinary text in physical pixels.
    pub fn text_px(&self) -> f32 {
        self.font_size * self.scale
    }
}

/// The tokens of a flat look's palette, as the design gives them.
#[derive(Debug, Clone, Copy)]
struct FlatPalette {
    dark: bool,
    background: Color,
    text: Color,
    dim: Color,
    rule: Color,
    band: Color,
    accent: Color,
    people: [Color; 6],
    /// Failures only (the terminal design's warning token); without it
    /// the fourth and third person colours stand for danger and warning.
    warn: Option<Color>,
}

/// Terminal light, terminal dark, soft light, soft dark: the colour
/// tokens of `docs/design/terminal-chat-design-update.html` (the terminal
/// look) and `docs/design/soft-terminal-chat-concept.html` (the soft
/// look). The terminal dim token was moved one step, keeping its hue, so
/// it reaches the 6.2:1 the design asks for on the background: 8B949E →
/// 8C959F (dark, 6.20 → 6.28), 57606A → 565F69 (light, 6.16 → 6.26).
/// Where a soft token does not reach WCAG AA (4.5:1) for small text on
/// the background and on the band, its lightness was moved just enough
/// (tested below): soft dim 737B86 → 7C848E (dark), 6E7781 → 676F79
/// (light). The soft look uses four person colours; the last two of its
/// six are the terminal light ones, unused.
const FLAT_PALETTES: [FlatPalette; 4] = [
    FlatPalette {
        dark: false,
        background: Color::hex(0xFBFBF8),
        text: Color::hex(0x24292F),
        dim: Color::hex(0x565F69),
        rule: Color::hex(0xD8DEE4),
        band: Color::hex(0xEEF0EC),
        accent: Color::hex(0x116329),
        people: [
            Color::hex(0x0550AE),
            Color::hex(0x6639BA),
            Color::hex(0x7D4E00),
            Color::hex(0xA40E26),
            Color::hex(0x0F6A70),
            Color::hex(0x99286E),
        ],
        warn: Some(Color::hex(0x953800)),
    },
    FlatPalette {
        dark: true,
        background: Color::hex(0x0D1014),
        text: Color::hex(0xC9D1D9),
        dim: Color::hex(0x8C959F),
        rule: Color::hex(0x21262D),
        band: Color::hex(0x161B22),
        accent: Color::hex(0x7EE787),
        people: [
            Color::hex(0x79C0FF),
            Color::hex(0xD2A8FF),
            Color::hex(0xE3B341),
            Color::hex(0xFFA198),
            Color::hex(0x56D4DD),
            Color::hex(0xF778BA),
        ],
        warn: Some(Color::hex(0xF0883E)),
    },
    FlatPalette {
        dark: false,
        background: Color::hex(0xFBFBF8),
        text: Color::hex(0x24292F),
        dim: Color::hex(0x676F79),
        rule: Color::hex(0xDEE2E6),
        band: Color::hex(0xF0F2EE),
        accent: Color::hex(0x1A7F37),
        people: [
            Color::hex(0x0969DA),
            Color::hex(0x8250DF),
            Color::hex(0x9A6700),
            Color::hex(0xCF222E),
            Color::hex(0x0F6A70),
            Color::hex(0x99286E),
        ],
        warn: None,
    },
    FlatPalette {
        dark: true,
        background: Color::hex(0x0F1216),
        text: Color::hex(0xD3D8DE),
        dim: Color::hex(0x7C848E),
        rule: Color::hex(0x232830),
        band: Color::hex(0x171C23),
        accent: Color::hex(0x7EE787),
        people: [
            Color::hex(0x79C0FF),
            Color::hex(0xD2A8FF),
            Color::hex(0xE3B341),
            Color::hex(0xFFA198),
            Color::hex(0x56D4DD),
            Color::hex(0xF778BA),
        ],
        warn: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_scale() {
        assert_eq!(Color::hex(0x123456), Color(0x12, 0x34, 0x56));
        assert_eq!(Color(1, 2, 3).to_pixel(), 0x010203);
        assert_eq!(Color::BLACK.mix(Color::WHITE, 255), Color::WHITE);
        assert_eq!(Color::BLACK.mix(Color::WHITE, 0), Color::BLACK);
        let theme = Theme::light().with_scale(2.0);
        assert_eq!(theme.px(10.0), 20);
        assert_eq!(Theme::light().with_scale(0.5).px(1.0), 1, "hairlines never vanish");
        assert_eq!(theme.text_px(), 28.0);
        // Text must contrast with every surface it is drawn on.
        for theme in [Theme::light(), Theme::dark()] {
            for surface in [theme.background, theme.surface, theme.surface_hover] {
                let contrast = i32::from(theme.text.luma()) - i32::from(surface.luma());
                assert!(contrast.abs() > 120, "{theme:?}");
            }
        }
    }

    fn luminance(color: Color) -> f64 {
        let channel = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(color.0) + 0.7152 * channel(color.1) + 0.0722 * channel(color.2)
    }

    #[test]
    fn marks_are_seen_and_say_no_more_than_they_should() {
        for look in [Look::Classic, Look::Soft, Look::Terminal] {
            for dark in [false, true] {
                let theme = Theme::of(look, dark);
                // 3:1 is what WCAG asks of graphics.
                assert!(contrast(theme.mark, theme.background) >= 3.0 && contrast(theme.mark, theme.band) >= 3.0, "{look:?} {dark}");
                if look == Look::Terminal {
                    assert!(theme.mark != theme.danger && theme.mark != theme.accent && !theme.people.contains(&theme.mark));
                }
            }
        }
    }

    /// WCAG contrast ratio of two colours.
    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn muted_text_passes_wcag_aa_where_it_is_drawn() {
        for theme in [Theme::light(), Theme::dark()] {
            let on = [
                ("surface", theme.surface),
                ("raised surface", theme.surface_hover),
                ("background", theme.background),
            ];
            for (name, fill) in on {
                let ratio = contrast(theme.muted, fill);
                println!("dark={} muted on {name}: {ratio:.2}", theme.dark);
                assert!(ratio >= 4.5, "muted on {name} (dark: {}): {ratio:.2}", theme.dark);
            }
            // The selection fill stays clearly visible, so muted text does not
            // pass on it (light 3.7, dark 3.4): views draw the small text of
            // a marked line in the text colour instead.
            println!("dark={} muted on selection: {:.2}", theme.dark, contrast(theme.muted, theme.selection));
            let ratio = contrast(theme.text, theme.selection);
            println!("dark={} text on selection: {ratio:.2}", theme.dark);
            assert!(ratio >= 4.5);
        }
    }

    #[test]
    fn the_flat_palettes_pass_wcag_aa_on_background_and_band() {
        for look in [Look::Soft, Look::Terminal] {
            for dark in [false, true] {
                let theme = Theme::of(look, dark);
                assert_eq!(theme.dark, dark);
                for (name, fill) in [("background", theme.background), ("band", theme.band)] {
                    for (what, ink) in [("text", theme.text), ("dim", theme.muted), ("accent", theme.accent)] {
                        let ratio = contrast(ink, fill);
                        assert!(ratio >= 4.5, "{look:?} dark={dark}: {what} on {name}: {ratio:.2}");
                    }
                    for (index, person) in theme.people.iter().enumerate() {
                        let ratio = contrast(*person, fill);
                        assert!(ratio >= 3.0, "{look:?} dark={dark}: person {index} on {name}: {ratio:.2}");
                    }
                }
                let ratio = contrast(theme.text, theme.selection);
                assert!(ratio >= 4.5, "{look:?} dark={dark}: text on selection {ratio:.2}");
                // The mode label: background-coloured text on the accent.
                assert!(contrast(theme.on_accent, theme.accent) >= 4.5, "{look:?} dark={dark}: on accent");
            }
        }
    }

    /// The terminal design's readability rules, with the ratios printed
    /// (`cargo test -p caute-draw -- --nocapture terminal_contrast`).
    #[test]
    fn terminal_contrast() {
        for dark in [true, false] {
            let theme = Theme::of(Look::Terminal, dark);
            let ratio = contrast(theme.muted, theme.background);
            println!("terminal dark={dark}: dim on background {ratio:.2}, on band {:.2}", contrast(theme.muted, theme.band));
            assert!(ratio >= 6.2, "dim on background, dark={dark}: {ratio:.2}");
            for (index, person) in theme.people.iter().enumerate() {
                let (on_bg, on_band) = (contrast(*person, theme.background), contrast(*person, theme.band));
                println!("terminal dark={dark}: sender {} {on_bg:.2} / band {on_band:.2}", index + 1);
                assert!(on_band >= 5.5 && on_bg >= 5.5, "sender {} dark={dark}: {on_band:.2}", index + 1);
            }
            for (what, ink) in [("text", theme.text), ("accent", theme.accent), ("warning", theme.danger)] {
                let (on_bg, on_band) = (contrast(ink, theme.background), contrast(ink, theme.band));
                println!("terminal dark={dark}: {what} {on_bg:.2} / band {on_band:.2}");
                assert!(on_band >= 4.5, "{what} dark={dark}");
            }
            assert_eq!(theme.danger, theme.warning, "one warning colour, for failures");
            assert_eq!(theme.font_size, 14.0);
            println!("terminal dark={dark}: inverted label {:.2}", contrast(theme.background, theme.text));
        }
    }
}
