use std::path::PathBuf;
use wail::__internal::{decode_jpeg, decode_png, jpeg_size};
use wail::{Error, Image, Rgb};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn next_token(data: &[u8], pos: &mut usize) -> String {
    loop {
        while data[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
        if data[*pos] == b'#' {
            while data[*pos] != b'\n' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
    let start = *pos;
    while !data[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    String::from_utf8(data[start..*pos].to_vec()).unwrap()
}

/// Reads a binary P6 or P5 file, expanding gray to RGB.
fn load_ppm(path: &std::path::Path) -> (u32, u32, Vec<Rgb>) {
    let data = std::fs::read(path).unwrap();
    let mut pos = 0;
    let magic = next_token(&data, &mut pos);
    let w: u32 = next_token(&data, &mut pos).parse().unwrap();
    let h: u32 = next_token(&data, &mut pos).parse().unwrap();
    let max: u32 = next_token(&data, &mut pos).parse().unwrap();
    assert_eq!(max, 255);
    pos += 1;
    let body = &data[pos..];
    let n = (w * h) as usize;
    let pixels = match magic.as_str() {
        "P6" => body[..n * 3]
            .chunks_exact(3)
            .map(|c| Rgb {
                r: c[0],
                g: c[1],
                b: c[2],
            })
            .collect(),
        "P5" => body[..n]
            .iter()
            .map(|&v| Rgb { r: v, g: v, b: v })
            .collect(),
        other => panic!("unsupported ppm magic {other}"),
    };
    (w, h, pixels)
}

const PNG_SET: &[&str] = &[
    "rgb8",
    "rgba8",
    "rgb16",
    "rgba16",
    "gray1",
    "gray2",
    "gray4",
    "gray8",
    "gray16",
    "graya8",
    "pal1",
    "pal2",
    "pal4",
    "pal8",
    "pal8-trns",
    "rgb8-adam7",
    "gray1-adam7",
    "png-tiny-1x1",
    "small-7x3-adam7",
];

#[test]
fn png_matches_reference() {
    for name in PNG_SET {
        let data = std::fs::read(fixture(&format!("{name}.png"))).unwrap();
        let img = decode_png(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (w, h, want) = load_ppm(&fixture(&format!("{name}.ppm")));
        assert_eq!((img.width, img.height), (w, h), "{name} size");
        for (i, (g, e)) in img.pixels.iter().zip(&want).enumerate() {
            assert_eq!(g, e, "{name} pixel {i}");
        }
    }
}

#[test]
fn png_rejects_corrupt() {
    for name in ["trunc.png", "badcrc.png"] {
        let data = std::fs::read(fixture(name)).unwrap();
        assert!(
            matches!(decode_png(&data), Err(Error::Corrupt(_))),
            "{name}"
        );
    }
    let data = std::fs::read(fixture("rgb8.png")).unwrap();
    for end in (0..data.len()).step_by(97) {
        let _ = decode_png(&data[..end]);
    }
}

fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut crc = 0xffff_ffffu32;
    for &b in kind.iter().chain(body) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
    out
}

fn ihdr(w: u32, h: u32, depth: u8, ctype: u8, interlace: u8) -> Vec<u8> {
    let mut b = w.to_be_bytes().to_vec();
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[depth, ctype, 0, 0, interlace]);
    png_chunk(b"IHDR", &b)
}

/// A zlib stream holding `raw` in one stored block.
fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend_from_slice(&(raw.len() as u16).to_le_bytes());
    z.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
    z.extend_from_slice(raw);
    let (mut a, mut b) = (1u32, 0u32);
    for &v in raw {
        a = (a + u32::from(v)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    z
}

fn assemble(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for c in chunks {
        out.extend_from_slice(c);
    }
    out
}

#[test]
fn png_hostile_inputs_are_errors() {
    let idat = |raw: &[u8]| png_chunk(b"IDAT", &zlib_stored(raw));
    let iend = png_chunk(b"IEND", &[]);
    let plte = png_chunk(b"PLTE", &[1, 2, 3, 4, 5, 6]);

    // Sanity: a valid 1x1 rgb8 image decodes.
    let ok = assemble(&[ihdr(1, 1, 8, 2, 0), idat(&[0, 9, 8, 7]), iend.clone()]);
    assert_eq!(
        decode_png(&ok).unwrap().pixels,
        vec![Rgb { r: 9, g: 8, b: 7 }]
    );

    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "missing ihdr",
            assemble(&[idat(&[0, 1, 2, 3]), iend.clone()]),
        ),
        (
            "ihdr after idat",
            assemble(&[idat(&[0, 1, 2, 3]), ihdr(1, 1, 8, 2, 0), iend.clone()]),
        ),
        (
            "bad color/depth",
            assemble(&[ihdr(1, 1, 4, 2, 0), idat(&[0, 1, 2, 3]), iend.clone()]),
        ),
        (
            "palette index out of range",
            assemble(&[
                ihdr(1, 1, 8, 3, 0),
                plte.clone(),
                idat(&[0, 5]),
                iend.clone(),
            ]),
        ),
        (
            "palette missing",
            assemble(&[ihdr(1, 1, 8, 3, 0), idat(&[0, 0]), iend.clone()]),
        ),
        (
            "unknown filter",
            assemble(&[ihdr(1, 1, 8, 2, 0), idat(&[9, 1, 2, 3]), iend.clone()]),
        ),
        (
            "short inflate output",
            assemble(&[ihdr(2, 2, 8, 2, 0), idat(&[0, 1, 2, 3]), iend.clone()]),
        ),
        (
            "long inflate output",
            assemble(&[ihdr(1, 1, 8, 2, 0), idat(&[0, 1, 2, 3, 4, 5]), iend.clone()]),
        ),
        (
            "zero width",
            assemble(&[ihdr(0, 1, 8, 2, 0), idat(&[0]), iend.clone()]),
        ),
        ("no idat", assemble(&[ihdr(1, 1, 8, 2, 0), iend.clone()])),
        ("chunk past eof", {
            let mut v = assemble(&[ihdr(1, 1, 8, 2, 0)]);
            v.extend_from_slice(&[0x7f, 0xff, 0xff, 0xff, b'I', b'D', b'A', b'T', 1, 2]);
            v
        }),
    ];
    for (name, data) in cases {
        assert!(
            matches!(decode_png(&data), Err(Error::Corrupt(_))),
            "{name}"
        );
    }

    let huge = assemble(&[ihdr(0x7fff_ffff, 0x7fff_ffff, 8, 2, 0), iend]);
    assert!(matches!(
        decode_png(&huge),
        Err(Error::Unsupported("image too large"))
    ));
}

fn solid(width: u32, height: u32, v: u8) -> Image {
    Image {
        width,
        height,
        pixels: vec![Rgb { r: v, g: v, b: v }; (width * height) as usize],
    }
}

#[test]
fn downscale_keeps_at_least_max_dim() {
    let wide = solid(1000, 10, 7).downscale(256);
    assert_eq!((wide.width, wide.height), (333, 3));
    assert!(wide.pixels.iter().all(|p| p.r == 7));

    let small = solid(100, 100, 3);
    assert_eq!(small.downscale(256), small);

    let img = Image {
        width: 2,
        height: 2,
        pixels: vec![
            Rgb { r: 0, g: 0, b: 0 },
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
        ],
    };
    let out = img.downscale(1);
    assert_eq!((out.width, out.height), (1, 1));
    assert_eq!(
        out.pixels,
        vec![Rgb {
            r: 191,
            g: 191,
            b: 191
        }]
    );
}

/// Timing probe for a large PNG. Run with
/// `WAIL_BENCH_PNG=/path/to.png cargo test --release --test decode -- --ignored --nocapture`.
#[test]
#[ignore]
fn png_decode_timing() {
    let Ok(path) = std::env::var("WAIL_BENCH_PNG") else {
        return;
    };
    let data = std::fs::read(path).unwrap();
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let img = decode_png(&data).unwrap();
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        assert!(img.width > 0);
    }
    println!("decode_png best of 5: {best:.1} ms");
}

/// Asserts that two pixel buffers differ by at most `max` per channel and by
/// at most `mean` per channel on average.
fn close(a: &[Rgb], b: &[Rgb], max: u8, mean: f32) {
    assert_eq!(a.len(), b.len(), "pixel count");
    let (worst, total) = channel_error(a, b);
    let avg = total as f32 / (a.len() * 3).max(1) as f32;
    assert!(worst <= max, "max channel error {worst} > {max}");
    assert!(avg <= mean, "mean channel error {avg} > {mean}");
}

/// Returns the largest and the summed per-channel absolute differences.
fn channel_error(a: &[Rgb], b: &[Rgb]) -> (u8, u64) {
    let mut worst = 0u8;
    let mut total = 0u64;
    for (p, q) in a.iter().zip(b) {
        for d in [p.r.abs_diff(q.r), p.g.abs_diff(q.g), p.b.abs_diff(q.b)] {
            worst = worst.max(d);
            total += u64::from(d);
        }
    }
    (worst, total)
}

const JPEG_SET: &[&str] = &[
    "s444",
    "s422",
    "s420",
    "s440",
    "gray",
    "restart",
    "optimized",
    "tiny-1x1",
    "odd-9x9",
    "nonint420",
];

fn jpeg_reference(name: &str, scale: u8) -> (u32, u32, Vec<Rgb>) {
    let file = if scale == 1 {
        format!("{name}.ppm")
    } else {
        format!("{name}.s{scale}.ppm")
    };
    load_ppm(&fixture(&file))
}

#[test]
fn jpeg_baseline_matches_djpeg() {
    for name in JPEG_SET {
        let data = std::fs::read(fixture(&format!("{name}.jpg"))).unwrap();
        for scale in [1u8, 2, 4, 8] {
            let img = decode_jpeg(&data, scale).unwrap_or_else(|e| panic!("{name}/{scale}: {e}"));
            let (w, h, want) = jpeg_reference(name, scale);
            assert_eq!((img.width, img.height), (w, h), "{name}/{scale} size");
            let (worst, total) = channel_error(&img.pixels, &want);
            println!(
                "{name} 1/{scale}: max {worst} mean {:.4}",
                total as f64 / (want.len() * 3) as f64
            );
            close(&img.pixels, &want, 3, 0.5);
        }
    }
}

#[test]
fn jpeg_rejects_truncated() {
    let data = std::fs::read(fixture("trunc.jpg")).unwrap();
    assert!(decode_jpeg(&data, 1).is_err());
    assert!(decode_jpeg(&data, 8).is_err());
    let data = std::fs::read(fixture("s420.jpg")).unwrap();
    for end in (0..data.len()).step_by(53) {
        for scale in [1, 8] {
            let _ = decode_jpeg(&data[..end], scale);
        }
        let _ = jpeg_size(&data[..end]);
    }
}

#[test]
fn jpeg_size_reads_header() {
    let data = std::fs::read(fixture("s420.jpg")).unwrap();
    assert_eq!(jpeg_size(&data).unwrap(), (67, 45));
    // Only the bytes up to SOF are needed.
    let sof = data.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    let len = usize::from(u16::from_be_bytes([data[sof + 2], data[sof + 3]]));
    assert_eq!(jpeg_size(&data[..sof + 2 + len]).unwrap(), (67, 45));
}

/// Splits a JPEG into its header segments (marker, body) and the bytes from
/// the first SOS body onward, which hold the entropy-coded data and EOI.
fn jpeg_segments(data: &[u8]) -> (Vec<(u8, Vec<u8>)>, Vec<u8>) {
    let mut segs = Vec::new();
    let mut pos = 2;
    loop {
        assert_eq!(data[pos], 0xff);
        let marker = data[pos + 1];
        let len = usize::from(u16::from_be_bytes([data[pos + 2], data[pos + 3]]));
        let body = data[pos + 4..pos + 2 + len].to_vec();
        pos += 2 + len;
        segs.push((marker, body));
        if marker == 0xda {
            return (segs, data[pos..].to_vec());
        }
    }
}

fn jpeg_assemble(segs: &[(u8, Vec<u8>)], rest: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8];
    for (marker, body) in segs {
        out.extend_from_slice(&[0xff, *marker]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    }
    out.extend_from_slice(rest);
    out
}

/// Rebuilds `tiny-1x1.jpg` after `edit` rewrites its header segments.
fn tiny_with(edit: impl FnOnce(&mut Vec<(u8, Vec<u8>)>)) -> Vec<u8> {
    let data = std::fs::read(fixture("tiny-1x1.jpg")).unwrap();
    let (mut segs, rest) = jpeg_segments(&data);
    edit(&mut segs);
    jpeg_assemble(&segs, &rest)
}

fn seg_mut(segs: &mut [(u8, Vec<u8>)], marker: u8) -> &mut Vec<u8> {
    &mut segs.iter_mut().find(|s| s.0 == marker).unwrap().1
}

#[test]
fn jpeg_hostile_inputs_are_errors() {
    // Sanity: the unmodified fixture decodes.
    let ok = tiny_with(|_| {});
    assert_eq!(decode_jpeg(&ok, 1).unwrap().pixels.len(), 1);

    let dht = |class_id: u8, counts: [u8; 16], nsyms: usize| {
        let mut b = vec![class_id];
        b.extend_from_slice(&counts);
        b.extend((0..nsyms).map(|i| i as u8));
        (0xc4u8, b)
    };
    let corrupt: Vec<(&str, Vec<u8>)> = vec![
        ("marker length past eof", {
            let data = std::fs::read(fixture("tiny-1x1.jpg")).unwrap();
            let mut v = data[..2].to_vec();
            v.extend_from_slice(&[0xff, 0xfe, 0x40, 0x00, 1, 2, 3]);
            v
        }),
        (
            "huffman table over 256 symbols",
            tiny_with(|s| {
                s.insert(
                    0,
                    dht(
                        0x00,
                        [0, 0, 0, 0, 0, 0, 0, 0, 255, 2, 0, 0, 0, 0, 0, 0],
                        257,
                    ),
                )
            }),
        ),
        (
            "oversubscribed huffman code",
            tiny_with(|s| {
                s.insert(
                    0,
                    dht(0x00, [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 3),
                )
            }),
        ),
        (
            "huffman table id out of range",
            tiny_with(|s| {
                s.insert(
                    0,
                    dht(0x04, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1),
                )
            }),
        ),
        (
            "huffman table class out of range",
            tiny_with(|s| {
                s.insert(
                    0,
                    dht(0x20, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 1),
                )
            }),
        ),
        (
            "quant table id out of range",
            tiny_with(|s| seg_mut(s, 0xdb)[0] = 0x04),
        ),
        (
            "scan uses undefined huffman table",
            tiny_with(|s| seg_mut(s, 0xda)[2] = 0x33),
        ),
        (
            "scan references unknown component",
            tiny_with(|s| seg_mut(s, 0xda)[1] = 0x77),
        ),
        (
            "component uses undefined quant table",
            tiny_with(|s| seg_mut(s, 0xc0)[8] = 3),
        ),
        (
            "sampling factor 0",
            tiny_with(|s| seg_mut(s, 0xc0)[7] = 0x01),
        ),
        (
            "sampling factor 5",
            tiny_with(|s| seg_mut(s, 0xc0)[7] = 0x51),
        ),
        (
            "sos before sof",
            tiny_with(|s| s.retain(|seg| seg.0 != 0xc0)),
        ),
        ("zero width", tiny_with(|s| seg_mut(s, 0xc0)[3..5].fill(0))),
        ("zero height", tiny_with(|s| seg_mut(s, 0xc0)[1..3].fill(0))),
        (
            "duplicate component id",
            tiny_with(|s| {
                let sof = seg_mut(s, 0xc0);
                sof[9] = sof[6];
            }),
        ),
        ("not a jpeg", b"\x89PNG\r\n\x1a\n".to_vec()),
        ("empty", Vec::new()),
    ];
    for (name, data) in &corrupt {
        for scale in [1, 2, 4, 8] {
            assert!(
                matches!(decode_jpeg(data, scale), Err(Error::Corrupt(_))),
                "{name} at 1/{scale}: {:?}",
                decode_jpeg(data, scale).map(|i| (i.width, i.height))
            );
        }
    }

    let sof_marker = |m: u8| tiny_with(|s| s.iter_mut().find(|g| g.0 == 0xc0).unwrap().0 = m);
    let unsupported: Vec<(&str, Vec<u8>)> = vec![
        ("huge", tiny_with(|s| seg_mut(s, 0xc0)[1..5].fill(0xff))),
        ("lossless", sof_marker(0xc3)),
        ("hierarchical", sof_marker(0xc5)),
        ("arithmetic", sof_marker(0xc9)),
        ("12-bit", tiny_with(|s| seg_mut(s, 0xc0)[0] = 12)),
        (
            "two components",
            tiny_with(|s| {
                let sof = seg_mut(s, 0xc0);
                sof[5] = 2;
                sof.truncate(12);
            }),
        ),
    ];
    for (name, data) in &unsupported {
        assert!(
            matches!(decode_jpeg(data, 1), Err(Error::Unsupported(_))),
            "{name}: {:?}",
            decode_jpeg(data, 1).map(|i| (i.width, i.height))
        );
    }
    assert!(matches!(
        decode_jpeg(&unsupported[0].1, 1),
        Err(Error::Unsupported("image too large"))
    ));
}

/// Timing probe for a large JPEG. Run with
/// `WAIL_BENCH_JPEG=/path/to.jpg cargo test --release --test decode -- --ignored --nocapture`.
#[test]
#[ignore]
fn jpeg_decode_timing() {
    let Ok(path) = std::env::var("WAIL_BENCH_JPEG") else {
        return;
    };
    let data = std::fs::read(path).unwrap();
    for scale in [1u8, 2, 4, 8] {
        let mut best = f64::MAX;
        for _ in 0..10 {
            let t = std::time::Instant::now();
            let img = decode_jpeg(&data, scale).unwrap();
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            assert!(img.width > 0);
        }
        println!("decode_jpeg 1/{scale} best of 10: {best:.2} ms");
    }
}
