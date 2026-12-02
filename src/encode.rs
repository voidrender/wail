//! PNG encoder for 8-bit RGB images.
//!
//! Each row gets the filter (None, Sub or Up) with the smallest sum of
//! absolute filtered bytes. The deflate stream is one block of fixed Huffman
//! codes whose only back-references repeat the previous byte. That suits
//! flat pixel art, where filtering turns most of the image into runs of
//! zeros, and keeps the encoder short. Photos come out larger than a full
//! LZ77 encoder would make them.

use crate::Image;
use crate::decode::inflate::adler32;
use crate::decode::png::{SIGNATURE, crc32};

/// Base match length of each length code from 257 to 285 (RFC 1951 3.2.5).
const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
/// Extra bits of each length code from 257 to 285.
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;

/// Encodes `image` as an 8-bit RGB PNG.
///
/// # Panics
///
/// Panics if `width` or `height` is 0, which PNG does not allow, or if
/// `image.pixels` holds fewer than `width * height` pixels.
pub fn encode_png(image: &Image) -> Vec<u8> {
    let (w, h) = (image.width as usize, image.height as usize);
    assert!(w > 0 && h > 0, "PNG images must be at least 1x1");
    assert!(image.pixels.len() >= w * h, "image has too few pixels");
    let stride = w * 3;
    let mut raw = Vec::with_capacity((stride + 1) * h);
    let mut prev = vec![0u8; stride];
    let mut cur = Vec::with_capacity(stride);
    let mut candidates = [vec![0u8; stride], vec![0u8; stride], vec![0u8; stride]];
    for row in image.pixels.chunks_exact(w).take(h) {
        cur.clear();
        cur.extend(row.iter().flat_map(|p| [p.r, p.g, p.b]));
        for i in 0..stride {
            let left = if i >= 3 { cur[i - 3] } else { 0 };
            candidates[0][i] = cur[i];
            candidates[1][i] = cur[i].wrapping_sub(left);
            candidates[2][i] = cur[i].wrapping_sub(prev[i]);
        }
        let cost = |c: &[u8]| {
            c.iter()
                .map(|&b| u64::from((b as i8).unsigned_abs()))
                .sum::<u64>()
        };
        let best = (0..3).min_by_key(|&f| cost(&candidates[f])).unwrap_or(0);
        raw.push(best as u8);
        raw.extend_from_slice(&candidates[best]);
        std::mem::swap(&mut prev, &mut cur);
    }

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&image.width.to_be_bytes());
    ihdr.extend_from_slice(&image.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);

    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib_compress(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32([kind, data]).to_be_bytes());
}

/// Packs bits least significant first, as deflate requires.
struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    fn bits(&mut self, value: u32, count: u32) {
        self.acc |= u64::from(value) << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// Writes a Huffman code, which deflate stores most significant bit first.
    fn code(&mut self, code: u32, len: u32) {
        self.bits(code.reverse_bits() >> (32 - len), len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// Writes literal/length symbol `sym` with the fixed Huffman code.
fn fixed_symbol(w: &mut BitWriter, sym: u32) {
    match sym {
        0..=143 => w.code(0x30 + sym, 8),
        144..=255 => w.code(0x190 + sym - 144, 9),
        256..=279 => w.code(sym - 256, 7),
        _ => w.code(0xc0 + sym - 280, 8),
    }
}

/// Writes a match of `len` bytes at distance 1.
fn run(w: &mut BitWriter, len: usize) {
    let idx = LEN_BASE
        .iter()
        .rposition(|&b| usize::from(b) <= len)
        .unwrap_or(0);
    fixed_symbol(w, 257 + idx as u32);
    let extra = u32::from(LEN_EXTRA[idx]);
    if extra > 0 {
        w.bits((len - usize::from(LEN_BASE[idx])) as u32, extra);
    }
    // Distance code 0 is distance 1, with no extra bits.
    w.code(0, 5);
}

/// Wraps `data` in a zlib stream (RFC 1950) of one fixed-Huffman block.
pub(crate) fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut w = BitWriter {
        out: vec![0x78, 0x01],
        acc: 0,
        n: 0,
    };
    w.bits(1, 1); // BFINAL
    w.bits(1, 2); // BTYPE 01: fixed Huffman
    let mut i = 0;
    while i < data.len() {
        let mut len = 0;
        if i > 0 {
            let limit = (data.len() - i).min(MAX_MATCH);
            while len < limit && data[i + len] == data[i - 1] {
                len += 1;
            }
        }
        if len >= MIN_MATCH {
            run(&mut w, len);
            i += len;
        } else {
            fixed_symbol(&mut w, u32::from(data[i]));
            i += 1;
        }
    }
    fixed_symbol(&mut w, 256);
    let mut out = w.finish();
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb;
    use crate::decode::inflate::zlib_decompress;
    use crate::decode::png::decode_png;

    fn image(width: u32, height: u32, f: impl Fn(u32, u32) -> Rgb) -> Image {
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect();
        Image {
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn zlib_round_trips_every_run_length() {
        let mut data = Vec::new();
        for len in 1..=600 {
            data.extend(std::iter::repeat_n((len % 251) as u8, len));
        }
        assert_eq!(
            zlib_decompress(&zlib_compress(&data), 1 << 20).unwrap(),
            data
        );
    }

    #[test]
    fn zlib_round_trips_empty_and_noise() {
        assert_eq!(zlib_decompress(&zlib_compress(&[]), 1 << 20).unwrap(), b"");
        let noise: Vec<u8> = (0u32..5000)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        assert_eq!(
            zlib_decompress(&zlib_compress(&noise), 1 << 20).unwrap(),
            noise
        );
    }

    #[test]
    fn png_round_trips() {
        let img = image(37, 23, |x, y| Rgb {
            r: (x * 7) as u8,
            g: (y * 11) as u8,
            b: ((x ^ y) * 5) as u8,
        });
        assert_eq!(decode_png(&encode_png(&img)).unwrap(), img);
    }

    #[test]
    fn png_round_trips_one_pixel() {
        let img = image(1, 1, |_, _| Rgb { r: 9, g: 8, b: 7 });
        assert_eq!(decode_png(&encode_png(&img)).unwrap(), img);
    }

    #[test]
    #[should_panic(expected = "at least 1x1")]
    fn zero_width_panics() {
        encode_png(&image(0, 5, |_, _| Rgb { r: 0, g: 0, b: 0 }));
    }

    #[test]
    #[should_panic(expected = "at least 1x1")]
    fn zero_height_panics() {
        encode_png(&image(5, 0, |_, _| Rgb { r: 0, g: 0, b: 0 }));
    }

    #[test]
    #[should_panic(expected = "too few pixels")]
    fn short_pixel_buffer_panics() {
        let mut img = image(4, 4, |_, _| Rgb { r: 0, g: 0, b: 0 });
        img.pixels.pop();
        encode_png(&img);
    }

    #[test]
    fn flat_art_compresses_well() {
        let img = image(800, 800, |x, y| {
            let v = (((x / 80) + (y / 80)) % 2 * 200) as u8;
            Rgb { r: v, g: v, b: 40 }
        });
        let png = encode_png(&img);
        assert!(png.len() < 20_000, "{} bytes", png.len());
        assert_eq!(decode_png(&png).unwrap(), img);
    }
}
