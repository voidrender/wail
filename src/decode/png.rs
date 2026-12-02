//! PNG decoder. Alpha is composited over black and the result is 8-bit RGB.

use super::MAX_RAW;
use super::inflate::zlib_decompress;
use crate::{Error, Image, Rgb};

/// The eight bytes every PNG file starts with.
pub(crate) const SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

/// Adam7 passes as `(x0, y0, dx, dy)`.
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

fn crc_tables() -> &'static [[u32; 256]; 8] {
    use std::sync::OnceLock;
    static T: OnceLock<[[u32; 256]; 8]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        for (i, entry) in t[0].iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xedb8_8320
                } else {
                    c >> 1
                };
            }
            *entry = c;
        }
        for i in 0..256 {
            for k in 1..8 {
                let prev = t[k - 1][i];
                t[k][i] = (prev >> 8) ^ t[0][(prev & 0xff) as usize];
            }
        }
        t
    })
}

pub(crate) fn crc32(parts: [&[u8]; 2]) -> u32 {
    let t = crc_tables();
    let mut crc = 0xffff_ffffu32;
    for part in parts {
        let mut chunks = part.chunks_exact(8);
        for c in &mut chunks {
            let lo = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ crc;
            let hi = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            crc = t[7][(lo & 0xff) as usize]
                ^ t[6][((lo >> 8) & 0xff) as usize]
                ^ t[5][((lo >> 16) & 0xff) as usize]
                ^ t[4][(lo >> 24) as usize]
                ^ t[3][(hi & 0xff) as usize]
                ^ t[2][((hi >> 8) & 0xff) as usize]
                ^ t[1][((hi >> 16) & 0xff) as usize]
                ^ t[0][(hi >> 24) as usize];
        }
        for &b in chunks.remainder() {
            crc = (crc >> 8) ^ t[0][((crc ^ u32::from(b)) & 0xff) as usize];
        }
    }
    !crc
}

#[derive(Clone, Copy)]
struct Header {
    width: usize,
    height: usize,
    depth: u8,
    ctype: u8,
    interlaced: bool,
}

