//! Search by meaning: one vector per image and embedding model, made from its
//! description and tags, and nearest-neighbour lookup.
//!
//! The model is a row (`embedding_model`: name, server, width, kind), and each
//! vector points at it (`description_vec.model_id`, a foreign key that
//! cascades). Every model has its own `sqlite-vec` `vec0` table,
//! `description_vec_m<id>`, because a `vec0` column has a fixed width. A new
//! Search model therefore embeds beside the old one: search keeps using the
//! model that serves it (`serving`) until the new one covers every described
//! image, and only then are the other models dropped (`settle`). The `kind`
//! column leaves room for models of another kind, such as a reranker.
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

/// Below this cosine similarity (above `1 - floor` cosine distance) an image
/// doesn't match the meaning of the query, for a Search model with no
/// measured cutoff of its own (`query_style`).
pub const MEANING_FLOOR: f32 = 0.5;

/// How a search is embedded for a Search model, and the cutoff measured
/// with it. Descriptions are always embedded plain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QueryStyle {
    pub prefix: &'static str,
    pub floor: f32,
}

/// Qwen3-Embedding is trained to take a search behind a one-line
/// instruction. With it, right and wrong separate best near 0.4; at 0.5
/// half the right images were cut (describe.md, Search eval, 2026-12-11).
const QWEN3_QUERY: QueryStyle = QueryStyle {
    prefix: "Instruct: Given a search query, retrieve image descriptions that match it\nQuery: ",
    floor: 0.4,
};

pub fn query_style(model: &str) -> QueryStyle {
    if model.to_lowercase().contains("qwen3-embedding") {
        QWEN3_QUERY
    } else {
        QueryStyle {
            prefix: "",
            floor: MEANING_FLOOR,
        }
    }
}

/// At most this many meaning-only hits join a result: the nearest ones.
pub const MEANING_CAP: usize = 50;

/// Texts sent to the server in one request when catching up.
const BATCH: usize = 16;

/// How long a search waits for the query's vector before it runs on words
/// alone.
pub const QUERY_BUDGET: Duration = Duration::from_secs(2);

/// Query vectors kept for the session.
const CACHE_SIZE: usize = 64;

/// The `embedding_model.kind` of a model that turns texts into vectors.
pub const KIND_EMBEDDING: &str = "embedding";

/// A model as the user set it: its id on the server, and the server's base
/// URL. An empty name means no model is set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelRef {
    pub name: String,
    pub server: String,
}

impl ModelRef {
    pub fn new(name: impl Into<String>, server: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            server: server.into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_empty()
    }
}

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

/// The `vec0` table of a model's vectors.
pub fn model_table(model_id: i64) -> String {
    format!("description_vec_m{model_id}")
}

/// The table of migration 11, one per width. Only the migrations use it.
fn width_table(dims: i64) -> String {
    format!("description_vec_{dims}")
}

fn create_vec_table(conn: &Connection, table: &str, dims: i64) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE IF NOT EXISTS {table} USING vec0(
             image_id TEXT PRIMARY KEY,
             embedding float[{dims}] distance_metric=cosine
         )"
    ))?;
    Ok(())
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?)",
        params![table],
        |r| r.get(0),
    )?)
}

/// The id of the row for `model`. A row that migration 12 made from a
/// version-11 catalog has no server (the migration can't read the
/// preferences); the first lookup with a server claims it.
pub fn find_model(conn: &Connection, model: &ModelRef) -> Result<Option<i64>> {
    let find = |server: &str| -> Result<Option<i64>> {
        Ok(conn
            .query_row(
                "SELECT id FROM embedding_model WHERE kind = ? AND name = ? AND server = ?",
                params![KIND_EMBEDDING, model.name, server],
                |r| r.get(0),
            )
            .optional()?)
    };
    if let Some(id) = find(&model.server)? {
        return Ok(Some(id));
    }
    if model.server.is_empty() {
        return Ok(None);
    }
    let Some(id) = find("")? else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE embedding_model SET server = ? WHERE id = ?",
        params![model.server, id],
    )?;
    Ok(Some(id))
}

