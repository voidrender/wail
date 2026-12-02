//! The `wail` command-line front end.

mod args;
mod run;

use args::Action;
use std::ffi::OsString;

const HELP: &str = "\
wail: generate a color palette from an image

Usage: wail -i <image> [options]

Options:
  -i <path>          Input image (required)
  -l                 Generate a light palette
  -s                 Do not send escape sequences to open terminals
  -q                 Quiet: print nothing except errors
  -n, -e             Accepted and ignored (pywal compatibility)
      --ansi         Hue-anchored slot mapping
      --print        Print swatches to stdout, write nothing to disk
      --json         Print colors.json to stdout, write nothing to disk
      --out <dir>    Output directory (default: $XDG_CACHE_HOME/wail)
      --templates <dir>
                     Template directory (default: $XDG_CONFIG_HOME/wail/templates)
      --polaroid <path>
                     Also write a pixel-art polaroid of the palette as a PNG
      --polaroid-title <text>
                     Polaroid label (default: the image's file name)
  -h, --help         Show this help
  -V, --version      Show the version
";

/// Runs the CLI and returns the process exit code.
pub fn main(argv: impl Iterator<Item = OsString>) -> i32 {
    match args::parse(argv) {
        Ok(Action::Help) => {
            run::write_stdout(HELP);
            0
        }
        Ok(Action::Version) => {
            run::write_stdout(&format!("wail {}\n", env!("CARGO_PKG_VERSION")));
            0
        }
        Ok(Action::Run(a)) => match run::run(&a) {
            Ok(()) => 0,
            Err(msg) => {
                eprintln!("wail: {msg}");
                1
            }
        },
        Err(msg) => {
            eprintln!("wail: {msg}");
            eprintln!("Try 'wail --help' for usage.");
            2
        }
    }
}
