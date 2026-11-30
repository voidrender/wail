//! Huffman tables and the entropy-coded bit reader.

use crate::Error;

/// Bits resolved by one table lookup. Longer codes take the slow path.
const LOOKUP_BITS: u32 = 9;

/// A canonical Huffman table from a DHT segment.
pub(super) struct HuffTable {
    /// Indexed by the next `LOOKUP_BITS` bits: `(length << 8) | symbol`, or 0
    /// when the code is longer than `LOOKUP_BITS`.
    lookup: [u16; 1 << LOOKUP_BITS],
    /// Largest code of each length, left-aligned to 16 bits, or -1 if none.
    maxcode: [i32; 18],
    /// `symbols` index of the first code of each length, minus that code.
    valoffset: [i32; 17],
    symbols: [u8; 256],
    /// AC fast path, indexed like `lookup`: `(value << 8) | (run << 4) |
    /// total_bits` when a code and its magnitude bits both fit in
    /// `LOOKUP_BITS` and the value fits in an `i8`, otherwise 0. A value of 0
    /// marks a symbol without magnitude bits (EOB or ZRL).
    fast_ac: [i16; 1 << LOOKUP_BITS],
    /// The largest symbol value, used to vet DC tables.
    pub(super) max_symbol: u8,
}

impl HuffTable {
    /// Builds a table from the 16 per-length counts and the symbol list.
    pub(super) fn new(counts: &[u8; 16], values: &[u8]) -> Result<HuffTable, Error> {
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total > 256 || total != values.len() {
            return Err(Error::Corrupt("invalid Huffman table size"));
        }
        let mut t = HuffTable {
            lookup: [0; 1 << LOOKUP_BITS],
            maxcode: [-1; 18],
            valoffset: [0; 17],
            symbols: [0; 256],
            fast_ac: [0; 1 << LOOKUP_BITS],
            max_symbol: values.iter().copied().max().unwrap_or(0),
        };
        t.symbols[..total].copy_from_slice(values);
        let mut code: u32 = 0;
        let mut k: usize = 0;
        for len in 1..=16u32 {
            let n = u32::from(counts[len as usize - 1]);
            if n > 0 {
                t.valoffset[len as usize] = k as i32 - code as i32;
                for _ in 0..n {
                    // libjpeg rejects tables that would use the all-ones
                    // code of any length, which also rules out overflow.
                    if code + 1 >= 1 << len {
                        return Err(Error::Corrupt("oversubscribed Huffman table"));
                    }
                    if len <= LOOKUP_BITS {
                        let shift = LOOKUP_BITS - len;
                        let entry = ((len as u16) << 8) | u16::from(values[k]);
                        let first = (code << shift) as usize;
                        t.lookup[first..first + (1 << shift)].fill(entry);
                    }
                    code += 1;
                    k += 1;
                }
                t.maxcode[len as usize] =
                    ((code - 1) << (16 - len)) as i32 | ((1 << (16 - len)) - 1);
            }
            code <<= 1;
        }
        t.maxcode[17] = i32::MAX;
        for (i, &entry) in t.lookup.iter().enumerate() {
            let (len, rs) = (u32::from(entry >> 8), entry as u8);
            let (run, size) = (i16::from(rs >> 4), u32::from(rs & 15));
            if entry == 0 || len + size > LOOKUP_BITS {
                continue;
            }
            if size == 0 {
                t.fast_ac[i] = (run << 4) | len as i16;
                continue;
            }
            let raw = (i as i32 >> (LOOKUP_BITS - len - size)) & ((1 << size) - 1);
            let v = extend(raw, size);
            if (-128..=127).contains(&v) {
                t.fast_ac[i] = ((v as i16) << 8) | (run << 4) | (len + size) as i16;
            }
        }
        Ok(t)
    }
}

/// Maps `n` raw magnitude bits to a signed value per JPEG's coding.
#[inline]
fn extend(v: i32, n: u32) -> i32 {
    if n == 0 {
        0
    } else if v < 1 << (n - 1) {
        v - (1 << n) + 1
    } else {
        v
    }
}

/// Reads bits MSB-first from entropy-coded data, removing stuffed zero bytes.
///
/// At a marker or at the end of the data it supplies zero bits, which is how
/// libjpeg handles a segment that ends early. Running past the end of the
/// data (as opposed to reaching a marker) is recorded so the caller can
/// report truncation.
pub(super) struct BitReader<'a> {
    data: &'a [u8],
    pub(super) pos: usize,
    /// Pending bits, left-aligned.
    buf: u64,
    bits: u32,
    /// Zero bits appended since the last restart because the data ran out
    /// or reached a marker. Padding always follows the real bits, so the
    /// reader has consumed padding exactly when `bits < pad`.
    pad: u32,
    /// True once a marker stopped the reader.
    at_marker: bool,
    /// Records padding consumed past the end of the file before a restart
    /// discarded the buffer.
    overrun: bool,
}

