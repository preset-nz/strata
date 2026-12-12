//! Keyword search: an FTS5 index with one row per image over the words that
//! describe it, ranked by BM25. Lexical, not semantic: it finds the image
//! whose prompt, keyword, caption or filename says the word.
//! Lean recorded in guidance `projects/strata/open-questions.md`, "BM25".
//!
//! The row is rebuilt from the source tables whenever they change
//! (`reindex`), so the index never holds anything the catalog doesn't.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

/// Column weights for `bm25()`, in column order after `image_id`: the prompt
/// counts most, then keywords, caption, and the filename last, since a
/// Draw Things filename is a truncated copy of the prompt.
pub const BM25_WEIGHTS: &str = "0.0, 10.0, 5.0, 3.0, 1.0";

/// Rebuilds one image's row from the catalog. Keywords are IPTC's, then a
/// description's tags and kind word; the caption is IPTC's, then the description, so an
/// existing caption keeps its place (describe.md, Shape).
pub fn reindex(conn: &Connection, image_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM image_search WHERE image_id = ?",
        params![image_id],
    )?;
    #[allow(clippy::type_complexity)]
    let source: Option<(String, Option<String>, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT i.original_filename,
                    (SELECT pr.text || ' ' || COALESCE(pr.negative, '')
                       FROM generation_output go
                       JOIN generation g ON g.generation_id = go.generation_id
                       JOIN prompt pr ON pr.prompt_id = g.prompt_id
                      WHERE go.image_id = i.id LIMIT 1),
                    concat_ws(' ',
                        (SELECT group_concat(keyword, ' ') FROM image_keyword WHERE image_id = i.id),
                        (SELECT group_concat(t.value, ' ')
                           FROM image_description d, json_each(d.tags) t
                          WHERE d.image_id = i.id AND d.status = 'ok'),
                        (SELECT group_concat(d.kind, ' ')
                           FROM image_description d
                          WHERE d.image_id = i.id AND d.status = 'ok')),
                    concat_ws(' ',
                        m.iptc_caption,
                        (SELECT group_concat(d.description, ' ')
                           FROM image_description d
                          WHERE d.image_id = i.id AND d.status = 'ok'))
               FROM images i LEFT JOIN image_metadata m ON m.image_id = i.id
              WHERE i.id = ?",
            params![image_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((filename, prompt, keywords, caption)) = source else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO image_search (image_id, prompt, keywords, caption, filename) VALUES (?, ?, ?, ?, ?)",
        params![
            image_id,
            prompt.as_deref().map(strip_weights).unwrap_or_default(),
            keywords.unwrap_or_default(),
            caption.unwrap_or_default(),
            filename_words(&filename),
        ],
    )?;
    Ok(())
}

/// Indexes every image that has no row yet: the first launch after the
/// index exists, and anything a crash left out.
pub fn backfill(conn: &Connection) -> Result<usize> {
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM images WHERE id NOT IN (SELECT image_id FROM image_search)")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        reindex(conn, id)?;
    }
    Ok(ids.len())
}

/// How the last typed word matches. While the user is typing it is a prefix,
/// so results follow the typing; once typing has paused, or on Enter, it is a
/// whole word, so "car" no longer finds "carpet".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastWord {
    Prefix,
    Whole,
}

/// Turns what was typed into an FTS5 query: every word must appear, and the
/// last is matched as `last` says. `None` when nothing searchable was typed.
pub fn match_query(typed: &str, last: LastWord) -> Option<String> {
    let words: Vec<String> = typed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{}\"", w.to_lowercase()))
        .collect();
    let mut q = words.join(" ");
    if q.is_empty() {
        return None;
    }
    if last == LastWord::Prefix {
        q.push('*');
    }
    Some(q)
}

