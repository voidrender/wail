use crate::{Image, Lab, Rgb};

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) struct Cluster {
    pub centroid: Lab,
    pub share: f32,
}

/// Distinct pixel colors in OKLab with their counts, ordered by `Rgb`.
#[allow(dead_code)]
pub(crate) fn histogram(image: &Image) -> Vec<(Lab, u32)> {
    // Packed keys sort in the same order as `Rgb` and compare in one op.
    let mut keys: Vec<u32> = image
        .pixels
        .iter()
        .map(|p| u32::from(p.r) << 16 | u32::from(p.g) << 8 | u32::from(p.b))
        .collect();
    keys.sort_unstable();
    let mut out = Vec::new();
    let mut i = 0;
    while i < keys.len() {
        let key = keys[i];
        let run = keys[i..].iter().take_while(|&&k| k == key).count();
        let rgb = Rgb {
            r: (key >> 16) as u8,
            g: (key >> 8) as u8,
            b: key as u8,
        };
        out.push((rgb.to_lab(), run as u32));
        i += run;
    }
    out
}

/// Stop iterating once no center moves more than this (OKLab units, about a
/// quarter of a just-noticeable difference). Tail iterations past this point
/// only shuffle boundary samples and cost most of the runtime.
const CONVERGED: f32 = 0.005;

/// For each center, half the distance to its nearest other center.
fn half_separation(centers: &[Lab]) -> Vec<f32> {
    centers
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let nearest = centers
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &o)| dist2(c, o))
                .fold(f32::INFINITY, f32::min);
            0.5 * nearest.sqrt()
        })
        .collect()
}

fn dist2(a: Lab, b: Lab) -> f32 {
    let (dl, da, db) = (a.l - b.l, a.a - b.a, a.b - b.b);
    dl * dl + da * da + db * db
}

