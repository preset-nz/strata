//! Reading a stored picture. Whatever shows or describes one (thumbnails,
//! palettes, its shape) reads it with `open`, which is the family's reader,
//! `preset-image`: turned upright, in sRGB. Thumbnails carry no profile and
//! are what Quickview and the describing model see. An EXR is rendered by
//! `ingest::exr`, at most 1024 across.
//!
//! The duplicate check alone reads with `open_upright`: it hashes the numbers
//! in the file, 16-bit detail included, and stored hashes have to keep
//! matching.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use anyhow::{anyhow, Result};
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::PngDecoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult, RgbaImage};

use crate::ingest::exr;

/// The picture as it is meant to be seen: EXIF turn applied, the colour
/// profile or PNG gamma converted to sRGB. A file the shared reader turns away
/// (a CMYK JPEG, one cut short, a very large one) is read by `open_upright`,
/// so it still imports.
pub fn open(path: &Path) -> Result<DynamicImage> {
    let bytes = std::fs::read(path)?;
    if exr::is_exr(&bytes) {
        return exr::render(&bytes);
    }
    let Ok(read) = preset_image::read_image_file(&bytes) else {
        drop(bytes);
        return open_upright(path);
    };
    RgbaImage::from_raw(read.width, read.height, read.pixels)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| anyhow!("the pixels don't fill the picture"))
}

/// The width and height `open` gives, from the headers alone.
pub fn dimensions(path: &Path) -> Result<(u32, u32)> {
    let bytes = std::fs::read(path)?;
    if exr::is_exr(&bytes) {
        return exr::dimensions(&bytes);
    }
    if let Ok(size) = preset_image::image_file_dimensions(&bytes) {
        return Ok(size);
    }
    drop(bytes);
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    Ok(match decoder.orientation() {
        // the four that turn a quarter
        Ok(
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH,
        ) => (h, w),
        _ => (w, h),
    })
}

/// Whether `open` can give something else than the file's numbers as stored:
/// there is a turn, a colour profile or a PNG gamma. Reads no pixels. These
/// are the pictures whose thumbnails an older Strata may have made otherwise.
pub fn differs_from_stored(path: &Path) -> bool {
    fn headers(path: &Path) -> ImageResult<bool> {
        let reader = ImageReader::new(BufReader::new(File::open(path)?)).with_guessed_format()?;
        let turned = |o: Orientation| o != Orientation::NoTransforms;
        Ok(match reader.format() {
            Some(ImageFormat::Png) => {
                let mut d = PngDecoder::new(reader.into_inner())?;
                turned(d.orientation()?) || d.icc_profile()?.is_some() || has_gamma(path)
            }
            Some(ImageFormat::Jpeg) => {
                let mut d = JpegDecoder::new(reader.into_inner())?;
                turned(d.orientation()?) || d.icc_profile()?.is_some()
            }
            _ => false,
        })
    }
    headers(path).unwrap_or(false)
}

/// A `gAMA` chunk before the pixels, which `image`'s decoder doesn't report.
fn has_gamma(path: &Path) -> bool {
    File::open(path)
        .ok()
        .and_then(|f| png::Decoder::new(BufReader::new(f)).read_info().ok())
        .is_some_and(|r| r.info().gama_chunk.is_some())
}

/// The file's own numbers with its EXIF turn applied, and no colour
/// conversion. A turn that can't be read counts as none.
pub fn open_upright(path: &Path) -> Result<DynamicImage> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turn);
    Ok(img)
}

#[cfg(test)]
pub(crate) mod tests;
