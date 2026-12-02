//! zlib/DEFLATE decoder (RFC 1950, RFC 1951).

use crate::Error;

const FAST_BITS: u32 = 9;
const MAX_BITS: usize = 15;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// LSB-first bit reader with a 64-bit buffer. Reads past the end of input
/// yield zero bits, and consuming them is reported as an error.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    nbits: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits {
            data,
            pos: 0,
            buf: 0,
            nbits: 0,
        }
    }

    #[inline(always)]
    fn refill(&mut self) {
        if let Some(chunk) = self.data.get(self.pos..self.pos + 8) {
            let mut b = [0u8; 8];
            b.copy_from_slice(chunk);
            self.buf |= u64::from_le_bytes(b) << self.nbits;
            self.pos += ((63 - self.nbits) >> 3) as usize;
            self.nbits |= 56;
        } else {
            while self.nbits <= 56 {
                let Some(&byte) = self.data.get(self.pos) else {
                    break;
                };
                self.buf |= u64::from(byte) << self.nbits;
                self.pos += 1;
                self.nbits += 8;
            }
        }
    }

    #[inline(always)]
    fn consume(&mut self, n: u32) -> Result<(), Error> {
        if n > self.nbits {
            return Err(Error::Corrupt("unexpected end of deflate stream"));
        }
        self.buf >>= n;
        self.nbits -= n;
        Ok(())
    }

    /// Reads `n` (at most 32) bits. The caller must have refilled first.
    #[inline(always)]
    fn take(&mut self, n: u32) -> Result<u32, Error> {
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.consume(n)?;
        Ok(v)
    }

    /// Discards bits up to the next byte boundary and returns the position of
    /// the next unread input byte.
    fn align(&mut self) -> usize {
        let whole = (self.nbits / 8) as usize;
        let at = self.pos - whole;
        self.buf = 0;
        self.nbits = 0;
        self.pos = at;
        at
    }
}

/// Canonical Huffman decoder: a 9-bit direct table plus a bit-by-bit
/// canonical fallback for longer codes.
struct Huffman {
    /// `(symbol << 4) | length`, or 0 when the code is longer than the table.
    fast: [u16; 1 << FAST_BITS],
    count: [u16; MAX_BITS + 1],
    symbols: [u16; 288],
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut h = Huffman {
            fast: [0; 1 << FAST_BITS],
            count: [0; MAX_BITS + 1],
            symbols: [0; 288],
        };
        if lengths.len() > 288 {
            return Err(Error::Corrupt("too many huffman symbols"));
        }
        for &l in lengths {
            h.count[usize::from(l)] += 1;
        }
        h.count[0] = 0;
        let mut left: i32 = 1;
        for len in 1..=MAX_BITS {
            left = (left << 1) - i32::from(h.count[len]);
            if left < 0 {
                return Err(Error::Corrupt("oversubscribed huffman code"));
            }
        }
        let mut offs = [0u16; MAX_BITS + 2];
        let mut next_code = [0u32; MAX_BITS + 2];
        let mut code = 0u32;
        for len in 1..=MAX_BITS {
            offs[len + 1] = offs[len] + h.count[len];
            code = (code + u32::from(h.count[len - 1])) << 1;
            next_code[len] = code;
        }
        for (sym, &l) in lengths.iter().enumerate() {
            let len = usize::from(l);
            if len == 0 {
                continue;
            }
            h.symbols[usize::from(offs[len])] = sym as u16;
            offs[len] += 1;
            let c = next_code[len];
            next_code[len] += 1;
            if len as u32 <= FAST_BITS {
                let rev = (c.reverse_bits() >> (32 - len)) as usize;
                let entry = ((sym as u16) << 4) | len as u16;
                let mut i = rev;
                while i < (1 << FAST_BITS) {
                    h.fast[i] = entry;
                    i += 1 << len;
                }
            }
        }
        Ok(h)
    }

    /// Decodes one symbol from the peeked bits, returning `(symbol, length)`.
    #[inline(always)]
    fn decode(&self, bits: u64) -> Result<(usize, u32), Error> {
        let e = self.fast[(bits & ((1 << FAST_BITS) - 1)) as usize];
        if e != 0 {
            return Ok((usize::from(e >> 4), u32::from(e & 15)));
        }
        self.decode_slow(bits)
    }

    #[cold]
    fn decode_slow(&self, bits: u64) -> Result<(usize, u32), Error> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=MAX_BITS {
            code |= ((bits >> (len - 1)) & 1) as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                let i = (index + (code - first)) as usize;
                return match self.symbols.get(i) {
                    Some(&s) => Ok((usize::from(s), len as u32)),
                    None => Err(Error::Corrupt("invalid huffman code")),
                };
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::Corrupt("invalid huffman code"))
    }
}

