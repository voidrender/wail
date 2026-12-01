//! Shared helpers for unit tests.

use crate::{Palette, Rgb};

/// A palette where `colors[i]` is `(i*16, 0, 255 - i*16)`, the background is
/// `colors[0]`, and the foreground and cursor are `colors[7]`.
pub(crate) fn fixed() -> Palette {
    let colors = std::array::from_fn(|i| Rgb {
        r: (i * 16) as u8,
        g: 0,
        b: (255 - i * 16) as u8,
    });
    Palette {
        colors,
        background: colors[0],
        foreground: colors[7],
        cursor: colors[7],
    }
}