/// Weighted k-means with farthest-point seeding. Returns at most `k`
/// clusters, largest share first (ties by lower `l`).
#[allow(dead_code)]
pub(crate) fn kmeans(samples: &[(Lab, u32)], k: usize) -> Vec<Cluster> {
    let k = k.min(samples.len());
    if k == 0 {
        return Vec::new();
    }

    // Seed: heaviest sample, then repeatedly the sample farthest from all seeds.
    let mut first = 0;
    for (i, s) in samples.iter().enumerate() {
        if s.1 > samples[first].1 {
            first = i;
        }
    }
    let mut centers = vec![samples[first].0];
    let mut min_d: Vec<f32> = samples.iter().map(|s| dist2(s.0, centers[0])).collect();
    while centers.len() < k {
        let mut far = 0;
        for (i, &d) in min_d.iter().enumerate() {
            if d > min_d[far] {
                far = i;
            }
        }
        if min_d[far] <= 0.0 {
            break;
        }
        let c = samples[far].0;
        centers.push(c);
        for (d, s) in min_d.iter_mut().zip(samples) {
            *d = d.min(dist2(s.0, c));
        }
    }

    // Lloyd iterations with weighted means, accelerated with Hamerly bounds
    // (upper bound to the assigned center, lower bound to the runner-up).
    // The bounds only skip scans that cannot change an assignment, so the
    // result matches plain Lloyd.
    let n = samples.len();
    let kc = centers.len();
    let mut assign = vec![u32::MAX; n];
    let mut upper = vec![0.0f32; n];
    let mut lower = vec![0.0f32; n];
    let mut dbuf = vec![0.0f32; kc];
    for iter in 0..20 {
        let half_sep = half_separation(&centers);
        let mut changed = false;
        for i in 0..n {
            let p = samples[i].0;
            if iter > 0 {
                let a = assign[i] as usize;
                if upper[i] <= lower[i].max(half_sep[a]) {
                    continue;
                }
                upper[i] = dist2(p, centers[a]).sqrt();
                if upper[i] <= lower[i].max(half_sep[a]) {
                    continue;
                }
            }
            for (d, &c) in dbuf.iter_mut().zip(&centers) {
                *d = dist2(p, c);
            }
            let d1 = dbuf.iter().copied().fold(f32::INFINITY, f32::min);
            let b1 = dbuf.iter().position(|&d| d == d1).unwrap_or(0);
            let d2 = dbuf
                .iter()
                .enumerate()
                .map(|(j, &d)| if j == b1 { f32::INFINITY } else { d })
                .fold(f32::INFINITY, f32::min);
            upper[i] = d1.sqrt();
            lower[i] = if kc > 1 { d2.sqrt() } else { f32::INFINITY };
            if assign[i] != b1 as u32 {
                assign[i] = b1 as u32;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        let mut sums = vec![[0.0f64; 4]; kc];
        for (&a, s) in assign.iter().zip(samples) {
            let w = f64::from(s.1);
            let acc = &mut sums[a as usize];
            acc[0] += w * f64::from(s.0.l);
            acc[1] += w * f64::from(s.0.a);
            acc[2] += w * f64::from(s.0.b);
            acc[3] += w;
        }
        let mut moved = vec![0.0f32; kc];
        let mut max_move = 0.0f32;
        for ((c, acc), m) in centers.iter_mut().zip(&sums).zip(&mut moved) {
            if acc[3] > 0.0 {
                let next = Lab {
                    l: (acc[0] / acc[3]) as f32,
                    a: (acc[1] / acc[3]) as f32,
                    b: (acc[2] / acc[3]) as f32,
                };
                *m = dist2(*c, next).sqrt();
                max_move = max_move.max(*m);
                *c = next;
            }
        }
        if max_move < CONVERGED {
            break;
        }
        for i in 0..n {
            upper[i] += moved[assign[i] as usize];
            lower[i] -= max_move;
        }
    }

    let mut weights = vec![0u64; centers.len()];
    for (&a, s) in assign.iter().zip(samples) {
        weights[a as usize] += u64::from(s.1);
    }
    let total = weights.iter().sum::<u64>() as f64;
    let mut clusters: Vec<Cluster> = centers
        .iter()
        .zip(&weights)
        .filter(|&(_, &w)| w > 0)
        .map(|(&centroid, &w)| Cluster {
            centroid,
            share: (w as f64 / total) as f32,
        })
        .collect();
    clusters.sort_by(|x, y| {
        y.share
            .total_cmp(&x.share)
            .then(x.centroid.l.total_cmp(&y.centroid.l))
    });
    clusters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_file;

    fn plasma() -> Image {
        decode_file(std::path::Path::new("tests/fixtures/pal-plasma.png"), 256).unwrap()
    }

    fn solid(r: u8, g: u8, b: u8, n: usize) -> Vec<Rgb> {
        vec![Rgb { r, g, b }; n]
    }

    #[test]
    fn two_colors_two_clusters() {
        let mut pixels = solid(0xc0, 0x30, 0x30, 30);
        pixels.extend(solid(0x20, 0x28, 0x38, 70));
        let img = Image {
            width: 10,
            height: 10,
            pixels,
        };
        let c = kmeans(&histogram(&img), 16);
        assert_eq!(c.len(), 2);
        assert!((c[0].share - 0.7).abs() < 1e-6);
    }

    #[test]
    fn single_color_one_cluster() {
        let img = Image {
            width: 10,
            height: 10,
            pixels: solid(9, 99, 199, 100),
        };
        assert_eq!(kmeans(&histogram(&img), 16).len(), 1);
    }

    #[test]
    fn histogram_counts_sorted_by_rgb() {
        let mut pixels = solid(5, 5, 5, 2);
        pixels.extend(solid(1, 1, 1, 3));
        let img = Image {
            width: 5,
            height: 1,
            pixels,
        };
        let h = histogram(&img);
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].1, h[1].1), (3, 2));
        assert_eq!(h[0].0, Rgb { r: 1, g: 1, b: 1 }.to_lab());
    }

    #[test]
    fn deterministic() {
        let h = histogram(&plasma());
        assert_eq!(
            format!("{:?}", kmeans(&h, 16)),
            format!("{:?}", kmeans(&h, 16))
        );
    }

    #[test]
    fn shares_sum_to_one() {
        let s: f32 = kmeans(&histogram(&plasma()), 16)
            .iter()
            .map(|c| c.share)
            .sum();
        assert!((s - 1.0).abs() < 1e-4);
    }

    #[test]
    fn sorted_by_share_descending() {
        let c = kmeans(&histogram(&plasma()), 16);
        assert!(c.len() > 1 && c.len() <= 16);
        assert!(c.windows(2).all(|w| w[0].share >= w[1].share));
    }

    #[test]
    fn empty_input_gives_no_clusters() {
        assert!(kmeans(&[], 16).is_empty());
        assert!(kmeans(&histogram(&plasma()), 0).is_empty());
    }
}
