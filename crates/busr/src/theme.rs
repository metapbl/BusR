// Arche Light/Dark theme 2.1.1 for Rust. Copyright (c) 2026 metapbl. MIT License.
// Values only: pure code with no OS calls, std only. The app reads the system colors and paints its controls.
// `derive` computes the same colors as the PySide6 theme's `derive` for the same input.
#![allow(dead_code, reason = "an app uses only part of the theme")]

/// An sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// The system colors `derive` reads. Same roles as the Qt palette the `PySide6` theme reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct System {
    /// Window background (Qt Window).
    pub surface: Rgb,
    /// Input and list background (Qt Base).
    pub base: Rgb,
    /// Text (Qt `WindowText`).
    pub text: Rgb,
    /// Button background (Qt Button).
    pub button: Rgb,
    /// System accent (Qt Highlight).
    pub highlight: Rgb,
    /// Text on the accent (Qt `HighlightedText`).
    pub on_highlight: Rgb,
    /// Link (Qt Link).
    pub link: Rgb,
    /// Disabled text (Qt disabled `WindowText`).
    pub faint: Rgb,
}

impl System {
    /// Windows light, as Qt (Fusion) reads it. Replace `highlight` and `link` with the user's accent.
    pub const LIGHT: System = System {
        surface: Rgb::new(0xf0, 0xf0, 0xf0),
        base: Rgb::new(0xff, 0xff, 0xff),
        text: Rgb::new(0x00, 0x00, 0x00),
        button: Rgb::new(0xf0, 0xf0, 0xf0),
        highlight: Rgb::new(0x00, 0x78, 0xd4),
        on_highlight: Rgb::new(0xff, 0xff, 0xff),
        link: Rgb::new(0x00, 0x3e, 0x92),
        faint: Rgb::new(0x78, 0x78, 0x78),
    };
    /// Windows dark, as Qt (Fusion) gives it. Replace `highlight` and `link` with the user's accent.
    pub const DARK: System = System {
        surface: Rgb::new(0x1e, 0x1e, 0x1e),
        base: Rgb::new(0x2d, 0x2d, 0x2d),
        text: Rgb::new(0xff, 0xff, 0xff),
        button: Rgb::new(0x3c, 0x3c, 0x3c),
        highlight: Rgb::new(0x00, 0x78, 0xd4),
        on_highlight: Rgb::new(0xff, 0xff, 0xff),
        link: Rgb::new(0x99, 0xeb, 0xff),
        faint: Rgb::new(0x9d, 0x9d, 0x9d),
    };
}

/// Every color name of the theme. Same names as the `PySide6` theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub base: Rgb,
    pub surface: Rgb,
    pub raised: Rgb,
    pub btn: Rgb,
    pub btn2: Rgb,
    pub line: Rgb,
    pub line2: Rgb,
    pub track: Rgb,
    pub text: Rgb,
    pub text2: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    pub accent: Rgb,
    pub accent2: Rgb,
    pub on_accent: Rgb,
    pub on_strong: Rgb,
    pub sel: Rgb,
    pub on_sel: Rgb,
    pub ext: Rgb,
    pub danger: Rgb,
    pub on_danger: Rgb,
    pub success: Rgb,
    pub success2: Rgb,
    pub warn: Rgb,
}

// Sizes in device-independent pixels (multiply by DPI / 96). No font sizes: use the system font.
pub const BORDER: i32 = 1;
/// Focus ring width, drawn in `text` outside the control after a 1-DIP gap, only after keyboard moves.
pub const FOCUS_RING: i32 = 2;
pub const BUTTON_RADIUS: i32 = 6;
pub const BUTTON_PADDING_Y: i32 = 6;
pub const BUTTON_PADDING_X: i32 = 14;
pub const INPUT_RADIUS: i32 = 4;
pub const INPUT_PADDING_Y: i32 = 4;
pub const INPUT_PADDING_X: i32 = 8;
pub const CARD_RADIUS: i32 = 6;
pub const BAR_RADIUS: i32 = 3;
pub const BAR_HEIGHT: i32 = 6;
pub const ROW_HEIGHT: i32 = 22;

