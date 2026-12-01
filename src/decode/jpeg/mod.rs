//! Baseline and progressive JPEG decoding with libjpeg-style scaled output.
//!
//! Decoding runs in three stages: entropy decoding produces coefficient
//! blocks, `Component::put_block` runs the (possibly reduced) IDCT into a
//! per-component sample plane, and `Frame::finish` upsamples chroma and
//! converts to RGB. Baseline scans run the IDCT as each block arrives.
//! Progressive scans add to coefficients buffered per component, and the IDCT
//! runs once after the last scan (see `progressive`).

mod huffman;
mod idct;
mod progressive;

use super::MAX_RAW;
use crate::{Error, Image, Rgb};
use huffman::{BitReader, HuffTable};

/// Largest full-resolution image accepted, in pixels, at any scale.
const MAX_PIXELS: u64 = 1 << 28;

/// Largest combined size of the coefficient buffers and sample planes, in
/// bytes. A progressive frame keeps every coefficient until the last scan.
const MAX_WORK: u64 = MAX_RAW;

/// A zeroed buffer of `len` elements, or an error when allocation fails.
fn zeroed<T: Copy + Default>(len: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| Error::Unsupported("image needs too much memory"))?;
    v.resize(len, T::default());
    Ok(v)
}

/// Zigzag index to natural (row-major) index, padded like libjpeg so a
/// corrupt run length lands on the last coefficient instead of overflowing.
const ZIGZAG: [u8; 80] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    63, 63, 63, 63, 63, 63,
];

const SOI: u8 = 0xd8;
const EOI: u8 = 0xd9;
const SOS: u8 = 0xda;

/// Walks the marker segments of a JPEG file.
struct Markers<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Markers<'a> {
    fn new(data: &'a [u8]) -> Result<Markers<'a>, Error> {
        if data.len() < 2 || data[0] != 0xff || data[1] != SOI {
            return Err(Error::Corrupt("missing JPEG SOI marker"));
        }
        Ok(Markers { data, pos: 2 })
    }

    /// Returns the next marker and its segment body, or `None` at the end
    /// of the data. Bytes between segments that are not markers are skipped,
    /// as libjpeg does.
    fn next(&mut self) -> Result<Option<(u8, &'a [u8])>, Error> {
        let d = self.data;
        loop {
            while self.pos < d.len() && d[self.pos] != 0xff {
                self.pos += 1;
            }
            while self.pos < d.len() && d[self.pos] == 0xff {
                self.pos += 1;
            }
            let Some(&marker) = d.get(self.pos) else {
                return Ok(None);
            };
            self.pos += 1;
            match marker {
                0x00 => continue,
                0x01 | 0xd0..=0xd7 | SOI | EOI => return Ok(Some((marker, &[]))),
                _ => {}
            }
            let len = d
                .get(self.pos..self.pos + 2)
                .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
                .ok_or(Error::Corrupt("truncated marker segment"))?;
            if len < 2 {
                return Err(Error::Corrupt("invalid marker segment length"));
            }
            let body = d
                .get(self.pos + 2..self.pos + len)
                .ok_or(Error::Corrupt("marker segment runs past end of file"))?;
            self.pos += len;
            return Ok(Some((marker, body)));
        }
    }
}

/// Maps an unsupported SOF marker to its error, or `None` for a supported
/// or non-SOF marker.
fn unsupported_sof(marker: u8) -> Option<Error> {
    match marker {
        0xc3 => Some(Error::Unsupported("lossless JPEG")),
        0xc5..=0xc7 => Some(Error::Unsupported("hierarchical JPEG")),
        0xc9..=0xcb | 0xcd..=0xcf => Some(Error::Unsupported("arithmetic-coded JPEG")),
        _ => None,
    }
}

fn is_sof(marker: u8) -> bool {
    matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
}

