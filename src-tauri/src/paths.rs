//! An image's two paths: Strata's own copy in the library, and the file it was
//! imported from, which may since have moved or gone to the Trash.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::store::StoreRoot;

#[derive(Debug, Serialize)]
pub struct ImagePaths {
    /// Absolute path of the library's copy.
    pub library: String,
    /// The recorded source path, whether or not a file is still there.
    pub source: Option<String>,
    pub source_missing: bool,
}

/// Paths for these images, in the order asked. Unknown ids are left out.
pub fn image_paths(
    conn: &Connection,
    store: &StoreRoot,
    ids: &[String],
) -> rusqlite::Result<Vec<ImagePaths>> {
    let mut stmt = conn.prepare("SELECT store_path, original_path FROM images WHERE id = ?")?;
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        let row = stmt
            .query_row(params![id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?;
        let Some((relative, source)) = row else {
            continue;
        };
        let source = Some(source).filter(|s| !s.is_empty());
        found.push(ImagePaths {
            library: store.root().join(relative).to_string_lossy().into_owned(),
            source_missing: source.as_deref().is_some_and(|s| !Path::new(s).exists()),
            source,
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue(rows: &[(&str, &str, &str)]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE images (id TEXT, store_path TEXT, original_path TEXT)")
            .unwrap();
        for (id, store_path, original_path) in rows {
            conn.execute(
                "INSERT INTO images VALUES (?, ?, ?)",
                params![id, store_path, original_path],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn paths_come_back_plain_and_absolute_in_the_order_asked() {
        // This source file exists; spaces and quotes must survive untouched.
        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let gone = "/nowhere/The \"best\" photographer's shot.png";
        let conn = catalogue(&[("a", "ab/cd/a.png", here), ("b", "ef/01/b.jpg", gone)]);
        let store = StoreRoot::new("/lib/Strata Library.strata/store".into());

        let ids = ["b".to_string(), "unknown".to_string(), "a".to_string()];
        let got = image_paths(&conn, &store, &ids).unwrap();

        assert_eq!(got.len(), 2);
        assert_eq!(
            Path::new(&got[0].library),
            Path::new("/lib/Strata Library.strata/store/ef/01/b.jpg")
        );
        assert_eq!(got[0].source.as_deref(), Some(gone));
        assert!(got[0].source_missing);
        assert_eq!(got[1].source.as_deref(), Some(here));
        assert!(!got[1].source_missing);
    }

    #[test]
    fn an_empty_source_path_is_no_source_path() {
        let conn = catalogue(&[("a", "ab/cd/a.png", "")]);
        let store = StoreRoot::new("/lib/store".into());
        let got = image_paths(&conn, &store, &["a".to_string()]).unwrap();
        assert_eq!(got[0].source, None);
        assert!(!got[0].source_missing);
    }
}