/// The row for `model`, made with its `vec0` table when it's new. The width
/// is known only from a first vector, which is why the row waits for one. If
/// the server now answers with another width under the same name, the
/// vectors it made are no longer comparable: they are dropped and the model
/// starts again at the new width.
fn ensure_model(conn: &Connection, model: &ModelRef, dims: i64) -> Result<i64> {
    if let Some(id) = find_model(conn, model)? {
        let have: i64 = conn.query_row(
            "SELECT dims FROM embedding_model WHERE id = ?",
            params![id],
            |r| r.get(0),
        )?;
        let table = model_table(id);
        if have != dims {
            conn.execute_batch(&format!("DROP TABLE IF EXISTS {table}"))?;
            conn.execute(
                "DELETE FROM description_vec WHERE model_id = ?",
                params![id],
            )?;
            conn.execute(
                "UPDATE embedding_model SET dims = ? WHERE id = ?",
                params![dims, id],
            )?;
        }
        create_vec_table(conn, &table, dims)?;
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO embedding_model (kind, name, server, dims, created_at) VALUES (?, ?, ?, ?, ?)",
        params![KIND_EMBEDDING, model.name, model.server, dims, Utc::now()],
    )?;
    let id = conn.last_insert_rowid();
    create_vec_table(conn, &model_table(id), dims)?;
    Ok(id)
}

/// Deletes a model: its `vec0` table, then its row, which takes its
/// `description_vec` rows with it (`ON DELETE CASCADE`).
pub fn drop_model(conn: &Connection, model_id: i64) -> Result<()> {
    conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", model_table(model_id)))?;
    conn.execute(
        "DELETE FROM embedding_model WHERE id = ?",
        params![model_id],
    )?;
    Ok(())
}

