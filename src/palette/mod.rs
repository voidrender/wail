mod contrast;
mod select;

use crate::cluster::{Cluster, histogram, kmeans};
use crate::{Image, Lab, Lch, Rgb};

/// Number of k-means clusters.
pub(crate) const K: usize = 16;
/// Smallest population share a cluster needs to become the background.
pub(crate) const BG_MIN_SHARE: f32 = 0.05;
/// Dark-mode background lightness ceiling.
pub(crate) const BG_MAX_L_DARK: f32 = 0.20;
/// Light-mode background lightness floor.
pub(crate) const BG_MIN_L_LIGHT: f32 = 0.95;
/// Background chroma ceiling, so it keeps a tint without being colorful.
pub(crate) const BG_MAX_C: f32 = 0.04;
/// Minimum OKLab distance between two accents picked from clusters.
pub(crate) const ACCENT_MIN_DIST: f32 = 0.08;
/// Population-weighted mean chroma below which an image is monochrome.
pub(crate) const MONO_CHROMA: f32 = 0.03;
/// Lightness step between gray accents of a monochrome image.
pub(crate) const MONO_L_STEP: f32 = 0.06;
/// Chroma of the generated `--ansi` accents of a monochrome image.
pub(crate) const ANSI_MONO_C: f32 = 0.06;
/// Furthest an `--ansi` accent may sit from its anchor hue, in degrees.
pub(crate) const ANSI_MAX_DRIFT: f32 = 45.0;
/// Chroma ceiling of the foreground tint.
pub(crate) const FG_MAX_C: f32 = 0.02;

/// Starting foreground lightness in dark and light mode.
pub(crate) const FG_L_DARK: f32 = 0.93;
pub(crate) const FG_L_LIGHT: f32 = 0.20;
/// How much further from the background `color15` starts than `color7`.
pub(crate) const C15_L_STEP: f32 = 0.04;
/// Lightness offset and chroma scale of a bright accent over its pair.
pub(crate) const BRIGHT_L_STEP: f32 = 0.08;
pub(crate) const BRIGHT_C_SCALE: f32 = 1.1;
/// Minimum OKLab distance between final accents, since fitting can merge them.
pub(crate) const ACCENT_MIN_FINAL_DIST: f32 = 0.02;

/// Largest hue shift used to separate two accents. Half the 10° fidelity
/// bound, leaving room for 8-bit rounding.
pub(crate) const SEPARATE_MAX_HUE_SHIFT: f32 = 5.0;
/// Hue step of the separation search, fine enough to find a gap.
pub(crate) const SEPARATE_HUE_STEP: f32 = 2.5;
/// Lightness steps (of `NUDGE_L`) tried each way when separating accents,
/// enough to cross the accent contrast window.
pub(crate) const SEPARATE_MAX_L_STEPS: i32 = 30;
/// Share of chroma a separated accent must keep, so a lightness move that
/// leaves the gamut doesn't wash it out.
pub(crate) const SEPARATE_MIN_CHROMA_KEEP: f32 = 0.9;

/// Contrast minimums against the background.
pub(crate) const ACCENT_CONTRAST: f32 = 4.5;
pub(crate) const BRIGHT_CONTRAST: f32 = 6.0;
pub(crate) const TEXT_CONTRAST: f32 = 10.0;
pub(crate) const DIM_CONTRAST_MIN: f32 = 3.0;
pub(crate) const DIM_CONTRAST_MAX: f32 = 4.5;

/// ANSI anchor hues for `color1` through `color6`: red, green, yellow, blue,
/// magenta, cyan.
pub(crate) const ANSI_ANCHORS: [f32; 6] = [29.0, 142.0, 110.0, 264.0, 328.0, 195.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SlotOrder {
    #[default]
    Wallpaper,
    Ansi,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub mode: Mode,
    pub order: SlotOrder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub colors: [Rgb; 16],
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
}

/// Builds a 16-color palette from an image. Every foreground slot meets its
/// contrast minimum against the background.
pub fn generate(image: &Image, options: &Options) -> Palette {
    generate_debug(image, options).0
}

/// Like [`generate`], and also returns the source cluster of each accent in
/// slot order (`None` for generated accents). Used by the fidelity tests.
#[doc(hidden)]
pub fn generate_debug(image: &Image, options: &Options) -> (Palette, [Option<Lch>; 6]) {
    let mut clusters = kmeans(&histogram(image), K);
    if clusters.is_empty() {
        clusters.push(Cluster {
            centroid: Lab {
                l: 0.0,
                a: 0.0,
                b: 0.0,
            },
            share: 1.0,
        });
    }
    let mode = options.mode;
    let bg_idx = select::background_index(&clusters, mode);
    let bg = select::background(clusters[bg_idx].centroid, mode);

    let (accents, tint) = if select::is_monochrome(&clusters) {
        let tint = select::mono_tint(&clusters);
        (select::mono_accents(tint, bg, options), tint)
    } else {
        let picked = select::pick_accents(&clusters, bg_idx);
        let tint = picked[0].lch;
        let ordered = match options.order {
            SlotOrder::Wallpaper => picked,
            SlotOrder::Ansi => select::ansi_order(picked),
        };
        (ordered, tint)
    };

    let colors = contrast::fill(bg, &accents, tint, options);
    let palette = Palette {
        colors,
        background: bg,
        foreground: colors[7],
        cursor: colors[7],
    };
    (palette, accents.map(|a| a.source))
}