/// The images whose words match `typed`, best BM25 score first. Empty when
/// nothing searchable was typed.
pub fn word_hits(conn: &Connection, typed: &str, last: LastWord) -> Result<Vec<String>> {
    let Some(q) = match_query(typed, last) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT image_id FROM image_search WHERE image_search MATCH ? \
         ORDER BY bm25(image_search, {BM25_WEIGHTS})"
    ))?;
    let ids = stmt
        .query_map(params![q], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// One list from two: exact-word hits first in their own order, then the
/// images that match only by meaning, in theirs (nearest first). Not rank
/// fusion: a word hit never falls below a meaning-only one (handover,
/// 2026-12-11).
pub fn fuse(words: &[String], meaning: &[String]) -> Vec<String> {
    let mut seen: std::collections::HashSet<&str> = words.iter().map(String::as_str).collect();
    let mut out = words.to_vec();
    for id in meaning {
        if seen.insert(id) {
            out.push(id.clone());
        }
    }
    out
}

/// Draw Things weights a phrase as `(mist:1.3)`; the number is noise to a
/// reader looking for "mist". Drops `:<number>` before a closing bracket.
pub fn strip_weights(prompt: &str) -> String {
    let mut out = String::with_capacity(prompt.len());
    let mut rest = prompt;
    while let Some(colon) = rest.find(':') {
        let (head, tail) = rest.split_at(colon);
        let number_len = tail[1..]
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(tail.len() - 1);
        let after = &tail[1 + number_len..];
        out.push_str(head);
        if number_len > 0 && after.starts_with(')') {
            rest = after;
        } else {
            out.push(':');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// A filename's words, extension included so a pasted filename matches.
/// Long digit runs (a Draw Things seed like `2736034274`) go: nobody types them.
fn filename_words(filename: &str) -> String {
    filename
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !is_long_digit_run(w))
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_long_digit_run(word: &str) -> bool {
    word.len() > 6 && word.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_words_come_first_then_meaning_only_hits() {
        // "c" is nearest by meaning but has no word hit: it follows "b".
        let merged = fuse(&ids(&["a", "b"]), &ids(&["c", "b", "d"]));
        assert_eq!(merged, ids(&["a", "b", "c", "d"]));
        assert_eq!(fuse(&[], &ids(&["x"])), ids(&["x"]));
        assert_eq!(fuse(&ids(&["a"]), &[]), ids(&["a"]));
    }

    #[test]
    fn weights_are_stripped_and_other_colons_kept() {
        assert_eq!(
            strip_weights("(mist:1.3) over (bark:0.8), ratio 3:2"),
            "(mist) over (bark), ratio 3:2"
        );
        assert_eq!(strip_weights("no weights here"), "no weights here");
        assert_eq!(strip_weights("trailing:"), "trailing:");
    }

    #[test]
    fn queries_need_every_word_and_prefix_the_last_only_while_typing() {
        assert_eq!(
            match_query("Fungal  bar", LastWord::Prefix).as_deref(),
            Some("\"fungal\" \"bar\"*")
        );
        assert_eq!(
            match_query("Fungal  bar", LastWord::Whole).as_deref(),
            Some("\"fungal\" \"bar\"")
        );
        assert_eq!(
            match_query("\"(mist)\"", LastWord::Prefix).as_deref(),
            Some("\"mist\"*")
        );
        assert_eq!(match_query("  -- ", LastWord::Prefix), None);
        assert_eq!(match_query("  -- ", LastWord::Whole), None);
    }

    #[test]
    fn a_settled_word_no_longer_finds_the_words_it_begins() {
        let dir =
            std::env::temp_dir().join(format!("strata-search-whole-{}", uuid::Uuid::new_v4()));
        let db = crate::db::Db::open(&dir.join("catalog.sqlite")).unwrap();
        let conn = db.0.lock().unwrap();
        for (id, hash, name) in [("a", "ha", "red car.jpg"), ("b", "hb", "carpet.jpg")] {
            conn.execute(
                "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
                 VALUES (?, ?, 'x', ?, '/in', 1, 'image/jpeg', '2026-12-12T00:00:00Z', 'b')",
                params![id, hash, name],
            )
            .unwrap();
            reindex(&conn, id).unwrap();
        }
        let mut typing = word_hits(&conn, "car", LastWord::Prefix).unwrap();
        typing.sort();
        assert_eq!(typing, ["a", "b"], "while typing, carpet too");
        assert_eq!(word_hits(&conn, "car", LastWord::Whole).unwrap(), ["a"]);
        assert_eq!(word_hits(&conn, "red car", LastWord::Whole).unwrap(), ["a"]);
        assert!(word_hits(&conn, "ca", LastWord::Whole).unwrap().is_empty());
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn descriptions_tags_and_kind_are_found_after_the_iptc_caption() {
        use crate::describe::prompt::Described;
        use crate::ingest::stages::description::{write_described, write_failed};

        let dir = std::env::temp_dir().join(format!("strata-search-{}", uuid::Uuid::new_v4()));
        let db = crate::db::Db::open(&dir.join("catalog.sqlite")).unwrap();
        let conn = db.0.lock().unwrap();
        for (id, hash) in [("a", "ha"), ("b", "hb")] {
            conn.execute(
                "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
                 VALUES (?, ?, 'x', 'img.jpg', '/in', 1, 'image/jpeg', '2026-12-11T00:00:00Z', 'b')",
                params![id, hash],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO image_metadata (image_id, iptc_caption, extracted_at, stage_version) VALUES ('a', 'Holiday', '2026-12-11T00:00:00Z', 'v')",
            [],
        )
        .unwrap();
        let d = Described {
            description: "a dog on a beach".into(),
            tags: vec!["dog".into(), "sand".into()],
            kind: "document".into(),
        };
        write_described(&conn, "a", "m", &d).unwrap();
        write_failed(&conn, "b", "m", "no").unwrap();
        reindex(&conn, "b").unwrap();

        let hits = |q: &str| -> Vec<String> {
            conn.prepare("SELECT image_id FROM image_search WHERE image_search MATCH ?")
                .unwrap()
                .query_map(params![match_query(q, LastWord::Whole).unwrap()], |r| {
                    r.get(0)
                })
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(hits("dog beach"), ["a"]);
        assert_eq!(hits("sand"), ["a"], "a tag");
        assert_eq!(hits("document"), ["a"], "the kind word");
        assert_eq!(hits("holiday"), ["a"]);
        assert!(hits("no").is_empty(), "a failed row adds nothing");
        let caption: String = conn
            .query_row(
                "SELECT caption FROM image_search WHERE image_id = 'a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            caption, "Holiday a dog on a beach",
            "the IPTC caption comes first"
        );
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_image_is_found_by_its_german_words_and_by_its_english_ones() {
        use crate::describe::prompt::Described;
        use crate::ingest::stages::description::{
            write_described, write_described_in, STAGE_VERSION_DE,
        };

        let dir = std::env::temp_dir().join(format!("strata-search-de-{}", uuid::Uuid::new_v4()));
        let db = crate::db::Db::open(&dir.join("catalog.sqlite")).unwrap();
        let conn = db.0.lock().unwrap();
        conn.execute(
            "INSERT INTO images (id, content_hash, store_path, original_filename, original_path, byte_size, mime, imported_at, ingest_batch_id)
             VALUES ('a', 'ha', 'x', 'img.jpg', '/in', 1, 'image/jpeg', '2026-12-11T00:00:00Z', 'b')",
            [],
        )
        .unwrap();
        let en = Described {
            description: "a dog on a beach".into(),
            tags: vec!["dog".into(), "sand".into()],
            kind: "photo".into(),
        };
        write_described(&conn, "a", "m", &en).unwrap();
        assert!(
            word_hits(&conn, "hund", LastWord::Whole)
                .unwrap()
                .is_empty(),
            "no German yet"
        );
        let de = Described {
            description: "ein Hund am Strand".into(),
            tags: vec!["hund".into(), "sand".into()],
            kind: "photo".into(),
        };
        write_described_in(&conn, "a", "de", STAGE_VERSION_DE, "m", &de).unwrap();
        for typed in ["hund", "strand", "Hund am", "dog", "beach", "sand"] {
            assert_eq!(
                word_hits(&conn, typed, LastWord::Whole).unwrap(),
                ["a"],
                "{typed}"
            );
        }
        assert!(word_hits(&conn, "katze", LastWord::Whole)
            .unwrap()
            .is_empty());
        drop(conn);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn filenames_lose_the_seed() {
        assert_eq!(
            filename_words("lichen_colony__wet_bark_2736034274(1).png"),
            "lichen colony wet bark 1 png"
        );
    }
}
