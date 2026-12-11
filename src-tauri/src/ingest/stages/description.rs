//! The description stage: one image's thumbnail to the describing model,
//! and its answer into `image_description`. Shaped like `palette.rs`, so
//! epic 02 can lift it with the others; the queue around it is
//! `describe::pass`.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use preset_agent_kit::client::{self, Failure, Model, Preset};
use rusqlite::{params, Connection};
use serde_json::{json, Value as Json};

use crate::db::Db;
use crate::describe::prompt::{self, Described, MAX_TOKENS, PROMPT};
use crate::search;
use crate::store::StoreRoot;

/// v2: prompt D (describe.md, Search eval, 2026-12-11). Rows from an older
/// prompt count as pending, so the pass describes them again; fields the
/// user edited are kept.
pub const STAGE_VERSION: &str = "description-v2";

/// The German row: the English description and tags, translated
/// (`describe::translate`). Its own version, so a better translation prompt
/// can mark the old rows out of date without touching the English ones.
/// v2 follows the English v2: a German row translated from an older English
/// description is out of date with it.
pub const STAGE_VERSION_DE: &str = "description-de-v2";

/// The language row the model describes in.
pub const LANGUAGE_DE: &str = "de";

/// The thumbnail sent, the one place it is set: 512 to start (handover,
/// 2026-12-11), to be measured against 1024 on a few hundred images.
pub const THUMB_SIZE: u32 = 512;

/// The model always describes in English; Deutsch is a translation of it.
pub const LANGUAGE: &str = "en";

/// The proof of concept's seed. Results are deterministic (family rule).
pub(crate) const SEED: u64 = 7;

/// Greedy sampling: temperature 0, nothing cut from the top. Not
/// `Sampling::default()`, which is 0.7.
pub(crate) const PRESET: Preset = Preset {
    temperature: 0.0,
    top_p: 1.0,
    top_k: 1,
    min_p: 0.0,
    presence_penalty: 0.0,
};

/// What a failed row says, one line for Properties.
pub const UNREADABLE: &str = "The model's answer wasn't readable";
pub(crate) const TOO_SLOW: &str = "The model took too long to answer";
const NO_THUMBNAIL: &str = "The image's thumbnail is missing";

pub struct Config {
    /// The model id as the user set it; never resolved (handover: after a
    /// Pause, and on LM Studio, `resolve` refuses a model that isn't loaded).
    pub model: String,
    /// The wall-clock budget of one request.
    pub budget: Duration,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Described,
    /// Recorded as a failed row, with the reason.
    Failed(String),
}

/// Why the stage stopped without recording anything.
#[derive(Debug)]
pub enum Stop {
    /// The server can't be reached, or refused the request. Nothing is
    /// written, so one wrong model id or a missing key doesn't fail the whole
    /// library; the pass holds and asks again.
    Server(String),
    Cancelled,
    Store(anyhow::Error),
}

impl From<anyhow::Error> for Stop {
    fn from(e: anyhow::Error) -> Self {
        Stop::Store(e)
    }
}

/// The request for one thumbnail.
pub fn request(model: &str, jpeg: &[u8]) -> Json {
    let messages = [client::user_with_image(PROMPT, "image/jpeg", jpeg)];
    let mut body = client::body(model, &messages, &Json::Null, true, MAX_TOKENS, &PRESET);
    body["seed"] = json!(SEED);
    body
}

