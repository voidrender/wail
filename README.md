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
wail -i forest.jpg --polaroid ~/forest.png --polaroid-title "forest walk"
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
| `--print` | Print the palette to stdout as colored swatches with hex codes. Nothing is written to disk except a `--polaroid` file. |
| `--json` | Print `colors.json` to stdout. Nothing is written to disk except a `--polaroid` file. |
| `--out <dir>` | Output directory. Defaults to `$XDG_CACHE_HOME/wail`, then `~/.cache/wail`. |
| `--templates <dir>` | Template directory. Defaults to `$XDG_CONFIG_HOME/wail/templates`, then `~/.config/wail/templates`. |
| `--polaroid <path>` | Also write a pixel-art polaroid of the palette to `<path>` as a PNG. See [Polaroid](#polaroid). |
| `--polaroid-title <text>` | Label for the polaroid instead of the image's file name. An empty value leaves the label blank. Requires `--polaroid`. |
| `-h`, `--help` | Show help. |
| `-V`, `--version` | Show the version. |

By default `color1` to `color6` hold the wallpaper's six most prominent accents, strongest first. The exit status is 0 on success. It is 1 if the image cannot be read or decoded, or if the output directory or the `--polaroid` file cannot be written. It is 2 for a usage error, such as an unknown flag or `--polaroid-title` without `--polaroid`.

## Output

A normal run writes these files to the output directory:

- `colors.json` uses pywal's schema: `wallpaper`, `alpha`, `special` (`background`, `foreground`, `cursor`) and `colors` (`color0` to `color15`). Hex values are lowercase `#rrggbb`.
- `colors` holds sixteen lines, one `#rrggbb` each.
- `sequences` holds the OSC escape sequences in pywal's format. A shell can `cat` it at startup to apply the palette.
- One rendered file for each template in the template directory, under the same filename.

Unless `-s` is given, wail also writes `sequences` to every `/dev/pts/*` device owned by the current user, which recolors open terminals. Failures on individual terminals are ignored. Files are written atomically, so a program reading `colors.json` never sees a partial file. Unless `-q` is given, wail then prints the palette to stdout as swatches, the same view `--print` gives.

## Polaroid

`--polaroid <path>` writes a pixel-art picture of the palette: the wallpaper as a small photo in a polaroid frame, with the palette's 16 colors as swatches on the frame. The picture at the top of this README is one.

```sh
wail -i forest.jpg --polaroid forest-polaroid.png
wail -i forest.jpg --polaroid forest-polaroid.png --polaroid-title "forest walk"
wail -i forest.jpg --polaroid forest-polaroid.png --polaroid-title ""   # no label
wail -i forest.jpg -l --json --polaroid forest-light.png                # light palette, no cache files
```

The polaroid is a PNG of 1040×1256 pixels. It is written atomically, like the other output files. It is also written with `--json` or `--print`, since you asked for it by path, so `--json --polaroid` makes a polaroid without touching the cache directory. The image comes from the same run as the palette, so `-l` and `--ansi` change it too.

### Layout

- **Photo.** The top of the frame holds a 96×84 photo made from the wallpaper.
- **Swatches.** Below the photo are two rows of eight swatches. `color0` to `color7` are on the top row and `color8` to `color15` on the bottom row.
- **Label.** Under the swatches is a label in a 3×5 pixel font. It is the image's file name without its extension, or the `--polaroid-title` text. The label is lowercased and keeps the ASCII letters `a` to `z`, the digits, spaces and the characters ``-_.'"!?,:&+/()#``. Every other character is dropped, including accented letters, so `café` becomes `caf`, and long labels are cut off before they reach the heart in the corner. Up to 21 characters fit.
- **Decorations.** The heart takes the strongest warm accent from `color1` to `color6`, and the tape at the top takes the strongest of the rest. The dotted backdrop and the frame's shadow come from the palette's background, and the four sparkles use `color9`, `color11`, `color13` and `color14`.

### How the photo is made

1. wail decodes the wallpaper at the same reduced size it uses for the palette, about 256 pixels on its longest side.
2. Near-black letterbox or pillarbox bars are trimmed off. Each bar can take at most a quarter of its side, so a dark wallpaper is never trimmed away.
3. The largest centered region with the photo's aspect ratio is cropped and averaged down to 96×84. The crop is always centered, so a subject near the edge of a wide wallpaper may be cut off.
4. The photo's colors are clustered into 28 groups with the same OKLab k-means that builds the palette, and each pixel is replaced by its group's color. This gives the flat look of pixel art.

The whole picture is drawn at 130×157 and scaled up 8 times with nearest-neighbor sampling, so every art pixel is an 8×8 block. wail writes the PNG with its own encoder, with no crate dependencies. Each row gets the PNG filter that suits it best, and the compressor stores repeated bytes as runs. Polaroids of 52 sample wallpapers came out between 40 and 80 KB.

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

The polaroid is available too:

```rust
use wail::{encode_png, render_polaroid};

let picture = render_polaroid(&image, &palette, "forest walk");
std::fs::write("forest-polaroid.png", encode_png(&picture))?;
```

`render_polaroid` returns an `Image`, and `encode_png` turns an `Image` into PNG bytes. `encode_png` panics if the width or height is 0, which PNG does not allow, or if `pixels` holds fewer than `width * height` entries. Check those first when the image comes from somewhere other than wail.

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
