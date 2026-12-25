use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, Connection};

pub struct Db(pub Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        register_vec_extension();
        let conn = Connection::open(path)?;
        configure(&conn)?;
        apply_migrations(&conn)?;
        Ok(Self(Mutex::new(conn)))
    }
}

/// Makes `sqlite-vec` (the `vec0` tables, `vec_distance_cosine`) part of every
/// connection opened from here on. SQLite keeps the registration for the
/// process, so it runs once.
fn register_vec_extension() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: `sqlite3_vec_init` is the extension entry point the crate
        // exports for exactly this call, as its documentation shows.
        unsafe {
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(
                    *mut rusqlite::ffi::sqlite3,
                    *mut *mut std::ffi::c_char,
                    *const rusqlite::ffi::sqlite3_api_routines,
                ) -> std::ffi::c_int,
            >(
                sqlite_vec::sqlite3_vec_init as *const (),
            )));
        }
    });
}

/// WAL lets the UI, the CLI and background jobs read while one of them
/// writes; the busy timeout makes a second writer wait its turn instead of
/// failing with SQLITE_BUSY.
fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // Off by default in SQLite and per connection. Only the embedding model
    // has a foreign key so far (`description_vec.model_id`).
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

// Ids are UUIDs stored as TEXT. Timestamps are TEXT written by rusqlite's
// chrono encoder (RFC 3339, UTC), so they sort and compare as strings; every
// timestamp must come through that encoder, never from SQL's own clock.
// Side tables carry no foreign keys: the hard-delete cascade is explicit in
// Rust (`purge_one`). The exception is `description_vec.model_id`, which
// points at `embedding_model` and cascades (`PRAGMA foreign_keys` is on).
const MIGRATIONS: &[(i64, &str)] = &[
    (
        1,
        r#"
    CREATE TABLE images (
        id TEXT PRIMARY KEY,
        content_hash TEXT NOT NULL UNIQUE,
        store_path TEXT NOT NULL,
        original_filename TEXT NOT NULL,
        original_path TEXT NOT NULL,
        byte_size INTEGER NOT NULL,
        mime TEXT NOT NULL,
        imported_at TEXT NOT NULL,
        ingest_batch_id TEXT NOT NULL,
        thumbnails_status TEXT NOT NULL DEFAULT 'missing',
        exif_created_at TEXT,
        fs_mtime TEXT,
        deleted_at TEXT,
        deleted_reason TEXT,
        -- Displayed pixel dimensions and the landscape / square / portrait
        -- bucket (epic 14), backfilled by `ingest::orientation::schedule`.
        width INTEGER,
        height INTEGER,
        orientation TEXT
    );

    CREATE INDEX idx_images_batch ON images(ingest_batch_id);
    CREATE INDEX idx_images_deleted_at ON images(deleted_at);

    CREATE TABLE ingest_batches (
        id TEXT PRIMARY KEY,
        source_folder TEXT NOT NULL,
        started_at TEXT NOT NULL,
        finished_at TEXT,
        imported_count INTEGER NOT NULL DEFAULT 0,
        skipped_count INTEGER NOT NULL DEFAULT 0,
        failed_count INTEGER NOT NULL DEFAULT 0
    );

    CREATE TABLE image_palette (
        image_id TEXT PRIMARY KEY,
        swatches TEXT NOT NULL,
        dominant_bucket TEXT NOT NULL,
        dominant_l REAL NOT NULL,
        dominant_c REAL NOT NULL,
        dominant_h REAL NOT NULL,
        extracted_at TEXT NOT NULL,
        stage_version TEXT NOT NULL
    );

    CREATE INDEX idx_image_palette_dominant_bucket
        ON image_palette(dominant_bucket);

    CREATE TABLE image_palette_bucket (
        image_id TEXT NOT NULL,
        bucket TEXT NOT NULL,
        PRIMARY KEY (image_id, bucket)
    );

    CREATE INDEX idx_image_palette_bucket_bucket
        ON image_palette_bucket(bucket);

    CREATE TABLE image_metadata (
        image_id TEXT PRIMARY KEY,

        camera_make TEXT,
        camera_model TEXT,
        lens_make TEXT,
        lens_model TEXT,
        focal_length_mm REAL,
        focal_length_35mm REAL,

        iso INTEGER,
        f_number REAL,
        exposure_time_sec REAL,
        exposure_bias REAL,
        exposure_program TEXT,
        metering_mode TEXT,
        flash_fired INTEGER,

        pixel_width INTEGER,
        pixel_height INTEGER,
        orientation INTEGER,
        color_space TEXT,

        gps_latitude REAL,
        gps_longitude REAL,
        gps_altitude_m REAL,

        iptc_title TEXT,
        iptc_caption TEXT,
        iptc_byline TEXT,
        iptc_copyright TEXT,
        iptc_city TEXT,
        iptc_state TEXT,
        iptc_country TEXT,
        iptc_date_created TEXT,

        software TEXT,
        extracted_at TEXT NOT NULL,
        stage_version TEXT NOT NULL
    );

    CREATE TABLE image_keyword (
        image_id TEXT NOT NULL,
        keyword TEXT NOT NULL,
        PRIMARY KEY (image_id, keyword)
    );

    CREATE INDEX idx_image_keyword_keyword ON image_keyword(keyword);
    "#,
    ),
    // v2 — provenance (guidance `design/provenance-and-evals.md`). A prompt is
    // its own entity, deduplicated by a hash of text and negative; a generation
    // keeps the producer's settings as JSON; generation_output links it to the
    // image. provenance_checked records which images have been read, found or
    // not, so the backfill is idempotent.
    (
        2,
        r#"
    CREATE TABLE prompt (
        prompt_id TEXT PRIMARY KEY,
        text TEXT NOT NULL,
        negative TEXT,
        first_seen TEXT NOT NULL
    );

    CREATE TABLE generation (
        generation_id TEXT PRIMARY KEY,
        prompt_id TEXT NOT NULL,
        producer TEXT NOT NULL,
        model TEXT,
        seed INTEGER,
        settings TEXT NOT NULL,
        at TEXT
    );

    CREATE INDEX idx_generation_prompt ON generation(prompt_id);

    CREATE TABLE generation_output (
        generation_id TEXT NOT NULL,
        image_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        PRIMARY KEY (generation_id, image_id)
    );

    CREATE INDEX idx_generation_output_image ON generation_output(image_id);

    CREATE TABLE provenance_checked (
        image_id TEXT PRIMARY KEY,
        stage_version TEXT NOT NULL,
        checked_at TEXT NOT NULL
    );
    "#,
    ),
    // v3 — keyword search (`search.rs`). One row per image over its prompt,
    // keywords, caption and filename; rebuilt from those tables on change.
    // unicode61 splits on everything that isn't a letter or digit, which covers
    // prompt-style commas, underscores and colons, and folds accents.
    (
        3,
        r#"
    CREATE VIRTUAL TABLE image_search USING fts5(
        image_id UNINDEXED,
        prompt,
        keywords,
        caption,
        filename,
        tokenize = 'unicode61 remove_diacritics 2'
    );
    "#,
    ),
    // v4 — saved searches (`saved_search.rs`). The query is the frontend's
    // versioned JSON, stored as text and never interpreted here.
    (
        4,
        r#"
    CREATE TABLE saved_search (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        query TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );
    "#,
    ),
    // v5 — favourites and colour labels (`curation.rs`). A row only while an
    // image has a heart or a label.
    (
        5,
        r#"
    CREATE TABLE image_mark (
        image_id TEXT PRIMARY KEY,
        favourite INTEGER NOT NULL DEFAULT 0,
        label TEXT,
        updated_at TEXT NOT NULL
    );

    CREATE INDEX idx_image_mark_label ON image_mark(label);
    "#,
    ),
    // v6 — collections (`collection.rs`): a name and members, an image in many.
    (
        6,
        r#"
    CREATE TABLE collection (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );

    CREATE TABLE collection_member (
        collection_id TEXT NOT NULL,
        image_id TEXT NOT NULL,
        added_at TEXT NOT NULL,
        PRIMARY KEY (collection_id, image_id)
    );

    CREATE INDEX idx_collection_member_image ON collection_member(image_id);
    "#,
    ),
    // v7 — projects (`project.rs`). The project itself is a folder with
    // project.preset; the catalog keeps only Strata's curation per key.
    (
        7,
        r#"
    CREATE TABLE project_curation (
        key TEXT PRIMARY KEY,
        favourite INTEGER NOT NULL DEFAULT 0,
        archived_at TEXT,
        updated_at TEXT NOT NULL
    );

    CREATE TABLE project_member (
        key TEXT NOT NULL,
        image_id TEXT NOT NULL,
        added_at TEXT NOT NULL,
        PRIMARY KEY (key, image_id)
    );

    CREATE INDEX idx_project_member_image ON project_member(image_id);

    -- A saved search can belong to a project; NULL is global.
    ALTER TABLE saved_search ADD COLUMN project_key TEXT;
    "#,
    ),
    // v8 — Describe (`describe/`, `ingest/stages/description.rs`). One row
    // per image and language: what the model wrote, or why it couldn't. The
    // edited flags keep the user's own text through a re-run. describe_rate
    // keeps the median time per image of each model, for the time left.
    (
        8,
        r#"
    CREATE TABLE image_description (
        image_id TEXT NOT NULL,
        language TEXT NOT NULL,
        status TEXT NOT NULL,
        description TEXT,
        tags TEXT,
        kind TEXT,
        error TEXT,
        model TEXT,
        stage_version TEXT NOT NULL,
        ran_at TEXT NOT NULL,
        description_edited INTEGER NOT NULL DEFAULT 0,
        tags_edited INTEGER NOT NULL DEFAULT 0,
        edited_at TEXT,
        PRIMARY KEY (image_id, language)
    );

    CREATE INDEX idx_image_description_status ON image_description(status);

    CREATE TABLE describe_rate (
        model TEXT PRIMARY KEY,
        median_ms INTEGER NOT NULL,
        images INTEGER NOT NULL,
        updated_at TEXT NOT NULL
    );
    "#,
    ),
    // v9 — Search by meaning (`describe/vector.rs`). One vector per image,
    // little-endian f32 in a BLOB, with the model that made it: a vector
    // from another model is stale and is made again. Nearest neighbours are
    // found by cosine in Rust, which is plenty for a library of ~10k images.
    (
        9,
        r#"
    CREATE TABLE description_vec (
        image_id TEXT PRIMARY KEY,
        model TEXT NOT NULL,
        dims INTEGER NOT NULL,
        embedding BLOB NOT NULL,
        embedded_at TEXT NOT NULL
    );
    "#,
    ),
    // v10 — Describe's own state (`describe::translation`): small values the
    // app keeps for itself that are not settings, such as the moment the
    // language question was answered.
    (
        10,
        r#"
    CREATE TABLE describe_state (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    ),
    // v11 — Search by meaning moves onto sqlite-vec. `description_vec` stays
    // as the record of which model made each image's vector (and its
    // dimensions); the vectors themselves go into `vec0` tables, one per
    // dimension count, because a `vec0` column has a fixed width and a model
    // change can change it (`describe::vector::ensure_table`). The BLOBs are
    // copied across by `vector::move_blobs` in this same transaction.
    (
        11,
        r#"
    ALTER TABLE description_vec RENAME TO description_vec_blob;
    CREATE TABLE description_vec (
        image_id TEXT PRIMARY KEY,
        model TEXT NOT NULL,
        dims INTEGER NOT NULL,
        embedded_at TEXT NOT NULL
    );
    INSERT INTO description_vec (image_id, model, dims, embedded_at)
        SELECT image_id, model, dims, embedded_at FROM description_vec_blob;
    "#,
    ),
    // v12 — The embedding model becomes a row. `embedding_model` holds the
    // model (its id on the server, the server's base URL, the vector width,
    // and a `kind` so a reranker can sit beside it later); `description_vec`
    // points at it, and each model has its own `vec0` table,
    // `description_vec_m<id>`. Version 11's per-width tables and its
    // (model, dims) strings are moved across by `vector::move_to_models`
    // in this same transaction; the server is left empty there and claimed
    // by the first lookup with the current `describe.base_url`.
    (
        12,
        r#"
    CREATE TABLE embedding_model (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL DEFAULT 'embedding',
        name TEXT NOT NULL,
        server TEXT NOT NULL,
        dims INTEGER NOT NULL,
        created_at TEXT NOT NULL,
        UNIQUE (name, server)
    );
    ALTER TABLE description_vec RENAME TO description_vec_v11;
    CREATE TABLE description_vec (
        image_id TEXT NOT NULL,
        model_id INTEGER NOT NULL REFERENCES embedding_model(id) ON DELETE CASCADE,
        embedded_at TEXT NOT NULL,
        PRIMARY KEY (image_id, model_id)
    );
    CREATE INDEX idx_description_vec_model ON description_vec(model_id);
    "#,
    ),
    // v13 — Pixel duplicates (`ingest/pixels.rs`, `duplicates.rs`).
    // `pixel_hash` is the hash of the decoded picture, `pixel_checked` the
    // stage version that last decoded the file (set without a hash when it
    // couldn't), `pixel_kept_at` when the person said "keep both".
    (
        13,
        r#"
    ALTER TABLE images ADD COLUMN pixel_hash TEXT;
    ALTER TABLE images ADD COLUMN pixel_checked TEXT;
    ALTER TABLE images ADD COLUMN pixel_kept_at TEXT;
    CREATE INDEX idx_images_pixel_hash ON images(pixel_hash);
    "#,
    ),
    // v14 — Thumbnails through the shared reader (`ingest/remake.rs`).
    // `thumbs_version` is the stage version an image's thumbnails and palette
    // were made or checked at.
    (
        14,
        r#"
    ALTER TABLE images ADD COLUMN thumbs_version TEXT;
    "#,
    ),
    // v15 — The apps' documents, listed in place (`documents.rs`). Strata
    // records a path and never copies or moves the file, so none of the
    // `images` columns apply. `seen` is when Strata first listed it,
    // `problem` why a listed file can no longer be read.
    (
        15,
        r#"
    CREATE TABLE documents (
        id TEXT PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        content_hash TEXT NOT NULL,
        size INTEGER NOT NULL,
        modified TEXT NOT NULL,
        seen TEXT NOT NULL,
        missing_since TEXT,
        removed_at TEXT,
        problem TEXT
    );
    "#,
    ),
];

/// Work a migration's SQL can't do, run in its transaction after the SQL.
type Step = fn(&Connection) -> Result<()>;
const AFTER: &[(i64, Step)] = &[
    (11, move_blobs),
    (12, crate::describe::vector::move_to_models),
];

/// Migration 11: copies the BLOB vectors of migration 9 into one `vec0` table
/// per width (`description_vec_<dims>`) and drops the old table. A vector
/// whose length doesn't match its recorded dimensions is dropped with its
/// record, so the image is embedded again. Migration 12 replaces these tables
/// with one per model.
fn move_blobs(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM description_vec WHERE image_id IN
             (SELECT image_id FROM description_vec_blob WHERE length(embedding) <> dims * 4)",
        [],
    )?;
    let all: Vec<i64> = conn
        .prepare("SELECT DISTINCT dims FROM description_vec")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for dims in all {
        conn.execute_batch(&format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS description_vec_{dims} USING vec0(
                 image_id TEXT PRIMARY KEY,
                 embedding float[{dims}] distance_metric=cosine
             )"
        ))?;
        conn.execute(
            &format!(
                "INSERT INTO description_vec_{dims} (image_id, embedding)
                 SELECT b.image_id, b.embedding FROM description_vec_blob b
                   JOIN description_vec d ON d.image_id = b.image_id
                  WHERE d.dims = ?"
            ),
            params![dims],
        )?;
    }
    conn.execute_batch("DROP TABLE description_vec_blob")?;
    Ok(())
}

