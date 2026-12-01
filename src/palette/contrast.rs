//! Contrast fitting and slot filling. Every ratio is measured on the final,
//! gamut-mapped 8-bit color, since that is what users see.

use super::select::{Accent, rotate_toward};
use super::{
    ACCENT_CONTRAST, ACCENT_MAX_L_DARK, ACCENT_MIN_FINAL_DIST, ACCENT_MIN_L_LIGHT,
    ACCENT_SEPARATION, ANSI_ANCHORS, ANSI_MAX_DRIFT, ANSI_MIN_C, BRIGHT_C_SCALE, BRIGHT_CONTRAST,
    BRIGHT_L_STEP, BRIGHT_MAX_L_DARK, BRIGHT_MIN_L_LIGHT, C15_L_STEP, DIM_CONTRAST_MAX,
    DIM_CONTRAST_MIN, FG_L_DARK, FG_L_LIGHT, FG_MAX_C, FIDELITY_MIN_C_DARK, FIDELITY_MIN_C_LIGHT,
    Mode, NUDGE_L, Options, SEARCH_STEPS, SEPARATE_HUE_STEP, SEPARATE_MAX_HUE_SHIFT,
    SEPARATE_MAX_L_STEPS, SEPARATE_MIN_CHROMA_KEEP, SlotOrder, TEXT_CONTRAST,
};
use crate::{Lab, Lch, Rgb, contrast, hue_diff};

/// Sign of a lightness step away from the background: up in dark mode, down
/// in light mode.
pub(super) fn away(mode: Mode) -> f32 {
    match mode {
        Mode::Dark => 1.0,
        Mode::Light => -1.0,
    }
}

/// Moves `c.l` away from the background (up in dark mode, down in light
/// mode) by binary search until the contrast reaches `min`. A color above
/// `max` moves toward the background instead. A color already in range is
/// returned unchanged. A moved color comes back gamut-mapped.
pub(crate) fn fit_contrast(c: Lch, bg: Rgb, min: f32, max: f32, mode: Mode) -> Lch {
    let ratio = |l: f32| contrast(Lch { l, ..c }.to_rgb(), bg);
    let r = ratio(c.l);
    if r >= min && r <= max {
        return c;
    }
    let bg_l = bg.to_lab().l;
    let (mut fail, mut pass) = if r < min {
        let extreme = match mode {
            Mode::Dark => 1.0,
            Mode::Light => 0.0,
        };
        if ratio(extreme) < min {
            debug_assert!(false, "contrast {min} unreachable from {c:?}");
            return Lch { l: extreme, ..c }.gamut_map();
        }
        let start = match mode {
            Mode::Dark => c.l.max(bg_l),
            Mode::Light => c.l.min(bg_l),
        };
        (start, extreme)
    } else {
        if ratio(bg_l) > max {
            debug_assert!(false, "contrast {max} unreachable from {c:?}");
            return Lch { l: bg_l, ..c }.gamut_map();
        }
        (c.l, bg_l)
    };
    // `pass` always satisfies the side being fixed, so the result is verified.
    let raising = r < min;
    let ok = |l: f32| {
        if raising {
            ratio(l) >= min
        } else {
            ratio(l) <= max
        }
    };
    for _ in 0..SEARCH_STEPS {
        let mid = 0.5 * (fail + pass);
        if ok(mid) {
            pass = mid;
        } else {
            fail = mid;
        }
    }
    // A window narrower than one 8-bit step could overshoot the other bound.
    debug_assert!(
        (min..=max).contains(&ratio(pass)),
        "contrast {} outside [{min}, {max}] for {c:?}",
        ratio(pass)
    );
    Lch { l: pass, ..c }.gamut_map()
}

/// Fits an accent to the accent contrast. In `--ansi` order it also keeps
/// the final hue within [`ANSI_MAX_DRIFT`] of `anchor`.
fn fit_accent(mut lch: Lch, bg: Rgb, mode: Mode, anchor: Option<f32>) -> Lch {
    let mut fitted = fit_contrast(lch, bg, ACCENT_CONTRAST, f32::INFINITY, mode);
    if let Some(anchor) = anchor {
        for _ in 0..36 {
            let got = fitted.to_rgb().to_lab().to_lch();
            if got.c < ANSI_MIN_C || hue_diff(got.h, anchor) <= ANSI_MAX_DRIFT {
                break;
            }
            let d = hue_diff(lch.h, anchor);
            lch.h = rotate_toward(lch.h, anchor, (d - 5.0).max(0.0));
            fitted = fit_contrast(lch, bg, ACCENT_CONTRAST, f32::INFINITY, mode);
        }
    }
    keep_headroom(fitted, bg, mode)
}

