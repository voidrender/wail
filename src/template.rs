//! pywal-compatible template rendering.

use crate::Palette;
use std::fmt;
use std::path::Path;

/// A placeholder the renderer does not understand.
#[derive(Debug, PartialEq)]
pub struct TemplateError {
    pub placeholder: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown placeholder {{{}}}", self.placeholder)
    }
}

impl std::error::Error for TemplateError {}

impl Palette {
    /// Renders a pywal-style template (a subset of Python `str.format`).
    ///
    /// `{{` and `}}` produce literal braces. Names are `color0` to `color15`,
    /// `background`, `foreground`, `cursor`, `wallpaper` and `alpha`.
    pub fn render_template(
        &self,
        template: &str,
        wallpaper: &Path,
    ) -> Result<String, TemplateError> {
        let b = template.as_bytes();
        let mut out = String::with_capacity(template.len());
        let mut i = 0;
        let mut copied = 0;
        while i < b.len() {
            match b[i] {
                b'{' if b.get(i + 1) == Some(&b'{') => {
                    out.push_str(&template[copied..=i]);
                    i += 2;
                    copied = i;
                }
                b'}' if b.get(i + 1) == Some(&b'}') => {
                    out.push_str(&template[copied..=i]);
                    i += 2;
                    copied = i;
                }
                b'}' => {
                    return Err(TemplateError {
                        placeholder: "}".to_string(),
                    });
                }
                b'{' => {
                    out.push_str(&template[copied..i]);
                    let start = i + 1;
                    let end = b[start..]
                        .iter()
                        .position(|&c| c == b'}' || c == b'\n')
                        .map(|p| start + p);
                    match end {
                        Some(e) if b[e] == b'}' => {
                            let name = &template[start..e];
                            let v = self.resolve(name, wallpaper).ok_or_else(|| TemplateError {
                                placeholder: name.to_string(),
                            })?;
                            out.push_str(&v);
                            i = e + 1;
                            copied = i;
                        }
                        other => {
                            let e = other.unwrap_or(b.len());
                            return Err(TemplateError {
                                placeholder: template[start..e].to_string(),
                            });
                        }
                    }
                }
                _ => i += 1,
            }
        }
        out.push_str(&template[copied..]);
        Ok(out)
    }

    fn resolve(&self, field: &str, wallpaper: &Path) -> Option<String> {
        let (name, modifier) = match field.split_once('.') {
            Some((n, m)) => (n, Some(m)),
            None => (field, None),
        };
        let rgb = match name {
            "wallpaper" if modifier.is_none() => {
                return Some(wallpaper.to_string_lossy().into_owned());
            }
            "alpha" if modifier.is_none() => return Some("100".to_string()),
            "background" => self.background,
            "foreground" => self.foreground,
            "cursor" => self.cursor,
            _ => {
                let n: usize = name.strip_prefix("color")?.parse().ok()?;
                // Reject forms like "color+1" or "color01" that Python would not name.
                if n > 15 || n.to_string() != name["color".len()..] {
                    return None;
                }
                self.colors[n]
            }
        };
        let hex = rgb.hex();
        Some(match modifier {
            None => hex,
            Some("strip") => hex[1..].to_string(),
            Some("rgb") => format!("{},{},{}", rgb.r, rgb.g, rgb.b),
            Some("rgba") => format!("rgba({},{},{},1.0)", rgb.r, rgb.g, rgb.b),
            Some("xrgba") => format!("{:02x}/{:02x}/{:02x}/ff", rgb.r, rgb.g, rgb.b),
            Some("alpha") => format!("[100]{hex}"),
            Some(_) => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fixed;

    fn r(t: &str) -> Result<String, TemplateError> {
        fixed().render_template(t, Path::new("/tmp/w.png"))
    }

    fn err(t: &str) -> String {
        r(t).unwrap_err().placeholder
    }

    #[test]
    fn plain_and_modifiers() {
        assert_eq!(r("{color1}").unwrap(), "#1000ef");
        assert_eq!(r("{color1.strip}").unwrap(), "1000ef");
        assert_eq!(r("{color1.rgb}").unwrap(), "16,0,239");
        assert_eq!(r("{color1.rgba}").unwrap(), "rgba(16,0,239,1.0)");
        assert_eq!(r("{color1.xrgba}").unwrap(), "10/00/ef/ff");
        assert_eq!(r("{color1.alpha}").unwrap(), "[100]#1000ef");
    }

    #[test]
    fn special_names() {
        assert_eq!(
            r("{background}{foreground}{cursor}").unwrap(),
            "#0000ff#70008f#70008f"
        );
        assert_eq!(r("{color15}").unwrap(), "#f0000f");
        assert_eq!(r("{wallpaper} {alpha}").unwrap(), "/tmp/w.png 100");
        assert_eq!(r("{foreground.strip}").unwrap(), "70008f");
    }

    #[test]
    fn escapes() {
        assert_eq!(r("{{ a = {color1.strip} }}").unwrap(), "{ a = 1000ef }");
    }

    #[test]
    fn unicode_is_copied() {
        assert_eq!(r("é {color0} ✓").unwrap(), "é #0000ff ✓");
    }

    #[test]
    fn errors() {
        assert_eq!(err("{color1.lighten(0.2)}"), "color1.lighten(0.2)");
        assert_eq!(err("{nope}"), "nope");
        assert_eq!(err("{color16}"), "color16");
        assert_eq!(err("{}"), "");
        assert_eq!(err("{wallpaper.strip}"), "wallpaper.strip");
        assert_eq!(err("{alpha.rgb}"), "alpha.rgb");
        assert_eq!(err("a {color1\nnext {color2}"), "color1");
        assert_eq!(err("{color1"), "color1");
        assert_eq!(err("x }"), "}");
        assert_eq!(err("{color1}}"), "}");
    }

    #[test]
    fn error_display() {
        assert_eq!(
            r("{nope}").unwrap_err().to_string(),
            "unknown placeholder {nope}"
        );
    }

    #[test]
    fn wraith_templates_render() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wraith-templates");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let t = std::fs::read_to_string(&p).unwrap();
            let out = r(&t).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            assert!(!out.contains("{color"), "{}", p.display());
            n += 1;
        }
        assert_eq!(n, 6);
    }
}
