//! Pixel duplicates waiting for a decision: images whose picture is already in
//! the library under other bytes (`ingest::pixels` hashes it).
//!
//! Waiting is worked out, not stored. Of the images that share a picture and
//! aren't in the Trash, the oldest import is the reference and every later one
//! waits, unless the person said "keep both" for it. So:
//! - trashing or purging the reference makes the next oldest the reference;
//! - restoring it puts it back, and the later ones wait against it again;
//! - an image kept stays settled, and a newer copy of it still waits;
//! - "keep both" lasts through Trash and restore until it is cleared.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::history::Step;

/// True for a row `i` of `images` that is waiting. The `+` keeps SQLite on the
/// pixel hash index rather than the one on `deleted_at`.
const WAITING: &str = "i.deleted_at IS NULL AND i.pixel_kept_at IS NULL \
     AND i.pixel_hash IS NOT NULL AND EXISTS (\
     SELECT 1 FROM images older WHERE older.pixel_hash = i.pixel_hash AND +older.deleted_at IS NULL \
     AND (older.imported_at, older.id) < (i.imported_at, i.id))";

/// Narrows a list's WHERE clause (over `images i`) to the waiting images.
pub fn filter(where_sql: String, waiting_only: bool) -> String {
    match (waiting_only, where_sql.is_empty()) {
        (false, _) => where_sql,
        (true, true) => format!(" WHERE {WAITING}"),
        (true, false) => format!("{where_sql} AND {WAITING}"),
    }
}

pub fn count(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        &format!("SELECT COUNT(*) FROM images i WHERE {WAITING}"),
        [],
        |r| r.get(0),
    )?)
}

/// Sets or clears "keep both", returning the ids that changed.
pub fn set_keep_both(conn: &Connection, ids: &[String], keep: bool) -> Result<Vec<String>> {
    let sql = if keep {
        "UPDATE images SET pixel_kept_at = ?2 \
          WHERE id = ?1 AND pixel_kept_at IS NULL AND pixel_hash IS NOT NULL"
    } else {
        "UPDATE images SET pixel_kept_at = ?2 WHERE id = ?1 AND pixel_kept_at IS NOT NULL"
    };
    let at = keep.then(Utc::now);
    let tx = conn.unchecked_transaction()?;
    let mut changed = Vec::new();
    for id in ids {
        if tx.execute(sql, params![id, at])? > 0 {
            changed.push(id.clone());
        }
    }
    tx.commit()?;
    Ok(changed)
}

/// "Keep Both" as one undo step, with the ids it settled; no step when none.
pub fn keep_both_step(conn: &Connection, ids: &[String]) -> Result<(Vec<String>, Option<Step>)> {
    let changed = set_keep_both(conn, ids, true)?;
    if changed.is_empty() {
        return Ok((changed, None));
    }
    let (undo, redo) = (changed.clone(), changed.clone());
    let step = Step {
        label: "Keep Both".into(),
        undo: Box::new(move |conn| set_keep_both(conn, &undo, false).map(drop)),
        redo: Box::new(move |conn| set_keep_both(conn, &redo, true).map(drop)),
    };
    Ok((changed, Some(step)))
}

/// Moves a waiting image to the Trash, as one undo step. `None`, and nothing
/// moved, when it isn't waiting.
pub fn trash_step(conn: &Connection, id: &str) -> Result<Option<Step>> {
    if review(conn, id)?.is_none() {
        return Ok(None);
    }
    let ids = vec![id.to_string()];
    crate::soft_delete(conn, &ids)?;
    let (undo, redo) = (ids.clone(), ids);
    Ok(Some(Step {
        label: "Move Duplicate to Trash".into(),
        undo: Box::new(move |conn| Ok(crate::restore(conn, &undo).map(drop)?)),
        redo: Box::new(move |conn| Ok(crate::soft_delete(conn, &redo).map(drop)?)),
    }))
}