/// The final color an accent becomes once fitted against `bg`, ignoring
/// `--ansi` anchors and separation. Accent selection compares these.
pub(super) fn project_accent(lch: Lch, bg: Rgb, mode: Mode) -> Lab {
    fit_accent(lch, bg, mode, None).to_rgb().to_lab()
}

/// Is the rounded color inside the accent lightness limits, leaving room
/// for a visibly different bright pair?
fn has_headroom(rgb: Rgb, mode: Mode) -> bool {
    let l = rgb.to_lab().l;
    match mode {
        Mode::Dark => l <= ACCENT_MAX_L_DARK,
        Mode::Light => l >= ACCENT_MIN_L_LIGHT,
    }
}

/// Moves an accent toward the background, by binary search, just far enough
/// that its rounded color has headroom for its bright pair. The limits sit
/// far past the accent minimum on any allowed background, so contrast holds.
fn keep_headroom(c: Lch, bg: Rgb, mode: Mode) -> Lch {
    let ok = |l: f32| has_headroom(Lch { l, ..c }.to_rgb(), mode);
    if ok(c.l) {
        return c;
    }
    // The background itself is always inside the limits.
    let (mut fail, mut pass) = (c.l, bg.to_lab().l);
    for _ in 0..SEARCH_STEPS {
        let mid = 0.5 * (fail + pass);
        if ok(mid) {
            pass = mid;
        } else {
            fail = mid;
        }
    }
    let out = Lch { l: pass, ..c };
    debug_assert!(
        contrast(out.to_rgb(), bg) >= ACCENT_CONTRAST,
        "headroom broke contrast for {c:?}"
    );
    out
}

/// Moves accents that land within [`ACCENT_SEPARATION`] of an earlier one,
/// or within [`ACCENT_MIN_FINAL_DIST`] when no candidate reaches that. It
/// tries lightness offsets inside the contrast window first, then small hue
/// shifts. A candidate must keep the accent contrast, headroom for
/// its bright pair, most of its chroma (and the fidelity share of its source
/// cluster's), and (in `--ansi` order) its anchor.
/// Hue never moves more than [`SEPARATE_MAX_HUE_SHIFT`], well inside the
/// fidelity bound.
fn separate(
    accents: &mut [Lch; 6],
    sources: &[Option<Lch>; 6],
    anchors: &[Option<f32>; 6],
    bg: Rgb,
    mode: Mode,
) {
    for i in 1..6 {
        for min_dist in [ACCENT_SEPARATION, ACCENT_MIN_FINAL_DIST] {
            if separate_one(i, min_dist, accents, sources, anchors, bg, mode) {
                break;
            }
            debug_assert!(
                min_dist > ACCENT_MIN_FINAL_DIST,
                "accent {i} could not be separated from {:?}",
                accents[i]
            );
        }
    }
}

