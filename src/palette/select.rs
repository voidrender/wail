//! Background, accent and slot-order selection.

use super::contrast::{fit_contrast, project_accent};
use super::{
    ACCENT_CONTRAST, ACCENT_MIN_DIST, ANSI_ANCHORS, ANSI_MONO_C, ANSI_ROTATE_TO, BG_MAX_C,
    BG_MAX_L_DARK, BG_MIN_L_LIGHT, BG_MIN_SHARE, FG_MAX_C, MONO_CHROMA, MONO_L_STEP, MONO_NUDGE_L,
    MONO_ROUNDING, Mode, Options, SlotOrder,
};
use crate::cluster::Cluster;
use crate::{Lab, Lch, Rgb, hue_diff};

/// An accent before contrast fitting, with the cluster it came from
/// (`None` when generated).
#[derive(Clone, Copy, Debug)]
pub(super) struct Accent {
    pub lch: Lch,
    pub source: Option<Lch>,
}

pub(super) fn is_monochrome(clusters: &[Cluster]) -> bool {
    let total: f32 = clusters.iter().map(|c| c.share).sum();
    let chroma: f32 = clusters
        .iter()
        .map(|c| c.share * c.centroid.to_lch().c)
        .sum();
    total <= 0.0 || chroma / total < MONO_CHROMA
}

/// Population-weighted mean color of the clusters, with chroma capped at
/// [`FG_MAX_C`]. Gives monochrome palettes the wallpaper's faint tint.
pub(super) fn mono_tint(clusters: &[Cluster]) -> Lch {
    let (mut a, mut b, mut l, mut w) = (0.0, 0.0, 0.0, 0.0);
    for c in clusters {
        a += c.share * c.centroid.a;
        b += c.share * c.centroid.b;
        l += c.share * c.centroid.l;
        w += c.share;
    }
    let w = if w > 0.0 { w } else { 1.0 };
    let lch = Lab {
        l: l / w,
        a: a / w,
        b: b / w,
    }
    .to_lch();
    Lch {
        c: lch.c.min(FG_MAX_C),
        ..lch
    }
}

/// Dark mode: the darkest cluster holding at least [`BG_MIN_SHARE`], or the
/// darkest overall if none does. Light mode mirrors this with the lightest.
pub(super) fn background_index(clusters: &[Cluster], mode: Mode) -> usize {
    let key = |c: &Cluster| match mode {
        Mode::Dark => c.centroid.l,
        Mode::Light => -c.centroid.l,
    };
    let best = |big_only: bool| {
        clusters
            .iter()
            .enumerate()
            .filter(|(_, c)| !big_only || c.share >= BG_MIN_SHARE)
            .min_by(|(i, x), (j, y)| key(x).total_cmp(&key(y)).then(i.cmp(j)))
            .map(|(i, _)| i)
    };
    best(true).or_else(|| best(false)).unwrap_or(0)
}

/// Clamps the source cluster's lightness and chroma into the background
/// window, checked on the final 8-bit color.
pub(super) fn background(src: Lab, mode: Mode) -> Rgb {
    let src = src.to_lch();
    let mut lch = Lch {
        l: match mode {
            Mode::Dark => src.l.min(BG_MAX_L_DARK),
            Mode::Light => src.l.max(BG_MIN_L_LIGHT),
        },
        c: src.c.min(BG_MAX_C),
        h: src.h,
    };
    for _ in 0..200 {
        let rgb = lch.to_rgb();
        let got = rgb.to_lab().to_lch();
        let l_ok = match mode {
            Mode::Dark => got.l <= BG_MAX_L_DARK,
            Mode::Light => got.l >= BG_MIN_L_LIGHT,
        };
        if l_ok && got.c <= BG_MAX_C {
            return rgb;
        }
        if got.c > BG_MAX_C {
            lch.c = (lch.c - 0.002).max(0.0);
        }
        if !l_ok {
            lch.l = match mode {
                Mode::Dark => (lch.l - 0.002).max(0.0),
                Mode::Light => (lch.l + 0.002).min(1.0),
            };
        }
    }
    match mode {
        Mode::Dark => Rgb { r: 0, g: 0, b: 0 },
        Mode::Light => Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
    }
}

