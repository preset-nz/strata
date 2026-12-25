//! EXR files: a picture, its masks and its depth as named channels, read with
//! the family's `preset-image`. The webview can't draw one, so whatever is
//! shown is rendered here.

use std::path::Path;

use anyhow::{anyhow, Result};
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageEncoder, RgbaImage};
use serde::Serialize;

/// The long side of a rendered picture or channel: the largest thumbnail's.
const MAX_SIDE: u32 = 1024;

pub fn is_exr(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x76, 0x2f, 0x31, 0x01])
}

/// What stands for the file: its picture, else `mask`, else `depth`, else its
/// first channel.
pub fn render(bytes: &[u8]) -> Result<DynamicImage> {
    match preset_image::thumbnail(bytes, MAX_SIDE) {
        Ok(read) => RgbaImage::from_raw(read.width, read.height, read.pixels)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| anyhow!("the pixels don't fill the picture")),
        Err(preset_image::Error::NothingToShow) => {
            let info = preset_image::info(bytes)?;
            let first = info
                .channels
                .first()
                .ok_or_else(|| anyhow!("no channels"))?;
            Ok(DynamicImage::ImageLuma8(grey(bytes, &first.name)?))
        }
        Err(e) => Err(e.into()),
    }
}

/// The full size, from the header alone.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let info = preset_image::info(bytes)?;
    Ok((info.width, info.height))
}

/// One channel as grey. Colour (`R`, `G`, `B`) is stored linear and gets the
/// sRGB curve; the rest is data and shows as it is. Data running outside 0 to 1
/// is stretched to its own range, or a distance channel would be all white.
fn grey(bytes: &[u8], name: &str) -> Result<GrayImage> {
    let (width, height) = dimensions(bytes)?;
    let samples = preset_image::read_channel(bytes, name)?;
    let colour = matches!(name, "R" | "G" | "B");
    let (mut low, mut high) = (0.0f32, 1.0f32);
    if !colour {
        for &v in samples.iter().filter(|v| v.is_finite()) {
            low = low.min(v);
            high = high.max(v);
        }
    }
    let pixels = samples
        .iter()
        .map(|&v| {
            let mut v = ((v - low) / (high - low)).clamp(0.0, 1.0);
            if colour {
                v = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
            }
            (v * 255.0).round() as u8
        })
        .collect();
    let full = GrayImage::from_raw(width, height, pixels)
        .ok_or_else(|| anyhow!("the channel doesn't fill the picture"))?;
    Ok(if width.max(height) > MAX_SIDE {
        DynamicImage::ImageLuma8(full)
            .resize(MAX_SIDE, MAX_SIDE, FilterType::Triangle)
            .into_luma8()
    } else {
        full
    })
}

/// One channel as a PNG the webview can draw.
pub fn channel_png(path: &Path, name: &str) -> Result<Vec<u8>> {
    let img = grey(&std::fs::read(path)?, name)?;
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::L8,
    )?;
    Ok(png)
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Channel {
    pub name: String,
    /// How it is stored, in words.
    pub stored: &'static str,
}

#[derive(Debug, Default, Serialize)]
pub struct Channels {
    /// There are `R`, `G` and `B` to show together.
    pub picture: bool,
    /// `R G B A` first, then the others by name.
    pub channels: Vec<Channel>,
}

/// The channels of the file at `path`; none when it isn't a readable EXR.
pub fn channels(path: &Path) -> Channels {
    // Told by the name first, so other pictures aren't read at all.
    let Some(info) = path
        .extension()
        .filter(|e| *e == "exr")
        .and_then(|_| std::fs::read(path).ok())
        .and_then(|b| preset_image::info(&b).ok())
    else {
        return Channels::default();
    };
    let has = |n: &str| info.channels.iter().any(|c| c.name == n);
    let picture = has("R") && has("G") && has("B");
    let mut channels: Vec<Channel> = info
        .channels
        .into_iter()
        .map(|c| Channel {
            stored: match c.sample {
                preset_image::Sample::Half => "16-bit float",
                preset_image::Sample::Float => "32-bit float",
                preset_image::Sample::Uint => "32-bit integer",
            },
            name: c.name,
        })
        .collect();
    channels.sort_by_key(|c| {
        ["R", "G", "B", "A"]
            .iter()
            .position(|n| *n == c.name)
            .unwrap_or(4)
    });
    Channels { picture, channels }
}

#[cfg(test)]
mod tests;
