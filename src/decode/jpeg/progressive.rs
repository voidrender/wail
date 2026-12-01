//! Progressive JPEG scans (ITU T.81 Annex G), following libjpeg's jdphuff.c.
//!
//! Each scan adds to the coefficients buffered in `Component::coefs`. DC
//! scans may interleave components; AC scans always cover one component.
//! `finish` runs the IDCT once every scan has been read.
//!
//! A component whose IDCT reads only the DC coefficient (`coef_len == 1`,
//! which happens at 1/8 scale) buffers only DC, and its AC scans are skipped
//! without decoding.

use super::huffman::{BitReader, HuffTable};
use super::{Component, Frame, Scan, ScanLayout, ScanUnits, ZIGZAG, walk_scan};
use crate::Error;

/// Checks a progressive scan's spectral selection and successive
/// approximation parameters, then records the new bit position of each
/// coefficient it covers.
///
/// libjpeg only warns when a scan refines bits that no earlier scan sent;
/// this decoder rejects it.
pub(super) fn check_scan(frame: &mut Frame, indices: &[usize], scan: &Scan) -> Result<(), Error> {
    let (ss, se, ah, al) = (scan.ss, scan.se, scan.ah, scan.al);
    if ss == 0 {
        if se != 0 {
            return Err(Error::Corrupt("invalid spectral selection"));
        }
    } else if ss > se || se > 63 {
        return Err(Error::Corrupt("invalid spectral selection"));
    } else if indices.len() != 1 {
        return Err(Error::Corrupt("AC scan with several components"));
    }
    if al > 13 || (ah != 0 && al + 1 != ah) {
        return Err(Error::Corrupt("invalid successive approximation"));
    }
    for &i in indices {
        let bits = &mut frame.comps[i].coef_bits;
        for bit in &mut bits[ss..=se] {
            if i16::from(ah) != i16::from(*bit).max(0) {
                return Err(Error::Corrupt("successive approximation out of order"));
            }
            *bit = al as i8;
        }
    }
    Ok(())
}

/// Decodes one progressive scan starting at `pos`. Returns the offset of the
/// marker that follows the entropy-coded data.
pub(super) fn decode_scan(
    data: &[u8],
    pos: usize,
    frame: &mut Frame,
    scan: &Scan,
    restart_interval: usize,
) -> Result<usize, Error> {
    let layout = ScanLayout::new(frame, scan.comps.iter().map(|c| c.0));
    let undefined = Error::Corrupt("scan uses undefined Huffman table");
    if scan.ss == 0 {
        if scan.ah != 0 {
            let indices: Vec<usize> = scan.comps.iter().map(|c| c.0).collect();
            let mut units = DcRefine {
                comps: &mut frame.comps,
                scan: &indices,
                bit: 1 << scan.al,
            };
            return walk_scan(data, pos, &layout, restart_interval, &mut units);
        }
        let tables = scan
            .comps
            .iter()
            .map(|&(i, dc, _)| dc.map(|t| (i, t)))
            .collect::<Option<Vec<_>>>()
            .ok_or(undefined)?;
        let mut units = DcFirst {
            comps: &mut frame.comps,
            scan: &tables,
            al: u32::from(scan.al),
        };
        return walk_scan(data, pos, &layout, restart_interval, &mut units);
    }
    let (index, _, ac) = scan.comps[0];
    let comp = &mut frame.comps[index];
    if comp.coef_len == 1 {
        // Only DC is used at this scale, so skip to the next marker.
        let end = BitReader::new(data, pos).end_of_scan();
        if end >= data.len() {
            return Err(Error::Corrupt("truncated JPEG scan data"));
        }
        return Ok(end);
    }
    let band = Band {
        comp,
        ac: ac.ok_or(undefined)?,
        ss: scan.ss,
        se: scan.se,
        al: scan.al,
        eobrun: 0,
    };
    if scan.ah == 0 {
        walk_scan(data, pos, &layout, restart_interval, &mut AcFirst(band))
    } else {
        walk_scan(data, pos, &layout, restart_interval, &mut AcRefine(band))
    }
}

/// Runs the IDCT on every buffered block that covers the image.
pub(super) fn finish(frame: &mut Frame) {
    for c in &mut frame.comps {
        let coefs = std::mem::take(&mut c.coefs);
        let mut block = [0i16; 64];
        for by in 0..c.scan_bh {
            for bx in 0..c.scan_bw {
                let off = (by * c.blocks_w + bx) * c.coef_len;
                block[..c.coef_len].copy_from_slice(&coefs[off..off + c.coef_len]);
                c.put_block(bx, by, &block);
            }
        }
    }
}

/// Offset of block (`bx`, `by`) in a component's coefficient buffer.
#[inline]
fn block_offset(c: &Component, bx: usize, by: usize) -> usize {
    (by * c.blocks_w + bx) * c.coef_len
}

/// First DC scan: Huffman-coded differences, shifted left by Al.
struct DcFirst<'c, 's, 't> {
    comps: &'c mut [Component],
    scan: &'s [(usize, &'t HuffTable)],
    al: u32,
}

