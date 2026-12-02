pub(crate) mod inflate;
pub(crate) mod jpeg;
pub(crate) mod png;

use std::path::Path;

use crate::image::downscale_factor;
use crate::{Error, Image};

/// Largest decoded buffer accepted, in bytes, so a forged header can't force
/// a huge allocation (ruling R8).
const MAX_RAW: u64 = 1 << 30;

/// Decodes an in-memory PNG or JPEG and shrinks it toward `max_dim` on its
/// longest side. `max_dim` is a target, not a bound. The shrink factor is an
/// integer and never exceeds the shorter side, so a thin image such as
/// 4000×1 comes back at full size. The format comes from the leading bytes,
/// never from a file name.
pub fn decode_bytes(data: &[u8], max_dim: u32) -> Result<Image, Error> {
    let max_dim = max_dim.max(1);
    let img = if data.starts_with(&png::SIGNATURE) {
        png::decode_png(data)?
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let (w, h) = jpeg::jpeg_size(data)?;
        let longest = w.max(h);
        let scale = [8u8, 4, 2]
            .into_iter()
            .find(|&s| longest.div_ceil(u32::from(s)) >= max_dim)
            .unwrap_or(1);
        jpeg::decode_jpeg(data, scale)?
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Err(Error::Unsupported("WebP"));
    } else {
        return Err(Error::UnknownFormat);
    };
    // A factor of 1 would only copy the image.
    if downscale_factor(img.width, img.height, max_dim) == 1 {
        Ok(img)
    } else {
        Ok(img.downscale(max_dim))
    }
}

/// Reads and decodes the image at `path`. See [`decode_bytes`].
pub fn decode_file(path: &Path, max_dim: u32) -> Result<Image, Error> {
    decode_bytes(&std::fs::read(path)?, max_dim)
}
