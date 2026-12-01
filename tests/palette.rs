use std::path::PathBuf;
use wail::__internal::generate_debug;
use wail::{
    Image, Lch, Mode, Options, Palette, Rgb, SlotOrder, contrast, decode_file, generate, hue_diff,
};

const FIXTURES: [&str; 7] = [
    "pal-plasma.png",
    "pal-plasma-dark.png",
    "pal-flat.png",
    "pal-gray.png",
    "pal-bw.png",
    "pal-twotone.png",
    "pal-plasma.jpg",
];

const MODES: [Options; 4] = [
    Options {
        mode: Mode::Dark,
        order: SlotOrder::Wallpaper,
    },
    Options {
        mode: Mode::Light,
        order: SlotOrder::Wallpaper,
    },
    Options {
        mode: Mode::Dark,
        order: SlotOrder::Ansi,
    },
    Options {
        mode: Mode::Light,
        order: SlotOrder::Ansi,
    },
];

/// ANSI anchor hues for `color1` through `color6`.
const ANCHORS: [f32; 6] = [29.0, 142.0, 110.0, 264.0, 328.0, 195.0];

fn load(name: &str) -> Image {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    decode_file(&path, 256).unwrap()
}

fn solid(rgb: Rgb) -> Image {
    Image {
        width: 4,
        height: 4,
        pixels: vec![rgb; 16],
    }
}

fn check_contrast(p: &Palette, light: bool) {
    let bg = p.background;
    let ratio = |c: Rgb| contrast(c, bg);
    assert_eq!(p.colors[0], bg, "color0 is the background");
    for i in 1..7 {
        let c = p.colors[i];
        assert!(ratio(c) >= 4.5, "color{i} {} at {}", c.hex(), ratio(c));
    }
    for i in 9..15 {
        let (c, pair) = (p.colors[i], p.colors[i - 8]);
        assert!(ratio(c) >= 6.0, "color{i} {} at {}", c.hex(), ratio(c));
        if light {
            assert!(
                c.luminance() < pair.luminance(),
                "color{i} darker than pair"
            );
        } else {
            assert!(
                c.luminance() > pair.luminance(),
                "color{i} lighter than pair"
            );
        }
    }
    for (name, c) in [
        ("color7", p.colors[7]),
        ("foreground", p.foreground),
        ("cursor", p.cursor),
    ] {
        assert!(ratio(c) >= 10.0, "{name} {} at {}", c.hex(), ratio(c));
    }
    let c8 = ratio(p.colors[8]);
    assert!((3.0..=4.5).contains(&c8), "color8 at {c8}");
    assert!(
        ratio(p.colors[15]) >= ratio(p.colors[7]),
        "color15 below color7"
    );
}

fn assert_distinct(p: &Palette, what: &str) {
    let a = &p.colors[1..7];
    for i in 0..6 {
        for j in i + 1..6 {
            assert_ne!(a[i], a[j], "{what}: color{} == color{}", i + 1, j + 1);
        }
    }
}

#[test]
fn every_fixture_meets_contrast() {
    for f in FIXTURES {
        let img = load(f);
        for o in MODES {
            check_contrast(&generate(&img, &o), o.mode == Mode::Light);
        }
    }
}

#[test]
fn deterministic() {
    for f in FIXTURES {
        let i = load(f);
        assert_eq!(
            generate(&i, &Options::default()),
            generate(&i, &Options::default())
        );
    }
}

#[test]
fn accents_are_distinct() {
    for f in FIXTURES {
        let img = load(f);
        for o in MODES {
            assert_distinct(&generate(&img, &o), &format!("{f} {o:?}"));
        }
    }
}

