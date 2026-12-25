//! Describe and search by meaning against a real model server (oMLX).
//!
//! Every test here is `#[ignore]`d: `just check-live` runs them, `just check`
//! never does. They drive the code the app's commands call (`describe::pass`,
//! the search through `ranked_hits_blocking`, `describe::edit`) on a temporary
//! catalog of real photos, with no Tauri window.
//!
//! The server comes from the environment, so no key is ever written down:
//!
//! - `STRATA_LIVE_API_KEY` (required; empty for a server with no key)
//! - `STRATA_LIVE_BASE_URL` (default `http://localhost:8000/v1`)
//! - `STRATA_LIVE_IMAGES` (a folder of the phone photos; default
//!   `~/rhizomatic-preset/scratchpad/strata-describe-checks/img`)
//!
//! The models are picked from what the server lists: the first chat model
//! named like `qwen3-vl-8b`, embedder `qwen3-embedding-0.6b`, reranker
//! `qwen3-reranker-0.6b`.
//!
//! One seam is left out: `ingest::job::run_batch` needs a Tauri `AppHandle`
//! for its progress events, so the catalog gets the rows and thumbnails
//! ingest would have written (`Rig::add_photo`), from the real photos.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use preset_agent_kit::client::ModelEntry;
use preset_preferences::Preferences;
use rusqlite::params;

use super::*;
use crate::describe::edit;
use crate::describe::pass::{Control, HeavyJob, Pass, Timing, Translate};
use crate::describe::rerank::RerankState;
use crate::describe::vector::QueryCache;
use crate::preferences::{
    schema, DESCRIBE_API_KEY, DESCRIBE_BASE_URL, DESCRIBE_EMBEDDING_MODEL, DESCRIBE_MODEL,
    DESCRIBE_RERANK_MODEL,
};

const DOLPHIN: &str = "IMG_4883.jpg";
const FROG: &str = "IMG_4925.jpg";
const OTHERS: [&str; 6] = [
    "IMG_1004.jpg", // martial arts
    "IMG_5135.jpg", // skatepark
    "IMG_5251.jpg", // apple tart
    "IMG_4965.jpg", // concert
    "IMG_5552.jpg", // kayak
    "IMG_5721.jpg", // x-ray
];

struct Server {
    base_url: String,
    api_key: String,
    chat: String,
    embedding: String,
    rerank: String,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn first_with(models: &[ModelEntry], needle: &str) -> String {
    models
        .iter()
        .map(|m| m.id.clone())
        .find(|id| id.to_lowercase().contains(needle))
        .unwrap_or_else(|| panic!("the server lists no model like {needle}: {models:?}"))
}

fn server() -> &'static Server {
    static SERVER: OnceLock<Server> = OnceLock::new();
    SERVER.get_or_init(|| {
        let base_url =
            env("STRATA_LIVE_BASE_URL").unwrap_or_else(|| "http://localhost:8000/v1".into());
        let api_key = env("STRATA_LIVE_API_KEY")
            .expect("set STRATA_LIVE_API_KEY (empty for a server with no key)");
        let chat = describe::chat_models(base_url.clone(), api_key.clone()).unwrap();
        let embedding = describe::embedding_models(base_url.clone(), api_key.clone()).unwrap();
        let rerank = describe::rerank_models(base_url.clone(), api_key.clone()).unwrap();
        Server {
            chat: first_with(&chat, "qwen3-vl-8b"),
            embedding: first_with(&embedding, "qwen3-embedding-0.6b"),
            rerank: first_with(&rerank, "qwen3-reranker-0.6b"),
            base_url,
            api_key,
        }
    })
}

fn images_dir() -> PathBuf {
    env("STRATA_LIVE_IMAGES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env("HOME").unwrap())
                .join("rhizomatic-preset/scratchpad/strata-describe-checks/img")
        })
}

