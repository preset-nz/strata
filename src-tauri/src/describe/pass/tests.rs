//! The pass against a stub model server on a local port: real HTTP through
//! the agent kit's client, real SQLite, no Tauri.

use super::*;
use crate::describe::prompt::Described;
use crate::ingest::stages::description::{write_described, write_failed, UNREADABLE};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

type Handler = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// Serves `handler`'s answer to every request, by request line, and records
/// the request lines. Reads each request whole, as agent-kit's `serve_each`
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
            let line = text.lines().next().unwrap_or_default().to_string();
            log.lock().unwrap().push(text.clone());
            let (status, body) = handler(&line);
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
            db,
            store,
            control: Arc::new(Control::default()),
            heavy: HeavyJob::default(),
            embedding_model: Arc::new(String::new),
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
        assert!(asked_for(&conn, &id(1), false).unwrap().is_some());
        assert!(asked_for(&conn, &id(4), false).unwrap().is_some());
        write_described(&conn, &id(0), "m", &described("new")).unwrap();
        assert!(asked_for(&conn, &id(0), false).unwrap().is_none());
        assert!(asked_for(&conn, &id(0), true).unwrap().is_some());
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
    Arc::get_mut(&mut f.pass).unwrap().embedding_model = Arc::new(|| "qwen3-embedding".into());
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
            "SELECT model, dims FROM description_vec WHERE image_id = ?",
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
    Arc::get_mut(&mut f.pass).unwrap().embedding_model = Arc::new(|| "qwen3-embedding".into());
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