impl Header {
    fn channels(&self) -> usize {
        match self.ctype {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }

    fn bits_per_pixel(&self) -> usize {
        self.channels() * usize::from(self.depth)
    }

    /// Computed in `u64` so a wide image cannot overflow a 32-bit `usize`.
    /// `raw_size` has already bounded the result, so the narrowing is exact.
    fn row_bytes(&self, pixels: usize) -> usize {
        (pixels as u64 * self.bits_per_pixel() as u64).div_ceil(8) as usize
    }
}

fn parse_ihdr(body: &[u8]) -> Result<Header, Error> {
    if body.len() != 13 {
        return Err(Error::Corrupt("bad IHDR length"));
    }
    let width = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let height = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
    let (depth, ctype) = (body[8], body[9]);
    if width == 0 || height == 0 || width > 0x7fff_ffff || height > 0x7fff_ffff {
        return Err(Error::Corrupt("invalid image dimensions"));
    }
    let valid = match ctype {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !valid {
        return Err(Error::Corrupt("invalid color type and bit depth"));
    }
    if body[10] != 0 || body[11] != 0 || body[12] > 1 {
        return Err(Error::Corrupt("invalid compression, filter or interlace"));
    }
    Ok(Header {
        width: width as usize,
        height: height as usize,
        depth,
        ctype,
        interlaced: body[12] == 1,
    })
}

/// Pass geometry as `(x0, y0, dx, dy, pass_width, pass_height)`, skipping empty passes.
fn passes(h: &Header) -> Vec<(usize, usize, usize, usize, usize, usize)> {
    if !h.interlaced {
        return vec![(0, 0, 1, 1, h.width, h.height)];
    }
    ADAM7
        .iter()
        .filter_map(|&(x0, y0, dx, dy)| {
            if h.width <= x0 || h.height <= y0 {
                return None;
            }
            let pw = (h.width - x0).div_ceil(dx);
            let ph = (h.height - y0).div_ceil(dy);
            Some((x0, y0, dx, dy, pw, ph))
        })
        .collect()
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn unfilter_row<const B: usize>(ft: u8, cur: &mut [u8], prev: &[u8]) -> Result<(), Error> {
    let n = cur.len();
    match ft {
        0 => {}
        1 => {
            for i in B..n {
                cur[i] = cur[i].wrapping_add(cur[i - B]);
            }
        }
        2 => {
            for (c, p) in cur.iter_mut().zip(prev) {
                *c = c.wrapping_add(*p);
            }
        }
        3 => {
            for i in 0..B.min(n) {
                cur[i] = cur[i].wrapping_add(prev[i] >> 1);
            }
            for i in B..n {
                let avg = ((u16::from(cur[i - B]) + u16::from(prev[i])) >> 1) as u8;
                cur[i] = cur[i].wrapping_add(avg);
            }
        }
        4 => {
            for i in 0..B.min(n) {
                cur[i] = cur[i].wrapping_add(prev[i]);
            }
            for i in B..n {
                let p = paeth(cur[i - B], prev[i], prev[i - B]);
                cur[i] = cur[i].wrapping_add(p);
            }
        }
        _ => return Err(Error::Corrupt("unknown PNG filter type")),
    }
    Ok(())
}

/// Reverses the scanline filters of one pass in place. Rows keep their filter byte.
fn unfilter(
    data: &mut [u8],
    row_bytes: usize,
    rows: usize,
    bpp: usize,
    zeros: &[u8],
) -> Result<(), Error> {
    let stride = row_bytes + 1;
    for y in 0..rows {
        let (before, rest) = data.split_at_mut(y * stride);
        let prev = if y == 0 {
            &zeros[..row_bytes]
        } else {
            &before[(y - 1) * stride + 1..]
        };
        let row = &mut rest[..stride];
        let (ft, cur) = (row[0], &mut row[1..]);
        match bpp {
            1 => unfilter_row::<1>(ft, cur, prev)?,
            2 => unfilter_row::<2>(ft, cur, prev)?,
            3 => unfilter_row::<3>(ft, cur, prev)?,
            4 => unfilter_row::<4>(ft, cur, prev)?,
            6 => unfilter_row::<6>(ft, cur, prev)?,
            _ => unfilter_row::<8>(ft, cur, prev)?,
        }
    }
    Ok(())
}

fn reduce16(v: u32) -> u8 {
    ((v * 255 + 32767) / 65535) as u8
}

fn composite8(c: u8, a: u8) -> u8 {
    ((u32::from(c) * u32::from(a) + 127) / 255) as u8
}

fn composite16(c: u32, a: u32) -> u8 {
    reduce16(((u64::from(c) * u64::from(a) + 32767) / 65535) as u32)
}

struct Palette {
    lut: [Rgb; 256],
    len: usize,
    /// The `tRNS` color key of a grayscale or truecolor image, as raw
    /// samples. Pixels that match it are fully transparent.
    key: Option<[u16; 3]>,
}

/// Converts one unfiltered scanline into `out`.
fn expand_row(h: &Header, pal: &Palette, src: &[u8], out: &mut [Rgb]) -> Result<(), Error> {
    let depth = usize::from(h.depth);
    match (h.ctype, depth) {
        (0, 8) => {
            for (o, &v) in out.iter_mut().zip(src) {
                *o = Rgb { r: v, g: v, b: v };
            }
        }
        (0, 16) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(2)) {
                let v = reduce16(u32::from(s[0]) << 8 | u32::from(s[1]));
                *o = Rgb { r: v, g: v, b: v };
            }
        }
        (0 | 3, 1 | 2 | 4) => {
            let mask = (1u8 << depth) - 1;
            let scale = 255 / mask;
            let mut bad = false;
            for (x, o) in out.iter_mut().enumerate() {
                let bit = x * depth;
                let v = (src[bit / 8] >> (8 - depth - bit % 8)) & mask;
                *o = if h.ctype == 0 {
                    let g = v * scale;
                    Rgb { r: g, g, b: g }
                } else {
                    bad |= usize::from(v) >= pal.len;
                    pal.lut[usize::from(v)]
                };
            }
            if bad {
                return Err(Error::Corrupt("palette index out of range"));
            }
        }
        (3, 8) => {
            let mut bad = 0u8;
            let limit = pal.len;
            for (o, &v) in out.iter_mut().zip(src) {
                bad |= u8::from(usize::from(v) >= limit);
                *o = pal.lut[usize::from(v)];
            }
            if bad != 0 {
                return Err(Error::Corrupt("palette index out of range"));
            }
        }
        (2, 8) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(3)) {
                *o = Rgb {
                    r: s[0],
                    g: s[1],
                    b: s[2],
                };
            }
        }
        (2, 16) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(6)) {
                let c = |i: usize| reduce16(u32::from(s[i]) << 8 | u32::from(s[i + 1]));
                *o = Rgb {
                    r: c(0),
                    g: c(2),
                    b: c(4),
                };
            }
        }
        (4, 8) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(2)) {
                let v = composite8(s[0], s[1]);
                *o = Rgb { r: v, g: v, b: v };
            }
        }
        (4, 16) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(4)) {
                let g = u32::from(s[0]) << 8 | u32::from(s[1]);
                let a = u32::from(s[2]) << 8 | u32::from(s[3]);
                let v = composite16(g, a);
                *o = Rgb { r: v, g: v, b: v };
            }
        }
        (6, 8) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(4)) {
                let a = s[3];
                *o = Rgb {
                    r: composite8(s[0], a),
                    g: composite8(s[1], a),
                    b: composite8(s[2], a),
                };
            }
        }
        (6, 16) => {
            for (o, s) in out.iter_mut().zip(src.chunks_exact(8)) {
                let v = |i: usize| u32::from(s[i]) << 8 | u32::from(s[i + 1]);
                let a = v(6);
                *o = Rgb {
                    r: composite16(v(0), a),
                    g: composite16(v(2), a),
                    b: composite16(v(4), a),
                };
            }
        }
        _ => return Err(Error::Corrupt("invalid color type and bit depth")),
    }
    if let Some(key) = pal.key {
        apply_key(h, key, src, out);
    }
    Ok(())
}