/// A temporary catalog and store holding some of the photos, and the
/// preferences the app would have: server, key, Describe, Search and Rerank
/// models.
struct Rig {
    db: Arc<Db>,
    store: StoreRoot,
    dir: PathBuf,
    /// Keep `dir` after the run (a library the window checks open).
    keep: bool,
    prefs: Preferences,
    ids: HashMap<String, String>,
    queries: Arc<QueryCache>,
    reranks: Arc<RerankState>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        if !self.keep {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }
}

impl Rig {
    fn new(files: &[&str]) -> Rig {
        let dir = std::env::temp_dir().join(format!("strata-live-{}", uuid::Uuid::new_v4()));
        Rig::at(dir, false, files)
    }

    fn at(dir: PathBuf, keep: bool, files: &[&str]) -> Rig {
        std::fs::create_dir_all(&dir).unwrap();
        let prefs_dir =
            std::env::temp_dir().join(format!("strata-live-p-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&prefs_dir).unwrap();
        let prefs = Preferences::open(
            schema(&dir.join("store"), &dir.join("catalog.sqlite")),
            prefs_dir.join("preferences.toml"),
        );
        if !keep {
            let s = server();
            for (id, value) in [
                (DESCRIBE_BASE_URL, &s.base_url),
                (DESCRIBE_API_KEY, &s.api_key),
                (DESCRIBE_MODEL, &s.chat),
                (DESCRIBE_EMBEDDING_MODEL, &s.embedding),
                (DESCRIBE_RERANK_MODEL, &s.rerank),
            ] {
                prefs.set(id, value.as_str()).unwrap();
            }
        }
        let mut rig = Rig {
            db: Arc::new(Db::open(&dir.join("catalog.sqlite")).unwrap()),
            store: StoreRoot::new(dir.join("store")),
            dir,
            keep,
            prefs,
            ids: HashMap::new(),
            queries: Arc::default(),
            reranks: Arc::default(),
        };
        rig.store.ensure().unwrap();
        for file in files {
            let id = rig.add_photo(file);
            rig.ids.insert((*file).to_string(), id);
        }
        rig
    }

    /// What ingest leaves behind for one photo: the image row, thumbnails in
    /// the store, provenance checked, the search row.
    fn add_photo(&self, file: &str) -> String {
        let source = images_dir().join(file);
        assert!(source.exists(), "no photo at {}", source.display());
        let hash = ingest::hash::hash_file(&source).unwrap();
        std::fs::create_dir_all(self.store.target_dir(&hash)).unwrap();
        let picture = ingest::thumb::open_upright(&source).unwrap();
        ingest::thumb::write(&self.store, &picture, &hash).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let conn = self.db.0.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO ingest_batches (id, source_folder, started_at, imported_count, skipped_count, failed_count) VALUES ('live', '/in', ?, 0, 0, 0)",
            params![Utc::now()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id, thumbnails_status)
             VALUES (?, ?, ?, ?, ?, 1, 'image/jpeg', ?, 'live', 'ready')",
            params![id, hash, format!("{hash}.jpg"), file, "/in", Utc::now()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO provenance_checked (image_id, stage_version, checked_at) VALUES (?, 'p', ?)",
            params![id, Utc::now()],
        )
        .unwrap();
        search::reindex(&conn, &id).unwrap();
        id
    }

    fn id(&self, file: &str) -> &str {
        &self.ids[file]
    }

    /// Runs the describing pass to the end as the app's does: describes each
    /// image (the ones asked for by id, `again`, else the library's), embeds
    /// it with the Search model and, with `german`, translates.
    fn run_pass(&self, german: bool, ask: Option<&str>) {
        let (prefs, embed_prefs) = (self.prefs.clone(), self.prefs.clone());
        let pass = Pass {
            db: self.db.clone(),
            store: self.store.clone(),
            control: Arc::new(Control::default()),
            heavy: HeavyJob::default(),
            timing: Timing {
                retry: Duration::from_secs(2),
                ..Timing::default()
            },
            embedding_model: Arc::new(move || describe::embedding_model(&embed_prefs)),
            translate: Arc::new(move || Translate {
                on: german,
                since: None,
            }),
        };
        let start = match ask {
            Some(id) => pass.control.enqueue(vec![id.to_string()], true),
            None => pass.control.kick(),
        };
        assert!(start.0);
        pass.run(|| describe::settings(&prefs).map(|s| s.client), |_| {});
    }

    /// The ranked ids for `typed`, as the app's search lists them.
    fn search(&self, typed: &str) -> Vec<String> {
        self.search_on(&self.queries, typed, "", &[])
            .unwrap_or_default()
    }

    fn search_on(
        &self,
        queries: &Arc<QueryCache>,
        typed: &str,
        where_sql: &str,
        bound: &[rusqlite::types::Value],
    ) -> Option<Vec<String>> {
        ranked_hits_blocking(
            &self.db,
            &self.prefs,
            queries,
            &self.reranks,
            typed,
            true,
            where_sql,
            bound,
        )
        .unwrap()
    }

    fn words(&self, typed: &str) -> Vec<String> {
        search::word_hits(&self.db.0.lock().unwrap(), typed, search::LastWord::Whole).unwrap()
    }

    fn files(&self, ids: &[String]) -> Vec<String> {
        let by_id: HashMap<&str, &str> = self
            .ids
            .iter()
            .map(|(f, i)| (i.as_str(), f.as_str()))
            .collect();
        ids.iter().map(|i| by_id[i.as_str()].to_string()).collect()
    }

    fn count(&self, sql: &str) -> i64 {
        self.db
            .0
            .lock()
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }
}

fn eventually(what: &str, limit: Duration, ok: impl Fn() -> bool) {
    let until = Instant::now() + limit;
    while !ok() {
        assert!(Instant::now() < until, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The eight-photo library, described and embedded once for the whole run.
/// Tests that change it put it back.
fn english() -> &'static Rig {
    static RIG: OnceLock<Rig> = OnceLock::new();
    RIG.get_or_init(|| {
        let mut files = vec![DOLPHIN, FROG];
        files.extend(OTHERS);
        let rig = Rig::new(&files);
        rig.run_pass(false, None);
        rig
    })
}

// --- Story 01: Settings ▸ Description --------------------------------------

/// The dropdowns fill from the real server: chat models for Describe,
/// embedding models for Search, rerankers for Rerank; a dead address says
/// nothing answers.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn settings_model_lists_fill_from_the_server() {
    let s = server();
    let ids = |m: Vec<ModelEntry>| m.into_iter().map(|m| m.id).collect::<Vec<_>>();
    let chat = ids(describe::chat_models(s.base_url.clone(), s.api_key.clone()).unwrap());
    let embedding = ids(describe::embedding_models(s.base_url.clone(), s.api_key.clone()).unwrap());
    let rerank = ids(describe::rerank_models(s.base_url.clone(), s.api_key.clone()).unwrap());
    assert!(chat.contains(&s.chat), "chat list: {chat:?}");
    assert!(
        !chat.contains(&s.embedding) && !chat.contains(&s.rerank),
        "chat list holds an embedder or reranker: {chat:?}"
    );
    assert!(
        embedding.contains(&s.embedding),
        "embedding list: {embedding:?}"
    );
    assert!(
        !embedding.contains(&s.chat),
        "embedding list: {embedding:?}"
    );
    assert!(rerank.contains(&s.rerank), "rerank list: {rerank:?}");
    assert!(!rerank.contains(&s.chat), "rerank list: {rerank:?}");

    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = dead.local_addr().unwrap().port();
    drop(dead);
    let err =
        describe::chat_models(format!("http://127.0.0.1:{port}/v1"), String::new()).unwrap_err();
    assert!(err.contains("Nothing answers"), "{err}");
}

// --- Stories 02, 05, 08: the pass, search by meaning, rerank ----------------

/// The pass describes every photo (no failed rows) and embeds each, and the
/// description is searchable by its own words.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn the_pass_describes_and_embeds_every_photo() {
    let rig = english();
    assert_eq!(
        rig.count("SELECT COUNT(*) FROM image_description WHERE language = 'en' AND status = 'ok'"),
        8,
        "every photo has an ok English row"
    );
    assert_eq!(rig.count("SELECT COUNT(*) FROM description_vec"), 8);
    assert!(
        describe::embed_status(&rig.prefs, &rig.db.0.lock().unwrap()).is_none(),
        "nothing waits for a vector"
    );
    assert_eq!(rig.files(&rig.words("dolphins")), [DOLPHIN]);
}

/// "animals in the sea" finds the dolphin photo though no word of the query
/// is in its description, and puts it first of the meaning-only hits.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn animals_in_the_sea_finds_the_dolphins() {
    let rig = english();
    let typed = "animals in the sea";
    let words = rig.words(typed);
    let found = rig.search(typed);
    let dolphin = rig.id(DOLPHIN).to_string();
    assert!(!words.contains(&dolphin), "the query shares a word with it");
    assert!(
        found.contains(&dolphin),
        "the dolphins weren't found: {:?}",
        rig.files(&found)
    );
    let meaning_only: Vec<String> = found
        .iter()
        .filter(|i| !words.contains(i))
        .cloned()
        .collect();
    assert_eq!(
        rig.files(&meaning_only).first().map(String::as_str),
        Some(DOLPHIN),
        "the dolphins lead the meaning hits: {:?}",
        rig.files(&meaning_only)
    );
}

/// An exact-word hit is never ranked below a meaning-only one, and the
/// reranker never removes it.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn word_hits_come_first_and_survive_the_reranker() {
    let rig = english();
    for typed in ["water", "frog", "night"] {
        let words = rig.words(typed);
        let found = rig.search(typed);
        assert!(!words.is_empty(), "'{typed}' hits no word, pick another");
        assert_eq!(
            &found[..words.len()],
            &words[..],
            "'{typed}': word hits lead and are all kept: {:?}",
            rig.files(&found)
        );
    }
}