/// Reads width and height from an SOF body.
fn sof_size(body: &[u8]) -> Result<(u32, u32), Error> {
    if body.len() < 6 {
        return Err(Error::Corrupt("truncated SOF segment"));
    }
    let h = u32::from(u16::from_be_bytes([body[1], body[2]]));
    let w = u32::from(u16::from_be_bytes([body[3], body[4]]));
    if w == 0 || h == 0 {
        return Err(Error::Corrupt("zero image dimension"));
    }
    Ok((w, h))
}

/// Reads the image dimensions, parsing only the segments before SOF.
pub fn jpeg_size(data: &[u8]) -> Result<(u32, u32), Error> {
    let mut markers = Markers::new(data)?;
    while let Some((marker, body)) = markers.next()? {
        if is_sof(marker) {
            return sof_size(body);
        }
        if marker == SOS || marker == EOI {
            break;
        }
    }
    Err(Error::Corrupt("missing SOF marker"))
}

/// One image component and its decoded sample plane.
struct Component {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Quantization table, latched at the component's first scan as libjpeg
    /// does.
    quant: Option<[u16; 64]>,
    /// IDCT output size: 8, 4, 2 or 1 samples per block side.
    ss: usize,
    /// Blocks decoded by a non-interleaved scan of this component.
    scan_bw: usize,
    scan_bh: usize,
    /// Sample plane covering whole MCUs.
    plane: Vec<u8>,
    stride: usize,
    /// Replication factors from plane samples to output pixels.
    rx: usize,
    ry: usize,
    dc_pred: i32,
    scanned: bool,
    /// Buffered coefficients of a progressive image, `coef_len` per block,
    /// for the padded block grid `blocks_w` blocks wide. `coef_len` is 1
    /// when the IDCT reads only the DC coefficient. Empty for baseline.
    coefs: Vec<i16>,
    coef_len: usize,
    blocks_w: usize,
    /// Successive approximation bit position of each coefficient after the
    /// scans so far, in zigzag order, or -1 before its first scan.
    coef_bits: [i8; 64],
}

impl Component {
    /// Runs the IDCT for block (`bx`, `by`) into the sample plane.
    fn put_block(&mut self, bx: usize, by: usize, coef: &[i16; 64]) {
        let quant = self.quant.as_ref().unwrap_or(&[0; 64]);
        let start = by * self.ss * self.stride + bx * self.ss;
        idct::idct(self.ss, coef, quant, &mut self.plane[start..], self.stride);
    }
}

/// Frame header data plus the decoded planes.
struct Frame {
    width: usize,
    height: usize,
    comps: Vec<Component>,
    mcus_x: usize,
    mcus_y: usize,
    /// Output pixels per image pixel, as a divisor.
    scale: usize,
    progressive: bool,
}

