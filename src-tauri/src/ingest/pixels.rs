//! The hash of the picture itself: width, height and RGBA pixels, upright.
//! Two files with the same pixels and different bytes (an embedded setting, a
//! re-saved chunk) share it; `content_hash` tells them apart. What a shared
//! hash means for the person is `crate::duplicates`.
//!
//! Import takes it from the picture it decodes for the thumbnails; the
//! backfill decodes the images catalogued before it existed.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use image::{DynamicImage, GenericImageView};
use rusqlite::params;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::db::Db;
use crate::ingest::metadata::backfill::BackfillProgress;
use crate::ingest::picture::{self, open_upright};
use crate::ingest::{remake, thumb};
use crate::store::StoreRoot;

/// Stored on every image that has been decoded, so a change to what is hashed
/// reads the library again.
pub const STAGE_VERSION: &str = "pixels-v1";

/// Pixels converted at a time, so an RGB picture isn't copied whole.
const RUN: usize = 16 * 1024;

/// SHA-256 over the size and the RGBA8 pixels of an upright picture. A 16-bit
/// picture whose values all fit in 8 bits hashes as the 8-bit one; with any
/// finer detail it is hashed at 16 bits, so two that differ only below 8 bits
/// are not called the same.
pub fn hash(img: &DynamicImage) -> String {
    let (w, h) = img.dimensions();
    let deep = matches!(
        img,
        DynamicImage::ImageLuma16(_)
            | DynamicImage::ImageLumaA16(_)
            | DynamicImage::ImageRgb16(_)
            | DynamicImage::ImageRgba16(_)
    )
    .then(|| img.to_rgba16())
    // 8 bits widen to 16 as `v * 257`.
    .filter(|wide| wide.as_raw().iter().any(|v| v % 257 != 0));

    let mut hasher = Sha256::new();
    hasher.update(if deep.is_some() {
        &b"rgba16"[..]
    } else {
        &b"rgba8"[..]
    });
    hasher.update(w.to_le_bytes());
    hasher.update(h.to_le_bytes());
    match (deep, img) {
        (Some(wide), _) => {
            for run in wide.as_raw().chunks(RUN) {
                let bytes: Vec<u8> = run.iter().flat_map(|v| v.to_le_bytes()).collect();
                hasher.update(&bytes);
            }
        }
        (None, DynamicImage::ImageRgba8(rgba)) => hasher.update(rgba.as_raw()),
        (None, DynamicImage::ImageRgb8(rgb)) => {
            let mut bytes = Vec::with_capacity(RUN * 4);
            for run in rgb.as_raw().chunks(RUN * 3) {
                bytes.clear();
                for p in run.as_chunks::<3>().0 {
                    bytes.extend_from_slice(&[p[0], p[1], p[2], 255]);
                }
                hasher.update(&bytes);
            }
        }
        (None, other) => hasher.update(other.to_rgba8().as_raw()),
    }
    hex::encode(hasher.finalize())
}

/// Records an image as read, with its hash, or without one when the file
/// couldn't be decoded, so it isn't tried again.
fn record(db: &Db, image_id: &str, pixel_hash: Option<&str>) -> Result<()> {
    let conn = db.0.lock().unwrap();
    conn.execute(
        "UPDATE images SET pixel_hash = ?, pixel_checked = ? WHERE id = ?",
        params![pixel_hash, STAGE_VERSION, image_id],
    )?;
    Ok(())
}

/// What import takes from a stored picture's pixels: its pixel hash is recorded
/// and its thumbnails are written. An error means no thumbnails.
pub fn hash_and_thumbnail(
    db: &Db,
    store: &StoreRoot,
    image_id: &str,
    stored_path: &Path,
    content_hash: &str,
) -> Result<()> {
    let img = open_upright(stored_path);
    let pixel_hash = img.as_ref().ok().map(hash);
    if let Err(e) = record(db, image_id, pixel_hash.as_deref()) {
        eprintln!("pixel hash for {image_id} not recorded: {e:?}");
    }
    // One decoded picture in memory at a time.
    drop(img);
    thumb::write(store, &picture::open(stored_path)?, content_hash)?;
    remake::record(db, image_id)
}

/// Hashes the images that haven't been read, in the background.
pub fn schedule(app: AppHandle, db: Arc<Db>, store: StoreRoot) {
    std::thread::spawn(move || {
        let emit = |event: &str, progress: BackfillProgress| {
            let _ = app.emit(event, progress);
        };
        if let Err(e) = backfill(&db, &store, emit) {
            eprintln!("pixel hash backfill failed: {e}");
        }
    });
}

/// Oldest import first, so a group's reference is known before its copies.
/// Trashed images are read too: one that is restored takes its place in its
/// group at once. Each image is recorded as it is done, so a quit loses at
/// most one. A file that can't be opened is left for the next launch; one that
/// opens and doesn't decode is recorded and not read again.
fn backfill(db: &Db, store: &StoreRoot, emit: impl Fn(&str, BackfillProgress)) -> Result<()> {
    let pending: Vec<(String, String)> = {
        let conn = db.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, store_path FROM images
              WHERE pixel_checked IS NULL OR pixel_checked <> ?
              ORDER BY imported_at, id",
        )?;
        let rows = stmt
            .query_map(params![STAGE_VERSION], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        rows
    };

    let mut progress = BackfillProgress {
        done: 0,
        total: pending.len(),
        failed: 0,
    };
    if pending.is_empty() {
        return Ok(());
    }
    emit("pixels://backfill-start", progress.clone());
    for (image_id, store_path) in pending {
        let target = store.root().join(&store_path);
        let result = File::open(&target)
            .map_err(anyhow::Error::from)
            .and_then(|_| match open_upright(&target) {
                Ok(img) => record(db, &image_id, Some(&hash(&img))),
                Err(e) => {
                    record(db, &image_id, None)?;
                    Err(e)
                }
            });
        if let Err(e) = result {
            progress.failed += 1;
            eprintln!("pixel hash backfill: {image_id} failed: {e}");
        }
        progress.done += 1;
        emit("pixels://backfill-progress", progress.clone());
    }
    emit("pixels://backfill-done", progress);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
