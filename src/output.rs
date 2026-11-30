//! Serializers for the palette: colors.json, the plain colors file and the
//! terminal escape sequences file.

use std::fmt::Write;
use std::path::Path;

use crate::Palette;

impl Palette {
    /// Renders pywal's colors.json layout with lowercase hex.
    pub fn to_json(&self, wallpaper: &Path) -> String {
        let mut out = String::with_capacity(768);
        out.push_str("{\n    \"wallpaper\": \"");
        escape_json(&wallpaper.to_string_lossy(), &mut out);
        out.push_str("\",\n    \"alpha\": \"100\",\n\n    \"special\": {\n");
        let _ = write!(
            out,
            "        \"background\": \"{}\",\n        \"foreground\": \"{}\",\n        \"cursor\": \"{}\"\n    }},\n    \"colors\": {{\n",
            self.background.hex(),
            self.foreground.hex(),
            self.cursor.hex()
        );
        for (i, c) in self.colors.iter().enumerate() {
            let sep = if i == 15 { "" } else { "," };
            let _ = writeln!(out, "        \"color{i}\": \"{}\"{sep}", c.hex());
        }
        out.push_str("    }\n}\n");
        out
    }

    /// Renders one `#rrggbb` line per ANSI color.
    pub fn colors_file(&self) -> String {
        let mut out = String::with_capacity(16 * 8);
        for c in &self.colors {
            out.push_str(&c.hex());
            out.push('\n');
        }
        out
    }

    /// Renders the OSC sequences a terminal needs to adopt the palette.
    pub fn sequences(&self) -> String {
        let mut out = String::with_capacity(26 * 16);
        let (bg, fg, cur) = (
            self.background.hex(),
            self.foreground.hex(),
            self.cursor.hex(),
        );
        for (i, c) in self.colors.iter().enumerate() {
            let _ = write!(out, "\x1b]4;{i};{}\x1b\\", c.hex());
        }
        let _ = write!(
            out,
            "\x1b]10;{fg}\x1b\\\x1b]11;{bg}\x1b\\\x1b]12;{cur}\x1b\\\x1b]13;{fg}\x1b\\\
             \x1b]17;{fg}\x1b\\\x1b]19;{bg}\x1b\\\x1b]4;232;{bg}\x1b\\\x1b]4;256;{fg}\x1b\\\
             \x1b]708;{bg}\x1b\\"
        );
        out
    }
}

/// Appends `s` escaped for use inside a JSON string (RFC 8259).
fn escape_json(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb;

    fn fixed() -> Palette {
        let colors = std::array::from_fn(|i| Rgb {
            r: (i * 16) as u8,
            g: 0,
            b: (255 - i * 16) as u8,
        });
        Palette {
            colors,
            background: colors[0],
            foreground: colors[7],
            cursor: colors[7],
        }
    }

    #[test]
    fn json_layout_matches_pywal() {
        let expected = r##"{
    "wallpaper": "/tmp/w.png",
    "alpha": "100",

    "special": {
        "background": "#0000ff",
        "foreground": "#70008f",
        "cursor": "#70008f"
    },
    "colors": {
        "color0": "#0000ff",
        "color1": "#1000ef",
        "color2": "#2000df",
        "color3": "#3000cf",
        "color4": "#4000bf",
        "color5": "#5000af",
        "color6": "#60009f",
        "color7": "#70008f",
        "color8": "#80007f",
        "color9": "#90006f",
        "color10": "#a0005f",
        "color11": "#b0004f",
        "color12": "#c0003f",
        "color13": "#d0002f",
        "color14": "#e0001f",
        "color15": "#f0000f"
    }
}
"##;
        assert_eq!(fixed().to_json(Path::new("/tmp/w.png")), expected);
    }

    #[test]
    fn json_escapes_path() {
        let json = fixed().to_json(Path::new(r#"/tmp/a "b"\c.png"#));
        assert!(json.contains(r#""wallpaper": "/tmp/a \"b\"\\c.png","#));
    }

    #[test]
    fn json_escapes_control_chars() {
        let json = fixed().to_json(Path::new("/tmp/a\tb\nc\r\x08\x0c\x01d.png"));
        assert!(json.contains(r#""wallpaper": "/tmp/a\tb\nc\r\b\f\u0001d.png","#));
    }

    #[test]
    fn colors_file_has_16_lines() {
        let s = fixed().colors_file();
        assert_eq!(s.lines().count(), 16);
        assert!(s.ends_with('\n'));
        assert_eq!(s.lines().next(), Some("#0000ff"));
    }

    #[test]
    fn sequences_order() {
        let s = fixed().sequences();
        assert!(s.starts_with("\x1b]4;0;#0000ff\x1b\\"));
        assert!(s.ends_with("\x1b]708;#0000ff\x1b\\"));
        assert_eq!(s.matches("\x1b\\").count(), 25);
        let tail = "\x1b]4;15;#f0000f\x1b\\\x1b]10;#70008f\x1b\\\x1b]11;#0000ff\x1b\\\
            \x1b]12;#70008f\x1b\\\x1b]13;#70008f\x1b\\\x1b]17;#70008f\x1b\\\
            \x1b]19;#0000ff\x1b\\\x1b]4;232;#0000ff\x1b\\\x1b]4;256;#70008f\x1b\\\
            \x1b]708;#0000ff\x1b\\";
        assert!(s.ends_with(tail));
    }
}