impl Frame {
    fn new(body: &[u8], scale: usize, progressive: bool) -> Result<Frame, Error> {
        let (w, h) = sof_size(body)?;
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(Error::Unsupported("image too large"));
        }
        match body[0] {
            8 => {}
            12 => return Err(Error::Unsupported("12-bit JPEG")),
            _ => return Err(Error::Corrupt("invalid sample precision")),
        }
        let n = usize::from(body[5]);
        match n {
            1 | 3 => {}
            2 => return Err(Error::Unsupported("2-component JPEG")),
            4 => return Err(Error::Unsupported("4-component (CMYK) JPEG")),
            _ => return Err(Error::Corrupt("invalid component count")),
        }
        if body.len() != 6 + 3 * n {
            return Err(Error::Corrupt("invalid SOF length"));
        }
        let out_w = u64::from(w).div_ceil(scale as u64);
        let out_h = u64::from(h).div_ceil(scale as u64);
        if out_w * out_h * 3 > MAX_RAW {
            return Err(Error::Unsupported("image too large"));
        }
        let mut specs: Vec<(u8, usize, usize, usize)> = Vec::with_capacity(n);
        for c in body[6..].chunks_exact(3) {
            let (hs, vs) = (usize::from(c[1] >> 4), usize::from(c[1] & 15));
            if !(1..=4).contains(&hs) || !(1..=4).contains(&vs) {
                return Err(Error::Corrupt("invalid sampling factor"));
            }
            if c[2] > 3 {
                return Err(Error::Corrupt("invalid quantization table id"));
            }
            if specs.iter().any(|&(id, ..)| id == c[0]) {
                return Err(Error::Corrupt("duplicate component id"));
            }
            specs.push((c[0], hs, vs, usize::from(c[2])));
        }
        let hmax = specs.iter().map(|s| s.1).max().unwrap_or(1);
        let vmax = specs.iter().map(|s| s.2).max().unwrap_or(1);
        let (wu, hu) = (w as usize, h as usize);
        let mcus_x = wu.div_ceil(8 * hmax);
        let mcus_y = hu.div_ceil(8 * vmax);
        let min_ss = 8 / scale;
        let mut comps = Vec::with_capacity(n);
        let mut work = 0u64;
        for (id, hs, vs, tq) in specs {
            // libjpeg-turbo's jdmaster.c picks a larger IDCT for subsampled
            // components so they need less upsampling.
            let mut ss = min_ss;
            while ss < 8
                && (hmax * min_ss).is_multiple_of(hs * ss * 2)
                && (vmax * min_ss).is_multiple_of(vs * ss * 2)
            {
                ss *= 2;
            }
            if !(hmax * min_ss).is_multiple_of(hs * ss) || !(vmax * min_ss).is_multiple_of(vs * ss)
            {
                return Err(Error::Unsupported("fractional chroma subsampling"));
            }
            let stride = mcus_x * hs * ss;
            let (blocks_w, coef_len) = (mcus_x * hs, if ss == 1 { 1 } else { 64 });
            let coef_count = if progressive {
                blocks_w * mcus_y * vs * coef_len
            } else {
                0
            };
            let plane_len = stride * mcus_y * vs * ss;
            // Every buffer so far plus this component's must fit the budget
            // before anything for this component is allocated.
            work += 2 * coef_count as u64 + plane_len as u64;
            if work > MAX_WORK {
                return Err(Error::Unsupported("image needs too much memory"));
            }
            let coefs = zeroed(coef_count)?;
            comps.push(Component {
                id,
                h: hs,
                v: vs,
                tq,
                quant: None,
                ss,
                scan_bw: (wu * hs).div_ceil(hmax).div_ceil(8),
                scan_bh: (hu * vs).div_ceil(vmax).div_ceil(8),
                plane: zeroed(plane_len)?,
                stride,
                rx: hmax * min_ss / (hs * ss),
                ry: vmax * min_ss / (vs * ss),
                dc_pred: 0,
                scanned: false,
                coefs,
                coef_len,
                blocks_w,
                coef_bits: [-1; 64],
            });
        }
        Ok(Frame {
            width: wu,
            height: hu,
            comps,
            mcus_x,
            mcus_y,
            scale,
            progressive,
        })
    }

    /// Upsamples by replication and converts to RGB, cropping to the scaled
    /// image size.
    fn finish(&self, rgb: bool) -> Image {
        let ow = self.width.div_ceil(self.scale);
        let oh = self.height.div_ceil(self.scale);
        let mut pixels = Vec::with_capacity(ow * oh);
        let mut rows = vec![vec![0u8; ow]; self.comps.len()];
        for y in 0..oh {
            for (c, row) in self.comps.iter().zip(rows.iter_mut()) {
                let src = &c.plane[(y / c.ry) * c.stride..];
                if c.rx == 1 {
                    row.copy_from_slice(&src[..ow]);
                } else {
                    for (dst, &s) in row.chunks_mut(c.rx).zip(src) {
                        dst.fill(s);
                    }
                }
            }
            match rows.as_slice() {
                [g] => pixels.extend(g.iter().map(|&v| Rgb { r: v, g: v, b: v })),
                [a, b, c] if rgb => {
                    pixels.extend(a.iter().zip(b).zip(c).map(|((&r, &g), &b)| Rgb { r, g, b }))
                }
                [ys, cbs, crs] => pixels.extend(
                    ys.iter()
                        .zip(cbs)
                        .zip(crs)
                        .map(|((&y, &cb), &cr)| ycc_to_rgb(y, cb, cr)),
                ),
                _ => unreachable!("component count is validated"),
            }
        }
        Image {
            width: ow as u32,
            height: oh as u32,
            pixels,
        }
    }
}

