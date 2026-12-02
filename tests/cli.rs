use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

#[derive(Deserialize)]
struct Colors {
    wallpaper: String,
    special: Special,
}

#[derive(Deserialize)]
struct Special {
    background: String,
}

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(test: &str) -> Env {
        let root = std::env::temp_dir().join(format!("wail-cli-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Env { root }
    }

    fn cache(&self) -> PathBuf {
        self.root.join("cache/wail")
    }

    fn templates(&self) -> PathBuf {
        self.root.join("config/wail/templates")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_wail"))
            .env("HOME", &self.root)
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn fixture(name: &str) -> String {
    format!("{FIXTURES}/{name}")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn read_colors(dir: &Path) -> Colors {
    serde_json::from_str(&fs::read_to_string(dir.join("colors.json")).unwrap()).unwrap()
}

fn bg_lightness(hex: &str) -> u32 {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap();
    (n >> 16) + ((n >> 8) & 0xff) + (n & 0xff)
}

#[test]
fn writes_pywal_layout() {
    let env = Env::new("layout");
    assert!(!env.cache().exists());
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "-n", "-q", "-e", "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    for f in ["colors.json", "colors", "sequences"] {
        assert!(env.cache().join(f).is_file(), "{f} missing");
    }
    assert_eq!(
        fs::read_to_string(env.cache().join("colors"))
            .unwrap()
            .lines()
            .count(),
        16
    );
    let leftovers: Vec<_> = fs::read_dir(env.cache())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".wail-tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn renders_templates_and_skips_bad_ones() {
    let env = Env::new("templates");
    let t = env.templates();
    fs::create_dir_all(&t).unwrap();
    fs::write(t.join("good.conf"), "x={color1.strip}").unwrap();
    fs::write(t.join("bad.conf"), "{nope}").unwrap();
    fs::write(t.join("binary.conf"), [0xff, 0xfe, 0x00]).unwrap();
    fs::write(t.join(".hidden"), "{color1}").unwrap();
    fs::write(t.join(".good.conf.wail-tmp"), "{color1}").unwrap();
    fs::create_dir(t.join("subdir")).unwrap();
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let good = fs::read_to_string(env.cache().join("good.conf")).unwrap();
    assert!(good.starts_with("x=") && good.len() == 8, "{good}");
    for skipped in [
        "bad.conf",
        "binary.conf",
        ".hidden",
        ".good.conf.wail-tmp",
        "subdir",
    ] {
        assert!(!env.cache().join(skipped).exists(), "{skipped} written");
    }
    let err = stderr(&o);
    assert!(err.contains("bad.conf"), "{err}");
    assert!(err.contains("unknown placeholder {nope}"), "{err}");
    assert!(err.contains("binary.conf"), "{err}");
}

#[test]
fn quiet_suppresses_template_warnings() {
    let env = Env::new("quiet-warn");
    fs::create_dir_all(env.templates()).unwrap();
    fs::write(env.templates().join("bad.conf"), "{nope}").unwrap();
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "-s", "-q"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(stderr(&o).is_empty());
}

#[test]
fn templates_flag_overrides_default() {
    let env = Env::new("templates-flag");
    let t = env.root.join("mine");
    fs::create_dir_all(&t).unwrap();
    fs::write(t.join("a.txt"), "{background}").unwrap();
    let o = env.run(&[
        "-i",
        &fixture("pal-plasma.png"),
        "-s",
        "-q",
        "--templates",
        t.to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(env.cache().join("a.txt").is_file());
}

#[test]
fn relative_path_with_spaces_is_absolute_in_json() {
    let env = Env::new("spaces");
    let name = "my wall \"1\".png";
    fs::copy(fixture("pal-plasma.png"), env.root.join(name)).unwrap();
    let o = env.run(&["-i", name, "-q", "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let c = read_colors(&env.cache());
    assert_eq!(Path::new(&c.wallpaper), env.root.join(name));
}

#[test]
fn symlink_not_resolved() {
    let env = Env::new("symlink");
    let link = env.root.join("link.png");
    std::os::unix::fs::symlink(fixture("pal-plasma.png"), &link).unwrap();
    let o = env.run(&["-i", "link.png", "-q", "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let c = read_colors(&env.cache());
    assert!(c.wallpaper.ends_with("link.png"), "{}", c.wallpaper);
}

#[test]
fn corrupt_image_exits_1() {
    let env = Env::new("corrupt");
    let o = env.run(&["-i", &fixture("trunc.jpg"), "-s"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).starts_with("wail: "), "{}", stderr(&o));
    assert!(stderr(&o).contains("trunc.jpg"));
    assert!(!env.cache().join("colors.json").exists());
}

#[test]
fn non_utf8_wallpaper_path_exits_1() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let env = Env::new("non-utf8");
    let name = OsStr::from_bytes(b"wall\xff.png");
    fs::copy(fixture("pal-plasma.png"), env.root.join(name)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_wail"))
        .env("HOME", &env.root)
        .env("XDG_CACHE_HOME", env.root.join("cache"))
        .current_dir(&env.root)
        .arg("-i")
        .arg(name)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("not valid UTF-8"), "{}", stderr(&o));
    assert!(!env.cache().join("colors.json").exists());
}

#[test]
fn missing_image_exits_1() {
    let env = Env::new("missing");
    let o = env.run(&["-i", "nope.png", "-s"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("nope.png"));
}

#[test]
fn unknown_flag_exits_2() {
    let env = Env::new("unknown");
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "--bogus"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("--bogus"));
    assert_eq!(env.run(&[]).status.code(), Some(2));
    assert_eq!(env.run(&["-i"]).status.code(), Some(2));
}

#[test]
fn combined_flags() {
    let env = Env::new("combined");
    let o = env.run(&["-nqe", "-s", "-i", &fixture("pal-plasma.png")]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(o.stdout.is_empty());
}

#[test]
fn json_flag_writes_nothing() {
    let env = Env::new("json");
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "--json", "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let c: Colors = serde_json::from_slice(&o.stdout).unwrap();
    assert!(c.special.background.starts_with('#'));
    assert!(!env.cache().exists());
}

#[test]
fn print_flag_writes_nothing() {
    let env = Env::new("print");
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "--print", "-s"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains('#'), "{out}");
    assert!(!env.cache().exists());
}

#[test]
fn polaroid_flag_writes_a_png() {
    let env = Env::new("polaroid");
    let out = env.root.join("snap.png");
    let o = env.run(&[
        "-i",
        &fixture("pal-plasma.png"),
        "--json",
        "-s",
        "--polaroid",
        out.to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let img = wail::decode_file(&out, 4096).unwrap();
    assert_eq!((img.width, img.height), (1040, 1256));
    assert!(!env.cache().exists());
}

#[test]
fn polaroid_title_replaces_the_file_name() {
    let env = Env::new("polaroid-title");
    let render = |name: &str, extra: &[&str]| {
        let out = env.root.join(name);
        let mut args = vec!["-i", "", "-q", "-s", "--polaroid", out.to_str().unwrap()];
        let img = fixture("pal-plasma.png");
        args[1] = &img;
        args.extend_from_slice(extra);
        let o = env.run(&args);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        wail::decode_file(&out, 4096).unwrap()
    };
    let default = render("a.png", &[]);
    let same = render("b.png", &["--polaroid-title", "pal-plasma"]);
    let other = render("c.png", &["--polaroid-title", "beach day"]);
    assert_eq!(default, same);
    assert_ne!(default, other);
}

#[test]
fn unwritable_polaroid_path_exits_1() {
    let env = Env::new("polaroid-bad");
    let o = env.run(&[
        "-i",
        &fixture("pal-plasma.png"),
        "-q",
        "-s",
        "--polaroid",
        env.root.join("missing/snap.png").to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).starts_with("wail: "));
}

#[test]
fn normal_run_prints_swatches_unless_quiet() {
    let env = Env::new("swatches");
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "-s"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains('#'));
    let q = env.run(&["-i", &fixture("pal-plasma.png"), "-s", "-q"]);
    assert!(q.stdout.is_empty());
}

#[test]
fn light_flag_changes_background() {
    let env = Env::new("light");
    let bg = |extra: &[&str]| {
        let mut args = vec!["-i", "", "-q", "-s", "--json"];
        let img = fixture("pal-plasma.png");
        args[1] = &img;
        args.extend_from_slice(extra);
        let o = env.run(&args);
        let c: Colors = serde_json::from_slice(&o.stdout).unwrap();
        bg_lightness(&c.special.background)
    };
    assert!(bg(&["-l"]) > bg(&[]));
}

#[test]
fn unwritable_out_dir_exits_1() {
    let env = Env::new("unwritable");
    fs::write(env.root.join("file"), "x").unwrap();
    let o = env.run(&[
        "-i",
        &fixture("pal-plasma.png"),
        "-s",
        "--out",
        env.root.join("file/sub").to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).starts_with("wail: "));
}

#[test]
fn help_and_version() {
    let env = Env::new("help");
    let h = env.run(&["--help"]);
    assert_eq!(h.status.code(), Some(0));
    let text = String::from_utf8_lossy(&h.stdout);
    for flag in [
        "-i",
        "-l",
        "-s",
        "-q",
        "-n",
        "-e",
        "--ansi",
        "--print",
        "--json",
        "--out",
        "--templates",
        "--polaroid",
        "--polaroid-title",
        "-h",
        "-V",
    ] {
        assert!(text.contains(flag), "help lacks {flag}");
    }
    let v = env.run(&["--version"]);
    assert_eq!(
        String::from_utf8_lossy(&v.stdout),
        concat!("wail ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

#[test]
fn empty_xdg_cache_home_falls_back_to_home() {
    let env = Env::new("xdg-empty");
    let o = Command::new(env!("CARGO_BIN_EXE_wail"))
        .env("HOME", &env.root)
        .env("XDG_CACHE_HOME", "")
        .env("XDG_CONFIG_HOME", env.root.join("config"))
        .args(["-i", &fixture("pal-plasma.png"), "-q", "-s"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(env.root.join(".cache/wail/colors.json").is_file());
}

#[test]
fn relative_xdg_dirs_fall_back_to_home() {
    let env = Env::new("xdg-relative");
    let t = env.root.join(".config/wail/templates");
    fs::create_dir_all(&t).unwrap();
    fs::write(t.join("t.conf"), "{color1}").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_wail"))
        .env("HOME", &env.root)
        .env("XDG_CACHE_HOME", "cache")
        .env("XDG_CONFIG_HOME", "config")
        .current_dir(&env.root)
        .args(["-i", &fixture("pal-plasma.png"), "-q", "-s"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(env.root.join(".cache/wail/colors.json").is_file());
    assert!(env.root.join(".cache/wail/t.conf").is_file());
    assert!(!env.root.join("cache").exists());
}

#[test]
fn closed_stdout_does_not_panic() {
    let env = Env::new("closed-stdout");
    let mut child = Command::new(env!("CARGO_BIN_EXE_wail"))
        .env("HOME", &env.root)
        .env("XDG_CACHE_HOME", env.root.join("cache"))
        .env("XDG_CONFIG_HOME", env.root.join("config"))
        .args(["-i", &fixture("pal-plasma.png"), "--json", "-s"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let o = child.wait_with_output().unwrap();
    assert_ne!(o.status.code(), Some(101), "{}", stderr(&o));
    assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
}

#[test]
fn i_in_the_middle_of_a_group_exits_2() {
    let env = Env::new("i-group");
    let o = env.run(&["-iq", &fixture("pal-plasma.png")]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("-i must be last in a flag group"));
}

#[test]
fn template_write_failure_still_finishes_other_work() {
    let env = Env::new("tmpl-write-fail");
    let t = env.templates();
    fs::create_dir_all(&t).unwrap();
    fs::write(t.join("a.conf"), "{color1}").unwrap();
    fs::write(t.join("b.conf"), "{color2}").unwrap();
    // A directory with the target's name makes the rename of a.conf fail.
    fs::create_dir_all(env.cache().join("a.conf")).unwrap();
    let o = env.run(&["-i", &fixture("pal-plasma.png"), "-s"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("a.conf"));
    assert!(env.cache().join("b.conf").is_file());
    assert!(String::from_utf8_lossy(&o.stdout).contains('#'));
}