/// The six highest-scoring clusters, skipping any within [`ACCENT_MIN_DIST`]
/// of one already taken. Distance is measured on each cluster's projected
/// accent, the color it becomes after contrast fitting against `bg`, because
/// fitting lifts every dark cluster (or darkens every light one) to the same
/// lightness and would merge clusters that differed mainly in lightness.
/// The background's cluster competes only when its chroma is at least
/// [`BG_MAX_C`] (ruling R13), because the clamp strips its color from the
/// background. Missing accents are made by rotating the strongest accent's
/// hue, either in plain 60° steps or spread around the accents already
/// taken, whichever keeps the six further apart.
pub(super) fn pick_accents(
    clusters: &[Cluster],
    bg_idx: usize,
    bg: Rgb,
    mode: Mode,
) -> [Accent; 6] {
    let mut candidates: Vec<&Cluster> = clusters
        .iter()
        .enumerate()
        .filter(|&(i, c)| i != bg_idx || c.centroid.to_lch().c >= BG_MAX_C)
        .map(|(_, c)| c)
        .collect();
    if candidates.is_empty() {
        // Ruling R12: a single-color image seeds accents from its only color.
        candidates.push(&clusters[bg_idx]);
    }
    let score = |c: &Cluster| c.share * (c.centroid.to_lch().c + 0.01);
    candidates.sort_by(|x, y| score(y).total_cmp(&score(x)));

    // Each taken accent with its projected color.
    let mut taken: Vec<(Accent, Lab)> = Vec::with_capacity(6);
    for c in candidates {
        if taken.len() == 6 {
            break;
        }
        let lch = c.centroid.to_lch();
        let p = project_accent(lch, bg, mode);
        if taken.iter().all(|t| t.1.distance(p) >= ACCENT_MIN_DIST) {
            let source = Some(lch);
            taken.push((Accent { lch, source }, p));
        }
    }

    // Missing accents rotate the strongest one's hue: even 60° steps, then
    // the 30° offsets between them.
    let strongest = taken[0].0.lch;
    let rotations: Vec<(Accent, Lab)> = [
        60.0, 120.0, 180.0, 240.0, 300.0, 30.0, 90.0, 150.0, 210.0, 270.0, 330.0,
    ]
    .map(|deg: f32| {
        let lch = Lch {
            h: (strongest.h + deg).rem_euclid(360.0),
            ..strongest
        };
        (Accent { lch, source: None }, project_accent(lch, bg, mode))
    })
    .into();
    // The spec's plain rotation takes the 60° steps in order. The spread
    // fill takes the first rotation far enough from every accent so far,
    // or failing that the one furthest from them. Whichever leaves the
    // accents further apart wins, so a low-chroma wallpaper keeps its
    // evenly spaced rotation.
    let mut plain = taken.clone();
    plain.extend(rotations.iter().take(6 - taken.len()));
    let mut spread = taken;
    let mut left = rotations;
    while spread.len() < 6 {
        let gap = |r: &(Accent, Lab)| {
            spread
                .iter()
                .map(|t| t.1.distance(r.1))
                .fold(f32::INFINITY, f32::min)
        };
        let pick = left
            .iter()
            .position(|r| gap(r) >= ACCENT_MIN_DIST)
            .unwrap_or_else(|| {
                (0..left.len())
                    .rev()
                    .max_by(|&i, &j| gap(&left[i]).total_cmp(&gap(&left[j])))
                    .unwrap_or(0)
            });
        spread.push(left.remove(pick));
    }
    let taken = if min_distance(&spread) > min_distance(&plain) {
        spread
    } else {
        plain
    };
    let mut accents = [taken[0].0; 6];
    for (slot, t) in accents.iter_mut().zip(&taken) {
        *slot = t.0;
    }
    accents
}

/// Smallest distance between any two projected accents.
fn min_distance(accents: &[(Accent, Lab)]) -> f32 {
    accents
        .iter()
        .enumerate()
        .flat_map(|(i, a)| accents[i + 1..].iter().map(|b| a.1.distance(b.1)))
        .fold(f32::INFINITY, f32::min)
}