/// Fixed-point YCbCr to RGB conversion tables from libjpeg's jdcolor.c.
struct ColorTables {
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

static COLOR: ColorTables = {
    const ONE_HALF: i32 = 1 << 15;
    let mut t = ColorTables {
        cr_r: [0; 256],
        cb_b: [0; 256],
        cr_g: [0; 256],
        cb_g: [0; 256],
    };
    let mut i = 0;
    while i < 256 {
        let x = i as i32 - 128;
        t.cr_r[i] = (91881 * x + ONE_HALF) >> 16;
        t.cb_b[i] = (116130 * x + ONE_HALF) >> 16;
        t.cr_g[i] = -46802 * x;
        t.cb_g[i] = -22554 * x + ONE_HALF;
        i += 1;
    }
    t
};

#[inline]
fn ycc_to_rgb(y: u8, cb: u8, cr: u8) -> Rgb {
    let (y, cb, cr) = (i32::from(y), usize::from(cb), usize::from(cr));
    let t = &COLOR;
    Rgb {
        r: (y + t.cr_r[cr]).clamp(0, 255) as u8,
        g: (y + ((t.cb_g[cb] + t.cr_g[cr]) >> 16)).clamp(0, 255) as u8,
        b: (y + t.cb_b[cb]).clamp(0, 255) as u8,
    }
}

/// Decoder state carried between marker segments.
struct Decoder {
    quant: [Option<[u16; 64]>; 4],
    dc: [Option<Box<HuffTable>>; 4],
    ac: [Option<Box<HuffTable>>; 4],
    restart_interval: usize,
    adobe_transform: Option<u8>,
    jfif: bool,
}

impl Decoder {
    fn dqt(&mut self, mut body: &[u8]) -> Result<(), Error> {
        while let [pq_tq, rest @ ..] = body {
            let (pq, tq) = (pq_tq >> 4, usize::from(pq_tq & 15));
            if pq > 1 || tq > 3 {
                return Err(Error::Corrupt("invalid DQT table"));
            }
            let size = if pq == 0 { 64 } else { 128 };
            let vals = rest
                .get(..size)
                .ok_or(Error::Corrupt("truncated DQT segment"))?;
            let mut q = [0u16; 64];
            for k in 0..64 {
                let v = if pq == 0 {
                    u16::from(vals[k])
                } else {
                    u16::from_be_bytes([vals[2 * k], vals[2 * k + 1]])
                };
                q[usize::from(ZIGZAG[k])] = v;
            }
            self.quant[tq] = Some(q);
            body = &rest[size..];
        }
        Ok(())
    }

    fn dht(&mut self, mut body: &[u8]) -> Result<(), Error> {
        while let [tc_th, rest @ ..] = body {
            let (tc, th) = (tc_th >> 4, usize::from(tc_th & 15));
            if tc > 1 || th > 3 {
                return Err(Error::Corrupt("invalid DHT table"));
            }
            let counts: &[u8; 16] = rest
                .get(..16)
                .and_then(|c| c.try_into().ok())
                .ok_or(Error::Corrupt("truncated DHT segment"))?;
            let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
            if total > 256 {
                return Err(Error::Corrupt("invalid Huffman table size"));
            }
            let values = rest
                .get(16..16 + total)
                .ok_or(Error::Corrupt("truncated DHT segment"))?;
            let table = Some(Box::new(HuffTable::new(counts, values)?));
            if tc == 0 {
                self.dc[th] = table;
            } else {
                self.ac[th] = table;
            }
            body = &rest[16 + total..];
        }
        Ok(())
    }