/// A query for something the library doesn't hold returns nothing (rerank,
/// story 08), on the phone-photo set.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn an_absent_subject_returns_nothing() {
    let rig = english();
    for typed in ["car", "bicycle racing", "a snowy mountain"] {
        let found = rig.search(typed);
        assert!(
            found.is_empty(),
            "'{typed}' should find nothing, found {:?}",
            rig.files(&found)
        );
    }
}

/// A German query finds an image described only in English.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn a_german_query_finds_an_english_only_description() {
    let rig = english();
    assert_eq!(
        rig.count("SELECT COUNT(*) FROM image_description WHERE language = 'de'"),
        0,
        "this library has English rows only"
    );
    for (typed, file) in [("Tiere im Meer", DOLPHIN), ("Frosch im Terrarium", FROG)] {
        assert!(rig.words(typed).is_empty(), "'{typed}' hit a word");
        let found = rig.search(typed);
        assert_eq!(
            rig.files(&found).first().map(String::as_str),
            Some(file),
            "'{typed}' should lead to {file}: {:?}",
            rig.files(&found)
        );
    }
}

/// The grid count equals the list length with a filter on during a meaning
/// search: the same hits feed `search_join` for the list and for the count.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn the_count_equals_the_list_with_a_filter_on() {
    let rig = english();
    // Word hits and meaning hits both: "water" is in two descriptions, and
    // the meaning tier adds what is only about water.
    let typed = "water";
    let all = rig.search(typed);
    assert!(
        all.len() >= 2,
        "need a result to filter: {:?}",
        rig.files(&all)
    );
    {
        let conn = rig.db.0.lock().unwrap();
        conn.execute("DELETE FROM image_mark", []).unwrap();
        curation::change(&conn, &[rig.id(DOLPHIN).to_string()], "Favourite", |m| {
            curation::Mark {
                favourite: true,
                ..m.clone()
            }
        })
        .unwrap();
    }
    let favourites = ["favourite".to_string()];
    for filter in [&[][..], &favourites[..]] {
        let (where_sql, where_bound) = build_where(
            &[],
            &[],
            filter,
            None,
            None,
            None,
            DeletedFilter::HideDeleted,
        );
        let hits = rig.search_on(&rig.queries, typed, &where_sql, &where_bound);
        let (join_sql, mut bound) = search_join(hits.as_deref());
        bound.extend(where_bound);
        let conn = rig.db.0.lock().unwrap();
        let counted: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM images i{join_sql}{where_sql}"),
                rusqlite::params_from_iter(bound.iter()),
                |r| r.get(0),
            )
            .unwrap();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ROW_COLUMNS} FROM {ROW_SOURCE}{join_sql}{where_sql} ORDER BY hit.rank ASC LIMIT 100"
            ))
            .unwrap();
        let listed = stmt
            .query_map(rusqlite::params_from_iter(bound.iter()), row_from)
            .unwrap()
            .filter_map(Result::ok)
            .count() as i64;
        assert_eq!(counted, listed, "filter {filter:?}: count against list");
        if filter.is_empty() {
            assert_eq!(counted as usize, all.len());
        } else {
            assert_eq!(counted, 1, "only the favourite dolphins pass the filter");
        }
    }
    rig.db
        .0
        .lock()
        .unwrap()
        .execute("DELETE FROM image_mark", [])
        .unwrap();
}

