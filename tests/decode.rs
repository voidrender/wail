use std::path::PathBuf;
use wail::__internal::decode_png;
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

/// Fixtures where the reference tool rounds differently, so ±1 is allowed.
const TOLERANT: &[&str] = &["gray16", "rgb16", "rgba16", "graya8", "rgba8"];

#[test]
fn png_matches_reference() {
    for name in PNG_SET {
        let data = std::fs::read(fixture(&format!("{name}.png"))).unwrap();
        let img = decode_png(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (w, h, want) = load_ppm(&fixture(&format!("{name}.ppm")));
        assert_eq!((img.width, img.height), (w, h), "{name} size");
        let tol = i32::from(TOLERANT.contains(name));
        for (i, (g, e)) in img.pixels.iter().zip(&want).enumerate() {
            let ok = (i32::from(g.r) - i32::from(e.r)).abs() <= tol
                && (i32::from(g.g) - i32::from(e.g)).abs() <= tol
                && (i32::from(g.b) - i32::from(e.b)).abs() <= tol;
            assert!(ok, "{name} pixel {i}: got {g:?}, want {e:?}");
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
