use std::path::PathBuf;

use preset_image::{picture_channels, write, Channel, Image, DEPTH, MASK};

use super::*;
use crate::db::Db;
use crate::ingest::{extension_for, orientation, pixels, stages::palette};
use crate::store::StoreRoot;

const W: u32 = 40;
const H: u32 = 20;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn exr(channels: Vec<Channel>) -> Vec<u8> {
    write(&Image {
        width: W,
        height: H,
        channels,
    })
    .unwrap()
}

/// Left half `value`, right half 0.
fn half(name: &str, value: f32) -> Channel {
    let samples = (0..W * H)
        .map(|i| if i % W < W / 2 { value } else { 0.0 })
        .collect();
    Channel::new(name, samples)
}

/// A red picture with a mask and depth.
fn with_picture() -> Vec<u8> {
    let rgba = [200u8, 30, 30, 255].repeat((W * H) as usize);
    let mut channels = picture_channels(&rgba).unwrap();
    channels.push(half(MASK, 1.0));
    channels.push(half(DEPTH, 0.5));
    exr(channels)
}

/// Stores `bytes` as import does and runs the stages that read them.
fn import(bytes: &[u8]) -> (Scratch, Db, StoreRoot, PathBuf, anyhow::Result<()>) {
    let dir = Scratch(std::env::temp_dir().join(format!("strata-exr-{}", uuid::Uuid::new_v4())));
    let store = StoreRoot::new(dir.0.join("store"));
    let hash = "abcdef";
    std::fs::create_dir_all(store.target_dir(hash)).unwrap();
    let file = store.target_path(hash, "exr");
    std::fs::write(&file, bytes).unwrap();
    let db = Db::open(&dir.0.join("catalog.sqlite")).unwrap();
    db.0.lock()
        .unwrap()
        .execute(
            "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
             VALUES ('a', ?1, 'x.exr', 'x.exr', '/in', 1, 'image/x-exr', '2026-12-26T00:00:00Z', 'b')",
            [hash],
        )
        .unwrap();
    orientation::run(&db, "a", &file).ok();
    let read = pixels::hash_and_thumbnail(&db, &store, "a", &file, hash)
        .and_then(|()| palette::run(&store, &file, hash, "a", &db));
    (dir, db, store, file, read)
}

fn thumb_pixel(store: &StoreRoot, x: u32) -> [u8; 3] {
    let thumb = image::open(store.thumb_path("abcdef", 256))
        .unwrap()
        .to_rgb8();
    assert_eq!(thumb.dimensions(), (W, H));
    thumb.get_pixel(x, H / 2).0
}

fn column<T: rusqlite::types::FromSql>(db: &Db, sql: &str) -> T {
    db.0.lock()
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

fn near(actual: u8, expected: u8) {
    assert!(actual.abs_diff(expected) <= 4, "{actual} is not {expected}");
}

#[test]
fn an_exr_is_imported_with_its_picture_as_thumbnail() {
    assert_eq!(extension_for(std::path::Path::new("Crab.EXR")), Some("exr"));
    let bytes = with_picture();
    let (_dir, db, store, file, read) = import(&bytes);
    read.unwrap();
    let [r, g, b] = thumb_pixel(&store, 5);
    near(r, 200);
    near(g, 30);
    near(b, 30);
    let size: String = column(
        &db,
        "SELECT width || 'x' || height || ' ' || orientation FROM images",
    );
    assert_eq!(size, "40x20 landscape");
    let bucket: String = column(&db, "SELECT dominant_bucket FROM image_palette");
    assert!(!bucket.is_empty());
    let extracted = crate::ingest::metadata::extract(&file).exif.unwrap();
    assert_eq!(
        (extracted.pixel_width, extracted.pixel_height),
        (Some(40), Some(20))
    );
    // The same picture with other masks is not a duplicate.
    let pixel_hash: Option<String> = column(&db, "SELECT pixel_hash FROM images");
    assert_eq!(pixel_hash, None);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[test]
fn without_a_picture_the_mask_is_the_thumbnail() {
    let (_dir, _db, store, _file, read) = import(&exr(vec![half(DEPTH, 0.5), half(MASK, 1.0)]));
    read.unwrap();
    near(thumb_pixel(&store, 5)[0], 255);
    near(thumb_pixel(&store, 35)[0], 0);
}

#[test]
fn without_picture_or_mask_the_first_channel_is_the_thumbnail() {
    let (_dir, _db, store, _file, read) = import(&exr(vec![half("Z", 8.0), half("ao", 1.0)]));
    read.unwrap();
    near(thumb_pixel(&store, 5)[0], 255);
    near(thumb_pixel(&store, 35)[0], 0);
}

#[test]
fn channels_are_listed_colour_first_with_how_each_is_stored() {
    let (_dir, _db, _store, file, _read) = import(&with_picture());
    let listed = channels(&file);
    assert!(listed.picture);
    let rows: Vec<(&str, &str)> = listed
        .channels
        .iter()
        .map(|c| (c.name.as_str(), c.stored))
        .collect();
    assert_eq!(
        rows,
        [
            ("R", "16-bit float"),
            ("G", "16-bit float"),
            ("B", "16-bit float"),
            ("A", "16-bit float"),
            ("depth", "32-bit float"),
            ("mask", "16-bit float"),
        ]
    );
}

#[test]
fn a_channel_is_rendered_as_grey() {
    let mut bytes_of = vec![half("Z", 8.0)];
    bytes_of.extend(picture_channels(&[200, 30, 30, 255].repeat((W * H) as usize)).unwrap());
    bytes_of.push(half(DEPTH, 0.5));
    let (_dir, _db, _store, file, _read) = import(&exr(bytes_of));
    let shown = |name: &str| {
        let png = channel_png(&file, name).unwrap();
        image::load_from_memory(&png).unwrap().into_luma8()
    };
    // Data as it is, colour as it looks, a far-running channel stretched.
    near(shown(DEPTH).get_pixel(5, 5).0[0], 128);
    near(shown("R").get_pixel(5, 5).0[0], 200);
    near(shown("Z").get_pixel(5, 5).0[0], 255);
    assert!(channel_png(&file, "nothing").is_err());
}

#[test]
fn a_damaged_file_is_left_without_a_thumbnail() {
    let whole = with_picture();
    let mut parts = b"v/1\x01".to_vec();
    parts.extend_from_slice(b"rubbish");
    for bytes in [
        whole[..whole.len() / 2].to_vec(),
        parts,
        b"not an exr".to_vec(),
    ] {
        let (_dir, _db, store, file, read) = import(&bytes);
        assert!(read.is_err());
        assert!(!store.thumb_path("abcdef", 256).exists());
        assert!(channel_png(&file, MASK).is_err());
    }
}
