use std::path::PathBuf;

use chrono::Utc;
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, ImageDecoder, ImageEncoder, ImageReader, Rgb, RgbImage, Rgba};

use super::*;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("strata-pixels-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn picture() -> RgbImage {
    RgbImage::from_fn(8, 6, |x, y| Rgb([x as u8 * 30, y as u8 * 40, 7]))
}

/// A PNG of `img` carrying `settings` in a text chunk, as two exports of one
/// generation do.
fn png_with_settings(path: &Path, img: &RgbImage, settings: &str) {
    let mut bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let mut bytes = bytes.into_inner();
    let data = [b"Comment\0".as_slice(), settings.as_bytes()].concat();
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    let body = [b"tEXt".as_slice(), &data].concat();
    let crc = !body.iter().fold(!0u32, |crc, &b| {
        (0..8).fold(crc ^ b as u32, |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1))
        })
    });
    chunk.extend(body);
    chunk.extend(crc.to_be_bytes());
    // Before IEND, the last twelve bytes.
    let end = bytes.len() - 12;
    bytes.splice(end..end, chunk);
    std::fs::write(path, bytes).unwrap();
}

fn hash_of(path: &Path) -> String {
    hash(&open_upright(path).unwrap())
}

#[test]
fn the_same_pixels_with_other_bytes_hash_the_same() {
    let dir = Dir::new();
    let (a, b) = (dir.0.join("a.png"), dir.0.join("b.png"));
    png_with_settings(&a, &picture(), "scale 10");
    png_with_settings(&b, &picture(), "scale 50");
    assert_ne!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    assert_eq!(hash_of(&a), hash_of(&b));

    let mut other = picture();
    other.put_pixel(3, 3, Rgb([0, 0, 0]));
    png_with_settings(&b, &other, "scale 10");
    assert_ne!(hash_of(&a), hash_of(&b));
}

#[test]
fn the_shape_is_part_of_the_picture() {
    let wide = DynamicImage::ImageRgb8(RgbImage::new(2, 1));
    let tall = DynamicImage::ImageRgb8(RgbImage::new(1, 2));
    assert_ne!(hash(&wide), hash(&tall));
}

#[test]
fn colour_type_does_not_matter_but_alpha_does() {
    let rgb = DynamicImage::ImageRgb8(picture());
    let opaque = DynamicImage::ImageRgba8(rgb.to_rgba8());
    assert_eq!(hash(&rgb), hash(&opaque));
    let mut clear = rgb.to_rgba8();
    clear.put_pixel(0, 0, Rgba([0, 0, 7, 0]));
    assert_ne!(hash(&rgb), hash(&DynamicImage::ImageRgba8(clear)));
}

#[test]
fn sixteen_bit_detail_counts_and_widened_eight_bit_does_not() {
    let eight = DynamicImage::ImageRgb8(picture());
    let widened = eight.to_rgb16();
    assert_eq!(
        hash(&eight),
        hash(&DynamicImage::ImageRgb16(widened.clone()))
    );

    // One step below 8 bits: the two round to the same RGBA8.
    let mut finer = widened.clone();
    finer.get_pixel_mut(2, 2).0[0] += 1;
    let mut finer_still = widened;
    finer_still.get_pixel_mut(2, 2).0[0] += 2;
    let finer = DynamicImage::ImageRgb16(finer);
    assert_eq!(finer.to_rgba8(), eight.to_rgba8());
    assert_ne!(hash(&finer), hash(&eight));
    assert_ne!(hash(&finer), hash(&DynamicImage::ImageRgb16(finer_still)));
    let grey: ImageBuffer<image::Luma<u16>, Vec<u16>> =
        ImageBuffer::from_pixel(2, 2, image::Luma([514]));
    assert_eq!(
        hash(&DynamicImage::ImageLuma16(grey)),
        hash(&DynamicImage::ImageLuma8(image::GrayImage::from_pixel(
            2,
            2,
            image::Luma([2])
        )))
    );
}

/// JPEG is lossy, so the upright PNG is made from what the JPEG decodes to,
/// turned by hand: then the two hold exactly the same pixels.
#[test]
fn a_turned_jpeg_hashes_as_its_upright_picture() {
    let dir = Dir::new();
    let (jpeg, png) = (dir.0.join("turned.jpg"), dir.0.join("upright.png"));
    let exif = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, // little-endian TIFF, first directory at 8
        1, 0, // one entry
        0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, // Orientation: turn 90 clockwise
        0, 0, 0, 0,
    ];
    let mut out = File::create(&jpeg).unwrap();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 90);
    encoder.set_exif_metadata(exif).unwrap();
    encoder
        .encode_image(&DynamicImage::ImageRgb8(picture()))
        .unwrap();
    drop(out);

    let decoder = ImageReader::open(&jpeg).unwrap().into_decoder().unwrap();
    assert_eq!(decoder.dimensions(), (8, 6), "stored sideways");
    let stored = DynamicImage::from_decoder(decoder).unwrap();
    stored.rotate90().save(&png).unwrap();

    assert_eq!(hash_of(&jpeg), hash_of(&png));
}