impl ScanUnits for DcFirst<'_, '_, '_> {
    #[inline]
    fn block(&mut self, r: &mut BitReader, slot: usize, bx: usize, by: usize) -> Result<(), Error> {
        let (index, table) = self.scan[slot];
        let c = &mut self.comps[index];
        let s = r.decode(table)?;
        c.dc_pred = c.dc_pred.wrapping_add(r.receive_extend(u32::from(s)));
        let off = block_offset(c, bx, by);
        c.coefs[off] = (c.dc_pred << self.al) as i16;
        Ok(())
    }

    fn restart(&mut self) {
        for &(index, _) in self.scan {
            self.comps[index].dc_pred = 0;
        }
    }
}

/// DC refinement: one raw bit per block.
struct DcRefine<'c, 's> {
    comps: &'c mut [Component],
    scan: &'s [usize],
    bit: i16,
}

impl ScanUnits for DcRefine<'_, '_> {
    #[inline]
    fn block(&mut self, r: &mut BitReader, slot: usize, bx: usize, by: usize) -> Result<(), Error> {
        let c = &mut self.comps[self.scan[slot]];
        if r.bits(1) != 0 {
            let off = block_offset(c, bx, by);
            c.coefs[off] |= self.bit;
        }
        Ok(())
    }

    fn restart(&mut self) {}
}

/// State shared by the AC scans of one component's spectral band.
struct Band<'c, 't> {
    comp: &'c mut Component,
    ac: &'t HuffTable,
    ss: usize,
    se: usize,
    al: u8,
    /// Blocks left in the current end-of-band run.
    eobrun: u32,
}

/// First AC scan of a band: run-length coded values and EOB runs.
struct AcFirst<'c, 't>(Band<'c, 't>);

impl ScanUnits for AcFirst<'_, '_> {
    #[inline]
    fn block(
        &mut self,
        r: &mut BitReader,
        _slot: usize,
        bx: usize,
        by: usize,
    ) -> Result<(), Error> {
        let b = &mut self.0;
        if b.eobrun > 0 {
            b.eobrun -= 1;
            return Ok(());
        }
        let off = block_offset(b.comp, bx, by);
        let blk = &mut b.comp.coefs[off..off + 64];
        let al = u32::from(b.al);
        let mut k = b.ss;
        while k <= b.se {
            let (run, size, value) = match r.fast_ac(b.ac) {
                Some((run, 0)) => (run, 0, 0),
                Some((run, v)) => (run, 1, i32::from(v)),
                None => {
                    let rs = r.decode(b.ac)?;
                    let size = u32::from(rs & 15);
                    (usize::from(rs >> 4), size, r.receive_extend(size))
                }
            };
            if size != 0 {
                k += run;
                blk[usize::from(ZIGZAG[k])] = (value << al) as i16;
                k += 1;
            } else if run == 15 {
                k += 16;
            } else {
                // EOBn: this block ends the run, so count it now.
                b.eobrun = (1 << run) + r.bits(run as u32) - 1;
                break;
            }
        }
        Ok(())
    }

    fn restart(&mut self) {
        self.0.eobrun = 0;
    }
}

/// AC refinement of a band: new coefficients of magnitude 1 << Al, plus
/// one correction bit for each coefficient that is already nonzero.
struct AcRefine<'c, 't>(Band<'c, 't>);

impl ScanUnits for AcRefine<'_, '_> {
    fn block(
        &mut self,
        r: &mut BitReader,
        _slot: usize,
        bx: usize,
        by: usize,
    ) -> Result<(), Error> {
        let b = &mut self.0;
        let p1: i16 = 1 << b.al;
        let m1: i16 = -1 << b.al;
        let off = block_offset(b.comp, bx, by);
        let blk = &mut b.comp.coefs[off..off + 64];
        let refine = |r: &mut BitReader, c: &mut i16| {
            if r.bits(1) != 0 && *c & p1 == 0 {
                *c = c.wrapping_add(if *c >= 0 { p1 } else { m1 });
            }
        };
        let mut k = b.ss;
        if b.eobrun == 0 {
            while k <= b.se {
                let rs = r.decode(b.ac)?;
                let mut run = i32::from(rs >> 4);
                let mut value = 0;
                if rs & 15 != 0 {
                    // The size should be 1. libjpeg warns and carries on
                    // otherwise, and so does this decoder.
                    value = if r.bits(1) != 0 { p1 } else { m1 };
                } else if run != 15 {
                    b.eobrun = (1 << run) + r.bits(run as u32);
                    break;
                }
                // Skip `run` zero coefficients, refining nonzero ones on
                // the way, then place the new value.
                loop {
                    let c = &mut blk[usize::from(ZIGZAG[k])];
                    if *c != 0 {
                        refine(r, c);
                    } else {
                        run -= 1;
                        if run < 0 {
                            break;
                        }
                    }
                    k += 1;
                    if k > b.se {
                        break;
                    }
                }
                if value != 0 {
                    blk[usize::from(ZIGZAG[k])] = value;
                }
                k += 1;
            }
        }
        if b.eobrun > 0 {
            while k <= b.se {
                let c = &mut blk[usize::from(ZIGZAG[k])];
                if *c != 0 {
                    refine(r, c);
                }
                k += 1;
            }
            b.eobrun -= 1;
        }
        Ok(())
    }

    fn restart(&mut self) {
        self.0.eobrun = 0;
    }
}
