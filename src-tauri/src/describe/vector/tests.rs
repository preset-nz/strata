//! Vectors against a temp catalog and a scripted embedder, and the
//! offline fallback against a port nothing listens on.

use super::*;
use crate::describe::prompt::Described;
use crate::ingest::stages::description::write_described;
use preset_agent_kit::client;
use preset_preferences::Preferences;
use std::sync::atomic::{AtomicUsize, Ordering};

fn id(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

fn catalog(texts: &[&str]) -> (Db, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("strata-vector-{}", uuid::Uuid::new_v4()));
    let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
    {
        let conn = db.0.lock().unwrap();
        for (i, text) in texts.iter().enumerate() {
            conn.execute(
                "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id, thumbnails_status)
                 VALUES (?, ?, 'h.jpg', 'img.jpg', '/in', 1, 'image/jpeg', ?, 'b', 'ready')",
                params![id(i), format!("h{i}"), Utc::now()],
            )
            .unwrap();
            write_described(
                &conn,
                &id(i),
                "chat",
                &Described {
                    description: (*text).into(),
                    tags: vec!["tag".into()],
                    kind: "photo".into(),
                },
            )
            .unwrap();
        }
    }
    (db, dir)
}

/// Three dimensions: sea, city, food. A text's vector counts its topic words.
struct Scripted {
    calls: AtomicUsize,
    /// Added to the first dimension, to tell one model's vectors from another's.
    bias: f32,
}

impl Scripted {
    fn new(bias: f32) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            bias,
        }
    }
}

impl Embedder for Scripted {
    fn embed(&self, _model: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let count =
            |t: &str, words: &[&str]| words.iter().filter(|w| t.contains(*w)).count() as f32;
        Ok(texts
            .iter()
            .map(|t| {
                vec![
                    count(t, &["dolphin", "sea", "ocean"]) + self.bias,
                    count(t, &["street", "city"]),
                    count(t, &["bread", "soup"]),
                ]
            })
            .collect())
    }
}

