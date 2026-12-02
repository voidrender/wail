//! Renders a pixel-art polaroid: the wallpaper as the photo and the palette
//! as swatches along the bottom of the frame.

use crate::cluster::{histogram, kmeans};
use crate::{Image, Lab, Palette, Rgb};

/// Photo width in art pixels.
const PHOTO_W: usize = 96;
/// Photo height in art pixels.
const PHOTO_H: usize = 84;
/// Frame width on the top and sides.
const BORDER: usize = 7;
/// Frame height below the photo, holding the swatches and label.
const BOTTOM: usize = 42;
const FRAME_W: usize = PHOTO_W + 2 * BORDER;
const FRAME_H: usize = PHOTO_H + BORDER + BOTTOM;
/// Background around the frame.
const MARGIN: usize = 10;
const CANVAS_W: usize = FRAME_W + 2 * MARGIN;
const CANVAS_H: usize = FRAME_H + 2 * MARGIN + 4;
/// Each art pixel becomes a `SCALE` by `SCALE` block in the output.
const SCALE: usize = 8;
/// Colors left in the photo after posterizing.
const PHOTO_COLORS: usize = 28;

const SWATCH_W: usize = 11;
const SWATCH_H: usize = 9;
const HEART: [&str; 6] = [
    "0110110", "1111111", "1111111", "0111110", "0011100", "0001000",
];

const CREAM: Rgb = Rgb {
    r: 250,
    g: 244,
    b: 230,
};
const CREAM_SHADE: Rgb = Rgb {
    r: 232,
    g: 222,
    b: 204,
};
const INK: Rgb = Rgb {
    r: 74,
    g: 52,
    b: 42,
};
const WHITE: Rgb = Rgb {
    r: 255,
    g: 255,
    b: 255,
};
const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

/// Renders `wallpaper` as a pixel-art polaroid with `palette` on its frame
/// and `label` written under the swatches.
///
/// The photo is a center crop of the wallpaper, posterized to a few dozen
/// flat colors. The label is lowercased. It keeps ASCII letters, digits, spaces
/// and the punctuation in ``-_.'"!?,:&+/()#``, and drops any other
/// character. The result is 1040 by 1256 pixels.
pub fn render_polaroid(wallpaper: &Image, palette: &Palette, label: &str) -> Image {
    let c = palette.colors;
    let mut cv = Canvas::new(CANVAS_W, CANVAS_H, palette.background);

    // Dotted backdrop.
    let dot = mix(palette.background, palette.foreground, 0.15);
    for y in (0..CANVAS_H).step_by(4) {
        let shift = (y / 4) % 2 * 2;
        for x in (shift..CANVAS_W).step_by(4) {
            cv.set(x, y, dot);
        }
    }

    let (ox, oy) = (MARGIN, MARGIN + 2);
    cv.rect(
        ox + 3,
        oy + 3,
        FRAME_W,
        FRAME_H,
        mix(palette.background, BLACK, 0.3),
    );
    frame(&mut cv, ox, oy, palette.background);

    let photo = posterize(&crop(wallpaper, palette.background));
    for (i, &p) in photo.iter().enumerate() {
        cv.set(ox + BORDER + i % PHOTO_W, oy + BORDER + i / PHOTO_W, p);
    }
    cv.rect(ox + BORDER, oy + BORDER - 1, PHOTO_W, 1, CREAM_SHADE);
    cv.rect(ox + BORDER - 1, oy + BORDER, 1, PHOTO_H, CREAM_SHADE);

    // Two rows of eight swatches: color0-7, then color8-15.
    let (sx, sy) = (ox + BORDER, oy + BORDER + PHOTO_H + 5);
    for (i, &color) in c.iter().enumerate() {
        let x = sx + (i % 8) * (SWATCH_W + 1);
        let y = sy + (i / 8) * (SWATCH_H + 3);
        cv.rect(x + 1, y + 1, SWATCH_W, SWATCH_H, CREAM_SHADE);
        cv.rect(x, y, SWATCH_W, SWATCH_H, INK);
        cv.rect(x + 1, y + 1, SWATCH_W - 2, SWATCH_H - 2, color);
        cv.set(x + 2, y + 2, mix(color, WHITE, 0.25));
    }

    let (heart, tape) = accent_picks(palette);
    let ty = sy + 2 * (SWATCH_H + 3) + 2;
    let heart_x = ox + FRAME_W - BORDER - HEART[0].len();
    text(
        &mut cv,
        ox + BORDER,
        ty,
        label,
        (heart_x - ox - BORDER - 2) / 4,
    );
    for (j, row) in HEART.iter().enumerate() {
        for (i, b) in row.bytes().enumerate() {
            if b == b'1' {
                let shine = i == 1 && j == 1;
                cv.set(heart_x + i, ty - 1 + j, if shine { WHITE } else { heart });
            }
        }
    }

    washi_tape(
        &mut cv,
        ox + FRAME_W / 2 - 15,
        oy - 4,
        mix(tape, CREAM, 0.3),
    );

    for (x, y, color) in [
        (4, 8, c[11]),
        (CANVAS_W - 6, 20, c[14]),
        (5, CANVAS_H - 14, c[13]),
        (CANVAS_W - 7, CANVAS_H - 9, c[9]),
    ] {
        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            cv.set(x.wrapping_add_signed(dx), y.wrapping_add_signed(dy), color);
        }
    }

    cv.upscale(SCALE)
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
}