/// Moves accent `i` at least `min_dist` from every earlier accent, if it is
/// closer. Returns false when no valid candidate is far enough.
fn separate_one(
    i: usize,
    min_dist: f32,
    accents: &mut [Lch; 6],
    sources: &[Option<Lch>; 6],
    anchors: &[Option<f32>; 6],
    bg: Rgb,
    mode: Mode,
) -> bool {
    let clashes = |c: Rgb, accents: &[Lch; 6]| {
        let lab = c.to_lab();
        accents[..i]
            .iter()
            .any(|o| o.to_rgb().to_lab().distance(lab) < min_dist)
    };
    if !clashes(accents[i].to_rgb(), accents) {
        return true;
    }
    let a = accents[i].gamut_map();
    // Chroma must stay near the fitted accent's and, for a cluster
    // accent, above the fidelity share of its source (ruling R14).
    let fidelity = match mode {
        Mode::Dark => FIDELITY_MIN_C_DARK,
        Mode::Light => FIDELITY_MIN_C_LIGHT,
    };
    let min_c = sources[i]
        .map_or(0.0, |src| fidelity * src.c)
        .max(SEPARATE_MIN_CHROMA_KEEP * a.c);
    let valid = |cand: Lch| {
        let rgb = cand.to_rgb();
        let got = rgb.to_lab().to_lch();
        let anchored = match anchors[i] {
            Some(h) => got.c < ANSI_MIN_C || hue_diff(got.h, h) <= ANSI_MAX_DRIFT,
            None => true,
        };
        contrast(rgb, bg) >= ACCENT_CONTRAST
            && has_headroom(rgb, mode)
            && cand.gamut_map().c >= min_c
            && anchored
            && !clashes(rgb, accents)
    };
    let hue_steps = (SEPARATE_MAX_HUE_SHIFT / SEPARATE_HUE_STEP) as i32;
    let found = (0..=2 * hue_steps)
        .map(|k| signed_step(k) as f32 * SEPARATE_HUE_STEP)
        .flat_map(|dh| {
            (0..=2 * SEPARATE_MAX_L_STEPS).map(move |k| (dh, signed_step(k) as f32 * NUDGE_L))
        })
        .map(|(dh, dl)| Lch {
            l: a.l + dl,
            c: a.c,
            h: (a.h + dh).rem_euclid(360.0),
        })
        .filter(|c| (0.0..=1.0).contains(&c.l))
        .find(|&c| valid(c));
    match found {
        Some(c) => {
            accents[i] = c;
            true
        }
        None => false,
    }
}

/// Maps 0, 1, 2, 3, 4, ... to 0, 1, -1, 2, -2, ... so searches try the
/// smallest change first.
fn signed_step(k: i32) -> i32 {
    if k % 2 == 1 { k / 2 + 1 } else { -(k / 2) }
}

/// Is `a` further from the background than `b` (lighter in dark mode,
/// darker in light mode)?
fn beyond(a: Rgb, b: Rgb, mode: Mode) -> bool {
    match mode {
        Mode::Dark => a.luminance() > b.luminance(),
        Mode::Light => a.luminance() < b.luminance(),
    }
}

/// The bright pair of a fitted accent: further from the background, a bit
/// more chroma, and at least [`BRIGHT_CONTRAST`].
fn bright(n: Lch, bg: Rgb, mode: Mode) -> Rgb {
    let n = n.gamut_map();
    let normal = n.to_rgb();
    let mut b = Lch {
        l: match mode {
            Mode::Dark => (n.l + BRIGHT_L_STEP).min(BRIGHT_MAX_L_DARK),
            Mode::Light => (n.l - BRIGHT_L_STEP).max(BRIGHT_MIN_L_LIGHT),
        },
        c: n.c * BRIGHT_C_SCALE,
        h: n.h,
    };
    b = fit_contrast(b, bg, BRIGHT_CONTRAST, f32::INFINITY, mode);
    for _ in 0..100 {
        if beyond(b.to_rgb(), normal, mode) {
            break;
        }
        b.l = (b.l + away(mode) * NUDGE_L).clamp(0.0, 1.0);
    }
    debug_assert!(
        beyond(b.to_rgb(), normal, mode),
        "bright pair of {} is not beyond it",
        normal.hex()
    );
    b.to_rgb()
}

