mod contrast;
mod select;

use crate::cluster::{Cluster, histogram, kmeans};
use crate::{Image, Lab, Lch, Rgb};

// Tuning constants. The spec allows tuning these as long as the contrast
// minimums never drop below the table values.

/// Number of k-means clusters: enough to find six distinct accents plus a
/// background in a busy wallpaper.
pub(crate) const K: usize = 16;
/// Smallest population share for a background candidate, so a speck of
/// black doesn't become the background of a bright image.
pub(crate) const BG_MIN_SHARE: f32 = 0.05;
/// Dark-mode background lightness ceiling, low enough for text contrast.
pub(crate) const BG_MAX_L_DARK: f32 = 0.20;
/// Light-mode background lightness floor, high enough for text contrast.
pub(crate) const BG_MIN_L_LIGHT: f32 = 0.95;
/// Background chroma ceiling, so it keeps a tint without being colorful.
pub(crate) const BG_MAX_C: f32 = 0.04;
/// Minimum OKLab distance between picked accents, measured after contrast
/// fitting, so two slots don't spend themselves on near-identical colors.
pub(crate) const ACCENT_MIN_DIST: f32 = 0.08;
/// Mean chroma below which an image is monochrome and keeps gray accents
/// instead of inventing colors.
pub(crate) const MONO_CHROMA: f32 = 0.03;
/// Lightness step between gray accents of a monochrome image, so the six
/// grays stay distinguishable.
pub(crate) const MONO_L_STEP: f32 = 0.06;
/// Lightness nudge that keeps rounded grays [`MONO_L_STEP`] apart, finer
/// than one 8-bit gray step.
pub(crate) const MONO_NUDGE_L: f32 = 0.001;
/// How far 8-bit rounding may pull two grays under [`MONO_L_STEP`] apart.
/// About a quarter of one gray level, the tolerance ruling R15a allows.
pub(crate) const MONO_ROUNDING: f32 = 0.001;
/// Chroma of `--ansi` accents for a monochrome image: enough to read as the
/// ANSI color, muted enough to suit a gray wallpaper.
pub(crate) const ANSI_MONO_C: f32 = 0.06;
/// Furthest an `--ansi` accent may sit from its anchor hue, so "red" still
/// reads as red.
pub(crate) const ANSI_MAX_DRIFT: f32 = 45.0;
/// `--ansi` rotation target, 10° inside [`ANSI_MAX_DRIFT`] to absorb 8-bit
/// rounding of low-chroma hues.
pub(crate) const ANSI_ROTATE_TO: f32 = ANSI_MAX_DRIFT - 10.0;
/// Skips the `--ansi` hue check below this chroma, where hue is rounding noise.
pub(crate) const ANSI_MIN_C: f32 = 0.02;
/// Chroma ceiling of the foreground tint, so text reads as near-white (or
/// near-black) rather than colored.
pub(crate) const FG_MAX_C: f32 = 0.02;

