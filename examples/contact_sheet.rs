//! Renders an HTML contact sheet for a directory of images.
//!
//! Usage: `cargo run --release --example contact_sheet -- <dir> > sheet.html`
//!
//! Each row shows a thumbnail, then the dark and light palettes.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use wail::{Mode, Options, Palette, Rgb, SlotOrder, decode_file, generate};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Percent-encodes a path's raw bytes for use in a `file://` URL, so two
/// names that differ only in bytes that are not UTF-8 get different URLs.
fn file_url(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut url = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            url.push(b as char);
        } else {
            let _ = write!(url, "%{b:02X}");
        }
    }
    url
}

/// Black or white, whichever reads better on the swatch.
fn label_color(c: Rgb) -> &'static str {
    if c.luminance() > 0.179 {
        "#000"
    } else {
        "#fff"
    }
}

fn swatch(out: &mut String, c: Rgb, name: &str) {
    let _ = write!(
        out,
        "<div class=\"sw\" style=\"background:{};color:{}\"><b>{}</b>{}</div>",
        c.hex(),
        label_color(c),
        name,
        c.hex()
    );
}

fn palette_html(out: &mut String, title: &str, p: &Palette) {
    let _ = write!(
        out,
        "<div class=\"pal\"><h3>{title}</h3><div class=\"grid\">"
    );
    for (i, c) in p.colors.iter().enumerate() {
        swatch(out, *c, &i.to_string());
    }
    swatch(out, p.background, "bg");
    swatch(out, p.foreground, "fg");
    out.push_str("</div></div>");
}

fn main() {
    let Some(arg) = std::env::args_os().nth(1) else {
        eprintln!("usage: contact_sheet <dir>");
        std::process::exit(2);
    };
    let dir = std::fs::canonicalize(&arg).unwrap_or_else(|e| {
        eprintln!("{}: {e}", Path::new(&arg).display());
        std::process::exit(1);
    });
    let entries = std::fs::read_dir(&dir).and_then(|rd| {
        rd.map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<PathBuf>>>()
    });
    let mut paths = entries.unwrap_or_else(|e| {
        eprintln!("{}: {e}", dir.display());
        std::process::exit(1);
    });
    paths.retain(|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
    });
    paths.sort();

    let mut out = String::from(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>wail contact sheet</title>\
<style>\
body{background:#808080;margin:0;padding:16px;font:13px sans-serif;color:#000}\
.row{display:flex;flex-wrap:wrap;gap:16px;align-items:flex-start;background:#a0a0a0;padding:12px;margin-bottom:16px;border-radius:6px}\
.thumb{width:240px}.thumb img{width:240px;height:150px;object-fit:cover;display:block}\
.thumb p{margin:4px 0 0;word-break:break-all}\
.pal h3{margin:0 0 4px;font-size:13px}\
.grid{display:grid;grid-template-columns:repeat(9,64px);gap:2px}\
.sw{height:44px;font:11px monospace;display:flex;flex-direction:column;align-items:center;justify-content:center}\
</style></head><body>\n",
    );
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let _ = write!(
            out,
            "<div class=\"row\"><div class=\"thumb\"><img src=\"{}\" alt=\"{}\"><p>{}</p></div>",
            escape(&file_url(path)),
            escape(&name),
            escape(&name)
        );
        match decode_file(path, 256) {
            Ok(img) => {
                for (title, mode) in [("dark", Mode::Dark), ("light", Mode::Light)] {
                    let o = Options {
                        mode,
                        order: SlotOrder::Wallpaper,
                    };
                    palette_html(&mut out, title, &generate(&img, &o));
                }
            }
            Err(e) => {
                let _ = write!(out, "<p>decode failed: {}</p>", escape(&format!("{e:?}")));
            }
        }
        out.push_str("</div>\n");
    }
    out.push_str("</body></html>\n");
    print!("{out}");
}
