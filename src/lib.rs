mod cluster;
mod color;
mod decode;
mod image;
mod output;
mod palette;
mod template;
#[cfg(test)]
mod test_support;

pub use color::{Lab, Lch, Rgb, contrast, hue_diff};
pub use decode::{decode_bytes, decode_file};
pub use image::Image;
pub use palette::{Mode, Options, Palette, SlotOrder, generate};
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
