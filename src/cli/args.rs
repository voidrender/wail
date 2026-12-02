//! Command-line argument parsing.

use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub struct Args {
    pub image: PathBuf,
    pub light: bool,
    pub skip_sequences: bool,
    pub quiet: bool,
    pub ansi: bool,
    pub print: bool,
    pub json: bool,
    pub out: Option<PathBuf>,
    pub templates: Option<PathBuf>,
    pub polaroid: Option<PathBuf>,
    pub polaroid_title: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Run(Args),
    Help,
    Version,
}

/// Parses arguments (without the program name).
pub fn parse(argv: impl Iterator<Item = OsString>) -> Result<Action, String> {
    let mut argv = argv;
    let mut image = None;
    let mut a = Args {
        image: PathBuf::new(),
        light: false,
        skip_sequences: false,
        quiet: false,
        ansi: false,
        print: false,
        json: false,
        out: None,
        templates: None,
        polaroid: None,
        polaroid_title: None,
    };
    while let Some(arg) = argv.next() {
        let Some(s) = arg.to_str() else {
            return Err(format!("unknown argument {arg:?}"));
        };
        if let Some(long) = s.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(OsString::from(v))),
                None => (long, None),
            };
            match name {
                "help" => return Ok(Action::Help),
                "version" => return Ok(Action::Version),
                "ansi" => a.ansi = true,
                "print" => a.print = true,
                "json" => a.json = true,
                "out" | "templates" | "polaroid" => {
                    let v = inline
                        .or_else(|| argv.next())
                        .ok_or_else(|| format!("--{name} needs a value"))?;
                    let slot = match name {
                        "out" => &mut a.out,
                        "templates" => &mut a.templates,
                        _ => &mut a.polaroid,
                    };
                    *slot = Some(v.into());
                }
                "polaroid-title" => {
                    let v = inline
                        .or_else(|| argv.next())
                        .ok_or("--polaroid-title needs a value")?;
                    let title = v
                        .into_string()
                        .map_err(|v| format!("--polaroid-title {v:?} is not valid UTF-8"))?;
                    a.polaroid_title = Some(title);
                }
                _ => return Err(format!("unknown flag --{name}")),
            }
        } else if let Some(shorts) = s.strip_prefix('-').filter(|r| !r.is_empty()) {
            for (idx, c) in shorts.char_indices() {
                match c {
                    'h' => return Ok(Action::Help),
                    'V' => return Ok(Action::Version),
                    'l' => a.light = true,
                    's' => a.skip_sequences = true,
                    'q' => a.quiet = true,
                    'n' | 'e' => {}
                    'i' => {
                        if idx + 1 != shorts.len() {
                            return Err("-i must be last in a flag group".into());
                        }
                        image = Some(argv.next().ok_or("-i needs a value")?);
                    }
                    _ => return Err(format!("unknown flag -{c}")),
                }
            }
        } else {
            return Err(format!("unexpected argument '{s}'"));
        }
    }
    a.image = image.ok_or("missing required -i <image>")?.into();
    if a.polaroid_title.is_some() && a.polaroid.is_none() {
        return Err("--polaroid-title needs --polaroid".into());
    }
    Ok(Action::Run(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Action, String> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Args {
        match p(args).unwrap() {
            Action::Run(a) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn combined_short_flags() {
        let a = run(&["-nqe", "-ls", "-i", "x.png"]);
        assert!(a.quiet && a.light && a.skip_sequences);
        assert_eq!(a.image, PathBuf::from("x.png"));
    }

    #[test]
    fn long_flags_and_values() {
        let a = run(&[
            "-i",
            "x",
            "--ansi",
            "--print",
            "--json",
            "--out",
            "o",
            "--templates=t",
            "--polaroid",
            "p.png",
        ]);
        assert!(a.ansi && a.print && a.json);
        assert_eq!(a.out, Some("o".into()));
        assert_eq!(a.templates, Some("t".into()));
        assert_eq!(a.polaroid, Some("p.png".into()));
        assert_eq!(a.polaroid_title, None);
    }

    #[test]
    fn polaroid_title() {
        let a = run(&[
            "-i",
            "x",
            "--polaroid",
            "p.png",
            "--polaroid-title",
            "my desk",
        ]);
        assert_eq!(a.polaroid_title.as_deref(), Some("my desk"));
        let a = run(&["--polaroid-title=", "--polaroid=p.png", "-i", "x"]);
        assert_eq!(a.polaroid_title.as_deref(), Some(""));
        let e = p(&["-i", "x", "--polaroid-title", "t"]).unwrap_err();
        assert!(e.contains("needs --polaroid"), "{e}");
        assert!(p(&["-i", "x", "--polaroid", "p", "--polaroid-title"]).is_err());
    }

    #[test]
    fn i_last_in_group_works() {
        assert_eq!(run(&["-qi", "x.png"]).image, PathBuf::from("x.png"));
    }

    #[test]
    fn i_not_last_in_group_is_error() {
        let e = p(&["-iq", "x.png"]).unwrap_err();
        assert!(e.contains("-i must be last in a flag group"));
        assert!(p(&["-ifoo.png"]).is_err());
    }

    #[test]
    fn help_and_version() {
        assert_eq!(p(&["-h"]), Ok(Action::Help));
        assert_eq!(p(&["--help"]), Ok(Action::Help));
        assert_eq!(p(&["-V"]), Ok(Action::Version));
        assert_eq!(p(&["--version"]), Ok(Action::Version));
    }

    #[test]
    fn usage_errors() {
        assert!(p(&[]).is_err());
        assert!(p(&["-i"]).is_err());
        assert!(p(&["-i", "x", "--out"]).is_err());
        assert!(p(&["-i", "x", "--polaroid"]).is_err());
        assert!(p(&["-i", "x", "--bogus"]).is_err());
        assert!(p(&["-i", "x", "-z"]).is_err());
        assert!(p(&["-i", "x", "stray"]).is_err());
    }
}