// Base values for the semantic colors; `derive` adjusts them to 4.5:1 on the current background.
const DANGER: Rgb = Rgb::new(0xc8, 0x32, 0x3c);
const SUCCESS: Rgb = Rgb::new(0x1f, 0x8a, 0x4c);
const SUCCESS2: Rgb = Rgb::new(0x2a, 0xa3, 0x5c);
const WARN: Rgb = Rgb::new(0xa8, 0x6e, 0x00);

fn luminance(c: Rgb) -> f64 {
    let channel = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// Contrast ratio (WCAG).
#[must_use]
pub fn ratio(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the result stays within 0..=255"
)]
fn mix_channel(a: u8, b: u8, t: f64) -> u8 {
    // Python round() rounds half to even; match it so the colors equal the PySide6 theme's
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round_ties_even() as u8
}

/// `a` moved toward `b` by `t` (0..=1).
#[must_use]
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    Rgb {
        r: mix_channel(a.r, b.r, t),
        g: mix_channel(a.g, b.g, t),
        b: mix_channel(a.b, b.b, t),
    }
}

fn step(i: u32, of: u32) -> f64 {
    f64::from(i) / f64::from(of)
}

/// The first color from `start` toward `toward` that reaches `minimum` on every background.
fn readable(start: Rgb, toward: Rgb, backgrounds: &[Rgb], minimum: f64) -> Rgb {
    for i in 0..=50 {
        let candidate = mix(start, toward, step(i, 50));
        if backgrounds
            .iter()
            .all(|&bg| ratio(candidate, bg) >= minimum)
        {
            return candidate;
        }
    }
    toward
}

/// The candidate that reads best on `background` (the first one on a tie).
fn ink(background: Rgb, candidates: &[Rgb]) -> Rgb {
    let mut best = candidates[0];
    for &c in &candidates[1..] {
        if ratio(c, background) > ratio(best, background) {
            best = c;
        }
    }
    best
}

/// A high contrast theme has only a few colors: no mixed tones, semantic colors drawn in the text color.
fn high_contrast_colors(system: &System) -> Colors {
    let System {
        surface,
        base,
        text,
        button,
        highlight,
        on_highlight,
        link,
        faint,
    } = *system;
    Colors {
        base,
        surface,
        raised: surface,
        btn: button,
        btn2: text,
        line: text,
        line2: text,
        track: text,
        text,
        text2: text,
        muted: text,
        faint,
        accent: highlight,
        accent2: highlight,
        on_accent: on_highlight,
        on_strong: on_highlight,
        sel: highlight,
        on_sel: on_highlight,
        ext: link,
        danger: text,
        on_danger: surface,
        success: text,
        success2: text,
        warn: text,
    }
}