/// Fills all 16 slots from the background and six accents in slot order.
/// `tint` is the strongest accent, whose hue tints the text colors.
pub(super) fn fill(bg: Rgb, accents: &[Accent; 6], tint: Lch, options: &Options) -> [Rgb; 16] {
    let mode = options.mode;
    let mut normals = [Lch {
        l: 0.0,
        c: 0.0,
        h: 0.0,
    }; 6];
    let anchors = match options.order {
        SlotOrder::Ansi => ANSI_ANCHORS.map(Some),
        SlotOrder::Wallpaper => [None; 6],
    };
    for (i, n) in normals.iter_mut().enumerate() {
        *n = fit_accent(accents[i].lch, bg, mode, anchors[i]);
    }
    separate(&mut normals, &accents.map(|a| a.source), &anchors, bg, mode);

    let mut colors = [bg; 16];
    for (i, n) in normals.iter().enumerate() {
        colors[i + 1] = n.to_rgb();
        colors[i + 9] = bright(*n, bg, mode);
    }
    debug_assert!(
        (1..7).all(|i| (i + 1..7).all(|j| colors[i] != colors[j])),
        "duplicate accents survived separation: {colors:?}"
    );

    let fg_l = match mode {
        Mode::Dark => FG_L_DARK,
        Mode::Light => FG_L_LIGHT,
    };
    let fg = fit_contrast(
        Lch {
            l: fg_l,
            c: tint.c.min(FG_MAX_C),
            h: tint.h,
        },
        bg,
        TEXT_CONTRAST,
        f32::INFINITY,
        mode,
    );
    colors[7] = fg.to_rgb();
    let c15 = Lch {
        l: (fg.l + away(mode) * C15_L_STEP).clamp(0.0, 1.0),
        ..fg
    };
    colors[15] = fit_contrast(c15, bg, contrast(colors[7], bg), f32::INFINITY, mode).to_rgb();

    let dim = fit_contrast(
        bg.to_lab().to_lch(),
        bg,
        DIM_CONTRAST_MIN,
        DIM_CONTRAST_MAX,
        mode,
    );
    colors[8] = dim.to_rgb();
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same_six() -> [Lch; 6] {
        [Lch {
            l: 0.7,
            c: 0.1,
            h: 30.0,
        }; 6]
    }

    fn check_separated(accents: &[Lch; 6], bg: Rgb, mode: Mode) {
        for (i, a) in accents.iter().enumerate() {
            let rgb = a.to_rgb();
            let got = rgb.to_lab().to_lch();
            assert!(contrast(rgb, bg) >= ACCENT_CONTRAST, "accent {i} contrast");
            assert!(
                hue_diff(got.h, 30.0) <= SEPARATE_MAX_HUE_SHIFT + 1.0,
                "accent {i} hue {}",
                got.h
            );
            assert!(has_headroom(rgb, mode), "accent {i} headroom");
            for o in &accents[..i] {
                let d = o.to_rgb().to_lab().distance(rgb.to_lab());
                assert!(d >= ACCENT_MIN_FINAL_DIST, "accent {i} too close ({d})");
            }
        }
    }

    #[test]
    fn separate_spreads_identical_accents_within_bounds() {
        let bg = Rgb { r: 0, g: 0, b: 0 };
        let mut accents = same_six();
        separate(&mut accents, &[None; 6], &[None; 6], bg, Mode::Dark);
        check_separated(&accents, bg, Mode::Dark);
    }

    #[test]
    fn separate_keeps_ansi_anchor() {
        let bg = Rgb {
            r: 255,
            g: 255,
            b: 255,
        };
        let mut accents = same_six().map(|a| Lch { l: 0.45, ..a });
        separate(&mut accents, &[None; 6], &[Some(29.0); 6], bg, Mode::Light);
        check_separated(&accents, bg, Mode::Light);
    }

    #[test]
    fn separate_keeps_source_chroma() {
        // Blue near its gamut edge, where lightness moves cost chroma. The
        // fitted accents start at 72% of their source's chroma, just above
        // the 70% dark-mode fidelity bound.
        let bg = Rgb { r: 0, g: 0, b: 0 };
        let edge = Lch {
            l: 0.7,
            c: 0.4,
            h: 264.0,
        }
        .gamut_map();
        let source = Lch {
            c: edge.c / 0.72,
            ..edge
        };
        let mut accents = [edge; 6];
        separate(&mut accents, &[Some(source); 6], &[None; 6], bg, Mode::Dark);
        for (i, a) in accents.iter().enumerate() {
            let c = a.gamut_map().c;
            assert!(
                c >= FIDELITY_MIN_C_DARK * source.c,
                "accent {i} keeps {:.0}% of its source chroma",
                100.0 * c / source.c
            );
        }
    }

    #[test]
    fn signed_step_alternates() {
        let v: Vec<i32> = (0..5).map(signed_step).collect();
        assert_eq!(v, [0, 1, -1, 2, -2]);
    }
}
