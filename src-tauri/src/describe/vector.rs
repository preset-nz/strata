//! Search by meaning: one vector per image, made from its description and
//! tags by the user's embedding model, and nearest-neighbour lookup.
//!
//! The vectors live in `sqlite-vec` `vec0` tables keyed by image id, one table
//! per dimension count (`description_vec_<dims>`: a `vec0` column has a fixed
//! width, and a new Search model can change it). `description_vec` is the
//! side table that records, per image, the model that made the vector and its
//! dimensions. A vector made by another model than the one set now is stale:
//! search stays on words until `embed_pending` has made them again.
//!
//! The nearest-neighbour query runs in SQL, joined with the library filters,
//! so the cap applies to the filtered images (`nearest`).

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use preset_agent_kit::client::Http;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::db::Db;

/// Below this cosine similarity (above `1 - MEANING_FLOOR` cosine distance) an
/// image doesn't match the meaning of the query. A starting value, to be
/// tuned on real photos with the recommended embedder (handover, 2026-12-11).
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

fn table(dims: i64) -> String {
    format!("description_vec_{dims}")
}

fn table_exists(conn: &Connection, dims: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?)",
        params![table(dims)],
        |r| r.get(0),
    )?)
}

/// Creates the `vec0` table for vectors of `dims` numbers, if it isn't there.
fn ensure_table(conn: &Connection, dims: i64) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE IF NOT EXISTS {} USING vec0(
             image_id TEXT PRIMARY KEY,
             embedding float[{dims}] distance_metric=cosine
         )",
        table(dims)
    ))?;
    Ok(())
}

/// Forgets an image's vector and its record.
pub fn remove(conn: &Connection, image_id: &str) -> Result<()> {
    let dims: Option<i64> = conn
        .query_row(
            "SELECT dims FROM description_vec WHERE image_id = ?",
            params![image_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(dims) = dims {
        if table_exists(conn, dims)? {
            conn.execute(
                &format!("DELETE FROM {} WHERE image_id = ?", table(dims)),
                params![image_id],
            )?;
        }
        conn.execute(
            "DELETE FROM description_vec WHERE image_id = ?",
            params![image_id],
        )?;
    }
    Ok(())
}

/// Migration 11: copies the BLOB vectors of migration 9 into `vec0` tables
/// and drops the old table. A vector whose length doesn't match its recorded
/// dimensions is dropped with its record, so the image is embedded again.
pub fn move_blobs(conn: &Connection) -> Result<()> {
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
        ensure_table(conn, dims)?;
        conn.execute(
            &format!(
                "INSERT INTO {} (image_id, embedding)
                 SELECT b.image_id, b.embedding FROM description_vec_blob b
                   JOIN description_vec d ON d.image_id = b.image_id
                  WHERE d.dims = ?",
                table(dims)
            ),
            params![dims],
        )?;
    }
    conn.execute_batch("DROP TABLE description_vec_blob")?;
    Ok(())
}

fn store(conn: &Connection, image_id: &str, model: &str, vector: &[f32]) -> Result<()> {
    let dims = vector.len() as i64;
    remove(conn, image_id)?;
    ensure_table(conn, dims)?;
    conn.execute(
        &format!(
            "INSERT INTO {} (image_id, embedding) VALUES (?, ?)",
            table(dims)
        ),
        params![image_id, to_blob(vector)],
    )?;
    conn.execute(
        "INSERT INTO description_vec (image_id, model, dims, embedded_at) VALUES (?, ?, ?, ?)",
        params![image_id, model, dims, Utc::now()],
    )?;
    Ok(())
}

/// Embeds one image's text and keeps the vector, replacing any earlier one.
/// The embedding runs with no lock held. An image with no description loses
/// its vector.
pub fn embed_image(db: &Db, embedder: &dyn Embedder, model: &str, image_id: &str) -> Result<()> {
    let text = embedding_text(&db.0.lock().unwrap(), image_id)?;
    let Some(text) = text else {
        return remove(&db.0.lock().unwrap(), image_id);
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

/// The library filters a meaning search is held to: the `WHERE` clause
/// `build_where` made over `images i`, with its bound values. Empty for no
/// filter.
#[derive(Clone, Copy)]
pub struct Filters<'a> {
    pub where_sql: &'a str,
    pub bound: &'a [Value],
}

#[cfg(test)]
impl Filters<'_> {
    pub const NONE: Filters<'static> = Filters {
        where_sql: "",
        bound: &[],
    };
}

/// The images whose vector from `model` is nearest `query` and at least
/// `floor` similar (cosine), that also pass `filters`, nearest first, at most
/// `cap`. The filters apply before the cap, so a narrowed library still gets
/// its fifty nearest.
///
/// `vec0`'s own k-nearest query is limited to 4096 neighbours and filters
/// after picking them, so this scans the `vec0` table with
/// `vec_distance_cosine` instead and lets SQLite filter, sort and limit.
pub fn nearest(
    conn: &Connection,
    model: &str,
    query: &[f32],
    floor: f32,
    cap: usize,
    filters: Filters,
) -> Result<Vec<(String, f32)>> {
    let dims = query.len() as i64;
    if dims == 0 || !table_exists(conn, dims)? {
        return Ok(Vec::new());
    }
    let joiner = if filters.where_sql.is_empty() {
        " WHERE"
    } else {
        " AND"
    };
    let sql = format!(
        "SELECT i.id, vec_distance_cosine(v.embedding, ?) AS dist
           FROM images i
           JOIN description_vec d ON d.image_id = i.id AND d.model = ? AND d.dims = {dims}
           JOIN {} v ON v.image_id = i.id{}{joiner} dist <= ?
          ORDER BY dist, i.id LIMIT ?",
        table(dims),
        filters.where_sql,
    );
    let mut bound: Vec<Value> = vec![Value::Blob(to_blob(query)), Value::Text(model.to_string())];
    bound.extend(filters.bound.iter().cloned());
    bound.push(Value::Real(f64::from(1.0 - floor)));
    bound.push(Value::Integer(cap as i64));
    let mut stmt = conn.prepare(&sql)?;
    let hits = stmt
        .query_map(params_from_iter(bound.iter()), |r| {
            Ok((r.get::<_, String>(0)?, 1.0 - r.get::<_, f64>(1)? as f32))
        })?
        .collect::<rusqlite::Result<_>>()?;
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
