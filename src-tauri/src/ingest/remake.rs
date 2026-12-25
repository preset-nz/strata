//! Thumbnails and stored palettes made before the shared reader, made again
//! once: those of pictures with a turn, a colour profile or a PNG gamma
//! (`picture::differs_from_stored`). Every other picture reads as it did and is
//! only recorded.
//!
//! Nothing but the thumbnail files, `image_palette`, `image_palette_bucket`
//! and `images.thumbs_version` is written. Descriptions are made from
//! thumbnails but keyed on their own stage version, so none is asked for again.

use std::fs::File;
use std::sync::Arc;

use anyhow::Result;
use rusqlite::params;
use tauri::{AppHandle, Emitter};

use crate::db::Db;
use crate::ingest::metadata::backfill::BackfillProgress;
use crate::ingest::picture;
use crate::ingest::stages::palette;
use crate::ingest::thumb;
use crate::store::StoreRoot;

/// Stored on every image whose thumbnails are current, so a change to how they
/// are made goes through the library again.
pub const STAGE_VERSION: &str = "thumbs-v2";

pub fn record(db: &Db, image_id: &str) -> Result<()> {
    db.0.lock().unwrap().execute(
        "UPDATE images SET thumbs_version = ? WHERE id = ?",
        params![STAGE_VERSION, image_id],
    )?;
    Ok(())
}

/// Remakes what is out of date, then fills in missing palettes, in the
/// background.
pub fn schedule(app: AppHandle, db: Arc<Db>, store: StoreRoot) {
    std::thread::spawn(move || {
        match run(&db, &store, |_| {}) {
            // The views hold the old thumbnails until told.
            Ok(done) if done.remade > 0 => {
                let _ = app.emit("thumbnails://remade", done.remade);
            }
            Ok(_) => {}
            Err(e) => eprintln!("thumbnail remake failed: {e}"),
        }
        if let Err(e) = crate::palette::backfill::run(&app, &db, &store) {
            eprintln!("palette backfill failed: {e}");
        }
    });
}

#[derive(Debug, Default, PartialEq)]
pub struct Done {
    /// Out of date when this run started.
    pub total: usize,
    pub remade: usize,
    /// Left for the next launch, or kept as they were.
    pub failed: usize,
}

/// Newest import first, as the grid shows them. Trashed images are included:
/// one that is restored should look right. Each image is recorded when it is
/// done, so a quit repeats at most one. An original that can't be opened keeps
/// its thumbnails and is looked for again at the next launch; one that opens
/// and doesn't decode keeps them for good.
pub fn run(db: &Db, store: &StoreRoot, progress: impl Fn(BackfillProgress)) -> Result<Done> {
    let pending: Vec<(String, String, String)> = {
        let conn = db.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content_hash, store_path FROM images
              WHERE thumbnails_status = 'ready'
                AND (thumbs_version IS NULL OR thumbs_version <> ?)
              ORDER BY imported_at DESC, id",
        )?;
        let rows = stmt
            .query_map(params![STAGE_VERSION], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows
    };

    let mut done = Done {
        total: pending.len(),
        ..Done::default()
    };
    for (i, (image_id, hash, store_path)) in pending.into_iter().enumerate() {
        let original = store.root().join(store_path);
        let result = (|| -> Result<()> {
            File::open(&original)?;
            if picture::differs_from_stored(&original) {
                match picture::open(&original) {
                    Ok(img) => {
                        thumb::write(store, &img, &hash)?;
                        drop(img);
                        palette::run(store, &original, &hash, &image_id, db)?;
                        done.remade += 1;
                    }
                    Err(e) => {
                        done.failed += 1;
                        eprintln!("thumbnail remake: {image_id} kept as it was: {e}");
                    }
                }
            }
            record(db, &image_id)
        })();
        if let Err(e) = result {
            done.failed += 1;
            eprintln!("thumbnail remake: {image_id} failed: {e}");
        }
        progress(BackfillProgress {
            done: i + 1,
            total: done.total,
            failed: done.failed,
        });
    }
    Ok(done)
}

#[cfg(test)]
mod tests;
