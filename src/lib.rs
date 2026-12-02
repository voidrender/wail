//! wail turns a wallpaper into a 16-color terminal palette in pywal's
//! format. It decodes PNG and JPEG itself, clusters the image's colors in
//! OKLab, and fits every foreground slot to a minimum WCAG contrast against
//! the background. The `wail` binary writes pywal's files, and this library
//! exposes the same steps.
//!
//! ```
//! use std::path::Path;
//! use wail::{Options, decode_file, generate};
//!
//! let path = Path::new(concat!(
//!     env!("CARGO_MANIFEST_DIR"),
//!     "/tests/fixtures/pal-plasma.png"
//! ));
//! let image = decode_file(path, 256)?;
//! let palette = generate(&image, &Options::default());
//! println!("{}", palette.colors[1].hex());
//! let json = palette.to_json(path);
//! assert!(json.contains("\"color15\""));
//! # Ok::<(), wail::Error>(())
//! ```

mod cluster;
mod color;
mod decode;
mod encode;
mod image;
mod output;
mod palette;
mod polaroid;
mod template;
#[cfg(test)]
mod test_support;

pub use color::{Lab, Lch, Rgb, contrast, hue_diff};
pub use decode::{decode_bytes, decode_file};
pub use encode::encode_png;
pub use image::Image;
pub use palette::{Mode, Options, Palette, SlotOrder, generate};
pub use polaroid::render_polaroid;
pub use template::TemplateError;

#[doc(hidden)]
pub mod __internal {
    pub use crate::decode::jpeg::{decode_jpeg, jpeg_size};
    pub use crate::decode::png::decode_png;
    pub use crate::palette::generate_debug;
}

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    UnknownFormat,
    Unsupported(&'static str),
    Corrupt(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io error: {e}"),
            Error::UnknownFormat => write!(f, "unknown image format"),
            Error::Unsupported(what) => write!(f, "unsupported: {what}"),
            Error::Corrupt(what) => write!(f, "corrupt image: {what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