/// Sets every pixel whose original samples equal the `tRNS` key to black, the
/// result of compositing a transparent pixel over black.
fn apply_key(h: &Header, key: [u16; 3], src: &[u8], out: &mut [Rgb]) {
    let depth = usize::from(h.depth);
    let be = |s: &[u8], i: usize| u16::from(s[i]) << 8 | u16::from(s[i + 1]);
    for (x, o) in out.iter_mut().enumerate() {
        let hit = match (h.ctype, depth) {
            (0, 16) => be(src, 2 * x) == key[0],
            (0, 8) => u16::from(src[x]) == key[0],
            (0, _) => {
                let bit = x * depth;
                let mask = (1u8 << depth) - 1;
                u16::from((src[bit / 8] >> (8 - depth - bit % 8)) & mask) == key[0]
            }
            (2, 16) => [be(src, 6 * x), be(src, 6 * x + 2), be(src, 6 * x + 4)] == key,
            (2, _) => {
                let s = &src[3 * x..3 * x + 3];
                [u16::from(s[0]), u16::from(s[1]), u16::from(s[2])] == key
            }
            _ => false,
        };
        if hit {
            *o = BLACK;
        }
    }
}

/// Decodes a PNG into full-size 8-bit RGB, compositing alpha over black.
pub fn decode_png(data: &[u8]) -> Result<Image, Error> {
    if data.len() < 8 || data[..8] != SIGNATURE {
        return Err(Error::Corrupt("bad PNG signature"));
    }
    let mut pos = 8;
    let mut header: Option<Header> = None;
    let mut plte: Option<&[u8]> = None;
    let mut trns: Option<&[u8]> = None;
    let mut idat: Vec<u8> = Vec::new();
    let mut seen_idat = false;
    let mut idat_done = false;
    let mut seen_iend = false;
    while pos < data.len() {
        let head = data
            .get(pos..pos + 8)
            .ok_or(Error::Corrupt("truncated chunk header"))?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        let body_start = pos + 8;
        let body_end = body_start
            .checked_add(len)
            .ok_or(Error::Corrupt("chunk length overflow"))?;
        let crc_end = body_end
            .checked_add(4)
            .filter(|&e| e <= data.len())
            .ok_or(Error::Corrupt("chunk runs past end of file"))?;
        let body = &data[body_start..body_end];
        let stored = u32::from_be_bytes([
            data[body_end],
            data[body_end + 1],
            data[body_end + 2],
            data[body_end + 3],
        ]);
        if crc32([&kind, body]) != stored {
            return Err(Error::Corrupt("chunk CRC mismatch"));
        }
        pos = crc_end;
        if seen_idat && &kind != b"IDAT" {
            idat_done = true;
        }
        match &kind {
            b"IHDR" => {
                if header.is_some() || pos != 8 + 12 + 13 {
                    return Err(Error::Corrupt("misplaced IHDR"));
                }
                let h = parse_ihdr(body)?;
                let raw = raw_size(&h)?;
                if raw > MAX_RAW || (h.width as u64) * (h.height as u64) * 3 > MAX_RAW {
                    return Err(Error::Unsupported("image too large"));
                }
                header = Some(h);
            }
            _ if header.is_none() => return Err(Error::Corrupt("missing IHDR")),
            b"PLTE" => {
                if seen_idat {
                    return Err(Error::Corrupt("PLTE after IDAT"));
                }
                if body.is_empty() || !body.len().is_multiple_of(3) || body.len() > 768 {
                    return Err(Error::Corrupt("invalid PLTE length"));
                }
                plte = Some(body);
            }
            b"tRNS" => {
                if !seen_idat {
                    trns = Some(body);
                }
            }
            b"IDAT" => {
                if idat_done {
                    return Err(Error::Corrupt("IDAT chunks are not contiguous"));
                }
                seen_idat = true;
                idat.extend_from_slice(body);
            }
            b"IEND" => {
                seen_iend = true;
                break;
            }
            // Bit 5 of the first byte clear marks a critical chunk, which a
            // decoder must understand to read the image.
            _ if kind[0].is_ascii_uppercase() => {
                return Err(Error::Unsupported("unknown critical PNG chunk"));
            }
            _ => {}
        }
    }
    let h = header.ok_or(Error::Corrupt("missing IHDR"))?;
    if !seen_idat {
        return Err(Error::Corrupt("missing IDAT"));
    }
    if !seen_iend {
        return Err(Error::Corrupt("missing IEND"));
    }

    let mut pal = Palette {
        lut: [BLACK; 256],
        len: 0,
        key: None,
    };
    let be = |t: &[u8], i: usize| u16::from(t[i]) << 8 | u16::from(t[i + 1]);
    pal.key = match (h.ctype, trns) {
        (0, Some(t)) if t.len() == 2 => Some([be(t, 0); 3]),
        (2, Some(t)) if t.len() == 6 => Some([be(t, 0), be(t, 2), be(t, 4)]),
        _ => None,
    };
    if h.ctype == 3 {
        let p = plte.ok_or(Error::Corrupt("missing PLTE"))?;
        pal.len = p.len() / 3;
        for (i, c) in p.chunks_exact(3).enumerate() {
            let alpha = trns.and_then(|t| t.get(i)).copied().unwrap_or(255);
            pal.lut[i] = Rgb {
                r: composite8(c[0], alpha),
                g: composite8(c[1], alpha),
                b: composite8(c[2], alpha),
            };
        }
    }

    let expected = raw_size(&h)? as usize;
    let mut raw = zlib_decompress(&idat, expected)?;
    drop(idat);
    if raw.len() != expected {
        return Err(Error::Corrupt("inflated data is shorter than expected"));
    }

    let bpp = h.bits_per_pixel().div_ceil(8);
    let zeros = vec![0u8; h.row_bytes(h.width)];
    let mut pixels = vec![BLACK; h.width * h.height];
    let mut offset = 0;
    let mut scratch: Vec<Rgb> = Vec::new();
    for (x0, y0, dx, dy, pw, ph) in passes(&h) {
        let row_bytes = h.row_bytes(pw);
        let stride = row_bytes + 1;
        let end = offset + stride * ph;
        let block = &mut raw[offset..end];
        unfilter(block, row_bytes, ph, bpp, &zeros)?;
        for py in 0..ph {
            let src = &block[py * stride + 1..(py + 1) * stride];
            let y = y0 + py * dy;
            if dx == 1 {
                let row = &mut pixels[y * h.width..(y + 1) * h.width];
                expand_row(&h, &pal, src, row)?;
            } else {
                scratch.clear();
                scratch.resize(pw, BLACK);
                expand_row(&h, &pal, src, &mut scratch)?;
                for (px, &c) in scratch.iter().enumerate() {
                    pixels[y * h.width + x0 + px * dx] = c;
                }
            }
        }
        offset = end;
    }
    Ok(Image {
        width: h.width as u32,
        height: h.height as u32,
        pixels,
    })
}

/// Total filtered byte count, summed over the Adam7 passes when interlaced.
fn raw_size(h: &Header) -> Result<u64, Error> {
    let mut total = 0u64;
    for (_, _, _, _, pw, ph) in passes(h) {
        let row = (pw as u64 * h.bits_per_pixel() as u64).div_ceil(8) + 1;
        total = total.saturating_add(row.saturating_mul(ph as u64));
    }
    Ok(total)
}
