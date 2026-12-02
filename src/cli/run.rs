//! The main `wail` run: decode, generate, write outputs.

use super::args::Args;
use std::fs::{self, OpenOptions};
use std::io::{IsTerminal, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use wail::{Mode, Options, Palette, SlotOrder, decode_file, encode_png, generate, render_polaroid};

const O_NONBLOCK: i32 = 0o4000;
const O_NOCTTY: i32 = 0o400;
const MAX_DIM: u32 = 256;

pub fn run(a: &Args) -> Result<(), String> {
    let wallpaper =
        std::path::absolute(&a.image).map_err(|e| format!("{}: {e}", a.image.display()))?;
    // colors.json and {wallpaper} hold the path as text. A lossy conversion
    // would name a different file, so refuse before writing anything.
    if wallpaper.to_str().is_none() {
        return Err(format!(
            "{}: wallpaper path is not valid UTF-8",
            wallpaper.display()
        ));
    }
    let image =
        decode_file(&a.image, MAX_DIM).map_err(|e| format!("{}: {e}", a.image.display()))?;
    let options = Options {
        mode: if a.light { Mode::Light } else { Mode::Dark },
        order: if a.ansi {
            SlotOrder::Ansi
        } else {
            SlotOrder::Wallpaper
        },
    };
    let palette = generate(&image, &options);

    // Asked for by path, so it is written even with --json or --print.
    if let Some(path) = &a.polaroid {
        let label = match &a.polaroid_title {
            Some(title) => title.into(),
            None => a.image.file_stem().unwrap_or_default().to_string_lossy(),
        };
        let png = encode_png(&render_polaroid(&image, &palette, &label));
        write_atomic(path, &png)?;
    }

    if a.json {
        write_stdout(&format!("{}\n", palette.to_json(&wallpaper)));
        return Ok(());
    }
    if a.print {
        print_swatches(&palette);
        return Ok(());
    }

    let out = match &a.out {
        Some(p) => p.clone(),
        None => env_dir("XDG_CACHE_HOME", ".cache")?.join("wail"),
    };
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let sequences = palette.sequences();
    write_atomic(
        &out.join("colors.json"),
        palette.to_json(&wallpaper).as_bytes(),
    )?;
    write_atomic(&out.join("colors"), palette.colors_file().as_bytes())?;
    write_atomic(&out.join("sequences"), sequences.as_bytes())?;

    let templates = match &a.templates {
        Some(p) => Some(p.clone()),
        None => env_dir("XDG_CONFIG_HOME", ".config")
            .ok()
            .map(|d| d.join("wail/templates")),
    };
    let template_result = match templates {
        Some(dir) => render_templates(&palette, &wallpaper, &dir, &out, a.quiet),
        None => Ok(()),
    };

    if !a.skip_sequences {
        write_terminals(Path::new("/dev/pts"), current_uid(), sequences.as_bytes());
    }
    if !a.quiet {
        print_swatches(&palette);
    }
    template_result
}

/// `$<xdg>` if it is an absolute path, else `$HOME/<fallback>`. The XDG
/// base directory spec says to ignore relative values.
fn env_dir(xdg: &str, fallback: &str) -> Result<PathBuf, String> {
    let get = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    if let Some(d) = get(xdg).map(PathBuf::from).filter(|d| d.is_absolute()) {
        return Ok(d);
    }
    get("HOME")
        .map(|h| PathBuf::from(h).join(fallback))
        .ok_or_else(|| format!("neither {xdg} nor HOME is set"))
}

fn current_uid() -> u32 {
    fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(u32::MAX)
}

/// The temporary file `write_atomic` uses for `path`. The process id keeps
/// two overlapping runs from writing the same temporary file.
fn temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}.wail-tmp", std::process::id()))
}

/// Writes `data` to `path` through a temporary file in the same directory.
fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let tmp = temp_path(path);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_data()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(err)
}

