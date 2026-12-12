//! The reranker against a scripted `Reranker` (ordering, budget, memory) and
//! against a stub server through `meaning_tier` (what the search shows).

use super::*;
use crate::db::Db;
use crate::describe::meaning_tier;
use crate::describe::prompt::Described;
use crate::describe::test_server::{serve, Handler};
use crate::describe::vector::{self, Embedder, Filters, ModelRef, QueryCache};
use crate::ingest::stages::description::write_described;
use crate::preferences::{
    DESCRIBE_BASE_URL, DESCRIBE_EMBEDDING_MODEL, DESCRIBE_MODEL, DESCRIBE_RERANK_MODEL,
};
use preset_preferences::Preferences;
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

fn cand(id: &str, cosine: f32) -> Candidate {
    Candidate {
        id: id.into(),
        cosine,
        document: format!("doc {id}"),
    }
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn kept_orders_by_score_then_cosine_and_drops_below_the_threshold() {
    let c = [
        cand("a", 0.9),
        cand("b", 0.8),
        cand("c", 0.7),
        cand("d", 0.6),
    ];
    // d scores best; a and c tie, so the nearer (a) goes first; b is below.
    let scores = [0.5, RERANK_KEEP / 2.0, 0.5, 0.9];
    assert_eq!(kept(&c, &scores), ids(&["d", "a", "c"]));
    // Exactly the threshold stays.
    assert_eq!(kept(&c[..1], &[RERANK_KEEP]), ids(&["a"]));
    assert!(kept(&c, &[0.0; 4]).is_empty());
}

#[test]
fn the_fallback_keeps_the_cosine_cutoff_and_the_order() {
    let c = [cand("a", 0.9), cand("b", FALLBACK_CUTOFF), cand("c", 0.49)];
    assert_eq!(fallback(&c), ids(&["a", "b"]));
}

struct Scripted {
    calls: Arc<AtomicUsize>,
    answer: Result<Reranked, String>,
    delay: Duration,
}

impl Reranker for Scripted {
    fn rerank(&self, _: &str, _: &str, documents: &[&str]) -> Result<Reranked, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        assert!(!documents.is_empty());
        self.answer.clone()
    }
}

fn scripted(
    answer: Result<Reranked, String>,
    delay: Duration,
) -> (Arc<Scripted>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    (
        Arc::new(Scripted {
            calls: calls.clone(),
            answer,
            delay,
        }),
        calls,
    )
}

fn model() -> ModelRef {
    ModelRef::new("rr", "http://server/v1")
}

