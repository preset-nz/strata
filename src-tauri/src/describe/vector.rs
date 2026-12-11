//! Search by meaning: one vector per image, made from its description and
//! tags by the user's embedding model, and nearest-neighbour lookup.
//!
//! Vectors are little-endian `f32` BLOBs in `description_vec` (migration 9),
//! each with the model that made it, and the lookup is a cosine scan in
//! Rust: at about 10k images that is a few milliseconds of arithmetic, and
//! it keeps a C extension out of the build (no `sqlite-vec`). A vector made
//! by another model than the one set now is stale: search stays on words
//! until `embed_pending` has made them again.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use preset_agent_kit::client::Http;
use rusqlite::{params, Connection};

use crate::db::Db;

/// Below this cosine similarity an image doesn't match the meaning of the
/// query. A starting value, to be tuned on real photos with the recommended
/// embedder (handover, 2026-12-11).
pub const MEANING_FLOOR: f32 = 0.5;

/// At most this many meaning-only hits join a result: the nearest ones.
pub const MEANING_CAP: usize = 50;

/// Texts sent to the server in one request when catching up.
const BATCH: usize = 16;

/// How long a search waits for the query's vector before it runs on words
/// alone.
pub const QUERY_BUDGET: Duration = Duration::from_secs(2);

/// Query vectors kept for the session.
const CACHE_SIZE: usize = 64;

/// Whatever turns texts into vectors; the agent kit's client in the app, a
/// script in tests.
pub trait Embedder {
    fn embed(&self, model: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, String>;
}

impl Embedder for Http {
    fn embed(&self, model: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        Http::embed(self, model, texts)
    }
}

/// What is embedded for an image: the description and tags of each of its
/// `ok` rows, joined. `None` when it has none.
pub fn embedding_text(conn: &Connection, image_id: &str) -> Result<Option<String>> {
    let text: Option<String> = conn.query_row(
        "SELECT group_concat(
                    trim(COALESCE(d.description, '') || ' ' ||
                         COALESCE((SELECT group_concat(t.value, ' ') FROM json_each(d.tags) t), '')),
                    ' ')
           FROM image_description d
          WHERE d.image_id = ? AND d.status = 'ok'",
        params![image_id],
        |r| r.get(0),
    )?;
    Ok(text.filter(|t| !t.trim().is_empty()))
}

fn to_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn from_blob(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn store(conn: &Connection, image_id: &str, model: &str, vector: &[f32]) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO description_vec (image_id, model, dims, embedding, embedded_at)
         VALUES (?, ?, ?, ?, ?)",
        params![
            image_id,
            model,
            vector.len() as i64,
            to_blob(vector),
            Utc::now()
        ],
    )?;
    Ok(())
}

/// Embeds one image's text and keeps the vector, replacing any earlier one.
/// The embedding runs with no lock held. An image with no description loses
/// its vector.
pub fn embed_image(db: &Db, embedder: &dyn Embedder, model: &str, image_id: &str) -> Result<()> {
    let text = embedding_text(&db.0.lock().unwrap(), image_id)?;
    let Some(text) = text else {
        db.0.lock().unwrap().execute(
            "DELETE FROM description_vec WHERE image_id = ?",
            params![image_id],
        )?;
        return Ok(());
    };
    let vectors = embedder
        .embed(model, &[&text])
        .map_err(anyhow::Error::msg)?;
    let Some(vector) = vectors.first() else {
        anyhow::bail!("the server returned no vector");
    };
    store(&db.0.lock().unwrap(), image_id, model, vector)
}

/// The described images with no vector from `model`: missing, or made by
/// another model.
pub fn pending(conn: &Connection, model: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT d.image_id FROM image_description d
          WHERE d.status = 'ok'
            AND NOT EXISTS (SELECT 1 FROM description_vec v
                             WHERE v.image_id = d.image_id AND v.model = ?)
          ORDER BY d.image_id",
    )?;
    let ids = stmt
        .query_map(params![model], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// Whether some vectors were made by another model than `model`. Search
/// then stays on words until they are made again.
pub fn stale(conn: &Connection, model: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM description_vec WHERE model <> ?)",
        params![model],
        |r| r.get(0),
    )?)
}