    fn app14(&mut self, body: &[u8]) {
        if body.len() >= 12 && body.starts_with(b"Adobe") {
            self.adobe_transform = Some(body[11]);
        }
    }

    /// True if the three components hold RGB rather than YCbCr, following
    /// libjpeg's `default_decompress_parms`.
    fn is_rgb(&self, frame: &Frame) -> bool {
        if self.jfif {
            return false;
        }
        if let Some(t) = self.adobe_transform {
            return t == 0;
        }
        let ids: Vec<u8> = frame.comps.iter().map(|c| c.id).collect();
        ids == [b'R', b'G', b'B']
    }
}

/// A component taking part in a baseline scan, with its Huffman tables.
struct ScanComp<'t> {
    index: usize,
    dc: &'t HuffTable,
    ac: &'t HuffTable,
}

/// A parsed SOS header. Each component carries the Huffman tables the scan
/// type needs, and `None` for a table it does not use.
struct Scan<'t> {
    comps: Vec<(usize, Option<&'t HuffTable>, Option<&'t HuffTable>)>,
    /// Spectral selection start and end, in zigzag order.
    ss: usize,
    se: usize,
    /// Successive approximation high and low bit positions.
    ah: u8,
    al: u8,
}

/// Parses an SOS header, checks its parameters and latches the quantization
/// tables of its components.
fn scan_header<'t>(body: &[u8], frame: &mut Frame, dec: &'t Decoder) -> Result<Scan<'t>, Error> {
    let ns = usize::from(
        *body
            .first()
            .ok_or(Error::Corrupt("truncated SOS segment"))?,
    );
    if ns == 0 || ns > frame.comps.len() || body.len() != 4 + 2 * ns {
        return Err(Error::Corrupt("invalid SOS segment"));
    }
    let tail = &body[1 + 2 * ns..];
    let mut scan = Scan {
        comps: Vec::with_capacity(ns),
        ss: usize::from(tail[0]),
        se: usize::from(tail[1]),
        ah: tail[2] >> 4,
        al: tail[2] & 15,
    };
    let mut ids = Vec::with_capacity(ns);
    for s in body[1..1 + 2 * ns].chunks_exact(2) {
        let index = frame
            .comps
            .iter()
            .position(|c| c.id == s[0])
            .ok_or(Error::Corrupt("scan references unknown component"))?;
        if ids.iter().any(|&(i, _)| i == index) {
            return Err(Error::Corrupt("component repeated in scan"));
        }
        ids.push((index, s[1]));
    }
    // Baseline scans ignore Ss, Se, Ah and Al, as libjpeg does.
    let (need_dc, need_ac) = if frame.progressive {
        let indices: Vec<usize> = ids.iter().map(|&(i, _)| i).collect();
        progressive::check_scan(frame, &indices, &scan)?;
        (scan.ss == 0 && scan.ah == 0, scan.ss != 0)
    } else {
        (true, true)
    };
    for (index, tables) in ids {
        let (td, ta) = (usize::from(tables >> 4), usize::from(tables & 15));
        let table = |set: &'t [Option<Box<HuffTable>>; 4], i: usize| {
            set.get(i)
                .and_then(|t| t.as_deref())
                .ok_or(Error::Corrupt("scan uses undefined Huffman table"))
        };
        let dc = if need_dc {
            Some(table(&dec.dc, td)?)
        } else {
            None
        };
        let ac = if need_ac {
            Some(table(&dec.ac, ta)?)
        } else {
            None
        };
        if dc.is_some_and(|t| t.max_symbol > 15) {
            return Err(Error::Corrupt("invalid DC Huffman table"));
        }
        let comp = &mut frame.comps[index];
        if comp.quant.is_none() {
            comp.quant =
                Some(dec.quant[comp.tq].ok_or(Error::Corrupt("undefined quantization table"))?);
        }
        comp.scanned = true;
        comp.dc_pred = 0;
        scan.comps.push((index, dc, ac));
    }
    Ok(scan)
}

