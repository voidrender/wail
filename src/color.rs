use std::sync::OnceLock;

/// An 8-bit sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A color in OKLab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

/// A color in OKLCH, with `h` in degrees in `[0, 360)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

const GAMUT_EPS: f32 = 1e-4;

fn srgb_table() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let c = i as f32 / 255.0;
            *v = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
        }
        t
    })
}

fn linear_to_srgb8(x: f32) -> u8 {
    let x = x.clamp(0.0, 1.0);
    let c = if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

impl Rgb {
    pub fn to_lab(self) -> Lab {
        let t = srgb_table();
        let (r, g, b) = (t[self.r as usize], t[self.g as usize], t[self.b as usize]);
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Lab {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    /// Lowercase `#rrggbb`.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f32 {
        let t = srgb_table();
        0.2126 * t[self.r as usize] + 0.7152 * t[self.g as usize] + 0.0722 * t[self.b as usize]
    }
}

impl Lab {
    pub fn to_lch(self) -> Lch {
        let h = self.b.atan2(self.a).to_degrees();
        let h = if h < 0.0 { h + 360.0 } else { h };
        Lch {
            l: self.l,
            c: self.a.hypot(self.b),
            // Adding 360 to a tiny negative angle can round up to exactly 360.
            h: if h >= 360.0 { 0.0 } else { h },
        }
    }

    pub fn distance(self, other: Lab) -> f32 {
        let (dl, da, db) = (self.l - other.l, self.a - other.a, self.b - other.b);
        (dl * dl + da * da + db * db).sqrt()
    }

    fn linear(self) -> [f32; 3] {
        let l = self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b;
        let m = self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b;
        let s = self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b;
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    pub fn in_gamut(self) -> bool {
        self.linear()
            .iter()
            .all(|&c| (-GAMUT_EPS..=1.0 + GAMUT_EPS).contains(&c))
    }

    /// Converts to sRGB, clamping out-of-gamut channels.
    pub fn to_rgb(self) -> Rgb {
        let [r, g, b] = self.linear();
        Rgb {
            r: linear_to_srgb8(r),
            g: linear_to_srgb8(g),
            b: linear_to_srgb8(b),
        }
    }
}

impl Lch {
    pub fn to_lab(self) -> Lab {
        let (sin, cos) = self.h.to_radians().sin_cos();
        Lab {
            l: self.l,
            a: self.c * cos,
            b: self.c * sin,
        }
    }

    /// Reduces chroma at constant lightness and hue until the color is in gamut.
    pub fn gamut_map(self) -> Lch {
        if self.to_lab().in_gamut() {
            return self;
        }
        let (mut lo, mut hi) = (0.0, self.c);
        for _ in 0..16 {
            let mid = 0.5 * (lo + hi);
            if (Lch { c: mid, ..self }).to_lab().in_gamut() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Lch { c: lo, ..self }
    }

    pub fn to_rgb(self) -> Rgb {
        self.gamut_map().to_lab().to_rgb()
    }
}

/// WCAG 2 contrast ratio.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Shortest angle between two hues in degrees, in `0..=180`.
pub fn hue_diff(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    if d > 180.0 { 360.0 - d } else { d }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_black_contrast_is_21() {
        assert!(
            (contrast(
                Rgb {
                    r: 255,
                    g: 255,
                    b: 255
                },
                Rgb { r: 0, g: 0, b: 0 }
            ) - 21.0)
                .abs()
                < 1e-3
        );
    }
    #[test]
    fn contrast_is_symmetric() {
        let (a, b) = (
            Rgb {
                r: 74,
                g: 67,
                b: 64,
            },
            Rgb {
                r: 12,
                g: 16,
                b: 21,
            },
        );
        assert_eq!(contrast(a, b), contrast(b, a));
    }
    #[test]
    fn pywal_color1_example_is_low_contrast() {
        let c = contrast(
            Rgb {
                r: 0x4a,
                g: 0x43,
                b: 0x40,
            },
            Rgb {
                r: 0x0c,
                g: 0x10,
                b: 0x15,
            },
        );
        assert!(c > 1.8 && c < 2.3);
    }
    #[test]
    fn red_to_oklab_matches_reference() {
        let l = Rgb { r: 255, g: 0, b: 0 }.to_lab();
        assert!(
            (l.l - 0.62796).abs() < 1e-3
                && (l.a - 0.22486).abs() < 1e-3
                && (l.b - 0.12585).abs() < 1e-3
        );
    }
    #[test]
    fn rgb_lab_round_trip_is_exact() {
        for r in (0..=255).step_by(5) {
            for g in (0..=255).step_by(5) {
                for b in (0..=255).step_by(5) {
                    let c = Rgb { r, g, b };
                    assert_eq!(c.to_lab().to_rgb(), c);
                }
            }
        }
    }
    #[test]
    fn hue_diff_wraps() {
        assert_eq!(hue_diff(350.0, 10.0), 20.0);
        assert_eq!(hue_diff(10.0, 190.0), 180.0);
    }
    #[test]
    fn gamut_map_keeps_hue_and_lightness() {
        let m = Lch {
            l: 0.7,
            c: 0.4,
            h: 150.0,
        }
        .gamut_map();
        assert!(m.to_lab().in_gamut() && m.c < 0.4 && m.l == 0.7 && m.h == 150.0);
    }
    #[test]
    fn hex_is_lowercase() {
        assert_eq!(
            Rgb {
                r: 0xAB,
                g: 0x0C,
                b: 0xFF
            }
            .hex(),
            "#ab0cff"
        );
    }
}