/// Starting foreground lightness in dark mode: near-white without glare.
pub(crate) const FG_L_DARK: f32 = 0.93;
/// Starting foreground lightness in light mode: near-black without full black.
pub(crate) const FG_L_LIGHT: f32 = 0.20;
/// How much further from the background `color15` starts than `color7`, so
/// the brightest text slot is visibly brighter.
pub(crate) const C15_L_STEP: f32 = 0.04;
/// Lightness offset of a bright accent over its pair, so the pair is
/// visibly brighter.
pub(crate) const BRIGHT_L_STEP: f32 = 0.08;
/// Darkest a light-mode bright accent may be, so it stays visibly apart
/// from black. Ruling R15a lowered it from 0.25, and R15b to 0.14, so six
/// monochrome 8-bit grays fit at the spec's 0.06 spacing on the darkest
/// light background allowed.
pub(crate) const BRIGHT_MIN_L_LIGHT: f32 = 0.14;
/// Lightest a dark-mode bright accent may be, so it stays visibly apart
/// from white. Ruling R15a raised it from 0.96 for the same reason.
pub(crate) const BRIGHT_MAX_L_DARK: f32 = 0.99;
/// Darkest a light-mode accent may be, so its bright pair still fits above
/// [`BRIGHT_MIN_L_LIGHT`].
pub(crate) const ACCENT_MIN_L_LIGHT: f32 = BRIGHT_MIN_L_LIGHT + BRIGHT_L_STEP;
/// Lightest a dark-mode accent may be, so its bright pair still fits below
/// [`BRIGHT_MAX_L_DARK`].
pub(crate) const ACCENT_MAX_L_DARK: f32 = BRIGHT_MAX_L_DARK - BRIGHT_L_STEP;
/// Chroma scale of a bright accent, so it reads as more vivid, not only
/// lighter.
pub(crate) const BRIGHT_C_SCALE: f32 = 1.1;
/// OKLab distance that separation keeps between final accents when it can,
/// so slots stay visibly different after contrast fitting.
pub(crate) const ACCENT_SEPARATION: f32 = 0.05;
/// Minimum OKLab distance between final accents, the fallback when
/// [`ACCENT_SEPARATION`] can't be reached, since contrast fitting can pull
/// two accents onto the same color.
pub(crate) const ACCENT_MIN_FINAL_DIST: f32 = 0.02;

/// Binary search steps, enough to resolve lightness well below one 8-bit step.
pub(crate) const SEARCH_STEPS: usize = 24;
/// Small lightness step for fixes the binary search can't express, such as
/// headroom and bright-pair ordering.
pub(crate) const NUDGE_L: f32 = 0.01;
/// Largest hue shift used to separate two accents. Half the 10° fidelity
/// bound, leaving room for 8-bit rounding.
pub(crate) const SEPARATE_MAX_HUE_SHIFT: f32 = 5.0;
/// Hue step of the separation search, fine enough to find a gap.
pub(crate) const SEPARATE_HUE_STEP: f32 = 2.5;
/// Lightness steps (of [`NUDGE_L`]) tried each way when separating accents,
/// enough to cross the accent contrast window.
pub(crate) const SEPARATE_MAX_L_STEPS: i32 = 30;
/// Share of chroma a separated accent must keep, so a lightness move that
/// leaves the gamut doesn't wash it out.
pub(crate) const SEPARATE_MIN_CHROMA_KEEP: f32 = 0.9;

/// Share of a source cluster's chroma an accent keeps in dark mode, the
/// spec's fidelity bound (ruling R14).
pub(crate) const FIDELITY_MIN_C_DARK: f32 = 0.7;
/// Share kept in light mode, lower because light saturated hues must darken
/// to reach the accent contrast on a near-white background (ruling R14).
pub(crate) const FIDELITY_MIN_C_LIGHT: f32 = 0.5;

/// WCAG minimum for `color1`-`color6`: the AA level for normal text.
pub(crate) const ACCENT_CONTRAST: f32 = 4.5;
/// Minimum for `color9`-`color14`, above the accents so bright reads as
/// brighter.
pub(crate) const BRIGHT_CONTRAST: f32 = 6.0;
/// Minimum for `color7`, foreground and cursor, which carry most text.
pub(crate) const TEXT_CONTRAST: f32 = 10.0;
/// Floor for `color8`, so comments stay legible.
pub(crate) const DIM_CONTRAST_MIN: f32 = 3.0;
/// Ceiling for `color8`, so comments stay visibly dimmer than accents.
pub(crate) const DIM_CONTRAST_MAX: f32 = 4.5;

/// ANSI anchor hues for `color1` through `color6` (red, green, yellow, blue,
/// magenta, cyan), so `--ansi` slots match what terminal programs expect.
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
        let picked = select::pick_accents(&clusters, bg_idx, bg, mode);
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