impl Canvas {
    fn new(w: usize, h: usize, fill: Rgb) -> Self {
        Canvas {
            w,
            h,
            px: vec![fill; w * h],
        }
    }

    /// Sets one pixel, ignoring coordinates outside the canvas.
    fn set(&mut self, x: usize, y: usize, c: Rgb) {
        if x < self.w && y < self.h {
            self.px[y * self.w + x] = c;
        }
    }

    fn get(&self, x: usize, y: usize) -> Rgb {
        self.px[y.min(self.h - 1) * self.w + x.min(self.w - 1)]
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: Rgb) {
        for j in y..y + h {
            for i in x..x + w {
                self.set(i, j, c);
            }
        }
    }

    fn upscale(&self, s: usize) -> Image {
        let mut pixels = Vec::with_capacity(self.w * s * self.h * s);
        for row in self.px.chunks_exact(self.w) {
            let wide: Vec<Rgb> = row
                .iter()
                .flat_map(|&p| std::iter::repeat_n(p, s))
                .collect();
            for _ in 0..s {
                pixels.extend_from_slice(&wide);
            }
        }
        Image {
            width: (self.w * s) as u32,
            height: (self.h * s) as u32,
            pixels,
        }
    }
}

/// Draws the frame with an ink outline, rounded corners and a shaded
/// bottom and right edge.
fn frame(cv: &mut Canvas, ox: usize, oy: usize, background: Rgb) {
    let (w, h) = (FRAME_W, FRAME_H);
    cv.rect(ox, oy, w, h, CREAM);
    cv.rect(ox + 1, oy + h - 2, w - 2, 1, CREAM_SHADE);
    cv.rect(ox + w - 2, oy + 2, 1, h - 4, CREAM_SHADE);
    cv.rect(ox, oy, w, 1, INK);
    cv.rect(ox, oy + h - 1, w, 1, INK);
    cv.rect(ox, oy, 1, h, INK);
    cv.rect(ox + w - 1, oy, 1, h, INK);
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        cv.set(ox + x, oy + y, background);
    }
    for (x, y) in [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)] {
        cv.set(ox + x, oy + y, INK);
    }
}

/// A 30 by 8 strip of tape with diagonal stripes and notched ends.
fn washi_tape(cv: &mut Canvas, x0: usize, y0: usize, tape: Rgb) {
    let stripe = mix(tape, WHITE, 0.08);
    for j in 0..8 {
        for i in 0..30 {
            if (i == 0 || i == 29) && j % 2 == 1 {
                continue;
            }
            let c = if (i + j) % 6 == 0 { stripe } else { tape };
            let under = cv.get(x0 + i, y0 + j);
            cv.set(x0 + i, y0 + j, mix(c, under, 0.08));
        }
    }
}

