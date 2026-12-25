use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::{anyhow, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, GenericImageView, ImageDecoder, ImageReader};

use crate::store::StoreRoot;

const SIZES: [u32; 3] = [256, 512, 1024];
const JPEG_QUALITY: u8 = 85;

/// The picture as it is meant to be seen, with its EXIF turn applied. A turn that can't be
/// read counts as none.
pub fn open_upright(path: &Path) -> Result<DynamicImage> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// The thumbnails of an already decoded, upright picture.
pub fn write(store: &StoreRoot, img: &DynamicImage, hash_hex: &str) -> Result<()> {
    let (w, h) = img.dimensions();
    let longest = w.max(h);

    for size in SIZES {
        let target = store.thumb_path(hash_hex, size);
        if target.exists() {
            continue;
        }

        let resized = if longest <= size {
            img.clone()
        } else {
            img.resize(size, size, FilterType::Triangle)
        };
        let rgb = resized.to_rgb8();
        let (rw, rh) = rgb.dimensions();

        let file = File::create(&target)?;
        let mut writer = BufWriter::new(file);
        let mut encoder = JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY);
        encoder
            .encode(rgb.as_raw(), rw, rh, ColorType::Rgb8.into())
            .map_err(|e| anyhow!("jpeg encode failed: {e}"))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgb, RgbImage};

    /// A 40x20 JPEG, red on the left and blue on the right, tagged "turn 90 degrees
    /// clockwise to show" (EXIF orientation 6).
    fn turned_jpeg(path: &Path) {
        let img = RgbImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let exif = vec![
            b'I', b'I', 42, 0, 8, 0, 0, 0, // little-endian TIFF, first directory at 8
            1, 0, // one entry
            0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, // Orientation, SHORT, one value: 6
            0, 0, 0, 0,
        ];
        let mut out = File::create(path).unwrap();
        let mut encoder = JpegEncoder::new_with_quality(&mut out, 95);
        encoder.set_exif_metadata(exif).unwrap();
        encoder.encode_image(&DynamicImage::ImageRgb8(img)).unwrap();
    }

    #[test]
    fn a_turned_photo_gets_an_upright_thumbnail() {
        let dir = std::env::temp_dir().join(format!("strata-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("turned.jpg");
        turned_jpeg(&source);
        let store = StoreRoot::new(dir.join("store"));
        let hash = "abcdef";
        std::fs::create_dir_all(store.thumb_path(hash, 256).parent().unwrap()).unwrap();

        write(&store, &open_upright(&source).unwrap(), hash).unwrap();

        let thumb = image::open(store.thumb_path(hash, 256)).unwrap().to_rgb8();
        assert_eq!(thumb.dimensions(), (20, 40));
        std::fs::remove_dir_all(&dir).unwrap();
        // Turned clockwise, the left half ends up on top.
        assert!(thumb.get_pixel(10, 5).0[0] > 200, "red on top");
        assert!(thumb.get_pixel(10, 35).0[2] > 200, "blue below");
    }
}