/// Decodes one block's coefficients in natural order. When `dc_only` is set
/// the AC coefficients are parsed but not stored.
#[inline]
fn decode_block(
    r: &mut BitReader,
    sc: &ScanComp,
    pred: &mut i32,
    block: &mut [i16; 64],
    dc_only: bool,
) -> Result<(), Error> {
    let s = r.decode(sc.dc)?;
    *pred = pred.wrapping_add(r.receive_extend(u32::from(s)));
    block[0] = *pred as i16;
    let mut k = 1;
    while k < 64 {
        if let Some((run, v)) = r.fast_ac(sc.ac) {
            if v == 0 {
                if run != 15 {
                    break;
                }
                k += 16;
                continue;
            }
            k += run;
            if !dc_only {
                block[usize::from(ZIGZAG[k])] = v;
            }
            k += 1;
            continue;
        }
        let rs = r.decode(sc.ac)?;
        let (run, size) = (usize::from(rs >> 4), u32::from(rs & 15));
        if size == 0 {
            if run != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        let v = r.receive_extend(size);
        if !dc_only {
            block[usize::from(ZIGZAG[k])] = v as i16;
        }
        k += 1;
    }
    Ok(())
}

/// Receives the blocks of a scan in coding order.
trait ScanUnits {
    /// Decodes the block at (`bx`, `by`) of the scan's `slot`th component.
    fn block(&mut self, r: &mut BitReader, slot: usize, bx: usize, by: usize) -> Result<(), Error>;

    /// Resets the entropy decoder state after a restart marker.
    fn restart(&mut self);
}

/// The unit grid of one scan and the block layout of each unit.
struct ScanLayout {
    units_x: usize,
    units_y: usize,
    /// Blocks per unit of each scan component, as (horizontal, vertical).
    /// A single-component scan has one block per unit.
    blocks: Vec<(usize, usize)>,
}

impl ScanLayout {
    /// An interleaved scan visits whole MCUs, while a single-component scan
    /// visits that component's blocks one at a time.
    fn new(frame: &Frame, scan: impl ExactSizeIterator<Item = usize>) -> ScanLayout {
        if scan.len() == 1 {
            let c = &frame.comps[scan.into_iter().next().unwrap_or(0)];
            return ScanLayout {
                units_x: c.scan_bw,
                units_y: c.scan_bh,
                blocks: vec![(1, 1)],
            };
        }
        ScanLayout {
            units_x: frame.mcus_x,
            units_y: frame.mcus_y,
            blocks: scan.map(|i| (frame.comps[i].h, frame.comps[i].v)).collect(),
        }
    }
}

/// Walks the units of a scan starting at `pos`, handling restart markers,
/// and hands each block to `units`. Returns the offset of the marker that
/// follows the entropy-coded data.
fn walk_scan(
    data: &[u8],
    pos: usize,
    layout: &ScanLayout,
    restart_interval: usize,
    units: &mut impl ScanUnits,
) -> Result<usize, Error> {
    let mut r = BitReader::new(data, pos);
    let mut left = restart_interval;
    for my in 0..layout.units_y {
        for mx in 0..layout.units_x {
            if restart_interval > 0 {
                if left == 0 {
                    r.restart();
                    units.restart();
                    left = restart_interval;
                }
                left -= 1;
            }
            for (slot, &(h, v)) in layout.blocks.iter().enumerate() {
                for by in 0..v {
                    for bx in 0..h {
                        units.block(&mut r, slot, mx * h + bx, my * v + by)?;
                    }
                }
            }
        }
        if r.overrun() {
            return Err(Error::Corrupt("truncated JPEG scan data"));
        }
    }
    Ok(r.end_of_scan())
}

/// Decodes a baseline scan block by block straight into the sample planes.
struct BaselineScan<'f, 's, 't> {
    comps: &'f mut [Component],
    scan: &'s [ScanComp<'t>],
    block: [i16; 64],
}