/// Accents for a monochrome image. Default order gives tinted grays spaced
/// [`MONO_L_STEP`] apart, starting at the lightness that meets the accent
/// contrast. `--ansi` gives muted colors at each anchor hue.
pub(super) fn mono_accents(tint: Lch, bg: Rgb, options: &Options) -> [Accent; 6] {
    let bg_l = bg.to_lab().l;
    match options.order {
        SlotOrder::Ansi => ANSI_ANCHORS.map(|h| Accent {
            lch: Lch {
                l: bg_l,
                c: ANSI_MONO_C,
                h,
            },
            source: None,
        }),
        SlotOrder::Wallpaper => {
            let start = Lch { l: bg_l, ..tint };
            let base = fit_contrast(start, bg, ACCENT_CONTRAST, f32::INFINITY, options.mode);
            let dir = match options.mode {
                Mode::Dark => 1.0,
                Mode::Light => -1.0,
            };
            let mut out = [Accent {
                lch: base,
                source: None,
            }; 6];
            // Each gray steps MONO_L_STEP from the previous one's rounded
            // lightness, nudged only if 8-bit rounding lands it more than
            // MONO_ROUNDING short. Nudging on every shortfall would let the
            // overshoot pile up past the accent lightness limit.
            let mut prev = base.to_rgb().to_lab().l;
            for a in out.iter_mut().skip(1) {
                let mut l = prev + dir * MONO_L_STEP;
                for _ in 0..20 {
                    if (Lch { l, ..base }.to_rgb().to_lab().l - prev) * dir
                        >= MONO_L_STEP - MONO_ROUNDING
                    {
                        break;
                    }
                    l += dir * MONO_NUDGE_L;
                }
                a.lch.l = l.clamp(0.0, 1.0);
                prev = a.lch.to_rgb().to_lab().l;
            }
            out
        }
    }
}

/// Assigns accents to slots by the permutation with the least total hue
/// distance to the ANSI anchors (first in lexicographic order on ties), then
/// rotates any accent too far from its anchor partway toward it.
pub(super) fn ansi_order(accents: [Accent; 6]) -> [Accent; 6] {
    let mut perm = [0usize, 1, 2, 3, 4, 5];
    let mut best = perm;
    let mut best_cost = f32::INFINITY;
    loop {
        let cost: f32 = perm
            .iter()
            .zip(ANSI_ANCHORS)
            .map(|(&a, anchor)| hue_diff(accents[a].lch.h, anchor))
            .sum();
        if cost < best_cost {
            best_cost = cost;
            best = perm;
        }
        if !next_permutation(&mut perm) {
            break;
        }
    }
    let mut out = best.map(|i| accents[i]);
    for (a, anchor) in out.iter_mut().zip(ANSI_ANCHORS) {
        a.lch.h = rotate_toward(a.lch.h, anchor, ANSI_ROTATE_TO);
    }
    out
}

/// Moves hue `h` to within `max` degrees of `anchor`, if it is further away.
pub(super) fn rotate_toward(h: f32, anchor: f32, max: f32) -> f32 {
    let d = (h - anchor + 540.0).rem_euclid(360.0) - 180.0;
    if d.abs() <= max {
        return h;
    }
    (anchor + max.copysign(d)).rem_euclid(360.0)
}

/// Rearranges `p` into the next permutation in lexicographic order. Returns
/// false when `p` was the last one.
fn next_permutation(p: &mut [usize]) -> bool {
    let Some(i) = (1..p.len()).rev().find(|&i| p[i - 1] < p[i]) else {
        return false;
    };
    let j = (i..p.len()).rev().find(|&j| p[j] > p[i - 1]).unwrap_or(i);
    p.swap(i - 1, j);
    p[i..].reverse();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permutations_are_lexicographic_and_complete() {
        let mut p = [0usize, 1, 2];
        let mut seen = vec![p];
        while next_permutation(&mut p) {
            seen.push(p);
        }
        assert_eq!(
            seen,
            vec![
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0]
            ]
        );
    }

    #[test]
    fn rotate_toward_wraps() {
        assert_eq!(rotate_toward(300.0, 29.0, 35.0), 354.0);
        assert_eq!(rotate_toward(100.0, 29.0, 35.0), 64.0);
        assert_eq!(rotate_toward(40.0, 29.0, 35.0), 40.0);
    }
}
