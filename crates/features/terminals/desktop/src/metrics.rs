//! The terminal's font and the size of its cells.

use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{font, px, App, Font, FontFeatures, Pixels, SharedString, Window};

/// The line height, as a share of the font's ascent and descent.
const LINE_HEIGHT: f32 = 1.2;

/// The theme's mono family, with ligatures off (`calt` 0 and `liga` 0): a ligature takes one
/// slot where the grid gives two.
pub fn terminal_font(family: SharedString) -> Font {
    let mut font = font(family);
    font.features = FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 0)]));
    font
}

/// A cell's size, and the size the font is drawn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub width: Pixels,
    pub height: Pixels,
    pub font_size: Pixels,
}

impl CellMetrics {
    /// The cell's size in whole pixels, for a program that asks for it.
    pub fn whole_pixels(self) -> (u16, u16) {
        let whole = |value: Pixels| {
            let value = f32::from(value).round().clamp(0.0, f32::from(u16::MAX));
            // Clamped to u16's range just above.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let whole = value as u16;
            whole
        };
        (whole(self.width), whole(self.height))
    }
}

/// The cells of the theme's mono font at its size: an `M`'s advance wide, and the ascent and
/// descent times 1.2 high, rounded up to a whole pixel.
pub fn cell_metrics(window: &mut Window, cx: &App) -> CellMetrics {
    let theme = cx.theme();
    let font_size = theme.mono_font_size;
    let font = terminal_font(theme.mono_font_family.clone());
    let text = window.text_system();
    let id = text.resolve_font(&font);
    let width = text
        .advance(id, font_size, 'M')
        .map_or(font_size * 0.6, |size| size.width);
    let height = (text.ascent(id, font_size) + text.descent(id, font_size).abs()) * LINE_HEIGHT;
    CellMetrics {
        width,
        height: px(f32::from(height).ceil()),
        font_size,
    }
}

#[cfg(test)]
mod tests {
    use super::terminal_font;

    #[test]
    fn the_terminal_font_has_no_ligatures() {
        let font = terminal_font("Mono".into());
        let features = &font.features.0;
        assert!(features.contains(&("calt".to_owned(), 0)));
        assert!(features.contains(&("liga".to_owned(), 0)));
    }
}
