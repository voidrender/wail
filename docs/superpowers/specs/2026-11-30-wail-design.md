# wail design

Date: 2026-11-30

## Intent

wail generates a 16-color terminal palette from a wallpaper image. It is a Rust library and CLI in the same family as pywal, wallust, and hellwal.

Its first consumer is [wraith](https://github.com/voidrender/wraith), which runs `wal` today. wail replaces that dependency. It should also be useful as a standalone tool for anyone who themes a Linux desktop from a wallpaper.

Three things set it apart from pywal:

- Speed: pywal shells out to ImageMagick and runs in Python. wail decodes images itself and should finish in tens of milliseconds.
- Zero crate dependencies: The shipped binary depends only on `std`.
- Better contrast: pywal picks colors in RGB and shades them blindly, so palettes often contain accents that are unreadable on the background. wail guarantees a minimum contrast for every foreground slot.

A real example from wraith's current pywal output: `color1` is `#4A4340` on background `#0C1015`. That is about 2:1 contrast, and `color9` through `color14` are exact copies of `color1` through `color6`.

## Goals

- Drop-in replacement for the way wraith uses pywal. Switching wraith over means changing `Command::new("wal")` to `Command::new("wail")` in `tui/src/actions/pywal.rs` and reading from wail's own directories. The flags, output files, and template syntax wraith relies on must keep working. wail's default directories are separate from pywal's `~/.cache/wal`, so the two can be installed side by side. An explicit `--out` can still point into pywal's cache and overwrite its files.
- Palettes that stay faithful to the wallpaper while meeting contrast minimums against the background.
- Dark and light palettes from the same image.
- Deterministic output: the same image and flags always produce the same palette from the same build on the same CPU architecture. Byte-identical output across architectures, Rust versions, or SIMD and scalar paths is not required, so `std` float math and SIMD are allowed. (Builder-check call.)
- Fast: decode plus palette generation, measured in-process on one thread, takes under 30 ms for a 3840x2160 baseline JPEG, under 60 ms for a 3840x2160 progressive JPEG, and under 150 ms for a 3840x2160 PNG, on a current desktop CPU in a release build. Process startup, template rendering, and file writes are excluded from the budget but should add only a few milliseconds. wail stays single-threaded. (Builder-check call.)
- Usable as a library: decoding, palette generation, and output writing are public APIs, separate from the CLI.

## Non-goals (for the first release)

- Platforms other than Linux.
- WebP, AVIF, GIF, BMP, or any format other than PNG and JPEG. WebP can come later behind the same decoder interface.
- pywal's full feature set: theme files (`--theme`), backends (`--backend`), `--saturate`, `-o` post-hook scripts, wallpaper setting, `-R` restore, and pywal's built-in template set (`colors.sh`, `colors-kitty.conf`, and the rest). Users who want those files can supply them as templates.
- Palette caching: pywal caches schemes under `~/.cache/wal/schemes/` because it is slow. wail is fast enough to regenerate every time.
- Reloading applications: wraith already does this.

## Anti-goals

These would make wail a failure even if it technically works:

- Palettes that no longer look like the wallpaper: Contrast fixes adjust lightness. They must not wash hues out to gray or swap one hue for another.
- Breaking any of wraith's six templates or its `colors.json` reader.
- Adding a runtime crate dependency: Dev-dependencies for tests and benchmarks are fine.
- Non-deterministic output, such as random k-means seeding without a fixed seed.

## Constraints

- Rust, stable toolchain, edition 2024. Linux only.
- No dependencies in `[dependencies]`. Argument parsing, JSON output, template rendering, PNG and JPEG decoding, and color math are written in-house.
- License: MIT, matching wraith.

## Approaches considered

The real choice was image decoding, since everything else is small enough to write by hand.

1. **Hand-written PNG and JPEG decoders (chosen):** About 600 lines for PNG (inflate plus row filters) and about 1,500 for baseline and progressive JPEG. Owning the JPEG decoder lets us decode at 1/2, 1/4, or 1/8 scale by running a reduced IDCT, which turns a 4K decode into a few milliseconds. The cost is owning correctness on unusual files. We reduce that risk by testing against reference decoders pulled in as dev-dependencies only.
2. **`zune-jpeg` and `zune-png`:** Pure Rust, fast, well fuzzed, with almost no transitive dependencies. Faster to ship and more trustworthy on day one, but it gives up scaled JPEG decoding and the zero-dependency goal.
3. **Shell out to ImageMagick like pywal:** Zero crates but a runtime dependency, and it is the main reason pywal is slow. Rejected.

The decoders sit behind a small internal interface (`fn decode(bytes, max_dim) -> Image`) so option 2 could be dropped in later if maintaining our own becomes a burden.

## Slot mapping

Decided: wallpaper order is the default and hue-anchored order is behind a flag.

- Default: `color1` through `color6` hold the wallpaper's six most prominent accent colors, ordered by prominence. `color1` is the strongest accent. This matters for wraith, whose Waybar, SwayNC, Rofi, and Hyprland themes use `color1`, `color2`, and `color4` as accents.
- `--ansi` flag: each of `color1` through `color6` takes the image color closest to its ANSI hue (red, green, yellow, blue, magenta, cyan), so terminal programs that rely on "red means error" keep working.

## Command-line interface

pywal-compatible flags (the subset wraith uses, plus `-s`):

| Flag | Meaning |
|---|---|
| `-i <path>` | Input image. Required. |
| `-l` | Generate a light palette. |
| `-s` | Skip sending escape sequences to open terminals. |
| `-q` | Quiet: print nothing except errors. |
| `-n` | Accepted and ignored. In pywal it skips setting the wallpaper, and wail never sets it. |
| `-e` | Accepted and ignored. In pywal it skips reloading apps, and wail never reloads them. |

wail-only flags:

| Flag | Meaning |
|---|---|
| `--ansi` | Hue-anchored slot mapping (see above). |
| `--print` | Print the palette to stdout as colored swatches with hex codes, and write nothing to disk. |
| `--json` | Print `colors.json` to stdout and write nothing to disk. |
| `--out <dir>` | Output directory. Default `$XDG_CACHE_HOME/wail`, falling back to `~/.cache/wail`. |
| `--templates <dir>` | Template directory. Default `$XDG_CONFIG_HOME/wail/templates`, falling back to `~/.config/wail/templates`. |
| `-h`, `--help`, `-V`, `--version` | The usual. |

Exit status is 0 on success and non-zero if the image cannot be read or decoded, or the output directory cannot be written.

## Outputs

Written to the output directory on a normal run:

- `colors.json`, matching pywal's schema exactly: `wallpaper` (absolute path), `alpha` (`"100"`), `special` with `background`, `foreground`, `cursor`, and `colors` with `color0` through `color15`. Hex values use the lowercase `#rrggbb` form. wraith's TUI reads this file with serde, so key names must match.
- `colors`: sixteen lines, one `#rrggbb` per line.
- `sequences`: the OSC escape sequences, in the same format pywal writes (`ESC ] 4 ; n ; #hex ESC \` for each slot, then OSC 10, 11, 12 for foreground, background, cursor, and OSC 13 for the mouse foreground). Shells can `cat` this file at startup to apply the palette.
- One rendered file per template found in the template directory, written to the output directory under the same filename.

Unless `-s` is given, wail also writes `sequences` to every `/dev/pts/*` device owned by the current user, which recolors open terminals the way pywal does. Write failures on individual terminals are ignored.

Files are written atomically (write to a temporary file in the same directory, then rename) so a program reading `colors.json` mid-run never sees a partial file.

## Templates

wail renders the subset of pywal's Python `str.format` syntax that real templates use:

- Names: `color0` through `color15`, `background`, `foreground`, `cursor`, `wallpaper`, `alpha`.
- Color modifiers, matching pywal's `Color` class in `pywal/util.py`: none (`#rrggbb`), `.strip` (`rrggbb`), `.rgb` (`R,G,B` in decimal), `.rgba` (`rgba(R,G,B,1.0)`, where the last value is `alpha` divided by 100 and printed like a Python float), `.xrgba` (`rr/gg/bb/ff`), `.alpha` (`[100]#rrggbb`).
- `{{` and `}}` render as literal `{` and `}`.

wraith's templates use only names, `.strip`, `.rgb`, and brace escapes.

If a template contains an unknown name or modifier, wail prints a warning naming the file and the placeholder, skips that template, and keeps going. Exit status stays 0 because `colors.json` and the other templates are still valid. pywal also supports method calls such as `{color1.lighten(0.2)}`. wail does not, and treats them as unknown.

## Palette algorithm

All color work happens in OKLab, and in OKLCH (its polar form) where hue and chroma matter. sRGB conversions use a 256-entry lookup table for linearization.

1. **Decode small:** Decode the image so its longest side is at least 256 px and as close to that as the decoder allows. JPEG uses scaled IDCT. PNG decodes at full size, then box-filters down. Alpha is composited over black.
2. **Collect samples:** Convert every pixel of the small image to OKLab.
3. **Cluster:** k-means in OKLab with k = 16, deterministic initialization (pick the most populous color, then repeatedly pick the sample farthest from all chosen centers), and a fixed iteration cap. Each cluster records its centroid and population share.
4. **Pick the background:** Dark mode: start from the darkest cluster holding at least 5% of pixels, then clamp lightness to L ≤ 0.20 and chroma to C ≤ 0.04. The background keeps the wallpaper's tint without being colorful. Light mode mirrors this with L ≥ 0.95.
5. **Pick accents:** Score each remaining cluster by population share weighted by chroma, so a small vivid region can beat a large gray one. Take the six highest scores, skipping any cluster within a minimum perceptual distance of one already taken. If fewer than six survive (common with monochrome wallpapers), generate the rest by rotating hue around the strongest accent in even steps, keeping its chroma.
   Monochrome images (decided): an image counts as monochrome when the population-weighted mean chroma of its clusters is below 0.03 (the cutoff is a builder-check call and may be tuned). In the default mode, a monochrome image keeps gray accents. They are spaced at least 0.06 apart in OKLab lightness inside the contrast window, so no two accents are identical. With `--ansi`, wail gives each accent a muted chroma of 0.06 at its ANSI anchor hue, because that mode promises terminal-correct colors. Fidelity bounds do not apply to these generated hues.
6. **Order the accents:** Default: by score, highest first, into `color1` through `color6`. With `--ansi`: assign by OKLCH hue distance to the anchors red 29°, yellow 110°, green 142°, cyan 195°, blue 264°, magenta 328°. Use an assignment that minimizes total hue distance rather than a greedy pass. If an assigned color is more than 45° from its anchor, rotate its hue partway toward the anchor (to within 45°) so the slot still reads as its ANSI color.
7. **Enforce contrast:** For each foreground slot, adjust only OKLab lightness (binary search) until its WCAG 2 contrast ratio against the background meets the target. If the color falls out of the sRGB gamut, reduce chroma at constant hue until it fits. Targets:

   | Slots | Role | Minimum contrast |
   |---|---|---|
   | `color1`-`color6` | accents | 4.5:1 |
   | `color9`-`color14` | bright accents | 6:1, and lighter than their normal pair in dark mode (darker in light mode) |
   | `color7`, `foreground`, `cursor` | text | 10:1 |
   | `color8` | dim text, comments | 3:1, and at most 4.5:1 so it stays visibly dim |
   | `color15` | brightest text | at least `color7`'s contrast |

8. **Fill the rest:** `color0` is the background. `color7` and `foreground` are a near-white (near-black in light mode) tinted toward the strongest accent's hue with chroma ≤ 0.02. `cursor` equals `foreground`. `color8` is the background hue at the lightness that meets its contrast window. `color9`-`color14` are their normal pairs raised in lightness and slightly in chroma, then contrast-checked. `color15` is `color7` pushed further toward white.

WCAG 2 contrast is the measure because it is widely understood and easy to verify with existing tools. APCA would track perceived contrast more accurately on dark backgrounds. The contrast function is isolated, so it can be swapped for APCA later.

The numeric thresholds above are starting values. The builder should tune them against a test set of real wallpapers, as long as the contrast minimums stay at or above the table values.

Fidelity has two checks (builder-check call):

- Numeric, enforced in tests: outside `--ansi` mode, each accent's final OKLCH hue stays within 10° of its source cluster's hue whenever the source chroma is at least 0.04. Gamut mapping keeps at least 70% of the cluster's chroma in dark mode and 50% in light mode, where light saturated hues must darken to reach 4.5:1 on a near-white background. Contrast minimums win when the two conflict. For example, pure blue on a near-black background needs lightness near 0.59 to reach 4.5:1, and the sRGB gamut holds only about 68% of its chroma there. In that case the accent keeps the most chroma the gamut allows at that lightness and hue.
- Visual, reviewed by the project owner: a `contact-sheet` dev tool renders an HTML page showing each corpus image next to its dark and light palettes. Tuning is done when the owner signs off on that page.

## Library API sketch

```rust
pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }

pub struct Image { pub width: u32, pub height: u32, pub pixels: Vec<Rgb> }

pub enum Mode { Dark, Light }
pub enum SlotOrder { Wallpaper, Ansi }

pub struct Options { pub mode: Mode, pub order: SlotOrder }

pub struct Palette {
    pub colors: [Rgb; 16],
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
}

pub fn decode_file(path: &Path, max_dim: u32) -> Result<Image, Error>;
pub fn generate(image: &Image, options: &Options) -> Palette;

impl Palette {
    pub fn to_json(&self, wallpaper: &Path) -> String;
    pub fn sequences(&self) -> String;
    pub fn render_template(&self, template: &str, wallpaper: &Path) -> Result<String, TemplateError>;
}
```

The exact shape is left to the builder. The requirement is that decoding, generation, and output formatting are usable without the CLI.

## Image decoding scope

PNG:

- Color types grayscale, RGB, palette, grayscale+alpha, and RGBA.
- Bit depths 1, 2, 4, 8, and 16 (16-bit is reduced to 8).
- Adam7 interlacing.
- Inflate written in-house. CRCs are checked; Adler-32 may be skipped for speed.
- Ancillary chunks (gamma, ICC profiles, text) are ignored.

JPEG:

- Baseline and progressive Huffman-coded JPEG.
- 1 component (grayscale) and 3 components (YCbCr), with any common chroma subsampling (4:4:4, 4:2:2, 4:2:0, 4:4:0).
- Restart markers.
- Scaled decoding at 1/1, 1/2, 1/4, and 1/8.
- EXIF orientation is ignored, because orientation does not change the palette.
- Arithmetic coding, lossless JPEG, 12-bit samples, and CMYK/Adobe 4-component files return a clear "unsupported JPEG" error.

Format detection uses the file's magic bytes, not its extension.

## Testing

- Unit tests for color conversions, contrast math, template rendering, JSON output, and each decoder stage.
- Decoder conformance: decode PngSuite and a set of JPEG test images (baseline, progressive, each subsampling mode, restart markers) and compare against a reference decoder added as a dev-dependency. PNG output must match exactly. JPEG output must be within a small per-channel tolerance at full scale.
- Palette properties: every slot meets its contrast target, output is deterministic across runs, accents pass the numeric fidelity bounds, and `--ansi` slots land within 45° of their anchors.
- Test images (builder-check call): the repo checks in small synthetic images (gradients, flat fields, noise, grayscale) plus a handful of CC0 or public-domain photos, all under a few hundred KB each and without Git LFS. These always run. A larger personal corpus is opt-in through the `WAIL_CORPUS` environment variable, and tests that need it skip when it is unset. 4K benchmark inputs are generated at test time rather than committed.
- wraith compatibility: render wraith's six templates from `wal/.config/wal/templates/` and parse the resulting `colors.json` with the same struct wraith uses.
- Fuzzing the decoders with `cargo fuzz` is recommended but not required for the first release.
- A benchmark binary or test that times decode plus generation on a 4K JPEG and a 4K PNG.

## Repository

- Location: `~/Source/voidrender/wail`, published later as `voidrender/wail` on GitHub.
- A single crate with `src/lib.rs` and `src/main.rs`, so there is one Cargo package with both a library and a binary target.
- Changing wraith to call `wail` is a separate follow-up in the wraith repo: swap the command name, and replace `pywal` with `wail` in `install.sh`'s dependency lists.

## Left to the builder

- Internal module layout.
- The k-means iteration cap, distance thresholds, and other tuning constants, within the limits above.
- Error type design and message wording.
- How `--print` draws swatches.
- Whether to use SIMD or other low-level tricks to hit the speed targets.
