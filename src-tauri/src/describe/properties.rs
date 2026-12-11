//! What Properties shows of a description: one image's row, and the summary
//! of several selected images.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::ingest::stages::description::LANGUAGE;

/// One image's description row, in the language Properties shows (English
/// until Deutsch, story 06).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DescriptionDetails {
    /// `ok` or `failed`.
    pub state: String,
    pub kind: Option<String>,
    pub text: Option<String>,
    pub tags: Vec<String>,
    pub model: Option<String>,
    /// Either field was edited by hand.
    pub edited: bool,
    /// Why describing failed, for a `failed` row.
    pub error: Option<String>,
}

pub fn details(conn: &Connection, image_id: &str) -> Result<Option<DescriptionDetails>> {
    let row = conn
        .query_row(
            "SELECT status, kind, description, tags, model,
                    description_edited OR tags_edited, error
               FROM image_description WHERE image_id = ? AND language = ?",
            params![image_id, LANGUAGE],
            |r| {
                Ok(DescriptionDetails {
                    state: r.get(0)?,
                    kind: r.get(1)?,
                    text: r.get(2)?,
                    tags: tags_of(r.get::<_, Option<String>>(3)?),
                    model: r.get(4)?,
                    edited: r.get(5)?,
                    error: r.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn tags_of(json: Option<String>) -> Vec<String> {
    json.and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

/// How many of a selection are described, and the tags all of those share.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub described: usize,
    pub total: usize,
    pub shared_tags: Vec<String>,
}

/// Undescribed and failed images count in `total` only. Shared tags keep
/// the order of the first described image.
pub fn summary(conn: &Connection, ids: &[String]) -> Result<Summary> {
    let mut stmt = conn.prepare(
        "SELECT tags FROM image_description WHERE image_id = ? AND language = ? AND status = 'ok'",
    )?;
    let mut described = 0;
    let mut shared: Option<Vec<String>> = None;
    for id in ids {
        let Some(json) = stmt
            .query_row(params![id, LANGUAGE], |r| r.get::<_, Option<String>>(0))
            .optional()?
        else {
            continue;
        };
        described += 1;
        let tags = tags_of(json);
        shared = Some(match shared {
            None => tags,
            Some(so_far) => so_far.into_iter().filter(|t| tags.contains(t)).collect(),
        });
    }
    Ok(Summary {
        described,
        total: ids.len(),
        shared_tags: shared.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::describe::prompt::Described;
    use crate::ingest::stages::description::{write_described, write_failed};

    fn id(i: usize) -> String {
        format!("00000000-0000-4000-8000-{i:012}")
    }

    #[test]
    fn shared_tags_are_the_intersection_and_undescribed_count_in_total_only() {
        let dir = std::env::temp_dir().join(format!("strata-summary-{}", uuid::Uuid::new_v4()));
        let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
        let conn = db.0.lock().unwrap();
        for (i, tags) in [vec!["dog", "beach", "sun"], vec!["beach", "dog"]]
            .into_iter()
            .enumerate()
        {
            let d = Described {
                description: "x".into(),
                tags: tags.into_iter().map(String::from).collect(),
                kind: "photo".into(),
            };
            write_described(&conn, &id(i), "m", &d).unwrap();
        }
        write_failed(&conn, &id(2), "m", "no").unwrap();
        let ids: Vec<String> = (0..4).map(id).collect();
        let s = summary(&conn, &ids).unwrap();
        assert_eq!((s.described, s.total), (2, 4));
        assert_eq!(s.shared_tags, ["dog", "beach"]);
        assert!(summary(&conn, &ids[2..]).unwrap().shared_tags.is_empty());

        let failed = details(&conn, &id(2)).unwrap().unwrap();
        assert_eq!(failed.state, "failed");
        assert_eq!(failed.error.as_deref(), Some("no"));
        assert!(details(&conn, &id(3)).unwrap().is_none());
        let ok = details(&conn, &id(0)).unwrap().unwrap();
        assert_eq!(ok.tags, ["dog", "beach", "sun"]);
        assert!(!ok.edited);
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }
}