#[test]
fn nearest_ranks_by_cosine_and_the_floor_and_cap_cut() {
    let (db, dir) = catalog(&[
        "dolphin in the sea",
        "dolphin in the sea near a city street",
        "bread and soup",
    ]);
    let embedder = Scripted::new(0.0);
    assert_eq!(embed_pending(&db, &embedder, "m").unwrap(), 3);
    let conn = db.0.lock().unwrap();
    let query = [1.0, 0.0, 0.0];

    let hits = nearest(
        &conn,
        "m",
        &query,
        MEANING_FLOOR,
        MEANING_CAP,
        Filters::NONE,
    )
    .unwrap();
    // The pure sea image is exact; the sea-and-city one is about 0.82 away;
    // bread and soup is orthogonal and falls under the floor.
    assert_eq!(
        hits.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(),
        [id(0), id(1)]
    );
    assert!(hits[0].1 > 0.99 && hits[1].1 > MEANING_FLOOR && hits[1].1 < hits[0].1);

    assert_eq!(
        nearest(&conn, "m", &query, 0.9, MEANING_CAP, Filters::NONE)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        nearest(&conn, "m", &query, -1.0, 1, Filters::NONE)
            .unwrap()
            .len(),
        1,
        "cap"
    );
    assert!(nearest(&conn, "other", &query, -1.0, 9, Filters::NONE)
        .unwrap()
        .is_empty());
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_model_change_makes_vectors_stale_and_embeds_them_again() {
    let (db, dir) = catalog(&["dolphin in the sea", "bread and soup"]);
    embed_pending(&db, &Scripted::new(0.0), "old").unwrap();
    {
        let conn = db.0.lock().unwrap();
        assert!(!stale(&conn, "old").unwrap());
        assert!(stale(&conn, "new").unwrap());
        assert_eq!(pending(&conn, "new").unwrap().len(), 2);
        assert!(pending(&conn, "old").unwrap().is_empty());
    }
    // The new model's vectors differ; the old ones are replaced, not kept.
    let again = Scripted::new(5.0);
    assert_eq!(embed_pending(&db, &again, "new").unwrap(), 2);
    let conn = db.0.lock().unwrap();
    assert!(!stale(&conn, "new").unwrap());
    assert!(pending(&conn, "new").unwrap().is_empty());
    let models: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM description_vec WHERE model = 'new'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(models, 2);
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn catching_up_embeds_only_what_is_missing_and_an_edit_replaces_one() {
    let (db, dir) = catalog(&["dolphin", "city street", "bread"]);
    let embedder = Scripted::new(0.0);
    embed_image(&db, &embedder, "m", &id(1)).unwrap();
    assert_eq!(embed_pending(&db, &embedder, "m").unwrap(), 2);
    assert_eq!(embed_pending(&db, &embedder, "m").unwrap(), 0);
    // Batches of 16: two calls for the catch-up, one for the single image.
    assert_eq!(embedder.calls.load(Ordering::SeqCst), 2);

    db.0.lock()
        .unwrap()
        .execute(
            "UPDATE image_description SET description = 'ocean dolphin' WHERE image_id = ?",
            params![id(2)],
        )
        .unwrap();
    embed_image(&db, &embedder, "m", &id(2)).unwrap();
    let conn = db.0.lock().unwrap();
    let hits = nearest(
        &conn,
        "m",
        &[1.0, 0.0, 0.0],
        MEANING_FLOOR,
        9,
        Filters::NONE,
    )
    .unwrap();
    assert!(hits.iter().any(|h| h.0 == id(2)), "the edit moved it");
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_cap_counts_only_filtered_images() {
    // 60 images, all well above the floor, the nearest first. The last ten
    // are landscape: unfiltered, the cap of 50 never reaches them.
    let texts: Vec<String> = (0..60).map(|i| format!("dolphin {i}")).collect();
    let (db, dir) = catalog(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    let conn = db.0.lock().unwrap();
    for i in 0..60 {
        conn.execute(
            "UPDATE images SET orientation = ? WHERE id = ?",
            params![if i >= 50 { "landscape" } else { "portrait" }, id(i)],
        )
        .unwrap();
        store(&conn, &id(i), "m", &[1.0, i as f32 * 0.01, 0.0]).unwrap();
    }
    let query = [1.0, 0.0, 0.0];
    let all = nearest(
        &conn,
        "m",
        &query,
        MEANING_FLOOR,
        MEANING_CAP,
        Filters::NONE,
    )
    .unwrap();
    assert_eq!(all.len(), 50);
    assert!(all.iter().all(|h| h.0 < id(50)), "unfiltered stops at 50");

    let bound = [Value::Text("landscape".into())];
    let filters = Filters {
        where_sql: " WHERE i.orientation = ?",
        bound: &bound,
    };
    let hits = nearest(&conn, "m", &query, MEANING_FLOOR, MEANING_CAP, filters).unwrap();
    assert_eq!(
        hits.iter().map(|h| h.0.clone()).collect::<Vec<_>>(),
        (50..60).map(id).collect::<Vec<_>>(),
        "the ten landscape images, nearest first"
    );
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_new_model_with_other_dimensions_replaces_the_vector_and_remove_forgets_it() {
    let (db, dir) = catalog(&["dolphin"]);
    let conn = db.0.lock().unwrap();
    store(&conn, &id(0), "a", &[1.0, 0.0, 0.0]).unwrap();
    store(&conn, &id(0), "b", &[1.0, 0.0]).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM description_vec_3", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0, "the three-number vector is gone");
    let n = |q: &[f32]| nearest(&conn, "b", q, 0.0, 9, Filters::NONE).unwrap().len();
    assert_eq!((n(&[1.0, 0.0]), n(&[1.0, 0.0, 0.0])), (1, 0));
    remove(&conn, &id(0)).unwrap();
    assert_eq!(n(&[1.0, 0.0]), 0);
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

fn nothing_listens() -> client::Settings {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    client::Settings {
        base_url: format!("http://127.0.0.1:{port}/v1"),
        model: "chat".into(),
        ..client::Settings::default()
    }
}

#[test]
fn an_offline_server_gives_no_query_vector_and_no_error() {
    let cache = Arc::new(QueryCache::default());
    let embedder = Arc::new(Http::new(&nothing_listens()));
    let started = std::time::Instant::now();
    let got = query_vector(&cache, embedder, "m", "animals in the sea", QUERY_BUDGET);
    assert!(got.is_none());
    assert!(started.elapsed() < QUERY_BUDGET + Duration::from_secs(1));
}

#[test]
fn a_query_is_embedded_once_per_session_and_a_slow_server_is_not_waited_for() {
    struct Counting(Arc<AtomicUsize>, Duration);
    impl Embedder for Counting {
        fn embed(&self, _: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.1);
            Ok(texts.iter().map(|_| vec![1.0, 0.0]).collect())
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let cache = Arc::new(QueryCache::default());
    let fast = Arc::new(Counting(calls.clone(), Duration::ZERO));
    for _ in 0..3 {
        assert!(query_vector(&cache, fast.clone(), "m", "sea", QUERY_BUDGET).is_some());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "cached");
    // Another model, or another text, is another entry.
    assert!(query_vector(&cache, fast, "m2", "sea", QUERY_BUDGET).is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Slower than the budget: words only now, the vector kept for next time.
    let slow = Arc::new(Counting(calls.clone(), Duration::from_millis(300)));
    assert!(query_vector(
        &cache,
        slow.clone(),
        "m",
        "ocean",
        Duration::from_millis(20)
    )
    .is_none());
    std::thread::sleep(Duration::from_millis(500));
    assert!(query_vector(&cache, slow, "m", "ocean", Duration::from_millis(20)).is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn meaning_hits_is_empty_while_stale_and_offline() {
    let (db, dir) = catalog(&["dolphin in the sea"]);
    embed_pending(&db, &Scripted::new(0.0), "old").unwrap();
    let prefs = Preferences::open(
        crate::preferences::schema(
            std::path::Path::new("/tmp/store"),
            std::path::Path::new("/tmp/c.sqlite"),
        ),
        dir.join("preferences.toml"),
    );
    prefs
        .set(
            crate::preferences::DESCRIBE_BASE_URL,
            nothing_listens().base_url,
        )
        .unwrap();
    prefs
        .set(crate::preferences::DESCRIBE_MODEL, "chat")
        .unwrap();
    prefs
        .set(crate::preferences::DESCRIBE_EMBEDDING_MODEL, "new")
        .unwrap();
    let cache = Arc::new(QueryCache::default());
    // Vectors from "old", the model set is "new": words only, no request.
    assert!(crate::describe::meaning_hits(
        &db,
        &prefs,
        &cache,
        "animals in the sea",
        Filters::NONE
    )
    .is_empty());
    // Re-embedded, but the server is gone: still empty, no panic, no error.
    embed_pending(&db, &Scripted::new(0.0), "new").unwrap();
    assert!(crate::describe::meaning_hits(
        &db,
        &prefs,
        &cache,
        "animals in the sea",
        Filters::NONE
    )
    .is_empty());
    std::fs::remove_dir_all(dir).ok();
}
