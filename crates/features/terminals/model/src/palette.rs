//! The terminal's colours. The theme has no ANSI palette, so two fixed sets of 16 are kept here,
//! one for light themes and one for dark ones; the theme gives the other four.

use crate::frame::Rgb;

/// The 16 colours on a dark background: black, red, green, yellow, blue, magenta, cyan, white,
/// then their bright twins.
const DARK: [Rgb; 16] = [
    Rgb(0x1d, 0x1f, 0x21),
    Rgb(0xcc, 0x66, 0x66),
    Rgb(0xb5, 0xbd, 0x68),
    Rgb(0xf0, 0xc6, 0x74),
    Rgb(0x81, 0xa2, 0xbe),
    Rgb(0xb2, 0x94, 0xbb),
    Rgb(0x8a, 0xbe, 0xb7),
    Rgb(0xc5, 0xc8, 0xc6),
    Rgb(0x66, 0x66, 0x66),
    Rgb(0xd5, 0x4e, 0x53),
    Rgb(0xb9, 0xca, 0x4a),
    Rgb(0xe7, 0xc5, 0x47),
    Rgb(0x7a, 0xa6, 0xda),
    Rgb(0xc3, 0x97, 0xd8),
    Rgb(0x70, 0xc0, 0xb1),
    Rgb(0xea, 0xea, 0xea),
];

/// The 16 colours on a light background, dark enough to read on it.
const LIGHT: [Rgb; 16] = [
    Rgb(0x00, 0x00, 0x00),
    Rgb(0xc8, 0x28, 0x29),
    Rgb(0x3e, 0x7e, 0x1c),
    Rgb(0x9a, 0x6a, 0x00),
    Rgb(0x2a, 0x5d, 0xb0),
    Rgb(0x8e, 0x3f, 0x9e),
    Rgb(0x1f, 0x7f, 0x86),
    Rgb(0xa0, 0xa0, 0xa0),
    Rgb(0x5c, 0x5c, 0x5c),
    Rgb(0xe0, 0x3e, 0x3e),
    Rgb(0x4f, 0x9a, 0x26),
    Rgb(0xb5, 0x83, 0x00),
    Rgb(0x3b, 0x75, 0xd4),
    Rgb(0xa8, 0x52, 0xb8),
    Rgb(0x2a, 0x9a, 0xa2),
    Rgb(0x6e, 0x6e, 0x6e),
];

/// The levels of each channel in the 6x6x6 colour cube (indexes 16 to 231).
const CUBE_LEVELS: [u8; 6] = [0, 0x5f, 0x87, 0xaf, 0xd7, 0xff];

/// The colours a terminal draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The default foreground: the theme's text.
    pub foreground: Rgb,
    /// The default background: the theme's surface.
    pub background: Rgb,
    /// The cursor.
    pub cursor: Rgb,
    /// A selection and a search match.
    pub selection: Rgb,
    /// The 16 ANSI colours.
    pub ansi: [Rgb; 16],
}

impl Palette {
    /// The fixed 16 colours for a light or a dark theme, with the theme's own four.
    #[must_use]
    pub fn for_theme(
        dark: bool,
        foreground: Rgb,
        background: Rgb,
        cursor: Rgb,
        selection: Rgb,
    ) -> Self {
        Self {
            foreground,
            background,
            cursor,
            selection,
            ansi: if dark { DARK } else { LIGHT },
        }
    }

    /// Index 0-15 from `ansi`, 16-231 the 6x6x6 cube, 232-255 the grey ramp.
    #[must_use]
    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi[usize::from(index)],
            16..=231 => {
                let cube = index - 16;
                Rgb(
                    CUBE_LEVELS[usize::from(cube / 36)],
                    CUBE_LEVELS[usize::from(cube / 6 % 6)],
                    CUBE_LEVELS[usize::from(cube % 6)],
                )
            }
            _ => {
                let grey = 8 + (index - 232) * 10;
                Rgb(grey, grey, grey)
            }
        }
    }
}