#[test]
fn unsupported_is_remembered_and_an_error_or_a_slow_server_is_not() {
    let c = [cand("a", 0.9), cand("b", 0.8)];
    let state = Arc::new(RerankState::default());
    let budget = Duration::from_secs(2);

    let (none, calls) = scripted(Ok(Reranked::Unsupported), Duration::ZERO);
    assert_eq!(
        rerank_meaning(&state, none.clone(), &model(), "q", &c, budget),
        None
    );
    assert_eq!(
        rerank_meaning(&state, none, &model(), "q", &c, budget),
        None
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "asked once for the session"
    );

    let state = Arc::new(RerankState::default());
    let (broken, calls) = scripted(Err("boom".into()), Duration::ZERO);
    for _ in 0..2 {
        assert_eq!(
            rerank_meaning(&state, broken.clone(), &model(), "q", &c, budget),
            None
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2, "an error is asked again");

    // Slower than the budget: the fallback now, the scores kept for next time.
    let state = Arc::new(RerankState::default());
    let (slow, calls) = scripted(
        Ok(Reranked::Scores(vec![0.2, 0.9])),
        Duration::from_millis(300),
    );
    let started = std::time::Instant::now();
    assert_eq!(
        rerank_meaning(
            &state,
            slow.clone(),
            &model(),
            "q",
            &c,
            Duration::from_millis(20)
        ),
        None
    );
    assert!(started.elapsed() < Duration::from_millis(250));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        rerank_meaning(&state, slow, &model(), "q", &c, Duration::from_millis(20)),
        Some(ids(&["b", "a"]))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_wrong_number_of_scores_falls_back() {
    let c = [cand("a", 0.9), cand("b", 0.8)];
    let (short, _) = scripted(Ok(Reranked::Scores(vec![0.9])), Duration::ZERO);
    assert_eq!(
        rerank_meaning(
            &Arc::default(),
            short,
            &model(),
            "q",
            &c,
            Duration::from_secs(2)
        ),
        None
    );
}

// ---- through meaning_tier, against a stub server ----

fn image_id(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

/// Three dimensions: sea, city, food. A text's vector counts its topic words.
struct Topics;

impl Embedder for Topics {
    fn embed(&self, _: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let count =
            |t: &str, words: &[&str]| words.iter().filter(|w| t.contains(*w)).count() as f32;
        Ok(texts
            .iter()
            .map(|t| {
                vec![
                    count(t, &["dolphin", "sea", "ocean"]),
                    count(t, &["street", "city"]),
                    count(t, &["bread", "soup"]),
                ]
            })
            .collect())
    }
}

/// Five described images and the query "sea", which the stub embeds as
/// (1, 0, 0). By cosine: 0 and 1 are 1.0, 2 is 0.71, 3 is 0.45 (above the
/// Qwen3 floor, below the fallback cutoff), 4 is not a hit.
const TEXTS: [&str; 5] = [
    "dolphin in the sea",
    "ocean with dolphins",
    "dolphin and sea near the city street",
    "dolphin city street",
    "bread and soup",
];

const EMBEDDER: &str = "qwen3-embedding-test";

struct World {
    db: Arc<Db>,
    prefs: Preferences,
    seen: Arc<Mutex<Vec<String>>>,
    queries: Arc<QueryCache>,
    reranks: Arc<RerankState>,
    dir: std::path::PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

impl World {
    fn rerank_requests(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST /v1/rerank"))
            .cloned()
            .collect()
    }

    fn tier(&self, words: &[String]) -> Vec<String> {
        meaning_tier(
            &self.db,
            &self.prefs,
            &self.queries,
            &self.reranks,
            "sea",
            Filters::NONE,
            words,
        )
    }
}

/// `rerank` answers `POST /v1/rerank` given the documents of the request.
fn world(
    rerank_model: &str,
    rerank: impl Fn(Vec<String>) -> (u16, String) + Send + Sync + 'static,
) -> World {
    let dir = std::env::temp_dir().join(format!("strata-rerank-{}", uuid::Uuid::new_v4()));
    let db = Arc::new(Db::open(&dir.join("catalog.sqlite")).unwrap());
    {
        let conn = db.0.lock().unwrap();
        for (i, text) in TEXTS.iter().enumerate() {
            conn.execute(
                "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id, thumbnails_status)
                 VALUES (?, ?, 'h.jpg', 'img.jpg', '/in', 1, 'image/jpeg', ?, 'b', 'ready')",
                rusqlite::params![image_id(i), format!("h{i}"), chrono::Utc::now()],
            )
            .unwrap();
            write_described(
                &conn,
                &image_id(i),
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
    let handler: Handler = Arc::new(move |request: &str| {
        if request.starts_with("POST /v1/embeddings") {
            let body = r#"{"data":[{"index":0,"embedding":[1.0,0.0,0.0]}]}"#;
            return (200, body.to_string());
        }
        let body = request.split("\r\n\r\n").nth(1).unwrap_or("");
        let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        let documents = parsed["documents"]
            .as_array()
            .map(|d| d.iter().map(|t| t.as_str().unwrap().to_string()).collect())
            .unwrap_or_default();
        rerank(documents)
    });
    let (base, seen) = serve(TcpListener::bind("127.0.0.1:0").unwrap(), handler);
    vector::embed_pending(&db, &Topics, &ModelRef::new(EMBEDDER, &base)).unwrap();
    let prefs = Preferences::open(
        crate::preferences::schema(
            std::path::Path::new("/tmp/store"),
            std::path::Path::new("/tmp/c.sqlite"),
        ),
        dir.join("preferences.toml"),
    );
    prefs.set(DESCRIBE_BASE_URL, base).unwrap();
    prefs.set(DESCRIBE_MODEL, "chat").unwrap();
    prefs.set(DESCRIBE_EMBEDDING_MODEL, EMBEDDER).unwrap();
    prefs.set(DESCRIBE_RERANK_MODEL, rerank_model).unwrap();
    World {
        db,
        prefs,
        seen,
        queries: Arc::default(),
        reranks: Arc::default(),
        dir,
    }
}

/// A rerank reply scoring each document by `score`, best first as servers do.
fn reply(documents: &[String], score: impl Fn(&str) -> f32) -> (u16, String) {
    let mut results: Vec<(usize, f32)> = documents
        .iter()
        .enumerate()
        .map(|(i, d)| (i, score(d)))
        .collect();
    results.sort_by(|a, b| b.1.total_cmp(&a.1));
    let results: Vec<_> = results
        .into_iter()
        .map(|(index, relevance_score)| {
            serde_json::json!({ "index": index, "relevance_score": relevance_score })
        })
        .collect();
    (200, serde_json::json!({ "results": results }).to_string())
}

#[test]
fn the_reranker_drops_a_meaning_hit_and_orders_the_rest_by_score() {
    let w = world("rr", |docs| {
        reply(&docs, |d| {
            if d.starts_with("dolphin in the sea") {
                0.4
            } else if d.starts_with("ocean") {
                0.9
            } else if d.contains("near the city") {
                RERANK_KEEP
            } else {
                RERANK_KEEP / 2.0
            }
        })
    });
    // Cosine alone would put image 0 first; the reranker puts 1 first, keeps
    // 2 at exactly the threshold, and drops 3.
    assert_eq!(w.tier(&[]), [image_id(1), image_id(0), image_id(2)]);
    let requests = w.rerank_requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].contains(r#""model":"rr""#), "{}", requests[0]);
    assert!(requests[0].contains(r#""query":"sea""#), "{}", requests[0]);
    assert!(
        requests[0].contains("dolphin in the sea tag"),
        "the documents are the embedded text: {}",
        requests[0]
    );
}

#[test]
fn a_search_the_library_lacks_shows_nothing() {
    let w = world("rr", |docs| reply(&docs, |_| 0.0));
    assert!(w.tier(&[]).is_empty());
    assert!(crate::search::fuse(&[], &w.tier(&[])).is_empty());
}

#[test]
fn a_word_hit_is_never_sent_to_the_reranker_or_dropped_by_it() {
    let w = world("rr", |docs| reply(&docs, |_| 0.0));
    let words = vec![image_id(2)];
    let tier = w.tier(&words);
    assert!(tier.is_empty());
    let requests = w.rerank_requests();
    assert!(
        !requests[0].contains("near the city"),
        "the word hit was sent: {}",
        requests[0]
    );
    assert_eq!(
        crate::search::fuse(&words, &tier),
        [image_id(2)],
        "scored 0.0 by every reading, it stays"
    );
}

#[test]
fn a_server_with_no_rerank_route_falls_back_to_the_cutoff_and_is_not_asked_again() {
    let w = world("rr", |_| (404, "{}".into()));
    // Cosine 1.0, 1.0, 0.71 stay; 0.45 is under the cutoff.
    let expected = [image_id(0), image_id(1), image_id(2)];
    assert_eq!(w.tier(&[]), expected);
    assert_eq!(w.tier(&[]), expected);
    assert_eq!(w.rerank_requests().len(), 1);
}

#[test]
fn a_failing_server_falls_back_for_that_search_only() {
    let w = world("rr", |_| (500, "{}".into()));
    let expected = [image_id(0), image_id(1), image_id(2)];
    assert_eq!(w.tier(&[]), expected);
    assert_eq!(w.tier(&[]), expected);
    assert_eq!(w.rerank_requests().len(), 2);
}

#[test]
fn no_rerank_model_makes_no_request_and_uses_the_cutoff() {
    let w = world("", |docs| reply(&docs, |_| 1.0));
    assert_eq!(w.tier(&[]), [image_id(0), image_id(1), image_id(2)]);
    assert!(w.rerank_requests().is_empty());
}

#[test]
fn the_grid_and_the_count_of_one_search_make_one_rerank_request() {
    let w = world("rr", |docs| {
        std::thread::sleep(Duration::from_millis(150));
        reply(&docs, |_| 0.5)
    });
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| w.tier(&[]));
        let b = s.spawn(|| w.tier(&[]));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(a, b);
    assert_eq!(a.len(), 4);
    assert_eq!(w.rerank_requests().len(), 1);
}
