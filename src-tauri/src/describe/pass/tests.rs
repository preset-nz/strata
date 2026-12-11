//! The pass against a stub model server on a local port: real HTTP through
//! the agent kit's client, real SQLite, no Tauri.

use super::*;
use crate::describe::prompt::Described;
use crate::ingest::stages::description::{
    write_described, write_described_in, write_failed, write_failed_in, STAGE_VERSION_DE,
    UNREADABLE,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

type Handler = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// Serves `handler`'s answer to every request, by the whole request (its
/// first line is the request line), and records them. Reads each request whole, as agent-kit's `serve_each`
/// does: answering early resets the connection under a large image upload.
fn serve(listener: TcpListener, handler: Handler) -> (String, Arc<Mutex<Vec<String>>>) {
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { break };
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 8192];
            while let Ok(n) = conn.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_lowercase();
                let Some(end) = text.find("\r\n\r\n") else {
                    if n == 0 {
                        break;
                    }
                    continue;
                };
                let length = text[..end]
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if n == 0 || got.len() >= end + 4 + length {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&got).to_string();
            log.lock().unwrap().push(text.clone());
            let (status, body) = handler(&text);
            let _ = write!(
                conn,
                "HTTP/1.1 {status} X\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, seen)
}

/// A streamed chat answer whose text is `content`.
fn chat(content: &str) -> String {
    let delta = serde_json::json!({ "choices": [{ "delta": { "content": content } }] });
    let end = serde_json::json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] });
    format!("data: {delta}\n\ndata: {end}\n\ndata: [DONE]\n\n")
}

const GOOD: &str = r#"{"description":"Two dolphins near a fishing boat.","tags":["dolphins","boat","sea"],"kind":"photo"}"#;

fn is_chat(line: &str) -> bool {
    line.starts_with("POST /v1/chat/completions")
}

