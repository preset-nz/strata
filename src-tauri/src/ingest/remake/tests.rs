use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};

use super::*;
use crate::ingest::picture::tests::{assert_near, p3_jpeg, AS_SRGB, P3};
use crate::ingest::pixels::tests::{catalog, insert};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn thumb_pixel(store: &StoreRoot, id: &str) -> [u8; 3] {
    image::open(store.thumb_path(id, 256))
        .unwrap()
        .to_rgb8()
        .get_pixel(8, 8)
        .0
}

/// An image as an older Strata left it: thumbnails and a palette made from the
/// file's own numbers, no `thumbs_version`.
fn old_import(db: &Db, store: &StoreRoot, id: &str, bytes: &[u8]) -> PathBuf {
    let name = format!("{id}.jpg");
    let path = store.root().join(&name);
    std::fs::write(&path, bytes).unwrap();
    insert(db, id, &name);
    std::fs::create_dir_all(store.target_dir(id)).unwrap();
    thumb::write(store, &picture::open_upright(&path).unwrap(), id).unwrap();
    palette::run(store, &path, id, id, db).unwrap();
    db.0.lock()
        .unwrap()
        .execute(
            "UPDATE images SET thumbnails_status = 'ready' WHERE id = ?",
            [id],
        )
        .unwrap();
    path
}

fn swatches(db: &Db, id: &str) -> String {
    db.0.lock()
        .unwrap()
        .query_row(
            "SELECT swatches FROM image_palette WHERE image_id = ?",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

/// Every row of everything a person typed or chose, as text.
fn entered(db: &Db) -> Vec<String> {
    let conn = db.0.lock().unwrap();
    [
        "SELECT quote(image_id) || quote(description) || quote(tags) || quote(description_edited)
                || quote(edited_at) || quote(ran_at) FROM image_description",
        "SELECT quote(image_id) || quote(favourite) || quote(label) FROM image_mark",
        "SELECT quote(collection_id) || quote(image_id) FROM collection_member",
        "SELECT quote(key) || quote(image_id) FROM project_member",
        "SELECT quote(id) || quote(original_filename) || quote(pixel_hash) || quote(deleted_at)
                || quote(width) || quote(height) || quote(thumbnails_status) FROM images",
    ]
    .iter()
    .flat_map(|sql| {
        let mut stmt = conn.prepare(sql).unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows
    })
    .collect()
}

#[test]
fn old_thumbnails_and_palettes_are_remade_once() {
    let (db, store, dir) = catalog();
    let _dir = Dir(dir);
    old_import(&db, &store, "aaaaaa", &p3_jpeg(64, 64));
    old_import(&db, &store, "bbbbbb", &p3_jpeg(48, 48));
    let gone = old_import(&db, &store, "cccccc", &p3_jpeg(32, 32));
    // No profile: nothing about it can change, so its files aren't rewritten.
    let plain = store.root().join("plain.png");
    RgbImage::from_pixel(16, 16, Rgb(P3)).save(&plain).unwrap();
    old_import(&db, &store, "dddddd", &std::fs::read(&plain).unwrap());
    db.0.lock()
        .unwrap()
        .execute_batch(
            "UPDATE images SET deleted_at = 'then' WHERE id = 'bbbbbb';
             INSERT INTO image_description
                 (image_id, language, status, description, tags, model, stage_version, ran_at,
                  description_edited, edited_at)
                 VALUES ('aaaaaa', 'en', 'ok', 'mine', '[\"moss\"]', 'm', 'description-v1', 'x', 1, 'y');
             INSERT INTO image_mark (image_id, favourite, label, updated_at)
                 VALUES ('aaaaaa', 1, 'red', 'x');
             INSERT INTO collection_member VALUES ('c', 'aaaaaa', 'x');
             INSERT INTO project_member VALUES ('p', 'aaaaaa', 'x');",
        )
        .unwrap();
    let kept_bytes = std::fs::read(&gone).unwrap();
    std::fs::remove_file(&gone).unwrap();
    assert_near(thumb_pixel(&store, "aaaaaa"), P3);
    let old_palette = swatches(&db, "aaaaaa");
    let untouched = std::fs::metadata(store.thumb_path("dddddd", 256))
        .unwrap()
        .modified()
        .unwrap();
    let before = entered(&db);

    // Quit after the first image: the callback never returns.
    let quit = catch_unwind(AssertUnwindSafe(|| {
        run(&db, &store, |_| panic!("quit")).unwrap()
    }));
    assert!(quit.is_err());

    let done = run(&db, &store, |_| {}).unwrap();
    assert_eq!((done.total, done.failed), (3, 1), "one was done before");
    for id in ["aaaaaa", "bbbbbb"] {
        assert_near(thumb_pixel(&store, id), AS_SRGB);
        assert_ne!(swatches(&db, id), old_palette);
    }
    assert_near(thumb_pixel(&store, "cccccc"), P3);
    assert_eq!(
        std::fs::metadata(store.thumb_path("dddddd", 256))
            .unwrap()
            .modified()
            .unwrap(),
        untouched
    );
    assert_eq!(entered(&db), before);

    // Only the missing original is looked for again, and remade once it is back.
    let again = run(&db, &store, |_| {}).unwrap();
    assert_eq!((again.total, again.remade), (1, 0));
    std::fs::write(&gone, kept_bytes).unwrap();
    assert_eq!(run(&db, &store, |_| {}).unwrap().remade, 1);
    assert_near(thumb_pixel(&store, "cccccc"), AS_SRGB);
    assert_eq!(run(&db, &store, |_| {}).unwrap(), Done::default());
}

#[test]
fn a_new_import_is_not_remade() {
    let (db, store, dir) = catalog();
    let _dir = Dir(dir);
    let path = store.root().join("a.jpg");
    std::fs::write(&path, p3_jpeg(32, 32)).unwrap();
    insert(&db, "aaaaaa", "a.jpg");
    std::fs::create_dir_all(store.target_dir("aaaaaa")).unwrap();
    crate::ingest::pixels::hash_and_thumbnail(&db, &store, "aaaaaa", &path, "aaaaaa").unwrap();
    db.0.lock()
        .unwrap()
        .execute("UPDATE images SET thumbnails_status = 'ready'", [])
        .unwrap();
    assert_eq!(run(&db, &store, |_| {}).unwrap(), Done::default());
}

#[test]
fn what_can_read_differently_is_told_from_the_headers() {
    let pictures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pictures");
    for (name, differs) in [
        ("p3.jpg", true),
        ("orient-6.jpg", true),
        ("iccp.png", true),
        ("gama.png", true),
        ("rgb16.png", false),
    ] {
        assert_eq!(
            picture::differs_from_stored(&pictures.join(name)),
            differs,
            "{name}"
        );
    }
}