/// Contrast fitting pulls dark clusters up (and light clusters down) to the
/// same lightness, so accents that were distinct in the wallpaper can land on
/// near-identical colors. Every pair of final accents stays at least 0.05
/// apart in OKLab on every fixture and mode, including the monochrome gray
/// ladders (0.06 apart in lightness) and the muted `--ansi` hues.
#[test]
fn accents_stay_apart_after_fitting() {
    let mut failures = Vec::new();
    for f in FIXTURES {
        let img = load(f);
        for o in MODES {
            let p = generate(&img, &o);
            let a = &p.colors[1..7];
            for i in 0..6 {
                for j in i + 1..6 {
                    let d = a[i].to_lab().distance(a[j].to_lab());
                    if d < 0.05 {
                        failures.push(format!(
                            "{f} {o:?}: color{} {} and color{} {} are {d:.3} apart",
                            i + 1,
                            a[i].hex(),
                            j + 1,
                            a[j].hex()
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Ruling R14: contrast minimums are hard, so fidelity allows more chroma
/// loss in light mode, where light saturated hues must darken to reach 4.5:1
/// on a near-white background. The hue bound is the same in both modes.
fn min_chroma_kept(mode: Mode) -> f32 {
    match mode {
        Mode::Dark => 0.7,
        Mode::Light => 0.5,
    }
}

/// Does the final accent keep enough of its source's chroma? Contrast wins
/// when the two conflict, but only when they really do: the exception applies
/// only if no lightness that meets the accent contrast against `bg` can hold
/// the floor at the accent's hue. Then the accent must keep the most chroma
/// the gamut allows at any such lightness. 0.95 absorbs rounding to 8 bits.
fn chroma_kept(mode: Mode, src: Lch, fin: Lch, bg: Rgb) -> bool {
    let floor = min_chroma_kept(mode) * src.c;
    if fin.c >= floor {
        return true;
    }
    // In-gamut chroma at each lightness that meets the contrast minimum.
    let reachable: Vec<f32> = (0..=400)
        .map(|i| {
            Lch {
                l: i as f32 / 400.0,
                c: src.c,
                h: fin.h,
            }
            .gamut_map()
        })
        .filter(|c| contrast(c.to_rgb(), bg) >= 4.5)
        .map(|c| c.c)
        .collect();
    let best = reachable.iter().copied().fold(0.0, f32::max);
    best < floor && fin.c >= 0.95 * best
}

/// Returns one message per accent that breaks the fidelity bounds, and how
/// many accents were checked.
fn fidelity_failures(f: &str, img: &Image) -> (Vec<String>, usize) {
    let mut failures = Vec::new();
    let mut checked = 0;
    for o in MODES.iter().filter(|o| o.order == SlotOrder::Wallpaper) {
        let (p, sources) = generate_debug(img, o);
        for (slot, src) in sources.iter().enumerate() {
            let Some(src) = src else { continue };
            if src.c < 0.04 {
                continue;
            }
            checked += 1;
            let fin = p.colors[slot + 1].to_lab().to_lch();
            let dh = hue_diff(fin.h, src.h);
            if dh > 10.0 || !chroma_kept(o.mode, *src, fin, p.colors[0]) {
                failures.push(format!(
                    "{f} {:?} color{}: src l={:.3} c={:.3} h={:.1}, final {} l={:.3} c={:.3} h={:.1}",
                    o.mode,
                    slot + 1,
                    src.l,
                    src.c,
                    src.h,
                    p.colors[slot + 1].hex(),
                    fin.l,
                    fin.c,
                    fin.h
                ));
            }
        }
    }
    (failures, checked)
}

#[test]
fn fidelity_bounds() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for f in FIXTURES {
        let (fail, n) = fidelity_failures(f, &load(f));
        failures.extend(fail);
        checked += n;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked > 0, "no accent had a source to check");
}

#[test]
fn pure_blue_on_near_black_keeps_contrast_over_chroma() {
    // On these backgrounds a 4.5:1 blue needs lightness near 0.59, where the
    // gamut holds only about 68% of pure blue's chroma (review of the first
    // PR). Contrast wins, and the accent keeps what the gamut allows.
    let blue = Rgb { r: 0, g: 0, b: 255 };
    for v in [0x11, 0x13, 0x15] {
        let img = mix(&[(Rgb { r: v, g: v, b: v }, 80), (blue, 20)]);
        let (fail, n) = fidelity_failures(&format!("bg {v:#x}"), &img);
        assert!(fail.is_empty(), "{}", fail.join("\n"));
        assert!(n > 0, "bg {v:#x}: blue was not an accent");
        let p = generate(&img, &MODES[0]);
        check_contrast(&p, false);
    }
}

#[test]
fn chroma_exception_needs_a_real_conflict() {
    let bg = Rgb {
        r: 0x15,
        g: 0x15,
        b: 0x15,
    };
    // Pure red meets 4.5:1 on this background with its chroma intact, so an
    // accent pushed toward white that lost chroma to the gamut must fail.
    let red = Rgb { r: 255, g: 0, b: 0 }.to_lab().to_lch();
    let washed = Lch { l: 0.9, ..red }.gamut_map();
    assert!(washed.c < 0.7 * red.c);
    assert!(!chroma_kept(Mode::Dark, red, washed, bg));
    // Pure blue cannot keep 70% at any lightness that meets 4.5:1, so the
    // most chroma the gamut allows there passes.
    let blue = Rgb { r: 0, g: 0, b: 255 }.to_lab().to_lch();
    let fitted = Rgb {
        r: 0x38,
        g: 0x72,
        b: 0xff,
    }
    .to_lab()
    .to_lch();
    assert!(chroma_kept(Mode::Dark, blue, fitted, bg));
}

/// Returns how many ANSI accents had enough chroma to be checked.
fn check_anchors(f: &str, img: &Image) -> usize {
    let mut checked = 0;
    for o in MODES.iter().filter(|o| o.order == SlotOrder::Ansi) {
        let p = generate(img, o);
        for (slot, anchor) in ANCHORS.iter().enumerate() {
            let lch = p.colors[slot + 1].to_lab().to_lch();
            if lch.c >= 0.02 {
                checked += 1;
                let d = hue_diff(lch.h, *anchor);
                assert!(
                    d <= 45.0,
                    "{f} {o:?} color{} hue {} is {d} off",
                    slot + 1,
                    lch.h
                );
            }
        }
    }
    checked
}

#[test]
fn ansi_slots_near_anchors() {
    let mut checked = 0;
    for f in ["pal-plasma.png", "pal-twotone.png", "pal-bw.png"] {
        checked += check_anchors(f, &load(f));
    }
    assert!(checked > 0, "no ANSI accent had enough chroma to check");
}

#[test]
fn monochrome_stays_gray_in_default_mode() {
    for f in ["pal-gray.png", "pal-bw.png"] {
        let p = generate(&load(f), &Options::default());
        for c in &p.colors[1..7] {
            assert!(c.to_lab().to_lch().c < 0.03, "{f} {}", c.hex());
        }
    }
}

#[test]
fn monochrome_gets_muted_color_in_ansi_mode() {
    let p = generate(
        &load("pal-bw.png"),
        &Options {
            mode: Mode::Dark,
            order: SlotOrder::Ansi,
        },
    );
    for c in &p.colors[1..7] {
        assert!(c.to_lab().to_lch().c > 0.04, "{}", c.hex());
    }
}

#[test]
fn background_is_dark_and_muted() {
    for f in FIXTURES {
        let img = load(f);
        for o in MODES {
            let bg = generate(&img, &o).background.to_lab().to_lch();
            match o.mode {
                Mode::Dark => assert!(bg.l <= 0.20 && bg.c <= 0.04, "{f} {o:?} {bg:?}"),
                Mode::Light => assert!(bg.l >= 0.95 && bg.c <= 0.04, "{f} {o:?} {bg:?}"),
            }
        }
    }
}

#[test]
fn tiny_image_full_palette() {
    let p = generate(
        &Image {
            width: 1,
            height: 1,
            pixels: vec![Rgb {
                r: 200,
                g: 50,
                b: 50,
            }],
        },
        &Options::default(),
    );
    check_contrast(&p, false);
}

#[test]
fn all_black_and_all_white_images() {
    for v in [0u8, 255] {
        let img = solid(Rgb { r: v, g: v, b: v });
        for o in MODES {
            let p = generate(&img, &o);
            check_contrast(&p, o.mode == Mode::Light);
            assert_distinct(&p, &format!("{v} {o:?}"));
        }
    }
}

#[test]
fn empty_image_full_palette() {
    let img = Image {
        width: 0,
        height: 0,
        pixels: Vec::new(),
    };
    for o in MODES {
        check_contrast(&generate(&img, &o), o.mode == Mode::Light);
    }
}

#[test]
fn cursor_equals_foreground_equals_color7() {
    for o in MODES {
        let p = generate(&load("pal-plasma.png"), &o);
        assert_eq!(p.cursor, p.foreground);
        assert_eq!(p.colors[7], p.foreground);
    }
}

#[test]
fn twotone_keeps_its_red_in_both_modes() {
    let red = Rgb {
        r: 0xc0,
        g: 0x30,
        b: 0x30,
    }
    .to_lab()
    .to_lch();
    let img = load("pal-twotone.png");
    for mode in [Mode::Dark, Mode::Light] {
        let p = generate(
            &img,
            &Options {
                mode,
                order: SlotOrder::Wallpaper,
            },
        );
        let kept = p.colors[1..7].iter().any(|c| {
            let lch = c.to_lab().to_lch();
            hue_diff(lch.h, red.h) <= 15.0 && lch.c >= 0.08
        });
        let hex: Vec<String> = p.colors[1..7].iter().map(|c| c.hex()).collect();
        assert!(kept, "{mode:?}: no red accent in {}", hex.join(" "));
    }
}

fn mix(parts: &[(Rgb, usize)]) -> Image {
    let pixels: Vec<Rgb> = parts
        .iter()
        .flat_map(|&(c, n)| std::iter::repeat_n(c, n))
        .collect();
    Image {
        width: pixels.len() as u32,
        height: 1,
        pixels,
    }
}

/// Rulings R15, R15a and R15b: each bright pair differs from its normal by at
/// least 0.06 in OKLab lightness on the rounded colors, and brights stay out
/// of the near-black (light mode, L >= 0.14) and near-white (dark mode,
/// L <= 0.99) ends, where lightness steps stop being visible. 0.005 allows
/// for rounding.
fn assert_pairs_apart(p: &Palette, light: bool, what: &str) {
    for i in 1..7 {
        let (n, b) = (p.colors[i].to_lab().l, p.colors[i + 8].to_lab().l);
        let bound_ok = if light {
            b >= 0.14 - 0.005
        } else {
            b <= 0.99 + 0.005
        };
        assert!(
            bound_ok,
            "{what}: color{} {} has L {b:.3}",
            i + 8,
            p.colors[i + 8].hex()
        );
        assert!(
            (n - b).abs() >= 0.06,
            "{what}: color{i} {} and color{} {} differ by {:.3} in L",
            p.colors[i].hex(),
            i + 8,
            p.colors[i + 8].hex(),
            (n - b).abs()
        );
    }
}

#[test]
fn bright_pairs_stay_distinct_near_black_and_white() {
    let white = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    let black = Rgb { r: 0, g: 0, b: 0 };
    let red = Rgb {
        r: 220,
        g: 30,
        b: 30,
    };
    let blue = Rgb {
        r: 30,
        g: 60,
        b: 220,
    };
    let images = [
        mix(&[(white, 50), (red, 25), (black, 25)]),
        mix(&[(white, 40), (red, 20), (blue, 20), (black, 20)]),
        mix(&[(black, 50), (red, 25), (white, 25)]),
    ];
    for (n, img) in images.iter().enumerate() {
        for o in MODES {
            let p = generate(img, &o);
            check_contrast(&p, o.mode == Mode::Light);
            assert_distinct(&p, &format!("image {n} {o:?}"));
            assert_pairs_apart(&p, o.mode == Mode::Light, &format!("image {n} {o:?}"));
        }
    }
}

fn assert_gray_spacing(p: &Palette, what: &str) {
    let ls: Vec<f32> = p.colors[1..7].iter().map(|c| c.to_lab().l).collect();
    // The spec spaces monochrome grays 0.06 apart (rulings R15a, R15b).
    // 0.059 allows for rounding to 8 bits. Every pair is checked, so a ladder
    // that turns back on itself still fails.
    for (i, a) in ls.iter().enumerate() {
        for b in &ls[i + 1..] {
            assert!((a - b).abs() >= 0.059, "{what}: grays at L {ls:?}");
        }
    }
}

#[test]
fn monochrome_grays_keep_their_spacing() {
    for f in ["pal-gray.png", "pal-bw.png"] {
        let img = load(f);
        for mode in [Mode::Dark, Mode::Light] {
            let o = Options {
                mode,
                order: SlotOrder::Wallpaper,
            };
            assert_gray_spacing(&generate(&img, &o), &format!("{f} {mode:?}"));
        }
    }

    // Light gray wallpapers from #ececec to #f0f0ea, plain and with a warm
    // tint, plus mid gray and black. They all clamp to light backgrounds
    // near L 0.95, where the gray window is tightest. #efefef is the
    // reviewer's reproduction.
    let light = Options {
        mode: Mode::Light,
        order: SlotOrder::Wallpaper,
    };
    let gray = Rgb {
        r: 128,
        g: 128,
        b: 128,
    };
    let black = Rgb { r: 0, g: 0, b: 0 };
    for v in 0xecu8..=0xf0 {
        for tint in [0u8, 3, 6] {
            let bg = Rgb {
                r: v,
                g: v,
                b: v - tint,
            };
            let img = mix(&[(bg, 60), (gray, 20), (black, 20)]);
            let p = generate(&img, &light);
            check_contrast(&p, true);
            assert_gray_spacing(&p, &format!("bg {}", bg.hex()));
        }
    }
}

/// Opt-in corpus: every `.png`, `.jpg` and `.jpeg` in the `WAIL_CORPUS`
/// directory runs through the same property checks as the fixtures.
fn corpus() -> Option<Vec<(String, Image)>> {
    let Some(dir) = std::env::var_os("WAIL_CORPUS") else {
        eprintln!("WAIL_CORPUS is unset, skipping corpus test");
        return None;
    };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("WAIL_CORPUS {dir:?}: {e}"))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        eprintln!("WAIL_CORPUS {dir:?} holds no images, skipping corpus test");
        return None;
    }
    Some(
        paths
            .into_iter()
            .map(|p| {
                let img = decode_file(&p, 256).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                (p.file_name().unwrap().to_string_lossy().into_owned(), img)
            })
            .collect(),
    )
}

/// Mean OKLab chroma below 0.02, a little under the spec's 0.03 cutoff so
/// borderline images are not mistaken for monochrome.
fn is_monochrome(img: &Image) -> bool {
    let total: f32 = img.pixels.iter().map(|p| p.to_lab().to_lch().c).sum();
    total / (img.pixels.len().max(1) as f32) < 0.02
}

#[test]
fn corpus_meets_contrast() {
    let Some(images) = corpus() else { return };
    for (f, img) in &images {
        for o in MODES {
            check_contrast(&generate(img, &o), o.mode == Mode::Light);
        }
        eprintln!("contrast ok: {f}");
    }
}

#[test]
fn corpus_is_deterministic_and_distinct() {
    let Some(images) = corpus() else { return };
    for (f, img) in &images {
        assert_eq!(
            generate(img, &Options::default()),
            generate(img, &Options::default()),
            "{f}"
        );
        for o in MODES {
            assert_distinct(&generate(img, &o), &format!("{f} {o:?}"));
        }
    }
}

#[test]
fn corpus_fidelity_bounds() {
    let Some(images) = corpus() else { return };
    let failures: Vec<String> = images
        .iter()
        .flat_map(|(f, img)| fidelity_failures(f, img).0)
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn corpus_ansi_slots_near_anchors() {
    let Some(images) = corpus() else { return };
    for (f, img) in &images {
        check_anchors(f, img);
    }
}

#[test]
fn corpus_background_is_dark_and_muted() {
    let Some(images) = corpus() else { return };
    for (f, img) in &images {
        for o in MODES {
            let bg = generate(img, &o).background.to_lab().to_lch();
            match o.mode {
                Mode::Dark => assert!(bg.l <= 0.20 && bg.c <= 0.04, "{f} {o:?} {bg:?}"),
                Mode::Light => assert!(bg.l >= 0.95 && bg.c <= 0.04, "{f} {o:?} {bg:?}"),
            }
        }
    }
}

#[test]
fn corpus_monochrome_images_stay_gray_and_spaced() {
    let Some(images) = corpus() else { return };
    for (f, img) in images.iter().filter(|(_, img)| is_monochrome(img)) {
        for mode in [Mode::Dark, Mode::Light] {
            let o = Options {
                mode,
                order: SlotOrder::Wallpaper,
            };
            let p = generate(img, &o);
            for c in &p.colors[1..7] {
                assert!(c.to_lab().to_lch().c < 0.03, "{f} {}", c.hex());
            }
            assert_gray_spacing(&p, &format!("{f} {mode:?}"));
        }
    }
}
