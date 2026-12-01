//! Integer inverse DCTs that reproduce libjpeg-turbo's output bit for bit.
//!
//! `idct_8x8` follows `jpeg_idct_islow` (jidctint.c). The reduced-size
//! versions follow `jpeg_idct_4x4`, `jpeg_idct_2x2` and `jpeg_idct_1x1`
//! (jidctred.c). Arithmetic is in `i64` like libjpeg's `JLONG`, so hostile
//! coefficients cannot overflow.

const CONST_BITS: u32 = 13;
const PASS1_BITS: u32 = 2;

const FIX_0_211164243: i64 = 1730;
const FIX_0_298631336: i64 = 2446;
const FIX_0_390180644: i64 = 3196;
const FIX_0_509795579: i64 = 4176;
const FIX_0_541196100: i64 = 4433;
const FIX_0_601344887: i64 = 4926;
const FIX_0_720959822: i64 = 5906;
const FIX_0_765366865: i64 = 6270;
const FIX_0_850430095: i64 = 6967;
const FIX_0_899976223: i64 = 7373;
const FIX_1_061594337: i64 = 8697;
const FIX_1_175875602: i64 = 9633;
const FIX_1_272758580: i64 = 10426;
const FIX_1_451774981: i64 = 11893;
const FIX_1_501321110: i64 = 12299;
const FIX_1_847759065: i64 = 15137;
const FIX_1_961570560: i64 = 16069;
const FIX_2_053119869: i64 = 16819;
const FIX_2_172734803: i64 = 17799;
const FIX_2_562915447: i64 = 20995;
const FIX_3_072711026: i64 = 25172;
const FIX_3_624509785: i64 = 29692;

/// libjpeg's post-IDCT range limit, indexed by `(value & 1023)` where
/// `value` is the descaled sample before the +128 level shift. Values that
/// wrap past the table's ends match libjpeg's behaviour on garbage input.
static RANGE_LIMIT: [u8; 1024] = {
    let mut t = [0u8; 1024];
    let mut i = 0;
    while i < 1024 {
        t[i] = if i < 128 {
            (i + 128) as u8
        } else if i < 512 {
            255
        } else if i < 896 {
            0
        } else {
            (i - 896) as u8
        };
        i += 1;
    }
    t
};

#[inline]
fn descale(x: i64, n: u32) -> i64 {
    (x + (1 << (n - 1))) >> n
}

#[inline]
fn clamp(x: i64) -> u8 {
    RANGE_LIMIT[(x & 1023) as usize]
}

/// Dequantizes a natural-order coefficient block.
#[inline]
fn dequantize(coef: &[i16; 64], quant: &[u16; 64]) -> [i64; 64] {
    let mut d = [0i64; 64];
    for i in 0..64 {
        d[i] = i64::from(coef[i]) * i64::from(quant[i]);
    }
    d
}

/// Writes an `size`x`size` block of samples at `out`, with rows `stride`
/// apart. `size` is 8, 4, 2 or 1, matching libjpeg's scaled IDCTs.
pub(super) fn idct(
    size: usize,
    coef: &[i16; 64],
    quant: &[u16; 64],
    out: &mut [u8],
    stride: usize,
) {
    match size {
        8 => idct_8x8(coef, quant, out, stride),
        4 => idct_4x4(coef, quant, out, stride),
        2 => idct_2x2(coef, quant, out, stride),
        _ => out[0] = clamp(descale(i64::from(coef[0]) * i64::from(quant[0]), 3)),
    }
}

fn idct_8x8(coef: &[i16; 64], quant: &[u16; 64], out: &mut [u8], stride: usize) {
    let d = dequantize(coef, quant);
    let mut ws = [0i64; 64];
    for c in 0..8 {
        let col = |r: usize| d[r * 8 + c];
        if (1..8).all(|r| col(r) == 0) {
            let dc = col(0) << PASS1_BITS;
            for r in 0..8 {
                ws[r * 8 + c] = dc;
            }
            continue;
        }
        let v = islow_1d([
            col(0),
            col(1),
            col(2),
            col(3),
            col(4),
            col(5),
            col(6),
            col(7),
        ]);
        for r in 0..8 {
            ws[r * 8 + c] = descale(v[r], CONST_BITS - PASS1_BITS);
        }
    }
    for r in 0..8 {
        let row: [i64; 8] = ws[r * 8..r * 8 + 8].try_into().unwrap();
        let o = &mut out[r * stride..r * stride + 8];
        if row[1..].iter().all(|&x| x == 0) {
            o.fill(clamp(descale(row[0], PASS1_BITS + 3)));
            continue;
        }
        let v = islow_1d(row);
        for i in 0..8 {
            o[i] = clamp(descale(v[i], CONST_BITS + PASS1_BITS + 3));
        }
    }
}