/// Decompresses a zlib stream. The Adler-32 trailer is not verified.
///
/// `max_len` is a hard cap on the output size. Output that would exceed it
/// is reported as corrupt.
pub(crate) fn zlib_decompress(data: &[u8], max_len: usize) -> Result<Vec<u8>, Error> {
    let (&cmf, &flg) = match data {
        [a, b, ..] => (a, b),
        _ => return Err(Error::Corrupt("zlib stream too short")),
    };
    if cmf & 0x0f != 8 {
        return Err(Error::Corrupt("zlib method is not deflate"));
    }
    if cmf >> 4 > 7 {
        return Err(Error::Corrupt("zlib window too large"));
    }
    if (u32::from(cmf) * 256 + u32::from(flg)) % 31 != 0 {
        return Err(Error::Corrupt("zlib header check failed"));
    }
    if flg & 0x20 != 0 {
        return Err(Error::Corrupt("zlib preset dictionary not supported"));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(max_len)
        .map_err(|_| Error::Corrupt("cannot allocate inflate output"))?;
    let mut br = Bits::new(&data[2..]);
    loop {
        br.refill();
        let last = br.take(1)? == 1;
        match br.take(2)? {
            0 => stored(&mut br, &mut out, max_len)?,
            1 => {
                let (lit, dist) = fixed_tables()?;
                codes(&mut br, &mut out, &lit, &dist, max_len)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut br)?;
                codes(&mut br, &mut out, &lit, &dist, max_len)?;
            }
            _ => return Err(Error::Corrupt("invalid deflate block type")),
        }
        if last {
            let at = 2 + br.align();
            let trailer = data
                .get(at..at + 4)
                .ok_or(Error::Corrupt("missing zlib checksum"))?;
            if u32::from_be_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]) != adler32(&out)
            {
                return Err(Error::Corrupt("zlib checksum mismatch"));
            }
            return Ok(out);
        }
    }
}