/// After a Properties edit (`describe_edit`: `edit::change`, then
/// `embed_in_background`) the next search reflects the new meaning, and the
/// undo brings the old meaning back.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn an_edit_changes_what_search_finds() {
    let rig = english();
    let typed = "a dog running on a beach";
    let frog = rig.id(FROG).to_string();
    assert!(
        !rig.search(typed).contains(&frog),
        "the frog already matched before the edit"
    );
    let changed: edit::Changed = {
        let (db, prefs) = (rig.db.clone(), rig.prefs.clone());
        Arc::new(move |id: &str| describe::embed_in_background(db.clone(), &prefs, id.to_string()))
    };
    let steps = {
        let conn = rig.db.0.lock().unwrap();
        let description = edit::change(
            &conn,
            &frog,
            "en",
            &edit::Edit::Description("A golden retriever dog running along a sandy beach.".into()),
            changed.clone(),
        )
        .unwrap()
        .expect("the description changed");
        let tags = edit::change(
            &conn,
            &frog,
            "en",
            &edit::Edit::Tags(vec!["dog".into(), "beach".into(), "retriever".into()]),
            changed,
        )
        .unwrap()
        .expect("the tags changed");
        [description, tags]
    };
    eventually(
        "the edited image to be found",
        Duration::from_secs(60),
        || rig.search(typed).first() == Some(&frog),
    );
    for step in steps.iter().rev() {
        (step.undo)(&rig.db.0.lock().unwrap()).unwrap();
        describe::embed_in_background(rig.db.clone(), &rig.prefs, frog.clone());
    }
    eventually("the old meaning to return", Duration::from_secs(60), || {
        !rig.search(typed).contains(&frog)
    });
}