/// A catalog with a store, and images put into it as they were before the
/// pixel hash: a row and its file.
pub(crate) fn catalog() -> (Db, StoreRoot, PathBuf) {
    let dir = std::env::temp_dir().join(format!("strata-pixels-{}", uuid::Uuid::new_v4()));
    let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
    let store = StoreRoot::new(dir.join("store"));
    store.ensure().unwrap();
    (db, store, dir)
}

pub(crate) fn insert(db: &Db, id: &str, store_path: &str) {
    db.0.lock()
        .unwrap()
        .execute(
            "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
             VALUES (?1, ?1, ?2, ?1 || '.png', '/in', 10, 'image/png', ?3, 'b')",
            params![id, store_path, Utc::now()],
        )
        .unwrap();
}

fn read_back(db: &Db, id: &str) -> (Option<String>, Option<String>) {
    db.0.lock()
        .unwrap()
        .query_row(
            "SELECT pixel_hash, pixel_checked FROM images WHERE id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn import_hashes_the_picture_it_makes_thumbnails_from() {
    let (db, store, dir) = catalog();
    let dir = Dir(dir);
    let source = dir.0.join("a.png");
    picture().save(&source).unwrap();
    insert(&db, "abcdef", "a.png");
    std::fs::create_dir_all(store.target_dir("abcdef")).unwrap();

    hash_and_thumbnail(&db, &store, "abcdef", &source, "abcdef").unwrap();
    assert_eq!(read_back(&db, "abcdef").0, Some(hash_of(&source)));
    assert!(store.thumb_path("abcdef", 256).exists());

    std::fs::write(&source, b"not a picture").unwrap();
    assert!(hash_and_thumbnail(&db, &store, "abcdef", &source, "abcdef").is_err());
    assert_eq!(read_back(&db, "abcdef"), (None, Some(STAGE_VERSION.into())));
}

#[test]
fn backfill_resumes_and_does_not_loop_on_bad_files() {
    let (db, store, dir) = catalog();
    let _dir = Dir(dir);
    picture().save(store.root().join("a.png")).unwrap();
    picture().save(store.root().join("trashed.png")).unwrap();
    std::fs::write(store.root().join("broken.png"), b"not a picture").unwrap();
    for id in ["a", "trashed", "broken", "missing"] {
        insert(&db, id, &format!("{id}.png"));
    }
    db.0.lock()
        .unwrap()
        .execute(
            "UPDATE images SET deleted_at = 'then' WHERE id = 'trashed'",
            [],
        )
        .unwrap();

    let run = || {
        let last = std::cell::RefCell::new(None);
        backfill(&db, &store, |_, p| *last.borrow_mut() = Some(p)).unwrap();
        last.into_inner().map(|p| (p.done, p.total, p.failed))
    };
    assert_eq!(run(), Some((4, 4, 2)));
    let hashed = read_back(&db, "a").0;
    assert!(hashed.is_some());
    assert_eq!(read_back(&db, "trashed").0, hashed);
    assert_eq!(read_back(&db, "broken"), (None, Some(STAGE_VERSION.into())));
    assert_eq!(read_back(&db, "missing"), (None, None));

    // Only the missing file is tried again, and is read once it is back.
    assert_eq!(run(), Some((1, 1, 1)));
    picture().save(store.root().join("missing.png")).unwrap();
    assert_eq!(run(), Some((1, 1, 0)));
    assert_eq!(read_back(&db, "missing").0, hashed);
    assert_eq!(run(), None, "nothing left");
}

/// What is in the catalog already must keep matching what is imported from
/// now on, so these never change without a new `STAGE_VERSION`. The pictures
/// are `preset-image`'s, drawn by its `make_pictures.py`.
#[test]
fn hashes_of_fixed_pictures_are_pinned() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pictures");
    for (name, pinned) in [
        (
            "p3.jpg",
            "c33301b589b24653487a9dfc38ecde802d3597c5ab628f8fa98273fa11f1d31a",
        ),
        (
            "orient-6.jpg",
            "ba11c1f12f7756a4d970e0821d4d62a7e02da94f6d2dbbf512be98f4a4f5ab82",
        ),
        (
            "cmyk.jpg",
            "20530e2103872dd78ce2bd39d561f43e296debad5e6b988de1bbd011af7def96",
        ),
        (
            "gama.png",
            "d354c350b47da99d2ad92e89ba4973ec2747c9fc017eac40fbb43c3459626106",
        ),
        (
            "iccp.png",
            "d354c350b47da99d2ad92e89ba4973ec2747c9fc017eac40fbb43c3459626106",
        ),
        (
            "rgb16.png",
            "55f5dd1233c51b0256775ea47d868c9c2636bc5c4126e58ff9aec8948e0cd5a9",
        ),
    ] {
        assert_eq!(hash_of(&dir.join(name)), pinned, "{name}");
    }
}