/// The heart takes the strongest warm accent among `color1` to `color6`, and
/// the tape takes the strongest remaining accent.
fn accent_picks(p: &Palette) -> (Rgb, Rgb) {
    let score = |i: usize, warm_bonus: bool| {
        let lch = p.colors[i].to_lab().to_lch();
        let warm = lch.h < 70.0 || lch.h > 300.0;
        lch.c * if warm_bonus && warm { 2.0 } else { 1.0 }
    };
    let best = |warm: bool, skip: usize| {
        (1..7)
            .filter(|&i| i != skip)
            .max_by(|&a, &b| score(a, warm).total_cmp(&score(b, warm)))
            .unwrap_or(1)
    };
    let heart = best(true, 0);
    let tape = best(false, heart);
    (p.colors[heart], p.colors[tape])
}

/// Brightest channel value a letterbox bar may have.
const BAR_MAX: u8 = 24;

/// The bounds `(x0, y0, x1, y1)` of `image` inside any near-black letterbox
/// or pillarbox bars. Each bar may take at most a quarter of its side.
fn trim_bars(image: &Image) -> (usize, usize, usize, usize) {
    let (w, h) = (image.width as usize, image.height as usize);
    let dark = |p: &Rgb| p.r.max(p.g).max(p.b) <= BAR_MAX;
    let row_dark = |y: usize| image.pixels[y * w..(y + 1) * w].iter().all(dark);
    let col_dark =
        |x: usize, y0: usize, y1: usize| (y0..y1).all(|y| dark(&image.pixels[y * w + x]));
    let (mut y0, mut y1) = (0, h);
    while y0 < h / 4 && row_dark(y0) {
        y0 += 1;
    }
    while h - y1 < h / 4 && row_dark(y1 - 1) {
        y1 -= 1;
    }
    let (mut x0, mut x1) = (0, w);
    while x0 < w / 4 && col_dark(x0, y0, y1) {
        x0 += 1;
    }
    while w - x1 < w / 4 && col_dark(x1 - 1, y0, y1) {
        x1 -= 1;
    }
    (x0, y0, x1, y1)
}

/// Center-crops `image` to the photo's aspect ratio, after trimming
/// letterbox bars, and area-averages it down to `PHOTO_W` by `PHOTO_H`. An
/// empty image gives a photo of `fill`.
fn crop(image: &Image, fill: Rgb) -> Vec<Rgb> {
    let full_w = image.width as usize;
    if full_w == 0 || image.height == 0 || image.pixels.len() < full_w * image.height as usize {
        return vec![fill; PHOTO_W * PHOTO_H];
    }
    let (bx, by, bx1, by1) = trim_bars(image);
    let (w, h) = (bx1 - bx, by1 - by);
    // Widest crop with the photo's aspect ratio that fits the image.
    let (cw, ch) = if w * PHOTO_H > h * PHOTO_W {
        ((h * PHOTO_W / PHOTO_H).max(1), h)
    } else {
        (w, (w * PHOTO_H / PHOTO_W).max(1))
    };
    let (x0, y0) = (bx + (w - cw) / 2, by + (h - ch) / 2);
    let span = |o: usize, out: usize, src: usize| {
        let a = o * src / out;
        (a, ((o + 1) * src / out).max(a + 1))
    };
    let mut out = Vec::with_capacity(PHOTO_W * PHOTO_H);
    for oy in 0..PHOTO_H {
        let (ya, yb) = span(oy, PHOTO_H, ch);
        for ox in 0..PHOTO_W {
            let (xa, xb) = span(ox, PHOTO_W, cw);
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for y in ya..yb {
                let row = (y0 + y) * full_w + x0;
                for p in &image.pixels[row + xa..row + xb] {
                    r += u32::from(p.r);
                    g += u32::from(p.g);
                    b += u32::from(p.b);
                }
            }
            let n = ((yb - ya) * (xb - xa)) as u32;
            out.push(Rgb {
                r: ((r + n / 2) / n) as u8,
                g: ((g + n / 2) / n) as u8,
                b: ((b + n / 2) / n) as u8,
            });
        }
    }
    out
}