/// Makes every missing or stale vector, in batches. Stops at the first
/// server error and says how many it made; the rest wait for the next call.
pub fn embed_pending(db: &Db, embedder: &dyn Embedder, model: &str) -> Result<usize, String> {
    let ids = pending(&db.0.lock().unwrap(), model).map_err(|e| e.to_string())?;
    let mut made = 0;
    for batch in ids.chunks(BATCH) {
        let mut texts: Vec<(&String, String)> = Vec::new();
        for id in batch {
            if let Some(t) = embedding_text(&db.0.lock().unwrap(), id).map_err(|e| e.to_string())? {
                texts.push((id, t));
            }
        }
        let inputs: Vec<&str> = texts.iter().map(|(_, t)| t.as_str()).collect();
        let vectors = embedder.embed(model, &inputs)?;
        if vectors.len() != texts.len() {
            return Err("the server returned the wrong number of vectors".into());
        }
        let conn = db.0.lock().unwrap();
        for ((id, _), vector) in texts.iter().zip(&vectors) {
            store(&conn, id, model, vector).map_err(|e| e.to_string())?;
            made += 1;
        }
    }
    Ok(made)
}

/// Cosine similarity; 0 for vectors of different length or no length.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// The images whose vector from `model` is nearest `query` and at least
/// `floor` similar, nearest first, at most `cap`.
pub fn nearest(
    conn: &Connection,
    model: &str,
    query: &[f32],
    floor: f32,
    cap: usize,
) -> Result<Vec<(String, f32)>> {
    let mut stmt =
        conn.prepare("SELECT image_id, embedding FROM description_vec WHERE model = ?")?;
    let mut hits: Vec<(String, f32)> = Vec::new();
    let mut rows = stmt.query(params![model])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let blob: Vec<u8> = row.get(1)?;
        let score = cosine(query, &from_blob(&blob));
        if score >= floor {
            hits.push((id, score));
        }
    }
    hits.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hits.truncate(cap);
    Ok(hits)
}

/// The query vectors of this session, by model and typed text.
#[derive(Default)]
pub struct QueryCache(Mutex<HashMap<(String, String), Vec<f32>>>);

impl QueryCache {
    fn get(&self, model: &str, text: &str) -> Option<Vec<f32>> {
        self.0
            .lock()
            .unwrap()
            .get(&(model.to_string(), text.to_string()))
            .cloned()
    }

    fn put(&self, model: &str, text: &str, vector: Vec<f32>) {
        let mut map = self.0.lock().unwrap();
        if map.len() >= CACHE_SIZE {
            map.clear();
        }
        map.insert((model.to_string(), text.to_string()), vector);
    }
}

/// The vector for a typed query: from the cache, else from the server within
/// `budget`. `None` on any error or a late answer, so search falls back to
/// words without a word said. A late answer still lands in the cache, so the
/// next search of the same text has it (a model that was still loading).
pub fn query_vector(
    cache: &Arc<QueryCache>,
    embedder: Arc<dyn Embedder + Send + Sync>,
    model: &str,
    text: &str,
    budget: Duration,
) -> Option<Vec<f32>> {
    if let Some(v) = cache.get(model, text) {
        return Some(v);
    }
    let (tx, rx) = mpsc::channel();
    let (cache, model, text) = (cache.clone(), model.to_string(), text.to_string());
    std::thread::spawn(move || {
        let vector = embedder
            .embed(&model, &[&text])
            .ok()
            .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)));
        if let Some(v) = &vector {
            cache.put(&model, &text, v.clone());
        }
        let _ = tx.send(vector);
    });
    rx.recv_timeout(budget).ok().flatten()
}

#[cfg(test)]
mod tests;
