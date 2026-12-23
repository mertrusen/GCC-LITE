//! Colours.

pub struct Palette {
    pub dark: bool,
    /// Behind the page
    pub bg: u32,
    /// Sidebar and title bar
    pub side: u32,
    pub card: u32,
    /// Background of controls on a card
    pub raised: u32,
    pub hover: u32,
    pub border: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,
    /// Text and lines in the accent colour
    pub accent: u32,
    /// The main button and the text on it
    pub fill: u32,
    pub on_fill: u32,
    /// Background of what is selected
    pub soft: u32,
    pub blue: u32,
    pub good: u32,
    pub warn: u32,
    pub bad: u32,
    /// Background of a warning
    pub warn_soft: u32,
}

pub static DARK: Palette = Palette {
    dark: true,
    bg: 0x0F_1318,
    side: 0x0A_0D11,
    card: 0x17_1C23,
    raised: 0x20_2730,
    hover: 0x2A_333E,
    border: 0x26_2E38,
    text: 0xE9_EEF3,
    dim: 0x9D_AAB7,
    faint: 0x64_7280,
    accent: 0x3C_DCC6,
    fill: 0x2D_D4BF,
    on_fill: 0x05_1F1C,
    soft: 0x15_322F,
    blue: 0x5B_9BFF,
    good: 0x5F_D08A,
    warn: 0xF5_B94A,
    bad: 0xFF_6B63,
    warn_soft: 0x2B_2416,
};

pub static LIGHT: Palette = Palette {
    dark: false,
    bg: 0xF3_F5F8,
    side: 0xE8_ECF1,
    card: 0xFF_FFFF,
    raised: 0xEF_F2F6,
    hover: 0xE2_E7ED,
    border: 0xD9_DFE6,
    text: 0x16_1E27,
    dim: 0x4F_5C69,
    faint: 0x7C_8996,
    accent: 0x09_736A,
    fill: 0x09_736A,
    on_fill: 0xFF_FFFF,
    soft: 0xDA_F1EE,
    blue: 0x1F_66D6,
    good: 0x1B_6E36,
    warn: 0x9A_6200,
    bad: 0xC4_3228,
    warn_soft: 0xFD_F3DD,
};

impl Palette {
    /// A colour for a temperature.
    pub fn heat(&self, t: i16) -> u32 {
        match t {
            ..70 => self.accent,
            70..85 => self.warn,
            _ => self.bad,
        }
    }
}

/// How well two colours can be told apart, as the WCAG defines it.
#[cfg(test)]
pub fn contrast(a: u32, b: u32) -> f32 {
    let luminance = |c: u32| {
        let f = |v: u32| {
            let v = (v & 255) as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c >> 16) + 0.7152 * f(c >> 8) + 0.0722 * f(c)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_in_both_themes() {
        for p in [&DARK, &LIGHT] {
            for bg in [p.bg, p.side, p.card, p.raised, p.hover, p.soft] {
                assert!(contrast(p.text, bg) >= 7.0, "{:06X} {bg:06X}", p.text);
                assert!(contrast(p.dim, bg) >= 4.5, "{:06X} {bg:06X} {}", p.dim, contrast(p.dim, bg));
            }
            for (fg, bg) in [
                (p.accent, p.card),
                (p.accent, p.soft),
                (p.blue, p.card),
                (p.good, p.card),
                (p.good, p.raised),
                (p.warn, p.raised),
                (p.accent, p.raised),
                (p.warn, p.card),
                (p.warn, p.warn_soft),
                (p.bad, p.card),
                (p.on_fill, p.fill),
            ] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:06X} {bg:06X} {}", contrast(fg, bg));
            }
            assert!(contrast(p.faint, p.card) >= 3.0);
        }
    }
}
