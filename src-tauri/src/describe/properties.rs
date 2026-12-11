//! What Properties shows of a description: one image's row, and the summary
//! of several selected images.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::describe::Language;
use crate::ingest::stages::description::LANGUAGE;

/// The language of the row Properties shows and edits for an image: the
/// language set in Settings when the image has an `ok` row in it, else
/// English (an image not yet translated, or whose translation failed, still
/// shows its English text), else the set language, so a failure still shows.
pub fn shown_language(
    conn: &Connection,
    image_id: &str,
    preferred: Language,
) -> Result<&'static str> {
    let has = |language: &str, ok_only: bool| -> Result<bool> {
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM image_description
              WHERE image_id = ? AND language = ? AND (? = 0 OR status = 'ok')",
            params![image_id, language, ok_only],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    };
    if preferred == Language::English || has(preferred.code(), true)? {
        return Ok(preferred.code());
    }
    Ok(if has(LANGUAGE, false)? {
        LANGUAGE
    } else {
        preferred.code()
    })
}

/// One image's description row, in the language Properties shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DescriptionDetails {
    /// The row's language: `en` or `de`.
    pub language: String,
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

pub fn details(
    conn: &Connection,
    image_id: &str,
    preferred: Language,
) -> Result<Option<DescriptionDetails>> {
    let language = shown_language(conn, image_id, preferred)?;
    let row = conn
        .query_row(
            "SELECT status, kind, description, tags, model,
                    description_edited OR tags_edited, error
               FROM image_description WHERE image_id = ? AND language = ?",
            params![image_id, language],
            |r| {
                Ok(DescriptionDetails {
                    language: language.to_string(),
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

/// Undescribed and failed images count in `total` only. Shared tags are in
/// the language shown for each image and keep the order of the first
/// described image.
pub fn summary(conn: &Connection, ids: &[String], preferred: Language) -> Result<Summary> {
    let mut stmt = conn.prepare(
        "SELECT tags FROM image_description WHERE image_id = ? AND language = ? AND status = 'ok'",
    )?;
    let mut described = 0;
    let mut shared: Option<Vec<String>> = None;
    for id in ids {
        let language = shown_language(conn, id, preferred)?;
        let Some(json) = stmt
            .query_row(params![id, language], |r| r.get::<_, Option<String>>(0))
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
    use crate::ingest::stages::description::{
        write_described, write_described_in, write_failed, write_failed_in, STAGE_VERSION_DE,
    };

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
        let s = summary(&conn, &ids, Language::English).unwrap();
        assert_eq!((s.described, s.total), (2, 4));
        assert_eq!(s.shared_tags, ["dog", "beach"]);
        assert!(summary(&conn, &ids[2..], Language::English)
            .unwrap()
            .shared_tags
            .is_empty());

        let failed = details(&conn, &id(2), Language::English).unwrap().unwrap();
        assert_eq!(failed.state, "failed");
        assert_eq!(failed.error.as_deref(), Some("no"));
        assert!(details(&conn, &id(3), Language::English).unwrap().is_none());
        let ok = details(&conn, &id(0), Language::English).unwrap().unwrap();
        assert_eq!(ok.tags, ["dog", "beach", "sun"]);
        assert!(!ok.edited);
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn properties_reads_the_chosen_language_else_english() {
        let dir = std::env::temp_dir().join(format!("strata-shown-{}", uuid::Uuid::new_v4()));
        let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
        let conn = db.0.lock().unwrap();
        let d = |text: &str, tag: &str| Described {
            description: text.into(),
            tags: vec![tag.into()],
            kind: "photo".into(),
        };
        // 0: both languages. 1: English only. 2: German failed. 3: both, tags shared.
        for i in [0, 1, 2, 3] {
            write_described(&conn, &id(i), "m", &d("a dog", "dog")).unwrap();
        }
        write_described_in(
            &conn,
            &id(0),
            "de",
            STAGE_VERSION_DE,
            "m",
            &d("ein Hund", "hund"),
        )
        .unwrap();
        write_described_in(
            &conn,
            &id(3),
            "de",
            STAGE_VERSION_DE,
            "m",
            &d("ein Hund", "hund"),
        )
        .unwrap();
        write_failed_in(&conn, &id(2), "de", STAGE_VERSION_DE, "m", "no").unwrap();

        let de = Language::German;
        let en = Language::English;
        let zero = details(&conn, &id(0), de).unwrap().unwrap();
        assert_eq!(
            (zero.language.as_str(), zero.text.as_deref()),
            ("de", Some("ein Hund"))
        );
        assert_eq!(zero.tags, ["hund"]);
        let zero_en = details(&conn, &id(0), en).unwrap().unwrap();
        assert_eq!(
            (zero_en.language.as_str(), zero_en.text.as_deref()),
            ("en", Some("a dog"))
        );
        for i in [1, 2] {
            let shown = details(&conn, &id(i), de).unwrap().unwrap();
            assert_eq!(
                (
                    shown.language.as_str(),
                    shown.state.as_str(),
                    shown.text.as_deref()
                ),
                ("en", "ok", Some("a dog")),
                "image {i} is not translated: its English text shows"
            );
        }
        assert_eq!(shown_language(&conn, &id(0), de).unwrap(), "de");
        assert_eq!(shown_language(&conn, &id(2), de).unwrap(), "en");
        // Nothing described: the set language, so there is still no row.
        assert_eq!(shown_language(&conn, &id(9), de).unwrap(), "de");
        assert!(details(&conn, &id(9), de).unwrap().is_none());

        // Shared tags are the ones shown: German where there is German.
        let ids: Vec<String> = [0, 3].into_iter().map(id).collect();
        assert_eq!(summary(&conn, &ids, de).unwrap().shared_tags, ["hund"]);
        assert_eq!(summary(&conn, &ids, en).unwrap().shared_tags, ["dog"]);
        let mixed: Vec<String> = [0, 1].into_iter().map(id).collect();
        assert!(summary(&conn, &mixed, de).unwrap().shared_tags.is_empty());
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }
}