impl ScanUnits for BaselineScan<'_, '_, '_> {
    #[inline]
    fn block(&mut self, r: &mut BitReader, slot: usize, bx: usize, by: usize) -> Result<(), Error> {
        let sc = &self.scan[slot];
        let comp = &mut self.comps[sc.index];
        let dc_only = comp.ss == 1;
        self.block.fill(0);
        decode_block(r, sc, &mut comp.dc_pred, &mut self.block, dc_only)?;
        comp.put_block(bx, by, &self.block);
        Ok(())
    }

    fn restart(&mut self) {
        for sc in self.scan {
            self.comps[sc.index].dc_pred = 0;
        }
    }
}

/// Decodes a baseline scan starting at `pos`. Returns the offset of the
/// marker that follows the entropy-coded data.
fn decode_scan(
    data: &[u8],
    pos: usize,
    frame: &mut Frame,
    scan: &Scan,
    restart_interval: usize,
) -> Result<usize, Error> {
    let scan = scan
        .comps
        .iter()
        .map(|&(index, dc, ac)| match (dc, ac) {
            (Some(dc), Some(ac)) => Ok(ScanComp { index, dc, ac }),
            _ => Err(Error::Corrupt("scan uses undefined Huffman table")),
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let scan = scan.as_slice();
    let layout = ScanLayout::new(frame, scan.iter().map(|sc| sc.index));
    let mut units = BaselineScan {
        comps: &mut frame.comps,
        scan,
        block: [0; 64],
    };
    walk_scan(data, pos, &layout, restart_interval, &mut units)
}

/// Decodes a baseline or progressive JPEG at 1/`scale` size, where `scale` is 1, 2, 4 or 8.
///
/// The output matches `djpeg -dct int -nosmooth -scale 1/scale`.
pub fn decode_jpeg(data: &[u8], scale: u8) -> Result<Image, Error> {
    if !matches!(scale, 1 | 2 | 4 | 8) {
        return Err(Error::Unsupported("JPEG scale must be 1, 2, 4 or 8"));
    }
    let mut markers = Markers::new(data)?;
    let mut dec = Decoder {
        quant: [None; 4],
        dc: [None, None, None, None],
        ac: [None, None, None, None],
        restart_interval: 0,
        adobe_transform: None,
        jfif: false,
    };
    let mut frame: Option<Frame> = None;
    while let Some((marker, body)) = markers.next()? {
        match marker {
            EOI => break,
            SOI => return Err(Error::Corrupt("unexpected SOI marker")),
            0xc0..=0xc2 => {
                if frame.is_some() {
                    return Err(Error::Corrupt("multiple SOF markers"));
                }
                frame = Some(Frame::new(body, usize::from(scale), marker == 0xc2)?);
            }
            0xc4 => dec.dht(body)?,
            0xdb => dec.dqt(body)?,
            0xdd => {
                let ri = body
                    .get(..2)
                    .ok_or(Error::Corrupt("truncated DRI segment"))?;
                dec.restart_interval = usize::from(u16::from_be_bytes([ri[0], ri[1]]));
            }
            0xe0 if body.starts_with(b"JFIF\0") => dec.jfif = true,
            0xee => dec.app14(body),
            SOS => {
                let f = frame.as_mut().ok_or(Error::Corrupt("SOS before SOF"))?;
                let scan = scan_header(body, f, &dec)?;
                let ri = dec.restart_interval;
                markers.pos = if f.progressive {
                    progressive::decode_scan(data, markers.pos, f, &scan, ri)?
                } else {
                    decode_scan(data, markers.pos, f, &scan, ri)?
                };
            }
            m => {
                if let Some(e) = unsupported_sof(m) {
                    return Err(e);
                }
            }
        }
    }
    let mut frame = frame.ok_or(Error::Corrupt("missing SOF marker"))?;
    if frame.comps.iter().any(|c| !c.scanned) {
        return Err(Error::Corrupt("component missing from scans"));
    }
    if frame.progressive {
        progressive::finish(&mut frame);
    }
    Ok(frame.finish(frame.comps.len() == 3 && dec.is_rgb(&frame)))
}