/// One 8-point pass of `jpeg_idct_islow`, before descaling.
#[inline]
fn islow_1d(x: [i64; 8]) -> [i64; 8] {
    // Even part.
    let z1 = (x[2] + x[6]) * FIX_0_541196100;
    let tmp2 = z1 - x[6] * FIX_1_847759065;
    let tmp3 = z1 + x[2] * FIX_0_765366865;
    let tmp0 = (x[0] + x[4]) << CONST_BITS;
    let tmp1 = (x[0] - x[4]) << CONST_BITS;
    let tmp10 = tmp0 + tmp3;
    let tmp13 = tmp0 - tmp3;
    let tmp11 = tmp1 + tmp2;
    let tmp12 = tmp1 - tmp2;

    // Odd part.
    let (t0, t1, t2, t3) = (x[7], x[5], x[3], x[1]);
    let z1 = t0 + t3;
    let z2 = t1 + t2;
    let z3 = t0 + t2;
    let z4 = t1 + t3;
    let z5 = (z3 + z4) * FIX_1_175875602;
    let t0 = t0 * FIX_0_298631336;
    let t1 = t1 * FIX_2_053119869;
    let t2 = t2 * FIX_3_072711026;
    let t3 = t3 * FIX_1_501321110;
    let z1 = -z1 * FIX_0_899976223;
    let z2 = -z2 * FIX_2_562915447;
    let z3 = -z3 * FIX_1_961570560 + z5;
    let z4 = -z4 * FIX_0_390180644 + z5;
    let t0 = t0 + z1 + z3;
    let t1 = t1 + z2 + z4;
    let t2 = t2 + z2 + z3;
    let t3 = t3 + z1 + z4;

    [
        tmp10 + t3,
        tmp11 + t2,
        tmp12 + t1,
        tmp13 + t0,
        tmp13 - t0,
        tmp12 - t1,
        tmp11 - t2,
        tmp10 - t3,
    ]
}

/// One 4-point pass of `jpeg_idct_4x4`, before descaling. Index 4 is unused.
#[inline]
fn red4_1d(x: [i64; 8]) -> [i64; 4] {
    let tmp0 = x[0] << (CONST_BITS + 1);
    let tmp2 = x[2] * FIX_1_847759065 - x[6] * FIX_0_765366865;
    let tmp10 = tmp0 + tmp2;
    let tmp12 = tmp0 - tmp2;
    let (z1, z2, z3, z4) = (x[7], x[5], x[3], x[1]);
    let tmp0 =
        -z1 * FIX_0_211164243 + z2 * FIX_1_451774981 - z3 * FIX_2_172734803 + z4 * FIX_1_061594337;
    let tmp2 =
        -z1 * FIX_0_509795579 - z2 * FIX_0_601344887 + z3 * FIX_0_899976223 + z4 * FIX_2_562915447;
    [tmp10 + tmp2, tmp12 + tmp0, tmp12 - tmp0, tmp10 - tmp2]
}

fn idct_4x4(coef: &[i16; 64], quant: &[u16; 64], out: &mut [u8], stride: usize) {
    let d = dequantize(coef, quant);
    let mut ws = [0i64; 32];
    for c in 0..8 {
        if c == 4 {
            continue;
        }
        let col = |r: usize| d[r * 8 + c];
        if [1, 2, 3, 5, 6, 7].iter().all(|&r| col(r) == 0) {
            let dc = col(0) << PASS1_BITS;
            for r in 0..4 {
                ws[r * 8 + c] = dc;
            }
            continue;
        }
        let v = red4_1d([
            col(0),
            col(1),
            col(2),
            col(3),
            col(4),
            col(5),
            col(6),
            col(7),
        ]);
        for r in 0..4 {
            ws[r * 8 + c] = descale(v[r], CONST_BITS - PASS1_BITS + 1);
        }
    }
    for r in 0..4 {
        let row: [i64; 8] = ws[r * 8..r * 8 + 8].try_into().unwrap();
        let o = &mut out[r * stride..r * stride + 4];
        if [1, 2, 3, 5, 6, 7].iter().all(|&i| row[i] == 0) {
            o.fill(clamp(descale(row[0], PASS1_BITS + 3)));
            continue;
        }
        let v = red4_1d(row);
        for i in 0..4 {
            o[i] = clamp(descale(v[i], CONST_BITS + PASS1_BITS + 3 + 1));
        }
    }
}

/// One 2-point pass of `jpeg_idct_2x2`, before descaling. Only odd inputs
/// and the DC term contribute.
#[inline]
fn red2_1d(x: [i64; 8]) -> [i64; 2] {
    let tmp10 = x[0] << (CONST_BITS + 2);
    let tmp0 = -x[7] * FIX_0_720959822 + x[5] * FIX_0_850430095 - x[3] * FIX_1_272758580
        + x[1] * FIX_3_624509785;
    [tmp10 + tmp0, tmp10 - tmp0]
}

fn idct_2x2(coef: &[i16; 64], quant: &[u16; 64], out: &mut [u8], stride: usize) {
    let d = dequantize(coef, quant);
    let mut ws = [0i64; 16];
    for c in [0, 1, 3, 5, 7] {
        let col = |r: usize| d[r * 8 + c];
        if [1, 3, 5, 7].iter().all(|&r| col(r) == 0) {
            let dc = col(0) << PASS1_BITS;
            ws[c] = dc;
            ws[8 + c] = dc;
            continue;
        }
        let v = red2_1d([
            col(0),
            col(1),
            col(2),
            col(3),
            col(4),
            col(5),
            col(6),
            col(7),
        ]);
        ws[c] = descale(v[0], CONST_BITS - PASS1_BITS + 2);
        ws[8 + c] = descale(v[1], CONST_BITS - PASS1_BITS + 2);
    }
    for r in 0..2 {
        let row: [i64; 8] = ws[r * 8..r * 8 + 8].try_into().unwrap();
        let o = &mut out[r * stride..r * stride + 2];
        if [1, 3, 5, 7].iter().all(|&i| row[i] == 0) {
            o.fill(clamp(descale(row[0], PASS1_BITS + 3)));
            continue;
        }
        let v = red2_1d(row);
        o[0] = clamp(descale(v[0], CONST_BITS + PASS1_BITS + 3 + 2));
        o[1] = clamp(descale(v[1], CONST_BITS + PASS1_BITS + 3 + 2));
    }
}