struct Fixture {
    pass: Arc<Pass>,
    dir: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// A catalog of `n` plain images, provenance read, thumbnails on disk.
fn fixture(n: usize) -> Fixture {
    let dir = std::env::temp_dir().join(format!("strata-describe-pass-{}", uuid::Uuid::new_v4()));
    let db = Arc::new(Db::open(&dir.join("catalog.sqlite")).unwrap());
    let store = StoreRoot::new(dir.join("store"));
    for i in 0..n {
        add_image(&db, &store, i);
    }
    Fixture {
        pass: Arc::new(Pass {
            db: db.clone(),
            store,
            control: Arc::new(Control::default()),
            heavy: HeavyJob::default(),
            embedding_model: Arc::new(vector::ModelRef::default),
            // Reads the library, as the app's does (`describe::translation`):
            // the pass must not hold the lock when it asks.
            translate: {
                let db = db.clone();
                Arc::new(move || {
                    drop(db.0.lock().unwrap());
                    Translate::default()
                })
            },
            timing: Timing {
                retry: Duration::from_millis(100),
                budget: Duration::from_secs(5),
                load_budget: Duration::from_secs(5),
                slice: Duration::from_millis(10),
            },
        }),
        dir,
    }
}

fn id(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

fn add_image(db: &Db, store: &StoreRoot, i: usize) {
    let hash = format!("{i:064x}");
    std::fs::create_dir_all(store.target_dir(&hash)).unwrap();
    image::RgbImage::from_pixel(32, 24, image::Rgb([20, 90, 160]))
        .save(store.thumb_path(&hash, stage::THUMB_SIZE))
        .unwrap();
    let conn = db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id, thumbnails_status)
         VALUES (?, ?, ?, ?, ?, 1, 'image/jpeg', ?, 'b', 'ready')",
        params![id(i), hash, format!("{hash}.jpg"), format!("img{i}.jpg"), "/in", Utc::now()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO provenance_checked (image_id, stage_version, checked_at) VALUES (?, 'p', ?)",
        params![id(i), Utc::now()],
    )
    .unwrap();
    crate::search::reindex(&conn, &id(i)).unwrap();
}

type Events = Arc<Mutex<Vec<DescribeProgress>>>;

/// Starts the pass on its own thread against `base`.
fn start(f: &Fixture, base: &str) -> Events {
    let events: Events = Arc::default();
    assert!(f.pass.control.kick().0);
    let pass = f.pass.clone();
    let log = events.clone();
    let settings = client::Settings {
        base_url: base.to_string(),
        model: "qwen3-vl-8b".into(),
        ..client::Settings::default()
    };
    std::thread::spawn(move || {
        pass.run(
            || Some(settings.clone()),
            |p| log.lock().unwrap().push(p.clone()),
        )
    });
    events
}

/// Waits until an event satisfies `ok`, and returns it.
fn wait(events: &Events, ok: impl Fn(&DescribeProgress) -> bool) -> DescribeProgress {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(p) = events.lock().unwrap().iter().find(|p| ok(p)) {
            return p.clone();
        }
        assert!(
            Instant::now() < until,
            "no such event: {:?}",
            events.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Status, description, tags and error.
type Row = (String, Option<String>, Option<String>, Option<String>);

fn row(db: &Db, image: &str) -> Option<Row> {
    db.0.lock()
        .unwrap()
        .query_row(
            "SELECT status, description, tags, error FROM image_description WHERE image_id = ?",
            params![image],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .unwrap()
}

fn found(db: &Db, word: &str) -> usize {
    db.0.lock()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM image_search WHERE image_search MATCH ?",
            params![word],
            |r| r.get::<_, i64>(0),
        )
        .unwrap() as usize
}

fn bind() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

#[test]
fn a_described_image_is_stored_and_found_by_its_words() {
    let f = fixture(1);
    let (base, seen) = serve(bind(), Arc::new(|_| (200, chat(GOOD))));
    let events = start(&f, &base);
    let last = wait(&events, |p| p.state == State::Idle);
    assert_eq!((last.done, last.total, last.failed), (1, 1, 0));
    assert!(
        events.lock().unwrap()[0].loading,
        "the first image waits for the load"
    );
    let (status, description, tags, _) = row(&f.pass.db, &id(0)).unwrap();
    assert_eq!(status, "ok");
    assert_eq!(
        description.as_deref(),
        Some("Two dolphins near a fishing boat.")
    );
    assert_eq!(tags.as_deref(), Some(r#"["dolphins","boat","sea"]"#));
    assert_eq!(found(&f.pass.db, "fishing"), 1, "a description word");
    assert_eq!(found(&f.pass.db, "keywords:dolphins"), 1, "a tag");
    let request = &seen.lock().unwrap()[0];
    assert!(request.contains(r#""seed":7"#));
    assert!(request.contains("data:image/jpeg;base64,"));
}

#[test]
fn a_bad_answer_is_asked_once_more() {
    let f = fixture(1);
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let (base, _) = serve(
        bind(),
        Arc::new(move |_| {
            let first = n.fetch_add(1, Ordering::SeqCst) == 0;
            (200, chat(if first { "dolphins, boat" } else { GOOD }))
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.failed), (1, 0));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(row(&f.pass.db, &id(0)).unwrap().0, "ok");
}

#[test]
fn two_bad_answers_record_a_failure_and_no_text() {
    let f = fixture(1);
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let (base, _) = serve(
        bind(),
        Arc::new(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
            (
                200,
                chat(r#"{"description":"x","tags":[],"kind":"painting"}"#),
            )
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.failed), (1, 1));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    let (status, description, _, error) = row(&f.pass.db, &id(0)).unwrap();
    assert_eq!(status, "failed");
    assert_eq!(description, None);
    assert_eq!(error.as_deref(), Some(UNREADABLE));
    let conn = f.pass.db.0.lock().unwrap();
    assert!(
        pending(&conn).unwrap().is_empty(),
        "a failure isn't retried by itself"
    );
    assert_eq!(failed_ids(&conn).unwrap(), [id(0)]);
}

#[test]
fn offline_holds_then_carries_on_when_the_server_is_back() {
    let f = fixture(1);
    // Bind, note the port, drop: nothing listens there yet.
    let port = bind().local_addr().unwrap().port();
    let events = start(&f, &format!("http://127.0.0.1:{port}/v1"));
    let offline = wait(&events, |p| p.state == State::Offline);
    assert_eq!(offline.done, 0);
    assert!(offline.error.is_some());
    assert!(
        row(&f.pass.db, &id(0)).is_none(),
        "nothing written while offline"
    );
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    serve(listener, Arc::new(|_| (200, chat(GOOD))));
    let last = wait(&events, |p| p.state == State::Idle);
    assert_eq!((last.done, last.failed), (1, 0));
}

#[test]
fn a_refusal_holds_rather_than_failing_the_library() {
    let f = fixture(2);
    let (base, _) = serve(
        bind(),
        Arc::new(|_| (404, r#"{"error":{"message":"model not found"}}"#.into())),
    );
    let events = start(&f, &base);
    let held = wait(&events, |p| p.state == State::Offline);
    assert!(held.error.unwrap().contains("model not found"));
    std::thread::sleep(Duration::from_millis(250));
    assert!(row(&f.pass.db, &id(0)).is_none());
    assert!(row(&f.pass.db, &id(1)).is_none());
}

/// Ollama's way: no listing, then `keep_alive: 0`, answered `unload`. The
/// user presses Pause while the first image is being described.
fn ollama(control: Arc<Control>, unload: u16) -> Handler {
    let first = AtomicBool::new(true);
    Arc::new(move |line| {
        if is_chat(line) {
            if first.swap(false, Ordering::SeqCst) {
                let _ = control.pause();
            }
            (200, chat(GOOD))
        } else if line.starts_with("POST /api/generate") {
            (unload, "{}".into())
        } else {
            (404, "not found".into())
        }
    })
}

#[test]
fn pause_stops_after_the_image_and_unloads_the_model() {
    let f = fixture(2);
    let (base, seen) = serve(bind(), ollama(f.pass.control.clone(), 200));
    let events = start(&f, &base);
    let paused = wait(&events, |p| p.state == State::Paused);
    assert_eq!(paused.done, 1, "the image in progress is finished");
    assert!(!paused.still_loaded);
    let unload = seen
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.starts_with("POST /api/generate"))
        .cloned()
        .expect("the model is unloaded");
    assert!(unload.contains(r#""keep_alive":0"#));
    assert!(!f.pass.control.resume().0, "the pass is still there");
    let last = wait(&events, |p| p.state == State::Idle);
    assert_eq!(last.done, 2);
    let resumed = events
        .lock()
        .unwrap()
        .iter()
        .skip_while(|p| p.state != State::Paused)
        .find(|p| p.state == State::Running)
        .cloned()
        .unwrap();
    assert!(resumed.loading, "a resume loads the model again");
}

#[test]
fn a_heavy_job_waits_and_says_when_the_model_stays_loaded() {
    let f = fixture(1);
    f.pass.heavy.set(Some("segmentation"));
    let (base, _) = serve(bind(), ollama(Arc::new(Control::default()), 404));
    let events = start(&f, &base);
    let waiting = wait(&events, |p| p.state == State::Waiting);
    assert!(waiting.still_loaded, "a server with no unload keeps it");
    f.pass.heavy.set(None);
    let last = wait(&events, |p| p.state == State::Idle);
    assert_eq!(last.done, 1);
}

#[test]
fn the_time_left_appears_at_ten_images_and_moves_only_every_ten() {
    let f = fixture(12);
    let (base, _) = serve(bind(), Arc::new(|_| (200, chat(GOOD))));
    let events = start(&f, &base);
    wait(&events, |p| p.state == State::Idle);
    let events = events.lock().unwrap();
    let after: Vec<_> = events
        .iter()
        .filter(|p| p.state == State::Running)
        .collect();
    for p in &after {
        match p.done {
            0..=9 => assert_eq!(p.seconds_left, None, "{p:?}"),
            _ => assert!(p.seconds_left.is_some(), "{p:?}"),
        }
    }
    let held: HashSet<_> = after
        .iter()
        .filter(|p| p.done >= 10)
        .map(|p| p.seconds_left)
        .collect();
    assert_eq!(held.len(), 1, "held between multiples of ten");
    let conn = f.pass.db.0.lock().unwrap();
    assert!(
        kept_rate(&conn, "qwen3-vl-8b").unwrap().is_some(),
        "the rate is kept"
    );
}

#[test]
fn the_estimate_is_a_held_median() {
    let mut e = Estimate::new(None);
    e.start(100);
    for _ in 0..9 {
        e.push(2000, 90);
    }
    assert_eq!(e.seconds_left(), None, "none at 9");
    e.push(2000, 90);
    assert_eq!(e.seconds_left(), Some(180), "a value at 10");
    for n in 11..20 {
        e.push(9000, 100 - n);
        assert_eq!(e.seconds_left(), Some(180), "unchanged at {n}");
    }
    let mut o = Estimate::new(None);
    for n in 0..20 {
        o.push(if n == 3 { 60_000 } else { 2000 }, 10);
    }
    assert_eq!(o.seconds_left(), Some(20), "one slow image barely moves it");
    let mut seeded = Estimate::new(Some(1500));
    seeded.start(4);
    assert_eq!(
        seeded.seconds_left(),
        Some(6),
        "a kept rate gives one at once"
    );
}

#[test]
fn pending_takes_only_plain_images_without_a_current_description() {
    let f = fixture(6);
    let db = &f.pass.db;
    {
        let conn = db.0.lock().unwrap();
        // 1: Draw Things. 2: provenance unread. 3: deleted. 4: failed. 5: stale.
        conn.execute(
            "INSERT INTO generation_output (generation_id, image_id, kind) VALUES ('g', ?, 'image')",
            params![id(1)],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM provenance_checked WHERE image_id = ?",
            params![id(2)],
        )
        .unwrap();
        conn.execute(
            "UPDATE images SET deleted_at = ? WHERE id = ?",
            params![Utc::now(), id(3)],
        )
        .unwrap();
        write_failed(&conn, &id(4), "m", UNREADABLE).unwrap();
        write_described(&conn, &id(5), "m", &described("old")).unwrap();
        conn.execute(
            "UPDATE image_description SET stage_version = 'description-v0' WHERE image_id = ?",
            params![id(5)],
        )
        .unwrap();
        let ids: Vec<_> = pending(&conn)
            .unwrap()
            .into_iter()
            .map(|p| p.image_id)
            .collect();
        assert_eq!(ids, [id(0), id(5)]);
        // By id, a Draw Things image and a failure are taken; a current one only again.
        assert!(asked_for(&conn, &id(1), false, &Translate::default())
            .unwrap()
            .is_some());
        assert!(asked_for(&conn, &id(4), false, &Translate::default())
            .unwrap()
            .is_some());
        write_described(&conn, &id(0), "m", &described("new")).unwrap();
        assert!(asked_for(&conn, &id(0), false, &Translate::default())
            .unwrap()
            .is_none());
        assert!(asked_for(&conn, &id(0), true, &Translate::default())
            .unwrap()
            .is_some());
    }
}

fn described(text: &str) -> Described {
    Described {
        description: text.into(),
        tags: vec![format!("{text}tag")],
        kind: "photo".into(),
    }
}

#[test]
fn an_edit_survives_a_rerun_and_a_failure_keeps_the_description() {
    let f = fixture(1);
    let conn = f.pass.db.0.lock().unwrap();
    write_described(&conn, &id(0), "m", &described("first")).unwrap();
    conn.execute(
        "UPDATE image_description SET description = 'mine', description_edited = 1 WHERE image_id = ?",
        params![id(0)],
    )
    .unwrap();
    write_described(&conn, &id(0), "m", &described("second")).unwrap();
    drop(conn);
    let (_, description, tags, _) = row(&f.pass.db, &id(0)).unwrap();
    assert_eq!(description.as_deref(), Some("mine"));
    assert_eq!(
        tags.as_deref(),
        Some(r#"["secondtag"]"#),
        "an unedited field refreshes"
    );
    write_failed(&f.pass.db.0.lock().unwrap(), &id(0), "m", UNREADABLE).unwrap();
    assert_eq!(row(&f.pass.db, &id(0)).unwrap().0, "ok");
    assert_eq!(found(&f.pass.db, "secondtag"), 1);
}

#[test]
fn queued_images_go_first_and_a_paused_pass_starts_on_resume() {
    let control = Control::default();
    let _ = control.pause();
    assert!(
        !control.kick().0,
        "a paused pass isn't started by an import"
    );
    assert!(
        control.enqueue(vec!["a".into()], false).0,
        "asking by id resumes"
    );
}

#[test]
fn a_kick_at_the_end_of_a_pass_is_never_lost() {
    let control = Control::default();
    assert!(control.kick().0, "the first kick starts a pass");
    assert!(!control.kick().0, "a second wakes the running one");
    assert!(control.stop_unless_kicked().is_none(), "kicked: it goes on");
    assert!(control.inner.lock().unwrap().running);
    let idle = control.stop_unless_kicked().expect("nothing new: it stops");
    assert_eq!(idle.state, State::Idle);
    assert!(control.kick().0, "a kick after the stop starts a new pass");
}

#[test]
fn an_image_imported_mid_run_is_described_in_the_same_run() {
    let f = fixture(1);
    let (db, store, control) = (
        f.pass.db.clone(),
        f.pass.store.clone(),
        f.pass.control.clone(),
    );
    let first = AtomicBool::new(true);
    let (base, _) = serve(
        bind(),
        Arc::new(move |line| {
            if is_chat(line) && first.swap(false, Ordering::SeqCst) {
                add_image(&db, &store, 1);
                let _ = control.kick();
            }
            (200, chat(GOOD))
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.total), (2, 2));
}

#[test]
fn an_image_both_asked_for_and_pending_counts_once() {
    let f = fixture(2);
    f.pass
        .control
        .inner
        .lock()
        .unwrap()
        .queue
        .push_back((id(1), false));
    let (base, _) = serve(bind(), Arc::new(|_| (200, chat(GOOD))));
    let events = start(&f, &base);
    let last = wait(&events, |p| p.state == State::Idle);
    assert_eq!((last.done, last.total), (2, 2));
    assert!(
        events.lock().unwrap().iter().all(|p| p.total <= 2),
        "{:?}",
        events.lock().unwrap()
    );
}

fn prefs_in(dir: &std::path::Path) -> preset_preferences::Preferences {
    preset_preferences::Preferences::open(
        crate::preferences::schema(
            std::path::Path::new("/tmp/store"),
            std::path::Path::new("/tmp/catalog.sqlite"),
        ),
        dir.join("preferences.toml"),
    )
}

#[test]
fn the_first_run_question_is_asked_only_when_it_can_be_answered() {
    use crate::preferences::{DESCRIBE_AUTO, DESCRIBE_MODEL};
    let f = fixture(3);
    let prefs = prefs_in(&f.dir);
    let ask = || crate::describe::first_run(&prefs, &f.pass.db.0.lock().unwrap()).unwrap();
    // No model set.
    assert_eq!(ask(), None);
    prefs.set(DESCRIBE_MODEL, "qwen3-vl-8b").unwrap();
    // No kept rate: a count, no hours.
    assert_eq!(
        ask(),
        Some(crate::describe::FirstRun {
            pending: 3,
            seconds: None
        })
    );
    // A kept rate of 2 s an image: 3 images, 6 s.
    keep_rate(&f.pass.db.0.lock().unwrap(), "qwen3-vl-8b", 2000, 10).unwrap();
    assert_eq!(ask().unwrap().seconds, Some(6));
    // A rate kept for another model doesn't count.
    prefs.set(DESCRIBE_MODEL, "other").unwrap();
    assert_eq!(ask().unwrap().seconds, None);
    // Auto already on.
    prefs.set(DESCRIBE_AUTO, true).unwrap();
    assert_eq!(ask(), None);
    // Nothing pending.
    prefs.set(DESCRIBE_AUTO, false).unwrap();
    {
        let conn = f.pass.db.0.lock().unwrap();
        for i in 0..3 {
            write_described(&conn, &id(i), "m", &described("x")).unwrap();
        }
    }
    assert_eq!(ask(), None);
}

#[test]
fn only_current_descriptions_count_as_described() {
    let f = fixture(4);
    let conn = f.pass.db.0.lock().unwrap();
    write_described(&conn, &id(0), "m", &described("a")).unwrap();
    write_failed(&conn, &id(1), "m", UNREADABLE).unwrap();
    write_described(&conn, &id(2), "m", &described("b")).unwrap();
    conn.execute(
        "UPDATE image_description SET stage_version = 'description-v0' WHERE image_id = ?",
        params![id(2)],
    )
    .unwrap();
    let ids: Vec<String> = (0..4).map(id).collect();
    assert_eq!(described_count(&conn, &ids).unwrap(), 1);
    assert_eq!(described_count(&conn, &[]).unwrap(), 0);
}

fn embeddings(line: &str) -> (u16, String) {
    assert!(line.starts_with("POST /v1/embeddings"), "{line}");
    (
        200,
        r#"{"data":[{"index":0,"embedding":[0.0,1.0,0.0]}]}"#.to_string(),
    )
}

#[test]
fn a_description_is_embedded_right_after_it_is_stored() {
    let mut f = fixture(1);
    Arc::get_mut(&mut f.pass).unwrap().embedding_model =
        Arc::new(|| vector::ModelRef::new("qwen3-embedding", "http://server/v1"));
    let (base, seen) = serve(
        bind(),
        Arc::new(|line| {
            if is_chat(line) {
                (200, chat(GOOD))
            } else {
                embeddings(line)
            }
        }),
    );
    wait(&start(&f, &base), |p| p.state == State::Idle);
    let conn = f.pass.db.0.lock().unwrap();
    let (model, dims): (String, i64) = conn
        .query_row(
            "SELECT m.name, m.dims FROM description_vec v
               JOIN embedding_model m ON m.id = v.model_id WHERE v.image_id = ?",
            params![id(0)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((model.as_str(), dims), ("qwen3-embedding", 3));
    let sent = seen.lock().unwrap().join("\n");
    assert!(sent.contains("Two dolphins near a fishing boat."));
}

#[test]
fn a_server_that_cannot_embed_never_fails_the_description() {
    let mut f = fixture(1);
    Arc::get_mut(&mut f.pass).unwrap().embedding_model =
        Arc::new(|| vector::ModelRef::new("qwen3-embedding", "http://server/v1"));
    let (base, _) = serve(
        bind(),
        Arc::new(|line| {
            if is_chat(line) {
                (200, chat(GOOD))
            } else {
                (404, r#"{"error":{"message":"no such model"}}"#.to_string())
            }
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.failed), (1, 0));
    assert_eq!(row(&f.pass.db, &id(0)).unwrap().0, "ok");
    let conn = f.pass.db.0.lock().unwrap();
    let vectors: i64 = conn
        .query_row("SELECT COUNT(*) FROM description_vec", [], |r| r.get(0))
        .unwrap();
    assert_eq!(vectors, 0);
}

// ---- Deutsch (story 06) ----------------------------------------------------

const DESCRIPTION_DE: &str = "Zwei Delfine in der Nähe eines Fischerboots.";
const TAGS_DE: &str = r#"{"dolphins":"delfine","boat":"boot","sea":"meer"}"#;

/// What a request is: the vision call, the description's translation or the
/// tag map, told apart by the prompt in its body.
fn is_vision(request: &str) -> bool {
    is_chat(request) && request.contains("data:image/jpeg")
}

fn is_translation(request: &str) -> bool {
    is_chat(request) && request.contains("Translate this photo catalogue description")
}

fn is_tag_map(request: &str) -> bool {
    is_chat(request) && request.contains("mapping each English tag")
}

/// A model server that describes, translates and maps tags, and embeds.
fn german_server(request: &str) -> (u16, String) {
    if is_vision(request) {
        (200, chat(GOOD))
    } else if is_translation(request) {
        (200, chat(DESCRIPTION_DE))
    } else if is_tag_map(request) {
        (200, chat(TAGS_DE))
    } else {
        embeddings(request)
    }
}

fn calls(seen: &Mutex<Vec<String>>, of: fn(&str) -> bool) -> usize {
    seen.lock().unwrap().iter().filter(|r| of(r)).count()
}

fn german_on(f: &mut Fixture, since: Option<DateTime<Utc>>) {
    Arc::get_mut(&mut f.pass).unwrap().translate = Arc::new(move || Translate { on: true, since });
}

/// A row of one language: status, description, tags, kind, error.
type LanguageRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn row_in(db: &Db, image: &str, language: &str) -> Option<LanguageRow> {
    db.0.lock()
        .unwrap()
        .query_row(
            "SELECT status, description, tags, kind, error FROM image_description
              WHERE image_id = ? AND language = ?",
            params![image, language],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .unwrap()
}

#[test]
fn with_deutsch_an_image_gets_both_rows_in_three_calls_and_is_found_in_both() {
    let mut f = fixture(1);
    german_on(&mut f, None);
    Arc::get_mut(&mut f.pass).unwrap().embedding_model =
        Arc::new(|| vector::ModelRef::new("qwen3-embedding", "http://server/v1"));
    let (base, seen) = serve(bind(), Arc::new(german_server));
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!(
        (last.done, last.total, last.failed),
        (1, 1, 0),
        "an image, not a call"
    );
    assert_eq!(calls(&seen, is_vision), 1);
    assert_eq!(calls(&seen, is_translation), 1);
    assert_eq!(calls(&seen, is_tag_map), 1);

    let en = row_in(&f.pass.db, &id(0), "en").unwrap();
    assert_eq!(en.0, "ok");
    assert_eq!(en.1.as_deref(), Some("Two dolphins near a fishing boat."));
    let de = row_in(&f.pass.db, &id(0), "de").unwrap();
    assert_eq!(de.0, "ok");
    assert_eq!(de.1.as_deref(), Some(DESCRIPTION_DE));
    assert_eq!(de.2.as_deref(), Some(r#"["delfine","boot","meer"]"#));
    assert_eq!(de.3, en.3, "the kind is copied");
    let version: String = f
        .pass
        .db
        .0
        .lock()
        .unwrap()
        .query_row(
            "SELECT stage_version FROM image_description WHERE image_id = ? AND language = 'de'",
            params![id(0)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, "description-de-v1");

    // Both languages are searchable: German and English words, tags and text.
    assert_eq!(found(&f.pass.db, "fishing"), 1);
    assert_eq!(found(&f.pass.db, "dolphins"), 1);
    assert_eq!(found(&f.pass.db, "fischerboots"), 1);
    assert_eq!(found(&f.pass.db, "keywords:delfine"), 1);
    assert_eq!(found(&f.pass.db, "keywords:dolphins"), 1);

    // One vector per image, made once from both languages.
    assert_eq!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST /v1/embeddings"))
            .count(),
        1
    );
    let sent = seen.lock().unwrap().join("\n");
    assert!(sent.contains("Fischerboots") && sent.contains("fishing boat"));
}

#[test]
fn with_english_set_no_german_is_written() {
    let f = fixture(1);
    let (base, seen) = serve(bind(), Arc::new(german_server));
    wait(&start(&f, &base), |p| p.state == State::Idle);
    assert!(row_in(&f.pass.db, &id(0), "de").is_none());
    assert_eq!(calls(&seen, is_translation) + calls(&seen, is_tag_map), 0);
}

#[test]
fn a_bad_german_description_twice_fails_the_german_row_and_keeps_the_english_one() {
    let mut f = fixture(1);
    german_on(&mut f, None);
    let (base, seen) = serve(
        bind(),
        Arc::new(|r| {
            if is_translation(r) {
                (200, chat("  "))
            } else {
                german_server(r)
            }
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.failed), (1, 1), "it counts as failed");
    assert_eq!(row_in(&f.pass.db, &id(0), "en").unwrap().0, "ok");
    let de = row_in(&f.pass.db, &id(0), "de").unwrap();
    assert_eq!(
        (de.0.as_str(), de.4.as_deref()),
        ("failed", Some(UNREADABLE))
    );
    assert_eq!(calls(&seen, is_translation), 2, "asked once more");
    assert_eq!(calls(&seen, is_tag_map), 0);
    assert_eq!(found(&f.pass.db, "fishing"), 1, "English stays searchable");
}

#[test]
fn a_tag_map_that_is_not_json_is_asked_again_then_fails() {
    let mut f = fixture(1);
    german_on(&mut f, None);
    let (base, seen) = serve(
        bind(),
        Arc::new(|r| {
            if is_tag_map(r) {
                (200, chat("delfine, boot"))
            } else {
                german_server(r)
            }
        }),
    );
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!(last.failed, 1);
    assert_eq!(calls(&seen, is_tag_map), 2);
    assert_eq!(row_in(&f.pass.db, &id(0), "de").unwrap().0, "failed");
    assert_eq!(row_in(&f.pass.db, &id(0), "en").unwrap().0, "ok");
}

#[test]
fn an_edited_german_description_survives_a_rerun() {
    let mut f = fixture(1);
    german_on(&mut f, None);
    let (base, _) = serve(bind(), Arc::new(german_server));
    wait(&start(&f, &base), |p| p.state == State::Idle);
    {
        let conn = f.pass.db.0.lock().unwrap();
        crate::describe::edit::change(
            &conn,
            &id(0),
            "de",
            &crate::describe::edit::Edit::Description("Meine Fassung.".into()),
            Arc::new(|_| {}),
        )
        .unwrap();
    }
    let mut http = Http::new(&client::Settings {
        base_url: base,
        model: "qwen3-vl-8b".into(),
        ..client::Settings::default()
    });
    let cfg = Config {
        model: "qwen3-vl-8b".into(),
        budget: Duration::from_secs(5),
    };
    let done = crate::describe::translate::run(
        &mut http,
        &cfg,
        &f.pass.db,
        &id(0),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(done, Outcome::Described);
    let de = row_in(&f.pass.db, &id(0), "de").unwrap();
    assert_eq!(de.1.as_deref(), Some("Meine Fassung."));
    assert_eq!(de.2.as_deref(), Some(r#"["delfine","boot","meer"]"#));
    assert_eq!(
        row_in(&f.pass.db, &id(0), "en").unwrap().1.as_deref(),
        Some("Two dolphins near a fishing boat."),
        "the edit went to the German row only"
    );
}

#[test]
fn german_is_wanted_from_the_moment_of_the_answer_on() {
    let f = fixture(5);
    let conn = f.pass.db.0.lock().unwrap();
    for i in 0..5 {
        write_described(&conn, &id(i), "m", &described("x")).unwrap();
    }
    let long_ago = Utc::now() - chrono::Duration::days(30);
    conn.execute(
        "UPDATE image_description SET ran_at = ? WHERE image_id = ?",
        params![long_ago, id(0)],
    )
    .unwrap();
    // 3 has a German row; 4's German failed, which is not pending either.
    write_described_in(&conn, &id(3), "de", STAGE_VERSION_DE, "m", &described("y")).unwrap();
    write_failed_in(&conn, &id(4), "de", STAGE_VERSION_DE, "m", UNREADABLE).unwrap();
    let ids = |since| -> Vec<String> {
        pending_german(&conn, since)
            .unwrap()
            .into_iter()
            .map(|p| p.image_id)
            .collect()
    };
    let yesterday = Utc::now() - chrono::Duration::days(1);
    assert_eq!(
        ids(Some(yesterday)),
        [id(1), id(2)],
        "Only New Images leaves 0 alone"
    );
    assert_eq!(
        ids(Some(DateTime::UNIX_EPOCH)),
        [id(0), id(1), id(2)],
        "Describe takes all"
    );
    assert_eq!(ids(None), [id(0), id(1), id(2)]);
    // An out-of-date German row is wanted again.
    conn.execute(
        "UPDATE image_description SET stage_version = 'description-de-v0' WHERE image_id = ? AND language = 'de'",
        params![id(3)],
    )
    .unwrap();
    assert_eq!(ids(None), [id(0), id(1), id(2), id(3)]);
    // By id: a failed German row is asked for again, a current one is not,
    // and Only New Images still leaves an older image alone.
    let on = Translate {
        on: true,
        since: Some(yesterday),
    };
    assert!(asked_for(&conn, &id(4), false, &on).unwrap().is_some());
    assert!(asked_for(&conn, &id(0), false, &on).unwrap().is_none());
    assert!(asked_for(&conn, &id(1), false, &on)
        .unwrap()
        .is_some_and(|p| !p.english));
    assert!(asked_for(&conn, &id(1), false, &Translate::default())
        .unwrap()
        .is_none());
}

#[test]
fn the_pass_translates_images_that_are_already_described_and_only_those_from_since() {
    let mut f = fixture(3);
    {
        let conn = f.pass.db.0.lock().unwrap();
        for i in 0..3 {
            write_described(&conn, &id(i), "m", &described("x")).unwrap();
        }
        conn.execute(
            "UPDATE image_description SET ran_at = ? WHERE image_id = ?",
            params![Utc::now() - chrono::Duration::days(30), id(0)],
        )
        .unwrap();
    }
    german_on(&mut f, Some(Utc::now() - chrono::Duration::days(1)));
    let (base, seen) = serve(bind(), Arc::new(german_server));
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.total, last.failed), (2, 2, 0));
    assert_eq!(calls(&seen, is_vision), 0, "no image is sent again");
    assert_eq!(calls(&seen, is_translation), 2);
    assert!(
        row_in(&f.pass.db, &id(0), "de").is_none(),
        "older than the answer"
    );
    assert_eq!(
        row_in(&f.pass.db, &id(1), "de").unwrap().1.as_deref(),
        Some(DESCRIPTION_DE)
    );
    assert_eq!(row_in(&f.pass.db, &id(2), "de").unwrap().0, "ok");
    assert_eq!(
        found(&f.pass.db, "fischerboots"),
        2,
        "the German text is indexed"
    );
    // The stub maps no entry for "xtag": the English tag stays.
    assert_eq!(
        row_in(&f.pass.db, &id(1), "de").unwrap().2.as_deref(),
        Some(r#"["xtag"]"#)
    );
}

#[test]
fn german_comes_after_the_english_of_the_same_image_and_never_twice() {
    let mut f = fixture(2);
    // 0 has a stale English row, so it is in both lists.
    {
        let conn = f.pass.db.0.lock().unwrap();
        write_described(&conn, &id(0), "m", &described("old")).unwrap();
        conn.execute(
            "UPDATE image_description SET stage_version = 'description-v0' WHERE image_id = ?",
            params![id(0)],
        )
        .unwrap();
    }
    german_on(&mut f, None);
    let (base, seen) = serve(bind(), Arc::new(german_server));
    let last = wait(&start(&f, &base), |p| p.state == State::Idle);
    assert_eq!((last.done, last.total), (2, 2));
    assert_eq!(calls(&seen, is_vision), 2);
    assert_eq!(calls(&seen, is_translation), 2);
}

#[test]
fn the_kept_rate_is_the_vision_call_alone() {
    let mut e = Estimate::new(None);
    for _ in 0..10 {
        e.note_vision(1000);
        e.push(3000, 5);
    }
    assert_eq!(e.rate(), Some((1000, 10)));
    assert_eq!(
        e.seconds_left(),
        Some(15),
        "the time left is of the whole image"
    );
}

#[test]
fn the_switch_question_counts_what_is_missing_and_times_it_three_calls_over() {
    use crate::preferences::{DESCRIBE_LANGUAGE, DESCRIBE_MODEL};
    let f = fixture(5);
    let prefs = prefs_in(&f.dir);
    let ask = || crate::describe::language_info(&prefs, &f.pass.db.0.lock().unwrap()).unwrap();
    assert_eq!(ask().missing, 0, "nothing is described yet");
    {
        let conn = f.pass.db.0.lock().unwrap();
        for i in 0..4 {
            write_described(&conn, &id(i), "m", &described("x")).unwrap();
        }
        write_described_in(&conn, &id(3), "de", STAGE_VERSION_DE, "m", &described("y")).unwrap();
    }
    // 3 described images lack German; no model, so no hours.
    assert_eq!(
        ask(),
        crate::describe::LanguageInfo {
            missing: 3,
            seconds: None
        }
    );
    prefs.set(DESCRIBE_MODEL, "qwen3-vl-8b").unwrap();
    assert_eq!(ask().seconds, None, "no kept rate yet");
    keep_rate(&f.pass.db.0.lock().unwrap(), "qwen3-vl-8b", 2000, 10).unwrap();
    // 3 images x 2 s x 3 calls.
    assert_eq!(ask().seconds, Some(18));
    // The first-run question quotes the same factor once Deutsch is set.
    let first = || {
        crate::describe::first_run(&prefs, &f.pass.db.0.lock().unwrap())
            .unwrap()
            .unwrap()
    };
    assert_eq!(first().seconds, Some(2)); // one image waits (4 is undescribed): 2 s
    prefs.set(DESCRIBE_LANGUAGE, "de").unwrap();
    assert_eq!(first().seconds, Some(6));
}