/// Snaps every pixel to the nearest of `PHOTO_COLORS` k-means centers in
/// OKLab, which gives the flat look of pixel art.
fn posterize(photo: &[Rgb]) -> Vec<Rgb> {
    let image = Image {
        width: PHOTO_W as u32,
        height: PHOTO_H as u32,
        pixels: photo.to_vec(),
    };
    let centers: Vec<(Lab, Rgb)> = kmeans(&histogram(&image), PHOTO_COLORS)
        .iter()
        .map(|c| (c.centroid, c.centroid.to_rgb()))
        .collect();
    photo
        .iter()
        .map(|&p| {
            let lab = p.to_lab();
            centers
                .iter()
                .min_by(|a, b| lab.distance(a.0).total_cmp(&lab.distance(b.0)))
                .map_or(p, |c| c.1)
        })
        .collect()
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let f = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Rgb {
        r: f(a.r, b.r),
        g: f(a.g, b.g),
        b: f(a.b, b.b),
    }
}

/// Writes up to `max_chars` characters of `s` in the 3 by 5 font.
fn text(cv: &mut Canvas, mut x: usize, y: usize, s: &str, max_chars: usize) {
    let glyphs = s
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(glyph)
        .take(max_chars);
    for rows in glyphs {
        for (j, row) in rows.iter().enumerate() {
            for i in 0..3 {
                if row >> (2 - i) & 1 == 1 {
                    cv.set(x + i, y + j, INK);
                }
            }
        }
        x += 4;
    }
}