/// Every color name from the system colors. With `high_contrast`, uses the system colors as they are.
#[must_use]
pub fn derive(system: &System, high_contrast: bool) -> Colors {
    if high_contrast {
        return high_contrast_colors(system);
    }
    let System {
        surface,
        base,
        text,
        button,
        highlight,
        on_highlight,
        link,
        faint,
    } = *system;
    // Mixed tones go from the background toward the text
    let (raised, line, line2) = (
        mix(surface, text, 0.06),
        mix(surface, text, 0.12),
        mix(surface, text, 0.24),
    );
    let btn2 = mix(surface, text, 0.28);
    let mut sel = mix(base, highlight, 0.30);
    for i in 0..=30 {
        // Mix in less accent until the text on a selected row reads
        if ratio(text, sel) >= 7.0 {
            break;
        }
        sel = mix(base, highlight, 0.30 * (1.0 - step(i, 30)));
    }
    let text2 = readable(
        mix(text, surface, 0.18),
        text,
        &[base, surface, raised, button, btn2, sel],
        4.5,
    );
    let muted = readable(
        mix(text, surface, 0.40),
        text,
        &[base, surface, raised],
        4.5,
    );
    // The accent is also text on the background: move it toward the text until 4.5, then pick the text on it
    let inks = [on_highlight, text, surface, base];
    let (mut accent, mut accent2, mut on_accent) = (highlight, highlight, highlight);
    for i in 0..=50 {
        accent = mix(highlight, text, step(i, 50));
        accent2 = mix(accent, text, 0.2);
        on_accent = ink(accent, &inks);
        if ratio(accent, base).min(ratio(accent, surface)) >= 4.5
            && ratio(on_accent, accent).min(ratio(on_accent, accent2)) >= 4.5
        {
            break;
        }
    }
    let semantic = |token: Rgb| readable(token, text, &[base, surface], 4.5);
    let danger = semantic(DANGER);
    Colors {
        base,
        surface,
        raised,
        btn: button,
        btn2,
        line,
        line2,
        track: line2,
        text,
        text2,
        muted,
        faint,
        accent,
        accent2,
        on_accent,
        on_strong: on_accent,
        sel,
        on_sel: text,
        ext: readable(link, text, &[base, surface], 4.5),
        danger,
        on_danger: ink(danger, &inks),
        success: semantic(SUCCESS),
        success2: semantic(SUCCESS2),
        warn: semantic(WARN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values from the PySide6 theme's derive for the same input
    #[test]
    fn light() {
        let system = System {
            surface: Rgb::new(0xf0, 0xf0, 0xf0),
            base: Rgb::new(0xff, 0xff, 0xff),
            text: Rgb::new(0x00, 0x00, 0x00),
            button: Rgb::new(0xf0, 0xf0, 0xf0),
            highlight: Rgb::new(0x00, 0x78, 0xd4),
            on_highlight: Rgb::new(0xff, 0xff, 0xff),
            link: Rgb::new(0x00, 0x3e, 0x92),
            faint: Rgb::new(0x78, 0x78, 0x78),
        };
        let colors = Colors {
            base: Rgb::new(0xff, 0xff, 0xff),
            surface: Rgb::new(0xf0, 0xf0, 0xf0),
            raised: Rgb::new(0xe2, 0xe2, 0xe2),
            btn: Rgb::new(0xf0, 0xf0, 0xf0),
            btn2: Rgb::new(0xad, 0xad, 0xad),
            line: Rgb::new(0xd3, 0xd3, 0xd3),
            line2: Rgb::new(0xb6, 0xb6, 0xb6),
            track: Rgb::new(0xb6, 0xb6, 0xb6),
            text: Rgb::new(0x00, 0x00, 0x00),
            text2: Rgb::new(0x2b, 0x2b, 0x2b),
            muted: Rgb::new(0x60, 0x60, 0x60),
            faint: Rgb::new(0x78, 0x78, 0x78),
            accent: Rgb::new(0x00, 0x6e, 0xc3),
            accent2: Rgb::new(0x00, 0x58, 0x9c),
            on_accent: Rgb::new(0xff, 0xff, 0xff),
            on_strong: Rgb::new(0xff, 0xff, 0xff),
            sel: Rgb::new(0xb2, 0xd6, 0xf2),
            on_sel: Rgb::new(0x00, 0x00, 0x00),
            ext: Rgb::new(0x00, 0x3e, 0x92),
            danger: Rgb::new(0xc8, 0x32, 0x3c),
            success: Rgb::new(0x1c, 0x7c, 0x44),
            success2: Rgb::new(0x20, 0x7c, 0x46),
            warn: Rgb::new(0x94, 0x61, 0x00),
            on_danger: Rgb::new(0xff, 0xff, 0xff),
        };
        assert_eq!(derive(&system, false), colors);
    }

    #[test]
    fn builtin_light() {
        let system = System {
            surface: Rgb::new(0xf0, 0xf0, 0xf0),
            base: Rgb::new(0xff, 0xff, 0xff),
            text: Rgb::new(0x00, 0x00, 0x00),
            button: Rgb::new(0xf0, 0xf0, 0xf0),
            highlight: Rgb::new(0x00, 0x78, 0xd4),
            on_highlight: Rgb::new(0xff, 0xff, 0xff),
            link: Rgb::new(0x00, 0x3e, 0x92),
            faint: Rgb::new(0x78, 0x78, 0x78),
        };
        assert_eq!(System::LIGHT, system);
    }

    #[test]
    fn dark() {
        let system = System {
            surface: Rgb::new(0x1e, 0x1e, 0x1e),
            base: Rgb::new(0x2d, 0x2d, 0x2d),
            text: Rgb::new(0xff, 0xff, 0xff),
            button: Rgb::new(0x3c, 0x3c, 0x3c),
            highlight: Rgb::new(0x00, 0x78, 0xd4),
            on_highlight: Rgb::new(0xff, 0xff, 0xff),
            link: Rgb::new(0x99, 0xeb, 0xff),
            faint: Rgb::new(0x9d, 0x9d, 0x9d),
        };
        let colors = Colors {
            base: Rgb::new(0x2d, 0x2d, 0x2d),
            surface: Rgb::new(0x1e, 0x1e, 0x1e),
            raised: Rgb::new(0x2c, 0x2c, 0x2c),
            btn: Rgb::new(0x3c, 0x3c, 0x3c),
            btn2: Rgb::new(0x5d, 0x5d, 0x5d),
            line: Rgb::new(0x39, 0x39, 0x39),
            line2: Rgb::new(0x54, 0x54, 0x54),
            track: Rgb::new(0x54, 0x54, 0x54),
            text: Rgb::new(0xff, 0xff, 0xff),
            text2: Rgb::new(0xd6, 0xd6, 0xd6),
            muted: Rgb::new(0xa5, 0xa5, 0xa5),
            faint: Rgb::new(0x9d, 0x9d, 0x9d),
            accent: Rgb::new(0x42, 0x9b, 0xdf),
            accent2: Rgb::new(0x68, 0xaf, 0xe5),
            on_accent: Rgb::new(0x1e, 0x1e, 0x1e),
            on_strong: Rgb::new(0x1e, 0x1e, 0x1e),
            sel: Rgb::new(0x20, 0x44, 0x5f),
            on_sel: Rgb::new(0xff, 0xff, 0xff),
            ext: Rgb::new(0x99, 0xeb, 0xff),
            danger: Rgb::new(0xdb, 0x78, 0x7e),
            success: Rgb::new(0x50, 0xa4, 0x73),
            success2: Rgb::new(0x37, 0xa9, 0x66),
            warn: Rgb::new(0xbb, 0x8e, 0x38),
            on_danger: Rgb::new(0x1e, 0x1e, 0x1e),
        };
        assert_eq!(derive(&system, false), colors);
    }

    #[test]
    fn builtin_dark() {
        let system = System {
            surface: Rgb::new(0x1e, 0x1e, 0x1e),
            base: Rgb::new(0x2d, 0x2d, 0x2d),
            text: Rgb::new(0xff, 0xff, 0xff),
            button: Rgb::new(0x3c, 0x3c, 0x3c),
            highlight: Rgb::new(0x00, 0x78, 0xd4),
            on_highlight: Rgb::new(0xff, 0xff, 0xff),
            link: Rgb::new(0x99, 0xeb, 0xff),
            faint: Rgb::new(0x9d, 0x9d, 0x9d),
        };
        assert_eq!(System::DARK, system);
    }

    #[test]
    fn light_purple_accent() {
        let system = System {
            surface: Rgb::new(0xf0, 0xf0, 0xf0),
            base: Rgb::new(0xff, 0xff, 0xff),
            text: Rgb::new(0x00, 0x00, 0x00),
            button: Rgb::new(0xf0, 0xf0, 0xf0),
            highlight: Rgb::new(0x87, 0x64, 0xb8),
            on_highlight: Rgb::new(0xff, 0xff, 0xff),
            link: Rgb::new(0x00, 0x3e, 0x92),
            faint: Rgb::new(0x78, 0x78, 0x78),
        };
        let colors = Colors {
            base: Rgb::new(0xff, 0xff, 0xff),
            surface: Rgb::new(0xf0, 0xf0, 0xf0),
            raised: Rgb::new(0xe2, 0xe2, 0xe2),
            btn: Rgb::new(0xf0, 0xf0, 0xf0),
            btn2: Rgb::new(0xad, 0xad, 0xad),
            line: Rgb::new(0xd3, 0xd3, 0xd3),
            line2: Rgb::new(0xb6, 0xb6, 0xb6),
            track: Rgb::new(0xb6, 0xb6, 0xb6),
            text: Rgb::new(0x00, 0x00, 0x00),
            text2: Rgb::new(0x2b, 0x2b, 0x2b),
            muted: Rgb::new(0x60, 0x60, 0x60),
            faint: Rgb::new(0x78, 0x78, 0x78),
            accent: Rgb::new(0x7c, 0x5c, 0xa9),
            accent2: Rgb::new(0x63, 0x4a, 0x87),
            on_accent: Rgb::new(0xff, 0xff, 0xff),
            on_strong: Rgb::new(0xff, 0xff, 0xff),
            sel: Rgb::new(0xdb, 0xd0, 0xea),
            on_sel: Rgb::new(0x00, 0x00, 0x00),
            ext: Rgb::new(0x00, 0x3e, 0x92),
            danger: Rgb::new(0xc8, 0x32, 0x3c),
            success: Rgb::new(0x1c, 0x7c, 0x44),
            success2: Rgb::new(0x20, 0x7c, 0x46),
            warn: Rgb::new(0x94, 0x61, 0x00),
            on_danger: Rgb::new(0xff, 0xff, 0xff),
        };
        assert_eq!(derive(&system, false), colors);
    }

    #[test]
    fn dark_bright_accent() {
        let system = System {
            surface: Rgb::new(0x1e, 0x1e, 0x1e),
            base: Rgb::new(0x2d, 0x2d, 0x2d),
            text: Rgb::new(0xff, 0xff, 0xff),
            button: Rgb::new(0x3c, 0x3c, 0x3c),
            highlight: Rgb::new(0x4c, 0xc2, 0xff),
            on_highlight: Rgb::new(0x00, 0x00, 0x00),
            link: Rgb::new(0x99, 0xeb, 0xff),
            faint: Rgb::new(0x9d, 0x9d, 0x9d),
        };
        let colors = Colors {
            base: Rgb::new(0x2d, 0x2d, 0x2d),
            surface: Rgb::new(0x1e, 0x1e, 0x1e),
            raised: Rgb::new(0x2c, 0x2c, 0x2c),
            btn: Rgb::new(0x3c, 0x3c, 0x3c),
            btn2: Rgb::new(0x5d, 0x5d, 0x5d),
            line: Rgb::new(0x39, 0x39, 0x39),
            line2: Rgb::new(0x54, 0x54, 0x54),
            track: Rgb::new(0x54, 0x54, 0x54),
            text: Rgb::new(0xff, 0xff, 0xff),
            text2: Rgb::new(0xd6, 0xd6, 0xd6),
            muted: Rgb::new(0xa5, 0xa5, 0xa5),
            faint: Rgb::new(0x9d, 0x9d, 0x9d),
            accent: Rgb::new(0x4c, 0xc2, 0xff),
            accent2: Rgb::new(0x70, 0xce, 0xff),
            on_accent: Rgb::new(0x00, 0x00, 0x00),
            on_strong: Rgb::new(0x00, 0x00, 0x00),
            sel: Rgb::new(0x36, 0x5a, 0x6c),
            on_sel: Rgb::new(0xff, 0xff, 0xff),
            ext: Rgb::new(0x99, 0xeb, 0xff),
            danger: Rgb::new(0xdb, 0x78, 0x7e),
            success: Rgb::new(0x50, 0xa4, 0x73),
            success2: Rgb::new(0x37, 0xa9, 0x66),
            warn: Rgb::new(0xbb, 0x8e, 0x38),
            on_danger: Rgb::new(0x00, 0x00, 0x00),
        };
        assert_eq!(derive(&system, false), colors);
    }

    #[test]
    fn high_contrast_aquatic() {
        let system = System {
            surface: Rgb::new(0x20, 0x20, 0x20),
            base: Rgb::new(0x20, 0x20, 0x20),
            text: Rgb::new(0xff, 0xff, 0xff),
            button: Rgb::new(0x20, 0x20, 0x20),
            highlight: Rgb::new(0x8e, 0xe3, 0xf0),
            on_highlight: Rgb::new(0x26, 0x3b, 0x50),
            link: Rgb::new(0x75, 0xe9, 0xfc),
            faint: Rgb::new(0xa6, 0xa6, 0xa6),
        };
        let colors = Colors {
            base: Rgb::new(0x20, 0x20, 0x20),
            surface: Rgb::new(0x20, 0x20, 0x20),
            raised: Rgb::new(0x20, 0x20, 0x20),
            btn: Rgb::new(0x20, 0x20, 0x20),
            btn2: Rgb::new(0xff, 0xff, 0xff),
            line: Rgb::new(0xff, 0xff, 0xff),
            line2: Rgb::new(0xff, 0xff, 0xff),
            track: Rgb::new(0xff, 0xff, 0xff),
            text: Rgb::new(0xff, 0xff, 0xff),
            text2: Rgb::new(0xff, 0xff, 0xff),
            muted: Rgb::new(0xff, 0xff, 0xff),
            faint: Rgb::new(0xa6, 0xa6, 0xa6),
            accent: Rgb::new(0x8e, 0xe3, 0xf0),
            accent2: Rgb::new(0x8e, 0xe3, 0xf0),
            on_accent: Rgb::new(0x26, 0x3b, 0x50),
            on_strong: Rgb::new(0x26, 0x3b, 0x50),
            sel: Rgb::new(0x8e, 0xe3, 0xf0),
            on_sel: Rgb::new(0x26, 0x3b, 0x50),
            ext: Rgb::new(0x75, 0xe9, 0xfc),
            danger: Rgb::new(0xff, 0xff, 0xff),
            on_danger: Rgb::new(0x20, 0x20, 0x20),
            success: Rgb::new(0xff, 0xff, 0xff),
            success2: Rgb::new(0xff, 0xff, 0xff),
            warn: Rgb::new(0xff, 0xff, 0xff),
        };
        assert_eq!(derive(&system, true), colors);
    }

    #[test]
    fn high_contrast_desert() {
        let system = System {
            surface: Rgb::new(0xff, 0xfa, 0xef),
            base: Rgb::new(0xff, 0xfa, 0xef),
            text: Rgb::new(0x3d, 0x3d, 0x3d),
            button: Rgb::new(0xff, 0xfa, 0xef),
            highlight: Rgb::new(0x90, 0x39, 0x09),
            on_highlight: Rgb::new(0xff, 0xf5, 0xe3),
            link: Rgb::new(0x1c, 0x5e, 0x75),
            faint: Rgb::new(0x6e, 0x6d, 0x6a),
        };
        let colors = Colors {
            base: Rgb::new(0xff, 0xfa, 0xef),
            surface: Rgb::new(0xff, 0xfa, 0xef),
            raised: Rgb::new(0xff, 0xfa, 0xef),
            btn: Rgb::new(0xff, 0xfa, 0xef),
            btn2: Rgb::new(0x3d, 0x3d, 0x3d),
            line: Rgb::new(0x3d, 0x3d, 0x3d),
            line2: Rgb::new(0x3d, 0x3d, 0x3d),
            track: Rgb::new(0x3d, 0x3d, 0x3d),
            text: Rgb::new(0x3d, 0x3d, 0x3d),
            text2: Rgb::new(0x3d, 0x3d, 0x3d),
            muted: Rgb::new(0x3d, 0x3d, 0x3d),
            faint: Rgb::new(0x6e, 0x6d, 0x6a),
            accent: Rgb::new(0x90, 0x39, 0x09),
            accent2: Rgb::new(0x90, 0x39, 0x09),
            on_accent: Rgb::new(0xff, 0xf5, 0xe3),
            on_strong: Rgb::new(0xff, 0xf5, 0xe3),
            sel: Rgb::new(0x90, 0x39, 0x09),
            on_sel: Rgb::new(0xff, 0xf5, 0xe3),
            ext: Rgb::new(0x1c, 0x5e, 0x75),
            danger: Rgb::new(0x3d, 0x3d, 0x3d),
            on_danger: Rgb::new(0xff, 0xfa, 0xef),
            success: Rgb::new(0x3d, 0x3d, 0x3d),
            success2: Rgb::new(0x3d, 0x3d, 0x3d),
            warn: Rgb::new(0x3d, 0x3d, 0x3d),
        };
        assert_eq!(derive(&system, true), colors);
    }
}