impl<'a> BitReader<'a> {
    pub(super) fn new(data: &'a [u8], pos: usize) -> BitReader<'a> {
        BitReader {
            data,
            pos,
            buf: 0,
            bits: 0,
            pad: 0,
            at_marker: false,
            overrun: false,
        }
    }

    #[inline]
    fn refill(&mut self) {
        // Fast path: copy whole bytes at once when none of them is 0xFF.
        if !self.at_marker
            && self.bits < 56
            && let Some(chunk) = self.data.get(self.pos..self.pos + 8)
        {
            let n = (63 - self.bits) / 8;
            let word = u64::from_be_bytes(chunk.try_into().unwrap_or([0; 8]));
            let keep = !0u64 << (64 - 8 * n);
            let inv = !word;
            let ff = inv.wrapping_sub(0x0101_0101_0101_0101) & !inv & 0x8080_8080_8080_8080;
            if ff & keep == 0 {
                self.buf |= (word & keep) >> self.bits;
                self.bits += 8 * n;
                self.pos += n as usize;
            }
        }
        while self.bits <= 56 {
            let mut byte = 0u8;
            let mut real = false;
            if !self.at_marker && self.pos < self.data.len() {
                let b = self.data[self.pos];
                if b != 0xff {
                    byte = b;
                    real = true;
                    self.pos += 1;
                } else {
                    match self.data.get(self.pos + 1) {
                        Some(0x00) => {
                            byte = 0xff;
                            real = true;
                            self.pos += 2;
                        }
                        Some(_) => self.at_marker = true,
                        // A lone 0xFF at the very end is truncation.
                        None => self.pos += 1,
                    }
                }
            }
            if !real {
                self.pad = self.pad.saturating_add(8);
            }
            self.buf |= u64::from(byte) << (56 - self.bits);
            self.bits += 8;
        }
    }

    #[inline]
    fn consume(&mut self, n: u32) {
        self.buf <<= n;
        self.bits -= n;
    }

    /// Reads `n` bits (0 to 16) as an unsigned value.
    #[inline]
    pub(super) fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.bits < n {
            self.refill();
        }
        let v = (self.buf >> (64 - n)) as u32;
        self.consume(n);
        v
    }

    /// Reads `n` bits and sign-extends them per JPEG's magnitude coding.
    #[inline]
    pub(super) fn receive_extend(&mut self, n: u32) -> i32 {
        extend(self.bits(n) as i32, n)
    }

    /// Decodes one Huffman symbol.
    #[inline]
    pub(super) fn decode(&mut self, t: &HuffTable) -> Result<u8, Error> {
        if self.bits < 16 {
            self.refill();
        }
        let entry = t.lookup[(self.buf >> (64 - LOOKUP_BITS)) as usize];
        if entry != 0 {
            self.consume(u32::from(entry >> 8));
            return Ok(entry as u8);
        }
        let code16 = (self.buf >> 48) as i32;
        let mut len = LOOKUP_BITS as usize + 1;
        while code16 > t.maxcode[len] {
            len += 1;
        }
        if len > 16 {
            return Err(Error::Corrupt("invalid Huffman code"));
        }
        let code = code16 >> (16 - len);
        self.consume(len as u32);
        let idx = (t.valoffset[len] + code) as usize;
        Ok(t.symbols[idx & 0xff])
    }

    /// Decodes one AC symbol and its value through the fast table, if the
    /// code is short enough. Returns `(run, value)`, where a value of 0 means
    /// EOB or ZRL.
    #[inline]
    pub(super) fn fast_ac(&mut self, t: &HuffTable) -> Option<(usize, i16)> {
        if self.bits < 16 {
            self.refill();
        }
        let f = t.fast_ac[(self.buf >> (64 - LOOKUP_BITS)) as usize];
        if f == 0 {
            return None;
        }
        self.consume((f & 15) as u32);
        Some((((f >> 4) & 15) as usize, f >> 8))
    }

    /// True if the reader has consumed padding beyond the end of the file.
    pub(super) fn overrun(&self) -> bool {
        self.overrun || (!self.at_marker && self.bits < self.pad)
    }

    /// Handles a restart marker: drops buffered bits, skips to the next
    /// marker and consumes it if it is RSTn.
    pub(super) fn restart(&mut self) {
        self.overrun = self.overrun();
        self.buf = 0;
        self.bits = 0;
        self.pad = 0;
        self.at_marker = false;
        while self.pos + 1 < self.data.len() {
            if self.data[self.pos] == 0xff && !matches!(self.data[self.pos + 1], 0x00 | 0xff) {
                if (0xd0..=0xd7).contains(&self.data[self.pos + 1]) {
                    self.pos += 2;
                }
                return;
            }
            self.pos += 1;
        }
        self.pos = self.data.len();
    }

    /// Returns the offset of the first marker after the scan data.
    pub(super) fn end_of_scan(&self) -> usize {
        let mut p = self.pos;
        while p + 1 < self.data.len() {
            if self.data[p] == 0xff && !matches!(self.data[p + 1], 0x00 | 0xff | 0xd0..=0xd7) {
                return p;
            }
            p += 1;
        }
        self.data.len()
    }
}