/// Rows of a 3 by 5 glyph, top first, with the leftmost pixel in bit 2.
fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        'a' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'b' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'c' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'd' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'e' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'f' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'g' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'h' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'i' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'j' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'k' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'l' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'm' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'n' => [0b110, 0b101, 0b101, 0b101, 0b101],
        'o' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'p' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'q' => [0b010, 0b101, 0b101, 0b110, 0b011],
        'r' => [0b110, 0b101, 0b110, 0b101, 0b101],
        's' => [0b011, 0b100, 0b010, 0b001, 0b110],
        't' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'u' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'v' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'w' => [0b101, 0b101, 0b101, 0b111, 0b101],
        'x' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b110, 0b001, 0b010, 0b100, 0b111],
        '3' => [0b110, 0b001, 0b010, 0b001, 0b110],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b110, 0b001, 0b110],
        '6' => [0b011, 0b100, 0b110, 0b101, 0b010],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b010, 0b101, 0b010, 0b101, 0b010],
        '9' => [0b010, 0b101, 0b011, 0b001, 0b110],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '_' => [0b000, 0b000, 0b000, 0b000, 0b111],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ' ' => [0; 5],
        '\'' => [0b010, 0b010, 0b000, 0b000, 0b000],
        '"' => [0b101, 0b101, 0b000, 0b000, 0b000],
        '!' => [0b010, 0b010, 0b010, 0b000, 0b010],
        '?' => [0b110, 0b001, 0b010, 0b000, 0b010],
        ',' => [0b000, 0b000, 0b000, 0b010, 0b100],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        '&' => [0b010, 0b101, 0b010, 0b101, 0b011],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100],
        '(' => [0b001, 0b010, 0b010, 0b010, 0b001],
        ')' => [0b100, 0b010, 0b010, 0b010, 0b100],
        '#' => [0b101, 0b111, 0b101, 0b111, 0b101],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, generate};

    fn gradient(w: u32, h: u32) -> Image {
        let pixels = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| Rgb {
                r: (x * 255 / w.max(1)) as u8,
                g: (y * 255 / h.max(1)) as u8,
                b: 120,
            })
            .collect();
        Image {
            width: w,
            height: h,
            pixels,
        }
    }

    fn art_pixel(img: &Image, x: usize, y: usize) -> Rgb {
        img.pixels[(y * SCALE) * img.width as usize + x * SCALE]
    }

    #[test]
    fn output_size_is_fixed() {
        let src = gradient(300, 170);
        let out = render_polaroid(&src, &generate(&src, &Options::default()), "x");
        assert_eq!((out.width, out.height), (1040, 1256));
        assert_eq!(out.pixels.len(), 1040 * 1256);
    }

    #[test]
    fn swatches_show_the_palette_in_order() {
        let src = gradient(300, 170);
        let palette = generate(&src, &Options::default());
        let out = render_polaroid(&src, &palette, "");
        let (sx, sy) = (MARGIN + 2 + BORDER, MARGIN + 2 + BORDER + PHOTO_H + 5);
        for (i, &want) in palette.colors.iter().enumerate() {
            let x = sx + (i % 8) * (SWATCH_W + 1) + 5;
            let y = sy + (i / 8) * (SWATCH_H + 3) + 4;
            assert_eq!(art_pixel(&out, x, y), want, "color{i}");
        }
    }

    #[test]
    fn photo_uses_few_colors() {
        let src = gradient(400, 400);
        let photo = posterize(&crop(&src, BLACK));
        let mut distinct = photo.clone();
        distinct.sort();
        distinct.dedup();
        assert!(distinct.len() <= PHOTO_COLORS, "{}", distinct.len());
        assert_eq!(photo.len(), PHOTO_W * PHOTO_H);
    }

    #[test]
    fn crop_handles_tiny_tall_and_empty_images() {
        for (w, h) in [(1, 1), (3, 500), (500, 3), (96, 84)] {
            assert_eq!(crop(&gradient(w, h), BLACK).len(), PHOTO_W * PHOTO_H);
        }
        let empty = Image {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        assert_eq!(crop(&empty, WHITE), vec![WHITE; PHOTO_W * PHOTO_H]);
    }

    #[test]
    fn crop_keeps_the_center() {
        // A wide image whose outer thirds are black and middle is white.
        let pixels = (0..90)
            .flat_map(|_| {
                (0..300).map(|x| {
                    if (100..200).contains(&x) {
                        WHITE
                    } else {
                        BLACK
                    }
                })
            })
            .collect();
        let img = Image {
            width: 300,
            height: 90,
            pixels,
        };
        let photo = crop(&img, BLACK);
        assert_eq!(photo[PHOTO_H / 2 * PHOTO_W + PHOTO_W / 2], WHITE);
    }

    #[test]
    fn crop_trims_letterbox_bars() {
        // White picture with black bars on the top and bottom.
        let pixels = (0..120)
            .flat_map(|y| (0..200).map(move |_| if (20..100).contains(&y) { WHITE } else { BLACK }))
            .collect();
        let img = Image {
            width: 200,
            height: 120,
            pixels,
        };
        assert_eq!(trim_bars(&img), (0, 20, 200, 100));
        assert!(crop(&img, BLACK).iter().all(|&p| p == WHITE));
    }

    #[test]
    fn dark_images_are_not_trimmed_away() {
        let img = Image {
            width: 40,
            height: 40,
            pixels: vec![BLACK; 1600],
        };
        let (x0, y0, x1, y1) = trim_bars(&img);
        assert!(x1 - x0 >= 20 && y1 - y0 >= 20);
    }

    #[test]
    fn every_font_glyph_is_defined() {
        for c in ('a'..='z')
            .chain('0'..='9')
            .chain("-_. '\"!?,:&+/()#".chars())
        {
            assert!(glyph(c).is_some(), "{c}");
        }
        assert!(glyph('@').is_none());
    }

    #[test]
    fn long_labels_stop_before_the_heart() {
        let src = gradient(200, 200);
        let palette = generate(&src, &Options::default());
        let long = "w".repeat(200);
        // Must not panic or draw past the frame.
        let out = render_polaroid(&src, &palette, &long);
        assert_eq!(out.width, 1040);
    }
}