/// With the server unreachable, search is words-only: no error, the word
/// hits as before, and it answers within two seconds (a server that accepts
/// and never answers costs the 2 s query budget, so its limit has slack).
#[test]
#[ignore = "needs a live model server: just check-live"]
fn with_the_server_gone_search_is_words_only_and_quick() {
    let rig = english();
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let refused = format!("http://{}/v1", dead.local_addr().unwrap());
    drop(dead);
    let hung = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent = format!("http://{}/v1", hung.local_addr().unwrap());

    let original: String = rig
        .db
        .0
        .lock()
        .unwrap()
        .query_row("SELECT server FROM embedding_model LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    // The vectors remember the server that made them, and search asks that one.
    let point_at = |url: &str| {
        rig.db
            .0
            .lock()
            .unwrap()
            .execute("UPDATE embedding_model SET server = ?", params![url])
            .unwrap();
        rig.prefs.set(DESCRIBE_BASE_URL, url).unwrap();
    };
    let words = rig.words("frog");
    assert!(!words.is_empty());

    for (name, url, limit) in [
        ("refused", &refused, Duration::from_secs(2)),
        ("silent", &silent, Duration::from_millis(2600)),
    ] {
        point_at(url);
        let fresh = Arc::new(QueryCache::default());
        let started = Instant::now();
        let meaning = rig.search_on(&fresh, "a reptile sitting in a glass box", "", &[]);
        let took = started.elapsed();
        let with_words = rig.search_on(&fresh, "frog", "", &[]);
        point_at(&original);
        assert_eq!(meaning.unwrap_or_default(), Vec::<String>::new(), "{name}");
        assert!(took < limit, "{name}: took {took:?}, limit {limit:?}");
        assert_eq!(with_words, Some(words.clone()), "{name}: word hits");
    }
    drop(hung);
}

// --- Story 06: Deutsch ------------------------------------------------------

/// With Deutsch on, the pass writes a `'de'` row beside the English one, and
/// a German word of that row (one the English row lacks) finds the image.
#[test]
#[ignore = "needs a live model server: just check-live"]
fn deutsch_writes_a_german_row_and_german_words_find_it() {
    let rig = Rig::new(&[DOLPHIN, FROG]);
    rig.run_pass(true, None);
    let clean = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    for file in [DOLPHIN, FROG] {
        let id = rig.id(file).to_string();
        let row = |language: &str| -> (String, String, String) {
            rig.db
                .0
                .lock()
                .unwrap()
                .query_row(
                    "SELECT status, description, tags FROM image_description WHERE image_id = ? AND language = ?",
                    params![id, language],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap_or_else(|e| panic!("{file}: no '{language}' row: {e}"))
        };
        let (status, description, tags) = row("de");
        assert_eq!(status, "ok", "{file}: {description}");
        let (_, en_description, en_tags) = row("en");
        let english = format!("{en_description} {en_tags}").to_lowercase();
        let tags: Vec<String> = serde_json::from_str(&tags).unwrap();
        let german_only = tags
            .iter()
            .cloned()
            .chain(description.split_whitespace().map(str::to_string))
            .map(|w| clean(&w))
            .find(|w| w.chars().count() > 4 && !english.contains(w.as_str()))
            .unwrap_or_else(|| panic!("{file}: the German row shares every word: {description}"));
        assert!(
            rig.words(&german_only).contains(&id),
            "{file}: German word '{german_only}' doesn't find the image"
        );
        let english_word = en_description
            .split_whitespace()
            .map(clean)
            .find(|w| w.chars().count() > 4)
            .unwrap();
        assert!(
            rig.words(&english_word).contains(&id),
            "{file}: the English word '{english_word}' no longer finds it"
        );
    }
    let info = describe::language_info(&rig.prefs, &rig.db.0.lock().unwrap()).unwrap();
    assert_eq!(info.missing, 0, "nothing is left to translate");
}

// --- A library for the window checks ----------------------------------------

/// Not a check: makes `$STRATA_SEED_HOME/Pictures/Strata Library.strata`
/// with the eight photos, undescribed, so the app (run with that HOME) opens
/// onto a small library. `just smoke` and the computer-use run use it.
#[test]
#[ignore = "makes a fixture library, not a check: see tests/window/README.md"]
fn seed_a_library_for_the_window_checks() {
    let home = PathBuf::from(env("STRATA_SEED_HOME").expect("set STRATA_SEED_HOME"));
    let root = home.join("Pictures/Strata Library.strata");
    std::fs::remove_dir_all(&root).ok();
    let mut files = vec![DOLPHIN, FROG];
    files.extend(OTHERS);
    let rig = Rig::at(root, true, &files);
    assert_eq!(rig.count("SELECT COUNT(*) FROM images"), 8);
}
