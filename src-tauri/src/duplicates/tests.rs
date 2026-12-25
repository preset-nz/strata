use serde_json::json;

use super::*;
use crate::db::Db;
use crate::ingest::pixels::tests::{catalog, insert};
use crate::ingest::provenance;

/// A catalog of `ids` in import order, all with one picture.
fn same_picture(ids: &[&str]) -> (Db, std::path::PathBuf) {
    let (db, _, dir) = catalog();
    for id in ids {
        add(&db, id);
    }
    (db, dir)
}

fn add(db: &Db, id: &str) {
    insert(db, id, "unused");
    sql(
        db,
        &format!("UPDATE images SET pixel_hash = 'same' WHERE id = '{id}'"),
    );
}

fn sql(db: &Db, sql: &str) {
    db.0.lock().unwrap().execute_batch(sql).unwrap();
}

fn trash(db: &Db, id: &str) {
    sql(
        db,
        &format!("UPDATE images SET deleted_at = 'then' WHERE id = '{id}'"),
    );
}

fn restore(db: &Db, id: &str) {
    sql(
        db,
        &format!("UPDATE images SET deleted_at = NULL WHERE id = '{id}'"),
    );
}

/// The waiting images, each with the one it is compared against.
fn waiting(db: &Db) -> Vec<(String, String)> {
    let conn = db.0.lock().unwrap();
    let ids: Vec<String> = conn
        .prepare(&format!(
            "SELECT i.id FROM images i{} ORDER BY i.imported_at",
            filter(String::new(), true)
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(count(&conn).unwrap(), ids.len() as i64);
    ids.into_iter()
        .map(|id| {
            let other = review(&conn, &id).unwrap().unwrap().other_id;
            (id, other)
        })
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn keep(db: &Db, id: &str, keep: bool) -> usize {
    set_keep_both(&db.0.lock().unwrap(), &[id.to_string()], keep)
        .unwrap()
        .len()
}

#[test]
fn later_copies_wait_against_the_oldest_through_trash_and_restore() {
    let (db, dir) = same_picture(&["a", "b", "c"]);
    insert(&db, "alone", "unused");
    let all = pairs(&[("b", "a"), ("c", "a")]);
    assert_eq!(waiting(&db), all);

    trash(&db, "a");
    assert_eq!(waiting(&db), pairs(&[("c", "b")]));
    restore(&db, "a");
    assert_eq!(waiting(&db), all);

    trash(&db, "b");
    assert_eq!(waiting(&db), pairs(&[("c", "a")]));
    restore(&db, "b");

    sql(&db, "DELETE FROM images WHERE id = 'a'");
    assert_eq!(waiting(&db), pairs(&[("c", "b")]));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn keep_both_lasts_can_be_cleared_and_leaves_new_copies_waiting() {
    let (db, dir) = same_picture(&["a", "b"]);
    insert(&db, "alone", "unused");
    assert_eq!(keep(&db, "b", true), 1);
    assert_eq!(keep(&db, "b", true), 0, "already kept");
    assert_eq!(keep(&db, "alone", true), 0, "no picture hashed");
    assert_eq!(waiting(&db), []);

    add(&db, "c");
    assert_eq!(waiting(&db), pairs(&[("c", "a")]));
    trash(&db, "a");
    assert_eq!(waiting(&db), pairs(&[("c", "b")]), "against the kept one");
    restore(&db, "a");
    trash(&db, "b");
    restore(&db, "b");
    assert_eq!(waiting(&db), pairs(&[("c", "a")]), "b stays settled");

    assert_eq!(keep(&db, "b", false), 1);
    assert_eq!(waiting(&db), pairs(&[("b", "a"), ("c", "a")]));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_review_names_what_differs() {
    let (db, dir) = same_picture(&["a", "b"]);
    let record = |scale: f64, ms: i64| {
        provenance::drawthings::parse_record(
            &json!({
                "c": "Lichen colony, wet bark", "scale": scale, "steps": 4,
                "profile": { "duration": ms },
                "v2": { "guidanceScale": scale, "steps": 4, "hiresFix": scale > 20.0 },
            })
            .to_string(),
        )
        .unwrap()
    };
    provenance::store(&db, "a", "a", Some(&record(10.0, 1))).unwrap();
    provenance::store(&db, "b", "b", Some(&record(50.0, 2))).unwrap();
    sql(&db, "UPDATE images SET byte_size = 11 WHERE id = 'b'");

    let conn = db.0.lock().unwrap();
    assert!(
        review(&conn, "a").unwrap().is_none(),
        "the reference doesn't wait"
    );
    let review = review(&conn, "b").unwrap().unwrap();
    assert_eq!(review.other_id, "a");
    assert_eq!(review.other_title, "lichen-colony");
    let difference = |name: &str, other: &str, this: &str| Difference {
        name: name.into(),
        other: Some(other.into()),
        this: Some(this.into()),
    };
    assert_eq!(
        review.settings,
        [
            difference("Guidance Scale", "10", "50"),
            difference("Hires Fix", "false", "true"),
        ]
    );
    assert_eq!(
        review.filename,
        Pair {
            other: "a.png".into(),
            this: "b.png".into()
        }
    );
    assert_eq!(
        review.byte_size,
        Pair {
            other: 10,
            this: 11
        }
    );
    assert!(review.imported_at.other < review.imported_at.this);
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_waiting_query_looks_copies_up_by_pixel_hash() {
    let (db, dir) = same_picture(&["a"]);
    let conn = db.0.lock().unwrap();
    let plan: Vec<String> = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM images i WHERE {WAITING}"
        ))
        .unwrap()
        .query_map([], |r| r.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|l| l.starts_with("SEARCH older") && l.contains("idx_images_pixel_hash")),
        "{plan:?}"
    );
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn keep_both_undoes_and_redoes() {
    let (db, dir) = same_picture(&["a", "b"]);
    let step = {
        let conn = db.0.lock().unwrap();
        assert!(keep_both_step(&conn, &ids(&["alone"])).unwrap().1.is_none());
        let (changed, step) = keep_both_step(&conn, &ids(&["b"])).unwrap();
        assert_eq!(changed, ids(&["b"]));
        step.unwrap()
    };
    assert_eq!(step.label, "Keep Both");
    assert_eq!(waiting(&db), []);
    (step.undo)(&db.0.lock().unwrap()).unwrap();
    assert_eq!(waiting(&db), pairs(&[("b", "a")]));
    (step.redo)(&db.0.lock().unwrap()).unwrap();
    assert_eq!(waiting(&db), []);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn moving_a_duplicate_to_the_trash_undoes_and_redoes() {
    let (db, dir) = same_picture(&["a", "b"]);
    let step = {
        let conn = db.0.lock().unwrap();
        assert!(
            trash_step(&conn, "a").unwrap().is_none(),
            "the reference doesn't wait"
        );
        trash_step(&conn, "b").unwrap().unwrap()
    };
    assert_eq!(step.label, "Move Duplicate to Trash");
    let trashed = || -> i64 {
        db.0.lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM images WHERE deleted_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!((trashed(), waiting(&db)), (1, vec![]));
    (step.undo)(&db.0.lock().unwrap()).unwrap();
    assert_eq!((trashed(), waiting(&db)), (0, pairs(&[("b", "a")])));
    (step.redo)(&db.0.lock().unwrap()).unwrap();
    assert_eq!((trashed(), waiting(&db)), (1, vec![]));
    std::fs::remove_dir_all(dir).ok();
}
