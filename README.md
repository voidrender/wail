# wail

<p align="center">
  <img src="assets/polaroid.png" alt="A pixel-art polaroid of a green meadow wallpaper, with the 16 colors wail picked from it as swatches on the frame" width="390">
</p>

wail turns a wallpaper into a 16-color terminal palette. It is a Rust library and command-line tool in the same family as pywal, wallust and hellwal. Its flags, output files and template syntax follow pywal, so it can replace `wal` in the [wraith](https://github.com/voidrender/wraith) desktop.

By default wail uses its own directories rather than pywal's, so both can be installed at once. It writes to `$XDG_CACHE_HOME/wail` and reads templates from `$XDG_CONFIG_HOME/wail/templates`. When those variables are unset or not absolute paths, it uses `~/.cache/wail` and `~/.config/wail/templates`. Switching a tool from `wal` to `wail` therefore takes more than the command name. The tool must read rendered files from wail's cache directory, and its templates must move to wail's template directory. A tool that can't change its paths can pass `--out ~/.cache/wal --templates ~/.config/wal/templates` instead, which writes into pywal's cache and overwrites its files.

wail has no crate dependencies. PNG and JPEG decoding, color math, JSON output and template rendering are all written in-house, and the binary depends only on `std`.

## Install

```sh
cargo install wail
```

Rust 1.88 or newer is required. Linux is the only supported platform. To build from a checkout instead, run `cargo install --path .`.

## Usage

```sh
wail -i ~/Pictures/wallpapers/forest.jpg
wail -i forest.jpg -l            # light palette
wail -i forest.jpg --ansi --print
wail -i forest.jpg --json | jq .colors.color1
```

### Flags

pywal-compatible flags:

| Flag | Meaning |
|---|---|
| `-i <path>` | Input image. Required. |
| `-l` | Generate a light palette. |
| `-s` | Skip sending escape sequences to open terminals. |
| `-q` | Quiet. Print nothing except errors. |
| `-n` | Accepted and ignored. pywal uses it to skip setting the wallpaper, and wail never sets it. |
| `-e` | Accepted and ignored. pywal uses it to skip reloading apps, and wail never reloads them. |

wail-only flags:

| Flag | Meaning |
|---|---|
| `--ansi` | Hue-anchored slot mapping. `color1` to `color6` take the image colors closest to red, green, yellow, blue, magenta and cyan. |
| `--print` | Print the palette to stdout as colored swatches with hex codes. Nothing is written to disk. |
| `--json` | Print `colors.json` to stdout. Nothing is written to disk. |
| `--out <dir>` | Output directory. Defaults to `$XDG_CACHE_HOME/wail`, then `~/.cache/wail`. |
| `--templates <dir>` | Template directory. Defaults to `$XDG_CONFIG_HOME/wail/templates`, then `~/.config/wail/templates`. |
| `--polaroid <path>` | Also write a pixel-art polaroid of the palette to `<path>` as a PNG. See [Polaroid](#polaroid). |
| `--polaroid-title <text>` | Label for the polaroid instead of the image's file name. Requires `--polaroid`. |
| `-h`, `--help` | Show help. |
| `-V`, `--version` | Show the version. |

By default `color1` to `color6` hold the wallpaper's six most prominent accents, strongest first. The exit status is 0 on success. It is non-zero if the image cannot be read or decoded, or the output directory cannot be written.

## Output

A normal run writes these files to the output directory:

- `colors.json` uses pywal's schema: `wallpaper`, `alpha`, `special` (`background`, `foreground`, `cursor`) and `colors` (`color0` to `color15`). Hex values are lowercase `#rrggbb`.
- `colors` holds sixteen lines, one `#rrggbb` each.
- `sequences` holds the OSC escape sequences in pywal's format. A shell can `cat` it at startup to apply the palette.
- One rendered file for each template in the template directory, under the same filename.

Unless `-s` is given, wail also writes `sequences` to every `/dev/pts/*` device owned by the current user, which recolors open terminals. Failures on individual terminals are ignored. Files are written atomically, so a program reading `colors.json` never sees a partial file. Unless `-q` is given, wail then prints the palette to stdout as swatches, the same view `--print` gives.

## Polaroid

```sh
wail -i forest.jpg --polaroid forest-polaroid.png
wail -i forest.jpg --polaroid forest-polaroid.png --polaroid-title "forest walk"
```

`--polaroid` draws the wallpaper as a small pixel-art photo in a polaroid frame and writes it as a 1040×1256 PNG. The 16 palette colors sit under the photo as two rows of swatches, `color0` to `color7` on top. The wallpaper's file name, without its extension, is written under them in a 3×5 pixel font. `--polaroid-title` replaces it with your own text, and an empty title leaves the label blank. The label keeps letters, digits, spaces and the punctuation in ``-_.'"!?,:&+/()#``. Other characters are dropped, and the label is cut short before it reaches the heart.

The photo is a center crop of the wallpaper, reduced to 28 flat colors. The backdrop uses the palette's background, and the heart and tape take two of its accents. The polaroid follows `-l` and `--ansi` like the rest of the output. It is written even with `--json` or `--print`, because the path is given explicitly.

## Templates

Templates use the subset of Python `str.format` syntax that real pywal templates rely on.

- Names: `color0` to `color15`, `background`, `foreground`, `cursor`, `wallpaper` and `alpha`.
- Color modifiers: none gives `#rrggbb`, `.strip` gives `rrggbb`, `.rgb` gives `R,G,B`, `.rgba` gives `rgba(R,G,B,1.0)`, `.xrgba` gives `rr/gg/bb/ff` and `.alpha` gives `[100]#rrggbb`.
- `{{` and `}}` render as literal `{` and `}`.

```
background = {background}
accent     = {color1.strip}
border     = rgb({color2.rgb})
literal    = {{braces}}
```

wail renders each file in the template directory, following symlinks. Dotfiles, subdirectories and other entries that are not files are skipped without a warning.

A template with an unknown name or modifier is skipped with a warning that names the file and the placeholder. The other templates and `colors.json` are still written, and the exit status stays 0. Method calls such as `{color1.lighten(0.2)}` are not supported.

## Algorithm

All color work happens in OKLab and OKLCH.

1. Decode the image so its longest side is about 256 px. JPEG uses a scaled IDCT, and PNG is box-filtered down.
2. Cluster the pixels with k-means (k = 16) using a deterministic farthest-point start.
3. Pick the background from the darkest sizable cluster, with lightness and chroma clamped so it keeps the wallpaper's tint without being colorful. Light mode mirrors this.
4. Score the remaining clusters by population weighted by chroma, and take the six best that stay perceptually distinct once fitted to the contrast table below. Monochrome wallpapers get evenly spaced grays, or muted ANSI hues with `--ansi`.
5. Adjust only lightness, by binary search, until each foreground slot meets its WCAG 2 contrast ratio against the background. Colors that fall outside sRGB lose chroma at constant hue.

| Slots | Minimum contrast |
|---|---|
| `color1` to `color6` | 4.5:1 |
| `color9` to `color14` | 6:1, lighter than their normal pair in dark mode and darker in light mode |
| `color7`, `foreground`, `cursor` | 10:1 |
| `color8` | between 3:1 and 4.5:1, so it stays visibly dim |
| `color15` | at least `color7`'s ratio |

Output is deterministic. The same image and flags give the same palette on the same build and CPU architecture. The full design is in `docs/superpowers/specs/2026-11-30-wail-design.md`.

## Library use

The crate exposes the steps the binary runs:

```rust
use std::path::Path;
use wail::{Options, decode_file, generate};

let path = Path::new("forest.jpg");
let image = decode_file(path, 256)?;
let palette = generate(&image, &Options::default());
println!("{}", palette.colors[1].hex());
let json = palette.to_json(path);
```

`decode_file` shrinks the image so its longest side is about the given size. The binary uses 256. `Options` picks light mode and `--ansi` ordering through its `mode` and `order` fields. `to_json` returns the `colors.json` text with the path written as given, while the binary passes an absolute path. `colors_file`, `sequences` and `render_template` produce the other outputs.

## Compared with pywal

- pywal shells out to ImageMagick from Python. wail decodes images itself and runs in one process.
- pywal shades colors in RGB, so accents can be unreadable. In one wraith setup `color1` was `#4A4340` on `#0C1015`, about 2:1, and `color9` to `color14` copied `color1` to `color6`. wail enforces the contrast table above.
- wail does not implement themes, backends, `--saturate`, post-hook scripts, wallpaper setting, `-R` restore, or pywal's built-in template set. Supply those files as templates.

### Speed

`scripts/gen-bench.sh` generates 3840x2160 test images, and `cargo run --release --example bench -- target/bench/*` times decode plus palette generation. Medians of 20 runs on an AMD Ryzen 7 5800X:

| Image | Median |
|---|---|
| Baseline JPEG | 19.0 ms |
| Progressive JPEG | 19.9 ms |
| 8-bit RGB PNG | 96.8 ms |

These numbers exclude process startup, template rendering and file writes.

## Development

```sh
cargo test
WAIL_CORPUS=~/Pictures/wallpapers cargo test --test palette corpus
cargo run --release --example contact_sheet -- ~/Pictures/wallpapers > sheet.html
```

`WAIL_CORPUS` points the palette property tests at your own folder of PNG and JPEG files. Without it those tests skip. The contact sheet shows each image beside its dark and light palettes for a visual check.

### Releasing

Bump `version` in `Cargo.toml`, merge to `main`, then push a matching tag:

```sh
git tag v0.2.0
git push origin v0.2.0
```

The release workflow runs CI, checks that the tag matches `Cargo.toml`, and publishes to crates.io through trusted publishing.

## License

MIT. See `LICENSE`.