fn render_templates(
    palette: &Palette,
    wallpaper: &Path,
    dir: &Path,
    out: &Path,
    quiet: bool,
) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    let warn = |path: &Path, msg: &dyn std::fmt::Display| {
        if !quiet {
            eprintln!("wail: {}: {msg}", path.display());
        }
    };
    let mut first_error = None;
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            warn(&path, &"file name is not valid UTF-8, skipped");
            continue;
        };
        if name.starts_with('.') || !path.is_file() {
            continue;
        }
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                warn(&path, &format_args!("{e}, skipped"));
                continue;
            }
        };
        match palette.render_template(&text, wallpaper) {
            Ok(rendered) => {
                if let Err(e) = write_atomic(&out.join(name), rendered.as_bytes()) {
                    first_error.get_or_insert(e);
                }
            }
            Err(e) => warn(&path, &e),
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Writes `data` to every `<pts_dir>/<digits>` owned by `uid`. Opens are
/// non-blocking and every error is ignored, so a stalled terminal cannot hang
/// or fail the run.
fn write_terminals(pts_dir: &Path, uid: u32, data: &[u8]) {
    let Ok(entries) = fs::read_dir(pts_dir) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name();
        let digits = name
            .to_str()
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !digits || entry.metadata().ok().map(|m| m.uid()) != Some(uid) {
            continue;
        }
        if let Ok(mut f) = OpenOptions::new()
            .write(true)
            .custom_flags(O_NONBLOCK | O_NOCTTY)
            .open(entry.path())
        {
            let _ = f.write_all(data);
        }
    }
}

/// Writes to stdout, ignoring errors such as a closed pipe.
pub fn write_stdout(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

fn print_swatches(p: &Palette) {
    let color = std::io::stdout().is_terminal();
    let mut out = String::new();
    let block = |out: &mut String, c: wail::Rgb| {
        if color {
            out.push_str(&format!("\x1b[48;2;{};{};{}m      \x1b[0m ", c.r, c.g, c.b));
        }
    };
    for row in p.colors.chunks(8) {
        for c in row {
            block(&mut out, *c);
        }
        if color {
            out.push('\n');
        }
        for c in row {
            out.push_str(&format!("{} ", c.hex()));
        }
        out.push('\n');
    }
    for (label, c) in [
        ("background", p.background),
        ("foreground", p.foreground),
        ("cursor", p.cursor),
    ] {
        block(&mut out, c);
        out.push_str(&format!("{label} {}\n", c.hex()));
    }
    write_stdout(&out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wail-pts-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_only_numeric_files_owned_by_uid() {
        let dir = scratch("owned");
        for n in ["0", "12", "ptmx", "1a"] {
            fs::write(dir.join(n), "").unwrap();
        }
        fs::create_dir(dir.join("7")).unwrap();
        write_terminals(&dir, current_uid(), b"seq");
        for n in ["0", "12"] {
            assert_eq!(fs::read(dir.join(n)).unwrap(), b"seq", "{n}");
        }
        for n in ["ptmx", "1a"] {
            assert!(fs::read(dir.join(n)).unwrap().is_empty(), "{n}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skips_files_of_other_users() {
        let dir = scratch("other");
        fs::write(dir.join("3"), "").unwrap();
        write_terminals(&dir, current_uid().wrapping_add(1), b"seq");
        assert!(fs::read(dir.join("3")).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stalled_fifo_does_not_block() {
        let dir = scratch("fifo");
        let fifo = dir.join("5");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        fs::write(dir.join("6"), "").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let d = dir.clone();
        std::thread::spawn(move || {
            write_terminals(&d, current_uid(), b"seq");
            let _ = tx.send(());
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(2));
        if finished.is_err() {
            // Unblock the stuck writer so the test process can exit cleanly.
            let _ = fs::File::open(&fifo);
        }
        assert!(finished.is_ok(), "write_terminals blocked on a FIFO");
        assert_eq!(fs::read(dir.join("6")).unwrap(), b"seq");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_directory_is_ignored() {
        write_terminals(Path::new("/nonexistent/pts"), 0, b"seq");
    }

    #[test]
    fn temp_path_is_hidden_and_unique_per_process() {
        let tmp = temp_path(Path::new("/out/colors.json"));
        let want = format!("/out/.colors.json.{}.wail-tmp", std::process::id());
        assert_eq!(tmp, PathBuf::from(want));
    }

    #[test]
    fn atomic_write_leaves_no_temp_file() {
        let dir = scratch("atomic");
        write_atomic(&dir.join("f"), b"hi").unwrap();
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["f"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
