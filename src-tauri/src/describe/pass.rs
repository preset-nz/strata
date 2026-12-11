//! The describing pass: a queue that sends each undescribed image to the
//! model one at a time, on its own thread, and says how far it has got.
//!
//! It holds for three reasons: the user paused it, a heavy job wants the
//! GPU, or the server isn't answering. The first two unload the model so the
//! card is free; the third asks again every minute. Held time never counts
//! towards the time left.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use preset_agent_kit::client::{self, Http, Unload};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::db::Db;
use crate::describe::vector;
use crate::ingest::stages::description::{
    self as stage, Config, Outcome, Stop, LANGUAGE, STAGE_VERSION,
};
use crate::store::StoreRoot;

/// Emitted after each image and on every change of state. Cumulative, so a
/// listener that joins late is still right (as `ingest://progress` is).
pub const PROGRESS_EVENT: &str = "describe://progress";

/// Images timed before the time left is worked out, and how often it is
/// worked out again.
pub const ESTIMATE_EVERY: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No pass: nothing left to describe, or never started.
    #[default]
    Idle,
    Running,
    /// Paused by the user.
    Paused,
    /// Holding for a heavy job.
    Waiting,
    /// The server isn't answering, or refused; asked again every minute.
    Offline,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DescribeProgress {
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub state: State,
    /// Absent until `ESTIMATE_EVERY` images are timed, unless this model has
    /// a kept rate. Rounding for display is the statusbar's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_left: Option<u64>,
    /// From a start or resume until the first answer: the model is loading.
    pub loading: bool,
    /// Paused or waiting, and the server couldn't unload the model.
    pub still_loaded: bool,
    /// Offline: the server's own sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A heavy GPU job holding the card, by name. Read between images; nothing
/// sets it until segmentation exists (describe.md, Decisions this touches).
#[derive(Clone, Default)]
pub struct HeavyJob(pub Arc<Mutex<Option<String>>>);

impl HeavyJob {
    pub fn current(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }

    /// Called by the heavy job when it takes and gives back the card.
    #[cfg_attr(not(test), allow(dead_code))] // set by the segmentation story
    pub fn set(&self, job: Option<&str>) {
        *self.0.lock().unwrap() = job.map(str::to_string);
    }
}

/// What the commands change and the pass reads.
#[derive(Default)]
struct Inner {
    /// A pass thread exists.
    running: bool,
    /// Work arrived while the pass was deciding to stop.
    kicked: bool,
    /// The user paused.
    paused: bool,
    /// Asked for by id, ahead of the library: (id, describe again).
    queue: VecDeque<(String, bool)>,
    progress: DescribeProgress,
}

#[derive(Default)]
pub struct Control {
    inner: Mutex<Inner>,
    wake: Condvar,
}

/// Whether the caller should start a pass thread.
#[must_use]
pub struct Start(pub bool);

impl Control {
    pub fn progress(&self) -> DescribeProgress {
        self.inner.lock().unwrap().progress.clone()
    }

    /// New work: wakes the running pass, or says to start one unless paused.
    pub fn kick(&self) -> Start {
        let mut inner = self.inner.lock().unwrap();
        if inner.running {
            inner.kicked = true;
            self.wake.notify_all();
            return Start(false);
        }
        if inner.paused {
            return Start(false);
        }
        inner.running = true;
        Start(true)
    }

    /// Queues images by id, ahead of the library, and resumes.
    pub fn enqueue(&self, ids: Vec<String>, again: bool) -> Start {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.queue.extend(ids.into_iter().map(|id| (id, again)));
            inner.paused = false;
        }
        self.kick()
    }

    /// Stops after the image in progress. Returns the progress to show.
    pub fn pause(&self) -> DescribeProgress {
        let mut inner = self.inner.lock().unwrap();
        inner.paused = true;
        if !inner.running {
            inner.progress.state = State::Paused;
        }
        self.wake.notify_all();
        inner.progress.clone()
    }

    pub fn resume(&self) -> Start {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.paused = false;
            if !inner.running && inner.progress.state == State::Paused {
                inner.progress.state = State::Idle;
            }
        }
        self.wake.notify_all();
        self.kick()
    }

    /// Takes a kick that arrived since the last look: new work to read.
    fn take_kicked(&self) -> bool {
        std::mem::take(&mut self.inner.lock().unwrap().kicked)
    }

    /// The end of a pass, decided in one critical section so a kick or a
    /// resume can't land between the look and the stop. `None` when work
    /// arrived and the pass goes on; else the idle progress to emit.
    fn stop_unless_kicked(&self) -> Option<DescribeProgress> {
        let mut inner = self.inner.lock().unwrap();
        if std::mem::take(&mut inner.kicked) {
            return None;
        }
        inner.running = false;
        let p = &mut inner.progress;
        p.state = State::Idle;
        p.total = p.done;
        p.loading = false;
        p.error = None;
        Some(p.clone())
    }

    fn update(&self, f: impl FnOnce(&mut DescribeProgress)) -> DescribeProgress {
        let mut inner = self.inner.lock().unwrap();
        f(&mut inner.progress);
        inner.progress.clone()
    }

    /// Waits up to `limit` for a pause, a resume or new work.
    fn nap(&self, limit: Duration) {
        let inner = self.inner.lock().unwrap();
        let _ = self.wake.wait_timeout(inner, limit).unwrap();
    }
}

