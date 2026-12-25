use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, GenericImageView, ImageEncoder, Rgb, RgbImage};

use super::*;
use crate::db::Db;
use crate::ingest::pixels::tests::{catalog, insert};
use crate::store::StoreRoot;

/// A Display P3 red-brown, and the sRGB numbers that show the same colour.
/// Worked out from the P3 to sRGB matrix, not by the code under test.
pub(crate) const P3: [u8; 3] = [180, 80, 60];
pub(crate) const AS_SRGB: [u8; 3] = [194, 72, 52];

struct Library {
    db: Db,
    store: StoreRoot,
    dir: PathBuf,
}

impl Drop for Library {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

impl Library {
    fn new() -> Self {
        let (db, store, dir) = catalog();
        Self { db, store, dir }
    }

    /// Imports `bytes` as far as the thumbnails and the stored palette.
    fn import(&self, id: &str, bytes: &[u8]) -> PathBuf {
        let name = format!("{id}.jpg");
        let path = self.store.root().join(&name);
        std::fs::write(&path, bytes).unwrap();
        insert(&self.db, id, &name);
        std::fs::create_dir_all(self.store.target_dir(id)).unwrap();
        crate::ingest::pixels::hash_and_thumbnail(&self.db, &self.store, id, &path, id).unwrap();
        crate::ingest::stages::palette::run(&self.store, &path, id, id, &self.db).unwrap();
        path
    }

    fn swatch(&self, id: &str) -> [u8; 3] {
        let json: String = self
            .db
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT swatches FROM image_palette WHERE image_id = ?",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        [0, 1, 2].map(|i| v[0]["rgb"][i].as_u64().unwrap() as u8)
    }
}

/// A flat JPEG with a Display P3 profile.
pub(crate) fn p3_jpeg(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 95);
    encoder
        .set_icc_profile(moxcms::ColorProfile::new_display_p3().encode().unwrap())
        .unwrap();
    encoder
        .encode_image(&DynamicImage::ImageRgb8(RgbImage::from_pixel(
            w,
            h,
            Rgb(P3),
        )))
        .unwrap();
    out
}

#[track_caller]
pub(crate) fn assert_near(got: [u8; 3], want: [u8; 3]) {
    assert!(
        got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3),
        "got {got:?}, want {want:?}"
    );
}

fn pixel(path: &Path) -> [u8; 3] {
    image::open(path).unwrap().to_rgb8().get_pixel(8, 8).0
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/pictures")
            .join(name),
    )
    .unwrap()
}

#[test]
fn a_wide_gamut_picture_has_srgb_thumbnails_and_palettes() {
    let library = Library::new();
    let original = library.import("aaaaaa", &p3_jpeg(64, 64));

    for size in [256, 512, 1024] {
        assert_near(pixel(&library.store.thumb_path("aaaaaa", size)), AS_SRGB);
    }
    assert_near(library.swatch("aaaaaa"), AS_SRGB);
    // The palette tool reads the original when a thumbnail is missing.
    let swatches = crate::palette::extract::extract(&original, 4).unwrap();
    let hex = u32::from_str_radix(&swatches[0].hex[1..], 16).unwrap();
    assert_near([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8], AS_SRGB);
}

#[test]
fn a_turned_picture_is_turned_once() {
    let dir = Library::new();
    // Stored 96 x 64 with EXIF orientation 6.
    let path = dir.dir.join("turned.jpg");
    std::fs::write(&path, fixture("orient-6.jpg")).unwrap();

    let shown = open(&path).unwrap();
    assert_eq!(shown.dimensions(), (64, 96));
    assert_eq!(shown.to_rgb8(), open_upright(&path).unwrap().to_rgb8());
}

#[test]
fn what_the_shared_reader_turns_away_still_imports() {
    let library = Library::new();
    let whole = p3_jpeg(64, 64);
    let cut = &whole[..whole.len() - 12];
    for (id, bytes) in [("cccccc", fixture("cmyk.jpg")), ("dddddd", cut.to_vec())] {
        assert!(preset_image::read_image_file(&bytes).is_err(), "{id}");
        library.import(id, &bytes);
        assert!(library.store.thumb_path(id, 256).exists(), "{id}");
    }
}
