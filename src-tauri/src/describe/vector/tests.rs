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

fn m(name: &str) -> ModelRef {
    ModelRef::new(name, "http://server/v1")
}

/// The id of the model's row, for tests that look at the tables.
fn mid(conn: &Connection, name: &str) -> i64 {
    find_model(conn, &m(name)).unwrap().unwrap()
}

#[test]
fn nearest_ranks_by_cosine_and_the_floor_and_cap_cut() {
    let (db, dir) = catalog(&[
        "dolphin in the sea",
        "dolphin in the sea near a city street",
        "bread and soup",
    ]);
    let embedder = Scripted::new(0.0);
    assert_eq!(embed_pending(&db, &embedder, &m("m")).unwrap(), 3);
    let conn = db.0.lock().unwrap();
    let model = mid(&conn, "m");
    let query = [1.0, 0.0, 0.0];

    let hits = nearest(
        &conn,
        model,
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
        nearest(&conn, model, &query, 0.9, MEANING_CAP, Filters::NONE)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        nearest(&conn, model, &query, -1.0, 1, Filters::NONE)
            .unwrap()
            .len(),
        1,
        "cap"
    );
    assert!(nearest(&conn, model + 1, &query, -1.0, 9, Filters::NONE)
        .unwrap()
        .is_empty());
    assert!(
        nearest(&conn, model, &[1.0, 0.0], -1.0, 9, Filters::NONE)
            .unwrap()
            .is_empty(),
        "a query of another width matches nothing"
    );
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_new_model_embeds_beside_the_old_one_and_search_switches_when_it_is_complete() {
    let (db, dir) = catalog(&["dolphin in the sea", "bread and soup", "city street"]);
    embed_pending(&db, &Scripted::new(0.0), &m("old")).unwrap();
    let new = m("new");
    {
        let conn = db.0.lock().unwrap();
        let old_id = mid(&conn, "old");
        // The new model has nothing yet: the old one serves.
        assert_eq!(serving(&conn, &new).unwrap().unwrap().id, old_id);
        assert_eq!(pending(&conn, &new).unwrap().len(), 3);
        assert!(pending(&conn, &m("old")).unwrap().is_empty());
    }
    // Two of three: the new vectors sit beside the old ones, and search stays.
    embed_image(&db, &Scripted::new(5.0), &new, &id(0)).unwrap();
    embed_image(&db, &Scripted::new(5.0), &new, &id(1)).unwrap();
    {
        let conn = db.0.lock().unwrap();
        let (old_id, new_id) = (mid(&conn, "old"), mid(&conn, "new"));
        assert_eq!(serving(&conn, &new).unwrap().unwrap().id, old_id);
        let count = |model: i64| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM description_vec WHERE model_id = ?",
                params![model],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!((count(old_id), count(new_id)), (3, 2), "old ones are kept");
        assert!(table_exists(&conn, &model_table(old_id)).unwrap());
        let status = crate::describe::EmbedStatus {
            model: "new".into(),
            pending: pending(&conn, &new).unwrap().len(),
            keeps: Some("old".into()),
        };
        assert_eq!(status.pending, 1);
    }
    // The last one covers every described image: it serves, and the old model goes.
    embed_pending(&db, &Scripted::new(5.0), &new).unwrap();
    let conn = db.0.lock().unwrap();
    let new_id = mid(&conn, "new");
    assert_eq!(serving(&conn, &new).unwrap().unwrap().id, new_id);
    assert!(find_model(&conn, &m("old")).unwrap().is_none());
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM description_vec", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 3, "only the new model's vectors are left");
    let tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'description_vec_m1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0, "the old model's vec0 table is dropped");
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn going_back_to_a_complete_model_switches_and_drops_the_half_done_one() {
    let (db, dir) = catalog(&["dolphin", "bread"]);
    embed_pending(&db, &Scripted::new(0.0), &m("a")).unwrap();
    embed_image(&db, &Scripted::new(1.0), &m("b"), &id(0)).unwrap();
    // "a" is wanted again: complete, so it serves and "b" is settled away.
    assert_eq!(embed_pending(&db, &Scripted::new(0.0), &m("a")).unwrap(), 0);
    let conn = db.0.lock().unwrap();
    assert!(find_model(&conn, &m("b")).unwrap().is_none());
    assert_eq!(
        serving(&conn, &m("a")).unwrap().unwrap().name,
        "a".to_string()
    );
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_server_is_part_of_the_model_and_a_migrated_row_adopts_the_first_one_asked() {
    let (db, dir) = catalog(&["dolphin"]);
    let conn = db.0.lock().unwrap();
    store(&conn, &id(0), &ModelRef::new("m", ""), &[1.0, 0.0]).unwrap();
    let first = find_model(&conn, &m("m")).unwrap().unwrap();
    assert_eq!(
        find_model(&conn, &ModelRef::new("m", "http://other/v1")).unwrap(),
        None,
        "claimed by the first server"
    );
    assert_eq!(find_model(&conn, &m("m")).unwrap(), Some(first));
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_model_answering_in_another_width_starts_again() {
    let (db, dir) = catalog(&["dolphin", "bread"]);
    let conn = db.0.lock().unwrap();
    store(&conn, &id(0), &m("a"), &[1.0, 0.0, 0.0]).unwrap();
    store(&conn, &id(1), &m("a"), &[0.0, 1.0, 0.0]).unwrap();
    store(&conn, &id(0), &m("a"), &[1.0, 0.0]).unwrap();
    let model = mid(&conn, "a");
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM description_vec", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1, "the three-number vectors are gone");
    let n = |q: &[f32]| {
        nearest(&conn, model, q, 0.0, 9, Filters::NONE)
            .unwrap()
            .len()
    };
    assert_eq!((n(&[1.0, 0.0]), n(&[1.0, 0.0, 0.0])), (1, 0));
    remove(&conn, &id(0)).unwrap();
    assert_eq!(n(&[1.0, 0.0]), 0);
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn deleting_a_model_deletes_its_vectors_but_not_another_models() {
    let (db, dir) = catalog(&["dolphin"]);
    let conn = db.0.lock().unwrap();
    store(&conn, &id(0), &m("a"), &[1.0, 0.0]).unwrap();
    store(&conn, &id(0), &m("b"), &[1.0, 0.0, 0.0]).unwrap();
    let (a, b) = (mid(&conn, "a"), mid(&conn, "b"));
    drop_model(&conn, a).unwrap();
    let left: Vec<i64> = conn
        .prepare("SELECT model_id FROM description_vec")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(left, [b]);
    assert!(!table_exists(&conn, &model_table(a)).unwrap());
    assert!(table_exists(&conn, &model_table(b)).unwrap());
    drop(conn);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn catching_up_embeds_only_what_is_missing_and_an_edit_replaces_one() {
    let (db, dir) = catalog(&["dolphin", "city street", "bread"]);
    let embedder = Scripted::new(0.0);
    embed_image(&db, &embedder, &m("m"), &id(1)).unwrap();
    assert_eq!(embed_pending(&db, &embedder, &m("m")).unwrap(), 2);
    assert_eq!(embed_pending(&db, &embedder, &m("m")).unwrap(), 0);
    // Batches of 16: two calls for the catch-up, one for the single image.
    assert_eq!(embedder.calls.load(Ordering::SeqCst), 2);

    db.0.lock()
        .unwrap()
        .execute(
            "UPDATE image_description SET description = 'ocean dolphin' WHERE image_id = ?",
            params![id(2)],
        )
        .unwrap();
    embed_image(&db, &embedder, &m("m"), &id(2)).unwrap();
    let conn = db.0.lock().unwrap();
    let hits = nearest(
        &conn,
        mid(&conn, "m"),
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
        store(&conn, &id(i), &m("m"), &[1.0, i as f32 * 0.01, 0.0]).unwrap();
    }
    let model = mid(&conn, "m");
    let query = [1.0, 0.0, 0.0];
    let all = nearest(
        &conn,
        model,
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
    let hits = nearest(&conn, model, &query, MEANING_FLOOR, MEANING_CAP, filters).unwrap();
    assert_eq!(
        hits.iter().map(|h| h.0.clone()).collect::<Vec<_>>(),
        (50..60).map(id).collect::<Vec<_>>(),
        "the ten landscape images, nearest first"
    );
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
    let got = query_vector(&cache, embedder, 1, "m", "animals in the sea", QUERY_BUDGET);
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
        assert!(query_vector(&cache, fast.clone(), 1, "m", "sea", QUERY_BUDGET).is_some());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "cached");
    // Another model, or another text, is another entry.
    assert!(query_vector(&cache, fast, 2, "m2", "sea", QUERY_BUDGET).is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Slower than the budget: words only now, the vector kept for next time.
    let slow = Arc::new(Counting(calls.clone(), Duration::from_millis(300)));
    assert!(query_vector(
        &cache,
        slow.clone(),
        1,
        "m",
        "ocean",
        Duration::from_millis(20)
    )
    .is_none());
    std::thread::sleep(Duration::from_millis(500));
    assert!(query_vector(&cache, slow, 1, "m", "ocean", Duration::from_millis(20)).is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn meaning_hits_use_the_old_model_while_the_new_one_fills_and_stay_empty_offline() {
    let (db, dir) = catalog(&["dolphin in the sea"]);
    let base_url = nothing_listens().base_url;
    embed_pending(&db, &Scripted::new(0.0), &ModelRef::new("old", &base_url)).unwrap();
    let prefs = Preferences::open(
        crate::preferences::schema(
            std::path::Path::new("/tmp/store"),
            std::path::Path::new("/tmp/c.sqlite"),
        ),
        dir.join("preferences.toml"),
    );
    prefs
        .set(crate::preferences::DESCRIBE_BASE_URL, base_url.clone())
        .unwrap();
    prefs
        .set(crate::preferences::DESCRIBE_MODEL, "chat")
        .unwrap();
    prefs
        .set(crate::preferences::DESCRIBE_EMBEDDING_MODEL, "new")
        .unwrap();
    let cache = Arc::new(QueryCache::default());
    let old_id = find_model(&db.0.lock().unwrap(), &ModelRef::new("old", &base_url))
        .unwrap()
        .unwrap();
    // Seen from the new model, the old one still serves: its query vector is
    // cached under its id, and no request is made to find the hits.
    cache.put(old_id, "animals in the sea", vec![1.0, 0.0, 0.0]);
    let hits =
        crate::describe::meaning_hits(&db, &prefs, &cache, "animals in the sea", Filters::NONE);
    assert_eq!(hits.into_iter().map(|h| h.0).collect::<Vec<_>>(), [id(0)]);
    let status = crate::describe::embed_status(&prefs, &db.0.lock().unwrap()).unwrap();
    assert_eq!(
        (
            status.model.as_str(),
            status.pending,
            status.keeps.as_deref()
        ),
        ("new", 1, Some("old"))
    );
    // Switched over, but the server is gone and nothing is cached: words only.
    embed_pending(
        &db,
        &Scripted::new(0.0),
        &ModelRef::new("new", prefs_base(&prefs)),
    )
    .unwrap();
    assert!(crate::describe::meaning_hits(
        &db,
        &prefs,
        &cache,
        "animals in the sea",
        Filters::NONE
    )
    .is_empty());
    assert!(crate::describe::embed_status(&prefs, &db.0.lock().unwrap()).is_none());
    std::fs::remove_dir_all(dir).ok();
}

fn prefs_base(prefs: &Preferences) -> String {
    prefs
        .get_text(crate::preferences::DESCRIBE_BASE_URL)
        .unwrap_or_default()
}

#[test]
fn qwen3_searches_carry_the_instruction_and_its_own_cutoff() {
    let qwen = query_style("qwen3-embedding-0.6b-4bit-dwq");
    assert!(qwen.prefix.starts_with("Instruct: ") && qwen.prefix.ends_with("\nQuery: "));
    assert_eq!(qwen.floor, 0.4);
    let other = query_style("nomic-embed-text-v1.5");
    assert_eq!((other.prefix, other.floor), ("", MEANING_FLOOR));
}