/// Describes one image: asks, retries an unusable answer once with the same
/// body, then writes a description or a failure, never half of one. The
/// catalog is not locked while the model works.
pub fn run<M: Model>(
    model: &mut M,
    cfg: &Config,
    store: &StoreRoot,
    hash: &str,
    image_id: &str,
    db: &Db,
    cancel: &AtomicBool,
) -> Result<Outcome, Stop> {
    let Ok(jpeg) = std::fs::read(store.thumb_path(hash, THUMB_SIZE)) else {
        write_failed(&db.0.lock().unwrap(), image_id, &cfg.model, NO_THUMBNAIL)?;
        return Ok(Outcome::Failed(NO_THUMBNAIL.into()));
    };
    let body = request(&cfg.model, &jpeg);
    let mut reason = UNREADABLE;
    for _attempt in 0..2 {
        let deadline = Instant::now() + cfg.budget;
        match model.turn(&body, deadline, cancel, &mut |_| {}) {
            Ok(turn) => match prompt::parse(&turn.text, turn.finish.as_deref()) {
                Ok(described) => {
                    write_described(&db.0.lock().unwrap(), image_id, &cfg.model, &described)?;
                    return Ok(Outcome::Described);
                }
                Err(e) => {
                    eprintln!("describe: {image_id}: {e}");
                    reason = UNREADABLE;
                }
            },
            Err(Failure::Looping) => reason = UNREADABLE,
            Err(Failure::Time) => reason = TOO_SLOW,
            Err(Failure::Cancelled) => return Err(Stop::Cancelled),
            Err(Failure::Http(message) | Failure::Unreachable(message)) => {
                return Err(Stop::Server(message))
            }
            Err(_) => reason = UNREADABLE,
        }
    }
    write_failed(&db.0.lock().unwrap(), image_id, &cfg.model, reason)?;
    Ok(Outcome::Failed(reason.into()))
}

/// Stores a description and reindexes the image, in one transaction. A
/// field the user edited keeps its text; the kind is never edited.
pub fn write_described(
    conn: &Connection,
    image_id: &str,
    model: &str,
    d: &Described,
) -> Result<()> {
    write_described_in(conn, image_id, LANGUAGE, STAGE_VERSION, model, d)
}

/// `write_described` for one language's row, with that row's stage version.
pub fn write_described_in(
    conn: &Connection,
    image_id: &str,
    language: &str,
    stage_version: &str,
    model: &str,
    d: &Described,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO image_description
             (image_id, language, status, description, tags, kind, error, model, stage_version, ran_at)
         VALUES (?, ?, 'ok', ?, ?, ?, NULL, ?, ?, ?)
         ON CONFLICT(image_id, language) DO UPDATE SET
             status = 'ok',
             description = CASE WHEN description_edited = 1 THEN description ELSE excluded.description END,
             tags = CASE WHEN tags_edited = 1 THEN tags ELSE excluded.tags END,
             kind = excluded.kind,
             error = NULL,
             model = excluded.model,
             stage_version = excluded.stage_version,
             ran_at = excluded.ran_at",
        params![
            image_id,
            language,
            d.description,
            serde_json::to_string(&d.tags)?,
            d.kind,
            model,
            stage_version,
            Utc::now(),
        ],
    )?;
    search::reindex(&tx, image_id)?;
    tx.commit()?;
    Ok(())
}

/// Records why an image couldn't be described. A description that is
/// already there stays, so a failed re-run never drops an image out of
/// search.
pub fn write_failed(conn: &Connection, image_id: &str, model: &str, error: &str) -> Result<()> {
    write_failed_in(conn, image_id, LANGUAGE, STAGE_VERSION, model, error)
}

/// `write_failed` for one language's row.
pub fn write_failed_in(
    conn: &Connection,
    image_id: &str,
    language: &str,
    stage_version: &str,
    model: &str,
    error: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO image_description
             (image_id, language, status, error, model, stage_version, ran_at)
         VALUES (?, ?, 'failed', ?, ?, ?, ?)
         ON CONFLICT(image_id, language) DO UPDATE SET
             status = 'failed',
             error = excluded.error,
             model = excluded.model,
             stage_version = excluded.stage_version,
             ran_at = excluded.ran_at
         WHERE image_description.status <> 'ok'",
        params![image_id, language, error, model, stage_version, Utc::now()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_greedy_seeded_and_has_no_response_format() {
        let body = request("qwen3-vl-8b", b"jpeg");
        assert_eq!(body["temperature"], 0.0);
        assert_eq!(body["top_k"], 1);
        assert_eq!(body["seed"], 7);
        assert_eq!(body["max_tokens"], MAX_TOKENS);
        assert!(body.get("response_format").is_none());
        let url = body["messages"][0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,"));
    }
}
