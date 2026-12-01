//! Contract test: wraith can switch from `wal` to `wail` with no other change.

use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

// Copied from wraith/tui/src/theme.rs (imports aside).
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct PywalColors {
    pub wallpaper: Option<String>,
    pub colors: PywalColorMap,
    pub special: PywalSpecial,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct PywalSpecial {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PywalColorMap {
    pub color0: String,
    pub color1: String,
    pub color2: String,
    pub color3: String,
    pub color4: String,
    pub color5: String,
    pub color6: String,
    pub color7: String,
    pub color8: String,
    pub color9: String,
    pub color10: String,
    pub color11: String,
    pub color12: String,
    pub color13: String,
    pub color14: String,
    pub color15: String,
}

const TEMPLATES: [&str; 6] = [
    "colors-ghostty.conf",
    "colors-gtk4.css",
    "colors-hyprland.lua",
    "colors-rofi.rasi",
    "colors-swaync.css",
    "colors-waybar.css",
];

fn is_hex(s: &str) -> bool {
    s.len() == 7
        && s.starts_with('#')
        && s[1..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_hex6(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Checks that `s` is `rgba(r,g,b, a)` with 0..=255 channels and a numeric alpha.
/// pywal's `.rgb` modifier yields `r,g,b` without spaces, and wail matches it.
fn is_rgba(s: &str) -> bool {
    let Some(inner) = s.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) else {
        return false;
    };
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    parts.len() == 4
        && parts[..3].iter().all(|p| p.parse::<u8>().is_ok())
        && parts[3].parse::<f32>().is_ok()
}

/// Every `rgba(` occurrence in `text` must be a well-formed `rgba(r, g, b, a)`.
fn check_rgba_calls(name: &str, text: &str) {
    for (i, _) in text.match_indices("rgba(") {
        let end = text[i..]
            .find(')')
            .unwrap_or_else(|| panic!("{name}: unclosed rgba"));
        let call = &text[i..=i + end];
        assert!(is_rgba(call), "{name}: bad rgba call {call:?}");
    }
}

fn check_define_colors(name: &str, text: &str) {
    let mut n = 0;
    for line in text.lines().filter(|l| l.starts_with("@define-color ")) {
        n += 1;
        let value = line
            .splitn(3, ' ')
            .nth(2)
            .and_then(|v| v.strip_suffix(';'))
            .unwrap_or_else(|| panic!("{name}: malformed line {line:?}"));
        // alpha(@name, .4) references another color and is valid GTK CSS.
        assert!(
            is_hex(value) || is_rgba(value) || value.starts_with("alpha(@"),
            "{name}: bad color value in {line:?}"
        );
    }
    assert!(n > 0, "{name}: no @define-color lines");
    check_rgba_calls(name, text);
}

fn run_case(image: &str, light: bool) {
    let tag = format!("{image}-{}", if light { "light" } else { "dark" });
    let root: PathBuf =
        std::env::temp_dir().join(format!("wail-wraith-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let out = root.join("out");
    let input = format!("{FIXTURES}/{image}");

    let mut args = vec!["-i", &input, "-n", "-q", "-e", "-s"];
    if light {
        args.push("-l");
    }
    let templates = format!("{FIXTURES}/wraith-templates");
    args.extend(["--templates", &templates, "--out", out.to_str().unwrap()]);
    let o = Command::new(env!("CARGO_BIN_EXE_wail"))
        .env("HOME", &root)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .current_dir(&root)
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{tag}: {}",
        String::from_utf8_lossy(&o.stderr)
    );

    let read = |p: &Path| fs::read_to_string(p).unwrap();
    let json: PywalColors = serde_json::from_str(&read(&out.join("colors.json"))).unwrap();

    // wraith's current_wallpaper() compares json["wallpaper"] as a PathBuf.
    assert_eq!(json.wallpaper.as_deref(), Some(input.as_str()), "{tag}");
    assert!(Path::new(&input).is_absolute());

    let c = &json.colors;
    let values = [
        &c.color0,
        &c.color1,
        &c.color2,
        &c.color3,
        &c.color4,
        &c.color5,
        &c.color6,
        &c.color7,
        &c.color8,
        &c.color9,
        &c.color10,
        &c.color11,
        &c.color12,
        &c.color13,
        &c.color14,
        &c.color15,
        &json.special.background,
        &json.special.foreground,
        &json.special.cursor,
    ];
    for v in values {
        assert!(is_hex(v), "{tag}: bad hex {v:?}");
    }
    let bg = u32::from_str_radix(&json.special.background[1..], 16).unwrap();
    let sum = (bg >> 16) + ((bg >> 8) & 0xff) + (bg & 0xff);
    assert_eq!(
        sum > 384,
        light,
        "{tag}: background {}",
        json.special.background
    );

    for name in TEMPLATES {
        let text = read(&out.join(name));
        assert!(
            !text.contains("{color"),
            "{tag}: {name} has unrendered placeholder"
        );
        assert!(
            !text.contains("{{") && !text.contains("}}"),
            "{tag}: {name} has doubled braces"
        );
        assert!(
            !text.contains("{background") && !text.contains("{foreground"),
            "{tag}: {name}"
        );
    }

    let ghostty = read(&out.join("colors-ghostty.conf"));
    assert!(
        ghostty.contains(&format!("background = {}", json.special.background)),
        "{tag}"
    );
    assert!(
        ghostty.contains(&format!("palette = 15={}", c.color15)),
        "{tag}"
    );

    let lua = read(&out.join("colors-hyprland.lua"));
    assert!(lua.contains('{') && lua.contains('}'), "{tag}: lua braces");
    assert!(lua.trim_start().starts_with("return {"), "{tag}");
    assert!(lua.trim_end().ends_with('}'), "{tag}");
    let mut rgb_count = 0;
    for (i, _) in lua.match_indices("rgb(") {
        let rest = &lua[i + 4..];
        let digits = &rest[..rest.find(')').unwrap()];
        assert!(is_hex6(digits), "{tag}: bad lua rgb({digits})");
        rgb_count += 1;
    }
    assert_eq!(rgb_count, 19, "{tag}");
    assert!(
        lua.contains(&format!("color4  = \"rgb({})\"", &c.color4[1..])),
        "{tag}"
    );

    let rofi = read(&out.join("colors-rofi.rasi"));
    assert!(
        rofi.contains(&format!("bg:          {}B3;", json.special.background)),
        "{tag}"
    );
    assert!(
        rofi.trim_start().starts_with("* {") || rofi.contains("\n* {"),
        "{tag}"
    );

    for name in ["colors-gtk4.css", "colors-swaync.css", "colors-waybar.css"] {
        let text = read(&out.join(name));
        check_define_colors(&format!("{tag}/{name}"), &text);
    }
    let gtk = read(&out.join("colors-gtk4.css"));
    assert!(gtk.contains("window,\ndialog {\n"), "{tag}: gtk4 escapes");
    assert!(
        gtk.contains(&format!("@define-color accent_bg_color {};", c.color4)),
        "{tag}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn png_dark() {
    run_case("pal-plasma.png", false);
}

#[test]
fn png_light() {
    run_case("pal-plasma.png", true);
}

#[test]
fn jpg_dark() {
    run_case("pal-plasma.jpg", false);
}

#[test]
fn jpg_light() {
    run_case("pal-plasma.jpg", true);
}
