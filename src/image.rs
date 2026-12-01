use crate::Rgb;

/// A decoded image with 8-bit RGB pixels in row-major order.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Rgb>,
}

impl Image {
    /// Box-filters the image by the integer factor `max(1, longest / max_dim)`.
    ///
    /// The longest side of the result stays at least `max_dim` unless the
    /// source was already smaller. Each output pixel averages a full block, and
    /// leftover edge rows and columns are dropped. The factor never exceeds the
    /// shorter side, so the result is never empty. An image with fewer
    /// pixels than its size implies comes back unchanged.
    pub fn downscale(&self, max_dim: u32) -> Image {
        let f = downscale_factor(self.width, self.height, max_dim);
        let expected = u64::from(self.width) * u64::from(self.height);
        if f == 1 || (self.pixels.len() as u64) < expected {
            return self.clone();
        }
        let (w, h) = (self.width / f, self.height / f);
        let (fu, wu) = (f as usize, self.width as usize);
        let n = (fu as u64) * (fu as u64);
        let mut pixels = Vec::with_capacity(w as usize * h as usize);
        for oy in 0..h as usize {
            for ox in 0..w as usize {
                let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
                for dy in 0..fu {
                    let start = (oy * fu + dy) * wu + ox * fu;
                    for p in &self.pixels[start..start + fu] {
                        r += u64::from(p.r);
                        g += u64::from(p.g);
                        b += u64::from(p.b);
                    }
                }
                pixels.push(Rgb {
                    r: ((r + n / 2) / n) as u8,
                    g: ((g + n / 2) / n) as u8,
                    b: ((b + n / 2) / n) as u8,
                });
            }
        }
        Image {
            width: w,
            height: h,
            pixels,
        }
    }
}

/// The box-filter factor [`Image::downscale`] uses for a `width` by `height`
/// image: `max(1, longest / max_dim)`, capped at the shorter side.
pub(crate) fn downscale_factor(width: u32, height: u32, max_dim: u32) -> u32 {
    let longest = width.max(height);
    let shortest = width.min(height);
    (longest / max_dim.max(1)).clamp(1, shortest.max(1))
}
