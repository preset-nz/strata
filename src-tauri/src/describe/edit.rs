//! Editing a description or its tags in Properties. An edit sets the field's
//! `*_edited` flag, so a re-run (`ingest::stages::description::write_described`)
//! leaves the text alone, and is one undo step. Shaped like `curation.rs`.

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;

use crate::history::Step;
use crate::search;

/// What the user changed: the whole new value of one field.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "camelCase")]
pub enum Edit {
    Description(String),
    Tags(Vec<String>),
}

impl Edit {
    /// What the Edit menu says: "Undo Edit Tags".
    fn label(&self) -> &'static str {
        match self {
            Edit::Description(_) => "Edit Description",
            Edit::Tags(_) => "Edit Tags",
        }
    }

    fn column(&self) -> Column {
        match self {
            Edit::Description(_) => Column::Description,
            Edit::Tags(_) => Column::Tags,
        }
    }

    /// The text stored for the field: trimmed, or the tags as a JSON array.
    fn stored(&self) -> Result<String> {
        Ok(match self {
            Edit::Description(text) => text.trim().to_string(),
            Edit::Tags(tags) => serde_json::to_string(&normalise_tags(tags))?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Column {
    Description,
    Tags,
}

impl Column {
    /// The column and its flag, from this fixed list: never user text.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Column::Description => ("description", "description_edited"),
            Column::Tags => ("tags", "tags_edited"),
        }
    }
}

/// Tags as the model's answers are cleaned (`describe::prompt::parse`):
/// trimmed, lower-cased, no repeats, no blanks. Uncapped: a person may add more.
pub fn normalise_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_lowercase();
        if !tag.is_empty() && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// A field as it stood: its text, whether it was edited, and when the row
/// was last edited.
#[derive(Debug, Clone)]
struct Was {
    text: Option<String>,
    edited: bool,
    edited_at: Option<DateTime<Utc>>,
}

fn read(conn: &Connection, image_id: &str, language: &str, column: Column) -> Result<Option<Was>> {
    let (text, flag) = column.names();
    let row = conn
        .query_row(
            &format!(
                "SELECT {text}, {flag}, edited_at FROM image_description
                  WHERE image_id = ? AND language = ? AND status = 'ok'"
            ),
            params![image_id, language],
            |r| {
                Ok(Was {
                    text: r.get(0)?,
                    edited: r.get(1)?,
                    edited_at: r.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Puts a field back to `was` (or forward to the edit) and reindexes.
fn write(
    conn: &Connection,
    image_id: &str,
    language: &str,
    column: Column,
    was: &Was,
) -> Result<()> {
    let (text, flag) = column.names();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        &format!(
            "UPDATE image_description SET {text} = ?, {flag} = ?, edited_at = ?
              WHERE image_id = ? AND language = ?"
        ),
        params![was.text, was.edited, was.edited_at, image_id, language],
    )?;
    search::reindex(&tx, image_id)?;
    tx.commit()?;
    Ok(())
}

/// Called with the image id after an edit, its undo or its redo has
/// changed the text, so the image's vector can be made again.
pub type Changed = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// Applies an edit to the row in `language` and returns the undo step that takes it back. `None` when
/// the field already reads that way. Only a described image can be edited.
/// Undo and redo restore this field alone, so a re-run in between keeps its
/// refreshed other field.
pub fn change(
    conn: &Connection,
    image_id: &str,
    language: &str,
    edit: &Edit,
    changed: Changed,
) -> Result<Option<Step>> {
    let column = edit.column();
    let Some(before) = read(conn, image_id, language, column)? else {
        bail!("this image has no description to edit");
    };
    let new_text = edit.stored()?;
    if before.text.as_deref() == Some(new_text.as_str()) {
        return Ok(None);
    }
    let after = Was {
        text: Some(new_text),
        edited: true,
        edited_at: Some(Utc::now()),
    };
    write(conn, image_id, language, column, &after)?;
    changed(image_id);
    let (id_undo, id_redo) = (image_id.to_string(), image_id.to_string());
    let (lang_undo, lang_redo) = (language.to_string(), language.to_string());
    let (on_undo, on_redo) = (changed.clone(), changed);
    Ok(Some(Step {
        label: edit.label().to_string(),
        undo: Box::new(move |conn| {
            write(conn, &id_undo, &lang_undo, column, &before)?;
            on_undo(&id_undo);
            Ok(())
        }),
        redo: Box::new(move |conn| {
            write(conn, &id_redo, &lang_redo, column, &after)?;
            on_redo(&id_redo);
            Ok(())
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::describe::prompt::Described;
    use crate::ingest::stages::description::{write_described, write_failed, UNREADABLE};

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn catalog() -> (Db, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("strata-edit-{}", uuid::Uuid::new_v4()));
        let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
        db.0.lock()
            .unwrap()
            .execute(
                "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id, thumbnails_status)
                 VALUES (?, 'h', 'h.jpg', 'img.jpg', '/in', 1, 'image/jpeg', ?, 'b', 'ready')",
                params![ID, Utc::now()],
            )
            .unwrap();
        (db, dir)
    }

    fn described(text: &str, tag: &str) -> Described {
        Described {
            description: text.into(),
            tags: vec![tag.into()],
            kind: "photo".into(),
        }
    }

    fn state(conn: &Connection) -> (String, String, bool, bool) {
        conn.query_row(
            "SELECT description, tags, description_edited, tags_edited FROM image_description WHERE image_id = ?",
            params![ID],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
    }

    fn none() -> Changed {
        std::sync::Arc::new(|_| {})
    }

    #[test]
    fn an_edit_its_undo_and_its_redo_each_ask_for_a_new_vector() {
        let (db, dir) = catalog();
        let conn = db.0.lock().unwrap();
        write_described(&conn, ID, "m", &described("a dog", "dog")).unwrap();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        let step = change(
            &conn,
            ID,
            "en",
            &Edit::Description("a cat".into()),
            std::sync::Arc::new(move |id| log.lock().unwrap().push(id.to_string())),
        )
        .unwrap()
        .unwrap();
        assert_eq!(asked.lock().unwrap().len(), 1, "the edit");
        (step.undo)(&conn).unwrap();
        assert_eq!(asked.lock().unwrap().len(), 2, "its undo");
        (step.redo)(&conn).unwrap();
        assert_eq!(*asked.lock().unwrap(), [ID, ID, ID], "its redo");
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    fn found(conn: &Connection, word: &str) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM image_search WHERE image_search MATCH ?",
            params![word],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn an_edit_sets_its_flag_reindexes_and_undoes() {
        let (db, dir) = catalog();
        let conn = db.0.lock().unwrap();
        write_described(&conn, ID, "m", &described("a dog on a beach", "dog")).unwrap();
        assert_eq!(found(&conn, "dolche"), 0);

        let tags = Edit::Tags(vec![
            " Dolche ".into(),
            "dolche".into(),
            "".into(),
            "Dog".into(),
        ]);
        let step = change(&conn, ID, "en", &tags, none()).unwrap().unwrap();
        assert_eq!(step.label, "Edit Tags");
        let (description, tags, d_edited, t_edited) = state(&conn);
        assert_eq!(description, "a dog on a beach");
        assert_eq!(
            tags, r#"["dolche","dog"]"#,
            "trimmed, lower-cased, no repeats"
        );
        assert!(!d_edited && t_edited, "only the edited field is flagged");
        assert_eq!(found(&conn, "dolche"), 1, "the edit is searchable at once");

        (step.undo)(&conn).unwrap();
        let (_, tags, _, t_edited) = state(&conn);
        assert_eq!(tags, r#"["dog"]"#);
        assert!(!t_edited, "undo clears the flag");
        assert_eq!(found(&conn, "dolche"), 0, "and the index");

        (step.redo)(&conn).unwrap();
        assert_eq!(state(&conn).1, r#"["dolche","dog"]"#);
        assert_eq!(found(&conn, "dolche"), 1);
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_no_op_is_no_step_and_a_missing_row_is_refused() {
        let (db, dir) = catalog();
        let conn = db.0.lock().unwrap();
        assert!(change(&conn, ID, "en", &Edit::Description("x".into()), none()).is_err());
        write_described(&conn, ID, "m", &described("a dog", "dog")).unwrap();
        assert!(change(
            &conn,
            ID,
            "en",
            &Edit::Description(" a dog ".into()),
            none()
        )
        .unwrap()
        .is_none());
        assert!(
            change(&conn, ID, "en", &Edit::Tags(vec!["DOG".into()]), none())
                .unwrap()
                .is_none()
        );
        write_failed(&conn, ID, "m", UNREADABLE).unwrap();
        assert!(
            change(&conn, ID, "en", &Edit::Description("x".into()), none()).is_ok(),
            "a failed re-run keeps the description, so it stays editable"
        );
        conn.execute("UPDATE image_description SET status = 'failed'", [])
            .unwrap();
        assert!(change(&conn, ID, "en", &Edit::Description("y".into()), none()).is_err());
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_rerun_keeps_the_edited_field_and_refreshes_the_other() {
        let (db, dir) = catalog();
        let conn = db.0.lock().unwrap();
        write_described(&conn, ID, "m", &described("first", "one")).unwrap();
        change(&conn, ID, "en", &Edit::Description("mine".into()), none())
            .unwrap()
            .unwrap();
        write_described(&conn, ID, "m", &described("second", "two")).unwrap();
        let (description, tags, d_edited, t_edited) = state(&conn);
        assert_eq!(description, "mine");
        assert_eq!(tags, r#"["two"]"#);
        assert!(d_edited && !t_edited);
        assert_eq!(found(&conn, "mine"), 1);
        assert_eq!(found(&conn, "second"), 0);
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }
}