fn apply_migrations(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );",
    )?;

    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_version",
        [],
        |r| r.get(0),
    )?;

    for (version, sql) in MIGRATIONS {
        if *version > current {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            for (_, run) in AFTER.iter().filter(|(v, _)| v == version) {
                run(&tx)?;
            }
            tx.execute(
                "INSERT INTO schema_version (version, applied_at) VALUES (?, ?)",
                params![version, Utc::now()],
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_in_wal_and_migrates_once() {
        let dir = std::env::temp_dir().join(format!("strata-db-{}", uuid::Uuid::new_v4()));
        let path = dir.join("catalog.sqlite");
        drop(Db::open(&path).unwrap());
        let db = Db::open(&path).unwrap();
        let conn = db.0.lock().unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let applied: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(applied, MIGRATIONS.len() as i64);
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    /// A catalog as migration 11 left it, to migrate with the rest.
    fn catalog_at_11() -> Connection {
        register_vec_extension();
        let conn = Connection::open_in_memory().unwrap();
        configure(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v <= 10) {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_version VALUES (?, 'then')",
                params![version],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn migrations_11_and_12_move_blob_vectors_into_a_vec0_table_per_model() {
        let conn = catalog_at_11();
        let blob = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        for (id, model, dims, v) in [
            ("a", "m", 2, blob(&[1.0, 0.0])),
            ("b", "m", 2, blob(&[0.0, 1.0])),
            ("c", "m", 2, blob(&[1.0])), // damaged: shorter than its dims
            ("d", "wide", 3, blob(&[0.0, 0.0, 1.0])),
        ] {
            conn.execute(
                "INSERT INTO description_vec VALUES (?, ?, ?, ?, 'then')",
                params![id, model, dims, v],
            )
            .unwrap();
        }
        apply_migrations(&conn).unwrap();

        let models: Vec<(i64, String, String, i64, String)> = conn
            .prepare("SELECT id, name, server, dims, kind FROM embedding_model ORDER BY name")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(
            (
                models[0].1.as_str(),
                models[0].2.as_str(),
                models[0].3,
                models[0].4.as_str()
            ),
            ("m", "", 2, "embedding")
        );
        let m = models[0].0;
        let nearest: String = conn
            .query_row(
                &format!(
                    "SELECT image_id FROM description_vec_m{m}
                      ORDER BY vec_distance_cosine(embedding, ?) LIMIT 1"
                ),
                params![blob(&[0.0, 1.0])],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(nearest, "b");
        let kept: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM description_vec WHERE model_id = ?",
                params![m],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 2, "the damaged one is dropped to be embedded again");
        let leftovers: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name IN
                     ('description_vec_blob', 'description_vec_v11', 'description_vec_2', 'description_vec_3')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn migration_15_adds_documents_to_a_catalog_the_previous_version_made() {
        register_vec_extension();
        let conn = Connection::open_in_memory().unwrap();
        configure(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v <= 14) {
            conn.execute_batch(sql).unwrap();
            for (_, run) in AFTER.iter().filter(|(v, _)| v == version) {
                run(&conn).unwrap();
            }
            conn.execute("INSERT INTO schema_version VALUES (?, 'then')", [version])
                .unwrap();
        }
        conn.execute(
            "INSERT INTO saved_search (id, name, query, created_at, updated_at)
             VALUES ('s', 'Bark', '{}', 't', 't')",
            [],
        )
        .unwrap();

        apply_migrations(&conn).unwrap();

        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count("saved_search"), count("documents")), (1, 0));
    }

    #[test]
    fn migration_13_only_adds_to_a_catalog_the_previous_version_made() {
        let conn = catalog_at_11();
        let (sql, run) = (MIGRATIONS[11].1, AFTER[1].1);
        conn.execute_batch(sql).unwrap();
        run(&conn).unwrap();
        conn.execute("INSERT INTO schema_version VALUES (12, 'then')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
             VALUES ('a', 'h', 'p', 'a.png', '/in', 10, 'image/png', 'then', 'b')",
            [],
        )
        .unwrap();

        apply_migrations(&conn).unwrap();

        let row: (String, Option<String>, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT original_filename, pixel_hash, pixel_checked, pixel_kept_at FROM images",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, ("a.png".into(), None, None, None));
    }

    #[test]
    fn deleting_a_model_takes_its_vector_rows_with_it() {
        let conn = catalog_at_11();
        apply_migrations(&conn).unwrap();
        for (name, server) in [("a", "s"), ("b", "s")] {
            conn.execute(
                "INSERT INTO embedding_model (name, server, dims, created_at) VALUES (?, ?, 2, 'now')",
                params![name, server],
            )
            .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO description_vec VALUES ('x', 1, 'now'), ('y', 1, 'now'), ('x', 2, 'now');",
        )
        .unwrap();
        // The pair is unique, and a vector can't point at a model that isn't there.
        assert!(conn
            .execute(
                "INSERT INTO embedding_model (name, server, dims, created_at) VALUES ('a', 's', 2, 'now')",
                [],
            )
            .is_err());
        assert!(conn
            .execute("INSERT INTO description_vec VALUES ('z', 99, 'now')", [])
            .is_err());
        conn.execute("DELETE FROM embedding_model WHERE id = 1", [])
            .unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM description_vec", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1, "only model 2's vector is left");
    }
}