/// Forgets an image's vectors, from every model.
pub fn remove(conn: &Connection, image_id: &str) -> Result<()> {
    let models: Vec<i64> = conn
        .prepare("SELECT model_id FROM description_vec WHERE image_id = ?")?
        .query_map(params![image_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in models {
        let table = model_table(id);
        if table_exists(conn, &table)? {
            conn.execute(
                &format!("DELETE FROM {table} WHERE image_id = ?"),
                params![image_id],
            )?;
        }
    }
    conn.execute(
        "DELETE FROM description_vec WHERE image_id = ?",
        params![image_id],
    )?;
    Ok(())
}

/// Migration 12: gives each (model, width) of version 11 a row, moves its
/// vectors into the model's own `vec0` table and drops the per-width tables.
/// The server is empty (`find_model` claims it later). A model name seen at
/// two widths keeps the width with more vectors; the rest are embedded again.
pub fn move_to_models(conn: &Connection) -> Result<()> {
    let groups: Vec<(String, i64)> = conn
        .prepare(
            "SELECT model, dims FROM description_vec_v11
              GROUP BY model, dims ORDER BY model, COUNT(*) DESC, dims",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut seen = std::collections::HashSet::new();
    for (name, dims) in groups {
        if !seen.insert(name.clone()) {
            continue;
        }
        conn.execute(
            "INSERT INTO embedding_model (kind, name, server, dims, created_at) VALUES (?, ?, '', ?, ?)",
            params![KIND_EMBEDDING, name, dims, Utc::now()],
        )?;
        let id = conn.last_insert_rowid();
        let table = model_table(id);
        create_vec_table(conn, &table, dims)?;
        if table_exists(conn, &width_table(dims))? {
            conn.execute(
                &format!(
                    "INSERT INTO {table} (image_id, embedding)
                     SELECT v.image_id, v.embedding FROM {} v
                       JOIN description_vec_v11 o ON o.image_id = v.image_id
                      WHERE o.model = ? AND o.dims = ?",
                    width_table(dims)
                ),
                params![name, dims],
            )?;
        }
        conn.execute(
            &format!(
                "INSERT INTO description_vec (image_id, model_id, embedded_at)
                 SELECT image_id, ?, embedded_at FROM description_vec_v11
                  WHERE model = ? AND dims = ? AND image_id IN (SELECT image_id FROM {table})"
            ),
            params![id, name, dims],
        )?;
    }
    let old: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB 'description_vec_[0-9]*'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for name in old {
        if name["description_vec_".len()..]
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            conn.execute_batch(&format!("DROP TABLE {name}"))?;
        }
    }
    conn.execute_batch("DROP TABLE description_vec_v11")?;
    Ok(())
}

/// Keeps `vector` as `model`'s vector for the image, replacing an earlier one.
fn store(conn: &Connection, image_id: &str, model: &ModelRef, vector: &[f32]) -> Result<i64> {
    let id = ensure_model(conn, model, vector.len() as i64)?;
    conn.execute(
        &format!("DELETE FROM {} WHERE image_id = ?", model_table(id)),
        params![image_id],
    )?;
    conn.execute(
        &format!(
            "INSERT INTO {} (image_id, embedding) VALUES (?, ?)",
            model_table(id)
        ),
        params![image_id, to_blob(vector)],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO description_vec (image_id, model_id, embedded_at) VALUES (?, ?, ?)",
        params![image_id, id, Utc::now()],
    )?;
    Ok(id)
}

/// Embeds one image's text and keeps the vector, replacing any earlier one
/// from the same model. The embedding runs with no lock held. An image with
/// no description loses its vectors.
pub fn embed_image(
    db: &Db,
    embedder: &dyn Embedder,
    model: &ModelRef,
    image_id: &str,
) -> Result<()> {
    let text = embedding_text(&db.0.lock().unwrap(), image_id)?;
    let Some(text) = text else {
        return remove(&db.0.lock().unwrap(), image_id);
    };
    let vectors = embedder
        .embed(&model.name, &[&text])
        .map_err(anyhow::Error::msg)?;
    let Some(vector) = vectors.first() else {
        anyhow::bail!("the server returned no vector");
    };
    let conn = db.0.lock().unwrap();
    store(&conn, image_id, model, vector)?;
    settle(&conn, model)?;
    Ok(())
}

/// The described images with no vector from `model`.
pub fn pending(conn: &Connection, model: &ModelRef) -> Result<Vec<String>> {
    let id = find_model(conn, model)?.unwrap_or(-1);
    // An image whose description and tags are both empty has nothing to
    // embed, so it never counts as waiting (`embedding_text`).
    let mut stmt = conn.prepare(
        "SELECT DISTINCT d.image_id FROM image_description d
          WHERE d.status = 'ok'
            AND (trim(COALESCE(d.description, '')) <> ''
                 OR json_array_length(COALESCE(d.tags, '[]')) > 0)
            AND NOT EXISTS (SELECT 1 FROM description_vec v
                             WHERE v.image_id = d.image_id AND v.model_id = ?)
          ORDER BY d.image_id",
    )?;
    let ids = stmt
        .query_map(params![id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// The model whose vectors answer a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Serving {
    pub id: i64,
    pub name: String,
    pub server: String,
    pub dims: i64,
}

impl Serving {
    fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            server: r.get(2)?,
            dims: r.get(3)?,
        })
    }
}

/// Which model search uses while `wanted` is the Search model. Once `wanted`
/// covers every described image, it is `wanted`. Until then, the model that
/// has the most vectors besides it, so changing the Search model never
/// switches search off. With no other model, a `wanted` that is still being
/// filled serves with what it has. `None` when nothing is embedded.
pub fn serving(conn: &Connection, wanted: &ModelRef) -> Result<Option<Serving>> {
    let wanted_id = find_model(conn, wanted)?;
    let row = |id: i64| -> Result<Serving> {
        Ok(conn.query_row(
            "SELECT id, name, server, dims FROM embedding_model WHERE id = ?",
            params![id],
            Serving::from_row,
        )?)
    };
    if let Some(id) = wanted_id {
        if pending(conn, wanted)?.is_empty() {
            return Ok(Some(row(id)?));
        }
    }
    let other = conn
        .query_row(
            "SELECT m.id, m.name, m.server, m.dims FROM embedding_model m
               JOIN description_vec v ON v.model_id = m.id
              WHERE m.kind = ? AND m.id IS NOT ?
              GROUP BY m.id ORDER BY COUNT(*) DESC, m.id LIMIT 1",
            params![KIND_EMBEDDING, wanted_id],
            Serving::from_row,
        )
        .optional()?;
    match (other, wanted_id) {
        (Some(o), _) => Ok(Some(o)),
        (None, Some(id)) => Ok(Some(row(id)?)),
        (None, None) => Ok(None),
    }
}

/// The switch: when `model` covers every described image, the other
/// embedding models go (their tables, rows and vectors). Returns how many.
pub fn settle(conn: &Connection, model: &ModelRef) -> Result<usize> {
    let Some(id) = find_model(conn, model)? else {
        return Ok(0);
    };
    if !pending(conn, model)?.is_empty() {
        return Ok(0);
    }
    let others: Vec<i64> = conn
        .prepare("SELECT id FROM embedding_model WHERE kind = ? AND id <> ?")?
        .query_map(params![KIND_EMBEDDING, id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for other in &others {
        drop_model(conn, *other)?;
    }
    Ok(others.len())
}

/// Makes every missing vector, in batches, then settles the switch. Stops at
/// the first server error and says how many it made; the rest wait for the
/// next call.
pub fn embed_pending(db: &Db, embedder: &dyn Embedder, model: &ModelRef) -> Result<usize, String> {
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
        let vectors = embedder.embed(&model.name, &inputs)?;
        if vectors.len() != texts.len() {
            return Err("the server returned the wrong number of vectors".into());
        }
        let conn = db.0.lock().unwrap();
        for ((id, _), vector) in texts.iter().zip(&vectors) {
            store(&conn, id, model, vector).map_err(|e| e.to_string())?;
            made += 1;
        }
    }
    settle(&db.0.lock().unwrap(), model).map_err(|e| e.to_string())?;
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

/// The images whose vector from the model `model_id` is nearest `query` and
/// at least `floor` similar (cosine), that also pass `filters`, nearest first,
/// at most `cap`. The filters apply before the cap, so a narrowed library
/// still gets its fifty nearest.
///
/// `vec0`'s own k-nearest query is limited to 4096 neighbours and filters
/// after picking them, so this scans the `vec0` table with
/// `vec_distance_cosine` instead and lets SQLite filter, sort and limit.
pub fn nearest(
    conn: &Connection,
    model_id: i64,
    query: &[f32],
    floor: f32,
    cap: usize,
    filters: Filters,
) -> Result<Vec<(String, f32)>> {
    let dims: Option<i64> = conn
        .query_row(
            "SELECT dims FROM embedding_model WHERE id = ?",
            params![model_id],
            |r| r.get(0),
        )
        .optional()?;
    if query.is_empty() || dims != Some(query.len() as i64) {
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
           JOIN description_vec d ON d.image_id = i.id AND d.model_id = ?
           JOIN {} v ON v.image_id = i.id{}{joiner} dist <= ?
          ORDER BY dist, i.id LIMIT ?",
        model_table(model_id),
        filters.where_sql,
    );
    let mut bound: Vec<Value> = vec![Value::Blob(to_blob(query)), Value::Integer(model_id)];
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

/// The query vectors of this session, by model id and typed text.
#[derive(Default)]
pub struct QueryCache(Mutex<HashMap<(i64, String), Vec<f32>>>);

impl QueryCache {
    fn get(&self, model_id: i64, text: &str) -> Option<Vec<f32>> {
        self.0
            .lock()
            .unwrap()
            .get(&(model_id, text.to_string()))
            .cloned()
    }

    fn put(&self, model_id: i64, text: &str, vector: Vec<f32>) {
        let mut map = self.0.lock().unwrap();
        if map.len() >= CACHE_SIZE {
            map.clear();
        }
        map.insert((model_id, text.to_string()), vector);
    }
}

/// The vector for a typed query: from the cache, else from the server within
/// `budget`. `None` on any error or a late answer, so search falls back to
/// words without a word said. A late answer still lands in the cache, so the
/// next search of the same text has it (a model that was still loading).
pub fn query_vector(
    cache: &Arc<QueryCache>,
    embedder: Arc<dyn Embedder + Send + Sync>,
    model_id: i64,
    model: &str,
    text: &str,
    budget: Duration,
) -> Option<Vec<f32>> {
    if let Some(v) = cache.get(model_id, text) {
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
            cache.put(model_id, &text, v.clone());
        }
        let _ = tx.send(vector);
    });
    rx.recv_timeout(budget).ok().flatten()
}

#[cfg(test)]
mod tests;