/// How long the pass waits for things. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Between asks while the server isn't answering.
    pub retry: Duration,
    /// One request's budget once the model is loaded.
    pub budget: Duration,
    /// The first request after a start or resume, a model load included.
    pub load_budget: Duration,
    /// How often a hold looks at whether it is over.
    pub slice: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(60),
            budget: Duration::from_secs(120),
            load_budget: Duration::from_secs(600),
            slice: Duration::from_secs(1),
        }
    }
}

/// Everything a pass runs on.
/// The Search model as saved now, read when an image is embedded.
pub type ModelNow = Arc<dyn Fn() -> String + Send + Sync>;

pub struct Pass {
    pub db: Arc<Db>,
    pub store: StoreRoot,
    pub control: Arc<Control>,
    pub heavy: HeavyJob,
    pub timing: Timing,
    pub embedding_model: ModelNow,
}

/// An image waiting for a description.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub image_id: String,
    pub hash: String,
}

/// The library's undescribed images, oldest import first: thumbnail ready,
/// not deleted, provenance read (else an unread Draw Things image would be
/// described), no Draw Things generation, and no current description. A
/// failed row is not pending: Try Again asks for it by id.
pub fn pending(conn: &Connection) -> Result<Vec<Pending>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.content_hash
           FROM images i
           JOIN provenance_checked pc ON pc.image_id = i.id
           LEFT JOIN image_description d ON d.image_id = i.id AND d.language = ?1
          WHERE i.thumbnails_status = 'ready'
            AND i.deleted_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM generation_output go WHERE go.image_id = i.id)
            AND (d.image_id IS NULL OR (d.status = 'ok' AND d.stage_version <> ?2))
          ORDER BY i.imported_at, i.id",
    )?;
    let rows = stmt
        .query_map(params![LANGUAGE, STAGE_VERSION], |r| {
            Ok(Pending {
                image_id: r.get(0)?,
                hash: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Whether one image is still pending, by the same rules as `pending`: it
/// may have been described, deleted or read as Draw Things since the list
/// was taken.
fn still_pending(conn: &Connection, id: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*)
           FROM images i
           JOIN provenance_checked pc ON pc.image_id = i.id
           LEFT JOIN image_description d ON d.image_id = i.id AND d.language = ?1
          WHERE i.id = ?3
            AND i.thumbnails_status = 'ready'
            AND i.deleted_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM generation_output go WHERE go.image_id = i.id)
            AND (d.image_id IS NULL OR (d.status = 'ok' AND d.stage_version <> ?2))",
        params![LANGUAGE, STAGE_VERSION, id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// The images whose last run failed.
pub fn failed_ids(conn: &Connection) -> Result<Vec<String>> {
    let ids = conn
        .prepare("SELECT image_id FROM image_description WHERE language = ? AND status = 'failed'")?
        .query_map(params![LANGUAGE], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// How many of `ids` already have a current description: the ones a re-run
/// would overwrite (edited fields aside). Failed and out-of-date rows don't
/// count, since `asked_for` takes those without `again`.
pub fn described_count(conn: &Connection, ids: &[String]) -> Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT COUNT(*) FROM image_description
          WHERE image_id = ? AND language = ? AND status = 'ok' AND stage_version = ?",
    )?;
    let mut n = 0;
    for id in ids {
        n += stmt.query_row(params![id, LANGUAGE, STAGE_VERSION], |r| r.get::<_, i64>(0))? as usize;
    }
    Ok(n)
}

/// Every image the library pass would take, described or not, for
/// describing them all again.
pub fn eligible_ids(conn: &Connection) -> Result<Vec<String>> {
    let ids = conn
        .prepare(
            "SELECT i.id FROM images i
               JOIN provenance_checked pc ON pc.image_id = i.id
              WHERE i.thumbnails_status = 'ready' AND i.deleted_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM generation_output go WHERE go.image_id = i.id)
              ORDER BY i.imported_at, i.id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// An image asked for by id, if it still wants describing. Draw Things
/// images are allowed; a current description only when `again`.
fn asked_for(conn: &Connection, id: &str, again: bool) -> Result<Option<Pending>> {
    let row: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT i.content_hash, d.status, d.stage_version
               FROM images i
               LEFT JOIN image_description d ON d.image_id = i.id AND d.language = ?
              WHERE i.id = ? AND i.deleted_at IS NULL AND i.thumbnails_status = 'ready'",
            params![LANGUAGE, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(hash, status, version)| {
        let current = status.as_deref() == Some("ok") && version.as_deref() == Some(STAGE_VERSION);
        (again || !current).then(|| Pending {
            image_id: id.to_string(),
            hash,
        })
    }))
}

/// The kept median time per image of `model`, in ms.
pub fn kept_rate(conn: &Connection, model: &str) -> Result<Option<u64>> {
    let ms: Option<i64> = conn
        .query_row(
            "SELECT median_ms FROM describe_rate WHERE model = ?",
            params![model],
            |r| r.get(0),
        )
        .optional()?;
    Ok(ms.map(|ms| ms.max(0) as u64))
}

fn keep_rate(conn: &Connection, model: &str, median_ms: u64, images: usize) -> Result<()> {
    conn.execute(
        "INSERT INTO describe_rate (model, median_ms, images, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(model) DO UPDATE SET
             median_ms = excluded.median_ms, images = excluded.images, updated_at = excluded.updated_at",
        params![model, median_ms as i64, images as i64, Utc::now()],
    )?;
    Ok(())
}

/// The time left, from the median time per image of the run so far. It is
/// worked out only after every `ESTIMATE_EVERY` images and held between, so
/// the number doesn't jitter; a kept rate gives one from the start.
#[derive(Debug, Default)]
pub struct Estimate {
    durations_ms: Vec<u64>,
    seed_ms: Option<u64>,
    median_ms: Option<u64>,
    seconds_left: Option<u64>,
}

impl Estimate {
    pub fn new(seed_ms: Option<u64>) -> Self {
        Self {
            seed_ms,
            ..Self::default()
        }
    }

    /// At the start, from the kept rate if there is one.
    pub fn start(&mut self, remaining: usize) {
        if self.seconds_left.is_none() {
            self.seconds_left = self.seed_ms.map(|ms| seconds(ms, remaining));
        }
    }

    /// One image took `ms`; `remaining` are left after it.
    pub fn push(&mut self, ms: u64, remaining: usize) {
        self.durations_ms.push(ms);
        if self.durations_ms.len().is_multiple_of(ESTIMATE_EVERY) {
            let median = median(&self.durations_ms);
            self.median_ms = Some(median);
            self.seconds_left = Some(seconds(median, remaining));
        }
    }

    pub fn seconds_left(&self) -> Option<u64> {
        self.seconds_left
    }

    /// The run's median and how many images it is over, once there is one.
    pub fn rate(&self) -> Option<(u64, usize)> {
        self.median_ms.map(|m| (m, self.durations_ms.len()))
    }
}

fn seconds(ms_per_image: u64, remaining: usize) -> u64 {
    (ms_per_image * remaining as u64).div_ceil(1000)
}

pub fn median(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    match sorted.len() {
        0 => 0,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2,
    }
}

/// Why a pass is holding.
enum Hold {
    User,
    HeavyJob,
}

impl Pass {
    fn hold(&self) -> Option<Hold> {
        if self.control.inner.lock().unwrap().paused {
            return Some(Hold::User);
        }
        self.heavy.current().map(|_| Hold::HeavyJob)
    }

    /// The library's pending images, read once per run and again after a
    /// kick or a hold, never per image. `tried` keeps an image whose re-run
    /// failed from coming back in the same run.
    fn library(&self, tried: &HashSet<String>) -> Result<VecDeque<Pending>> {
        let conn = self.db.0.lock().unwrap();
        Ok(pending(&conn)?
            .into_iter()
            .filter(|p| !tried.contains(&p.image_id))
            .collect())
    }

    /// The next image, and whether it came from the queue: one asked for
    /// by id first, then the library's. Also how many are left counting it,
    /// each image once. A queued image stays at the front until it is done,
    /// so a wait for the server doesn't lose it.
    #[allow(clippy::type_complexity)]
    fn next(&self, library: &mut VecDeque<Pending>) -> Result<(Option<(Pending, bool)>, usize)> {
        let conn = self.db.0.lock().unwrap();
        let mut inner = self.control.inner.lock().unwrap();
        while let Some((id, again)) = inner.queue.front().cloned() {
            if let Some(p) = asked_for(&conn, &id, again)? {
                let queued: HashSet<&str> = inner.queue.iter().map(|(id, _)| id.as_str()).collect();
                let rest = library
                    .iter()
                    .filter(|p| !queued.contains(p.image_id.as_str()))
                    .count();
                return Ok((Some((p, true)), queued.len() + rest));
            }
            inner.queue.pop_front();
        }
        drop(inner);
        while let Some(p) = library.pop_front() {
            if still_pending(&conn, &p.image_id)? {
                return Ok((Some((p, false)), library.len() + 1));
            }
        }
        Ok((None, 0))
    }

    /// Runs until nothing is left. `settings` is read at the start and on
    /// every resume, so a model changed in Settings is used next. The caller
    /// has set `running` (through `Control::kick`); this clears it.
    pub fn run(
        &self,
        settings: impl Fn() -> Option<client::Settings>,
        emit: impl Fn(&DescribeProgress),
    ) {
        let cancel = AtomicBool::new(false);
        let finish = |emit: &dyn Fn(&DescribeProgress)| {
            let p = {
                let mut inner = self.control.inner.lock().unwrap();
                inner.running = false;
                inner.kicked = false;
                inner.progress.state = State::Idle;
                inner.progress.loading = false;
                inner.progress.error = None;
                inner.progress.clone()
            };
            emit(&p);
        };
        let Some(mut s) = settings() else {
            return finish(&emit);
        };
        let mut http = Http::new(&s);
        let mut estimate = Estimate::new(self.rate(&s.model));
        let mut tried: HashSet<String> = HashSet::new();
        let mut loading = true;
        self.control.update(|p| *p = DescribeProgress::default());
        let _ = self.control.take_kicked();
        let mut library = match self.library(&tried) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("describe: reading the queue failed: {e}");
                return finish(&emit);
            }
        };

        loop {
            // New images, or the library changed during a hold: read it again.
            let mut stale = self.control.take_kicked();
            if let Some(hold) = self.hold() {
                // Each hold unloads once, so the card is free while it lasts.
                let still_loaded = match http.unload(&s.model) {
                    Ok(Unload::Done) => false,
                    Ok(Unload::Unsupported) => true,
                    // Nothing answering holds no model.
                    Err(e) if e.starts_with("Nothing answers") => false,
                    Err(e) => {
                        eprintln!("describe: unload: {e}");
                        true
                    }
                };
                let state = match hold {
                    Hold::User => State::Paused,
                    Hold::HeavyJob => State::Waiting,
                };
                emit(&self.control.update(|p| {
                    p.state = state;
                    p.loading = false;
                    p.still_loaded = still_loaded;
                    p.error = None;
                }));
                while self.hold().is_some() {
                    self.control.nap(self.timing.slice);
                }
                match settings() {
                    Some(fresh) => s = fresh,
                    None => return finish(&emit),
                }
                http = Http::new(&s);
                loading = true;
                stale = true;
            }
            if stale {
                library = match self.library(&tried) {
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("describe: reading the queue failed: {e}");
                        return finish(&emit);
                    }
                };
                continue;
            }

            let (next, left) = match self.next(&mut library) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("describe: reading the queue failed: {e}");
                    return finish(&emit);
                }
            };
            let Some((image, queued)) = next else {
                self.keep(&s.model, &estimate);
                self.embed_pending(&http);
                match self.control.stop_unless_kicked() {
                    Some(idle) => return emit(&idle),
                    None => {
                        library = match self.library(&tried) {
                            Ok(l) => l,
                            Err(e) => {
                                eprintln!("describe: reading the queue failed: {e}");
                                return finish(&emit);
                            }
                        };
                        continue;
                    }
                }
            };
            estimate.start(left);
            emit(&self.control.update(|p| {
                p.total = p.done + left;
                p.state = State::Running;
                p.loading = loading;
                p.still_loaded = false;
                p.error = None;
                p.seconds_left = estimate.seconds_left();
            }));

            let cfg = Config {
                model: s.model.clone(),
                budget: if loading {
                    self.timing.load_budget
                } else {
                    self.timing.budget
                },
            };
            let started = Instant::now();
            let outcome = stage::run(
                &mut http,
                &cfg,
                &self.store,
                &image.hash,
                &image.image_id,
                &self.db,
                &cancel,
            );
            let failed = match outcome {
                Ok(Outcome::Described) => {
                    self.embed(&http, &image.image_id);
                    false
                }
                Ok(Outcome::Failed(_)) => true,
                Err(Stop::Server(message)) => {
                    // Asked again after the wait; the wait isn't timed.
                    if !queued {
                        library.push_front(image);
                    }
                    emit(&self.control.update(|p| {
                        p.state = State::Offline;
                        p.error = Some(message.clone());
                    }));
                    let until = Instant::now() + self.timing.retry;
                    while Instant::now() < until && self.hold().is_none() {
                        self.control.nap(self.timing.slice.min(self.timing.retry));
                    }
                    continue;
                }
                Err(Stop::Cancelled) => return finish(&emit),
                Err(Stop::Store(e)) => {
                    eprintln!("describe: {}: {e}", image.image_id);
                    return finish(&emit);
                }
            };
            tried.insert(image.image_id.clone());
            if queued {
                self.control.inner.lock().unwrap().queue.pop_front();
                // Done by id: it no longer waits in the library either.
                library.retain(|p| p.image_id != image.image_id);
            }
            loading = false;
            estimate.push(started.elapsed().as_millis() as u64, left - 1);
            if estimate
                .rate()
                .is_some_and(|(_, n)| n.is_multiple_of(ESTIMATE_EVERY))
            {
                self.keep(&s.model, &estimate);
            }
            emit(&self.control.update(|p| {
                p.done += 1;
                p.failed += usize::from(failed);
                p.total = p.done + left - 1;
                p.loading = false;
                p.seconds_left = estimate.seconds_left();
            }));
        }
    }

    /// Makes the image's vector after its description. Never fails the
    /// description: an image without one is caught up by `embed_pending`.
    fn embed(&self, http: &Http, image_id: &str) {
        let model = (self.embedding_model)();
        if model.is_empty() {
            return;
        }
        if let Err(e) = vector::embed_image(&self.db, http, &model, image_id) {
            eprintln!("describe: embedding {image_id} failed: {e}");
        }
    }

    /// Catches up the images that have no vector yet: a Search model set
    /// late, or a server that was down when they were described.
    fn embed_pending(&self, http: &Http) {
        let model = (self.embedding_model)();
        if model.is_empty() {
            return;
        }
        if let Err(e) = vector::embed_pending(&self.db, http, &model) {
            eprintln!("describe: embedding the rest failed: {e}");
        }
    }

    fn rate(&self, model: &str) -> Option<u64> {
        kept_rate(&self.db.0.lock().unwrap(), model).unwrap_or_else(|e| {
            eprintln!("describe: reading the kept rate failed: {e}");
            None
        })
    }

    /// Keeps the run's median for this model, so the next run and the
    /// first-run question can name the hours.
    fn keep(&self, model: &str, estimate: &Estimate) {
        if let Some((median, images)) = estimate.rate() {
            if let Err(e) = keep_rate(&self.db.0.lock().unwrap(), model, median, images) {
                eprintln!("describe: keeping the rate failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