/// Adler-32 (RFC 1950). The sums are reduced every 5552 bytes, the most that
/// cannot overflow a `u32`. Each 16-byte block adds its bytes to `b` with
/// weights 16 down to 1 in one step, which breaks the byte-to-byte
/// dependency and lets the compiler vectorize the loop.
pub(crate) fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        const WEIGHTS: [u32; 16] = [16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1];
        let mut blocks = chunk.chunks_exact(16);
        for block in &mut blocks {
            let block: &[u8; 16] = block.try_into().unwrap_or(&[0; 16]);
            let (mut sum, mut weighted) = (0u32, 0u32);
            for i in 0..16 {
                sum += u32::from(block[i]);
                weighted += WEIGHTS[i] * u32::from(block[i]);
            }
            b += 16 * a + weighted;
            a += sum;
        }
        for &v in blocks.remainder() {
            a += u32::from(v);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn stored(br: &mut Bits, out: &mut Vec<u8>, max_len: usize) -> Result<(), Error> {
    let at = br.align();
    let hdr = br
        .data
        .get(at..at + 4)
        .ok_or(Error::Corrupt("truncated stored block"))?;
    let len = usize::from(u16::from_le_bytes([hdr[0], hdr[1]]));
    let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
    if nlen != !(len as u16) {
        return Err(Error::Corrupt("stored block length mismatch"));
    }
    let body = br
        .data
        .get(at + 4..at + 4 + len)
        .ok_or(Error::Corrupt("truncated stored block"))?;
    if body.len() > max_len - out.len() {
        return Err(over_cap());
    }
    out.extend_from_slice(body);
    br.pos = at + 4 + len;
    Ok(())
}

fn fixed_tables() -> Result<(Huffman, Huffman), Error> {
    let mut l = [8u8; 288];
    l[144..256].fill(9);
    l[256..280].fill(7);
    Ok((Huffman::new(&l)?, Huffman::new(&[5u8; 30])?))
}

fn dynamic_tables(br: &mut Bits) -> Result<(Huffman, Huffman), Error> {
    br.refill();
    let hlit = br.take(5)? as usize + 257;
    let hdist = br.take(5)? as usize + 1;
    let hclen = br.take(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(Error::Corrupt("too many deflate codes"));
    }
    let mut cl = [0u8; 19];
    for &slot in CL_ORDER.iter().take(hclen) {
        br.refill();
        cl[slot] = br.take(3)? as u8;
    }
    let clh = Huffman::new(&cl)?;
    let mut lengths = [0u8; 286 + 30];
    let total = hlit + hdist;
    let mut i = 0;
    while i < total {
        br.refill();
        let (sym, n) = clh.decode(br.buf)?;
        br.consume(n)?;
        let (val, rep) = match sym {
            0..=15 => (sym as u8, 1),
            16 => {
                let prev = if i > 0 {
                    lengths[i - 1]
                } else {
                    return Err(Error::Corrupt("repeat with no previous length"));
                };
                (prev, 3 + br.take(2)? as usize)
            }
            17 => (0, 3 + br.take(3)? as usize),
            _ => (0, 11 + br.take(7)? as usize),
        };
        if i + rep > total {
            return Err(Error::Corrupt("code length repeat overflow"));
        }
        lengths[i..i + rep].fill(val);
        i += rep;
    }
    if lengths[256] == 0 {
        return Err(Error::Corrupt("missing end-of-block code"));
    }
    Ok((
        Huffman::new(&lengths[..hlit])?,
        Huffman::new(&lengths[hlit..total])?,
    ))
}

fn over_cap() -> Error {
    Error::Corrupt("inflate output exceeds expected size")
}

fn codes(
    br: &mut Bits,
    out: &mut Vec<u8>,
    lit: &Huffman,
    dist: &Huffman,
    max_len: usize,
) -> Result<(), Error> {
    loop {
        br.refill();
        let (sym, n) = lit.decode(br.buf)?;
        br.consume(n)?;
        if sym < 256 {
            if out.len() >= max_len {
                return Err(over_cap());
            }
            out.push(sym as u8);
            continue;
        }
        if sym == 256 {
            return Ok(());
        }
        let li = sym - 257;
        let (Some(&base), Some(&extra)) = (LEN_BASE.get(li), LEN_EXTRA.get(li)) else {
            return Err(Error::Corrupt("invalid length symbol"));
        };
        let len = usize::from(base) + br.take(u32::from(extra))? as usize;
        let (dsym, n) = dist.decode(br.buf)?;
        br.consume(n)?;
        let (Some(&dbase), Some(&dextra)) = (DIST_BASE.get(dsym), DIST_EXTRA.get(dsym)) else {
            return Err(Error::Corrupt("invalid distance symbol"));
        };
        let d = usize::from(dbase) + br.take(u32::from(dextra))? as usize;
        if len > max_len - out.len() {
            return Err(over_cap());
        }
        if d > out.len() {
            return Err(Error::Corrupt("distance beyond start of output"));
        }
        copy_match(out, d, len);
    }
}

#[inline(always)]
fn copy_match(out: &mut Vec<u8>, d: usize, len: usize) {
    let start = out.len() - d;
    if d >= len {
        out.extend_from_within(start..start + len);
    } else if d == 1 {
        let b = out[start];
        out.resize(out.len() + len, b);
    } else {
        let mut left = len;
        let mut chunk = d;
        while left > 0 {
            let n = chunk.min(left);
            out.extend_from_within(start..start + n);
            left -= n;
            chunk *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_fixed_dynamic_match_payload() {
        let want = std::fs::read("tests/fixtures/zlib-payload.raw").unwrap();
        for f in ["stored", "fixed", "dynamic"] {
            let z = std::fs::read(format!("tests/fixtures/zlib-{f}.bin")).unwrap();
            assert_eq!(zlib_decompress(&z, want.len()).unwrap(), want, "{f}");
        }
    }

    #[test]
    fn truncated_stream_errors() {
        let want = std::fs::read("tests/fixtures/zlib-payload.raw").unwrap();
        let z = std::fs::read("tests/fixtures/zlib-dynamic.bin").unwrap();
        for cut in [0, 1, 2, 10, z.len() / 2, z.len() - 5] {
            assert!(zlib_decompress(&z[..cut], want.len()).is_err());
        }
    }

    #[test]
    fn output_over_cap_errors() {
        let want = std::fs::read("tests/fixtures/zlib-payload.raw").unwrap();
        for f in ["stored", "fixed", "dynamic"] {
            let z = std::fs::read(format!("tests/fixtures/zlib-{f}.bin")).unwrap();
            assert!(zlib_decompress(&z, want.len() - 1).is_err(), "{f}");
        }
    }

    #[test]
    fn bad_checksum_errors() {
        let want = std::fs::read("tests/fixtures/zlib-payload.raw").unwrap();
        for f in ["stored", "fixed", "dynamic"] {
            let z = std::fs::read(format!("tests/fixtures/zlib-{f}.bin")).unwrap();
            let mut bad = z.clone();
            *bad.last_mut().unwrap() ^= 1;
            assert!(matches!(
                zlib_decompress(&bad, want.len()),
                Err(Error::Corrupt("zlib checksum mismatch"))
            ));
            assert!(matches!(
                zlib_decompress(&z[..z.len() - 1], want.len()),
                Err(Error::Corrupt("missing zlib checksum"))
            ));
        }
    }

    #[test]
    fn adler32_matches_rfc_example() {
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
        let mut seed = 7u32;
        let mut data: Vec<u8> = (0..100_003)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        data[..20_000].fill(0xff);
        let (mut a, mut b) = (1u64, 0u64);
        for &v in &data {
            a = (a + u64::from(v)) % 65521;
            b = (b + a) % 65521;
        }
        assert_eq!(adler32(&data), (b << 16 | a) as u32);
    }

    #[test]
    fn bad_header_errors() {
        assert!(matches!(
            zlib_decompress(&[0x78, 0x9d, 0, 0], 0),
            Err(Error::Corrupt(_))
        ));
    }

    #[test]
    fn hostile_input_never_panics() {
        let z = std::fs::read("tests/fixtures/zlib-dynamic.bin").unwrap();
        let mut seed = 0x1234_5678u32;
        for i in 0..2000 {
            let mut m = z.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let at = 2 + (seed >> 8) as usize % (m.len() - 2);
                m[at] ^= 1 << (seed & 7);
            }
            let _ = zlib_decompress(&m, 1 << 20);
            let _ = zlib_decompress(&m[..i % m.len()], 1 << 20);
        }
    }
}