/// One fact about both images: the reference's and the waiting one's.
#[derive(Debug, PartialEq, Serialize)]
pub struct Pair<T> {
    pub other: T,
    pub this: T,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Difference {
    pub name: String,
    /// `None` when that image has no such setting.
    pub other: Option<String>,
    pub this: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Review {
    pub other_id: String,
    pub other_title: String,
    /// The generation settings that differ; empty when none do.
    pub settings: Vec<Difference>,
    pub filename: Pair<String>,
    pub byte_size: Pair<i64>,
    /// RFC 3339.
    pub imported_at: Pair<String>,
}

struct Side {
    filename: String,
    byte_size: i64,
    imported_at: String,
    title: String,
    settings: Map<String, Value>,
}

fn side(conn: &Connection, id: &str) -> Result<Side> {
    let (filename, byte_size, imported_at, prompt, settings) = conn.query_row(
        "SELECT i.original_filename, i.byte_size, i.imported_at, pr.text, g.settings
           FROM images i
           LEFT JOIN generation_output go ON go.image_id = i.id
           LEFT JOIN generation g ON g.generation_id = go.generation_id
           LEFT JOIN prompt pr ON pr.prompt_id = g.prompt_id
          WHERE i.id = ?",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, DateTime<Utc>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    Ok(Side {
        title: crate::display_title(prompt.as_deref(), &filename),
        filename,
        byte_size,
        imported_at: imported_at.to_rfc3339(),
        settings: settings
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
    })
}

/// The reference a waiting image duplicates, and what differs between them.
pub fn review(conn: &Connection, id: &str) -> Result<Option<Review>> {
    let other_id: Option<String> = conn
        .query_row(
            &format!(
                "SELECT o.id FROM images i JOIN images o ON o.pixel_hash = i.pixel_hash
                  WHERE i.id = ? AND {WAITING} AND +o.deleted_at IS NULL
                  ORDER BY o.imported_at, o.id LIMIT 1"
            ),
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(other_id) = other_id else {
        return Ok(None);
    };
    let other = side(conn, &other_id)?;
    let this = side(conn, id)?;
    Ok(Some(Review {
        settings: differences(&other.settings, &this.settings),
        other_title: other.title,
        other_id,
        filename: Pair {
            other: other.filename,
            this: this.filename,
        },
        byte_size: Pair {
            other: other.byte_size,
            this: this.byte_size,
        },
        imported_at: Pair {
            other: other.imported_at,
            this: this.imported_at,
        },
    }))
}

/// Draw Things' record: top-level keys, shown first, and a `v2` block that
/// repeats some of them under other names. `profile` is its render timings,
/// which aren't a setting.
const TIMINGS: &str = "profile";
const BLOCK: &str = "v2";
const REPEATED: [(&str, &str); 6] = [
    ("guidanceScale", "scale"),
    ("seedMode", "seed_mode"),
    ("width", "size"),
    ("height", "size"),
    ("loras", "lora"),
    ("negativePrompt", "uc"),
];

fn differences(other: &Map<String, Value>, this: &Map<String, Value>) -> Vec<Difference> {
    let mut found = Vec::new();
    let mut compare =
        |other: &Map<String, Value>, this: &Map<String, Value>, skip: &dyn Fn(&str) -> bool| {
            let mut keys: Vec<&String> = other.keys().chain(this.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                if key == TIMINGS || key == BLOCK || skip(key) {
                    continue;
                }
                let a = other.get(key).and_then(shown);
                let b = this.get(key).and_then(shown);
                if a != b {
                    found.push(Difference {
                        name: name(key),
                        other: a,
                        this: b,
                    });
                }
            }
        };
    compare(other, this, &|_| false);

    let empty = Map::new();
    let block = |m: &Map<String, Value>| m.get(BLOCK).and_then(Value::as_object).cloned();
    let (a, b) = (block(other), block(this));
    let top = |key: &str| other.contains_key(key) || this.contains_key(key);
    compare(
        a.as_ref().unwrap_or(&empty),
        b.as_ref().unwrap_or(&empty),
        &|key| {
            top(key)
                || REPEATED
                    .iter()
                    .any(|(inner, outer)| *inner == key && top(outer))
        },
    );
    found
}

/// A setting as display text, numbers to three decimals as Properties has them.
fn shown(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) if n.is_f64() => {
            let rounded = (n.as_f64()? * 1000.0).round() / 1000.0;
            Some(rounded.to_string())
        }
        other => Some(other.to_string()),
    }
}

/// Draw Things' name for a key: "scale" is its Guidance Scale; `seed_mode`
/// and `hiresFix` become words.
fn name(key: &str) -> String {
    match key {
        "c" => return "Prompt".into(),
        "uc" => return "Negative Prompt".into(),
        "scale" => return "Guidance Scale".into(),
        _ => {}
    }
    let mut out = String::new();
    let mut start = true;
    for c in key.chars() {
        if c == '_' {
            start = true;
            continue;
        }
        if (start || c.is_uppercase()) && !out.is_empty() {
            out.push(' ');
        }
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = false;
    }
    out
}

#[cfg(test)]
mod tests;
