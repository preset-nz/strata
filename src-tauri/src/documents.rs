//! The family apps' documents, listed where they are. Strata records a path and
//! what it read there; it never copies, moves, changes or trashes a document.
//!
//! A scan walks the folders it is given and reads only the files whose size or
//! date changed. A listed file that is gone keeps its row, marked missing, and
//! a new file with the same bytes takes that row over (a move or a rename). A
//! row the user removed stays removed, wherever its file goes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::history::Step;

/// The rhizome format version the apps write today (`rhizome-core`'s
/// `FORMAT_VERSION`). A file without it, or with another, isn't listed.
const FORMAT_VERSION: u64 = 1;

/// Extension, which is also the `app` a file's header names, and the app.
const KINDS: [(&str, &str); 4] = [
    ("shard", "Shard"),
    ("oblique", "Oblique"),
    ("fault", "Fault"),
    ("campaign", "Map & Territory"),
];

pub fn app_name(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("its app", |(_, app)| app)
}

/// The folders looked in, under the user's Documents folder: one per app, and
/// the work projects.
pub fn roots(documents: &Path) -> Vec<PathBuf> {
    let family = documents.join("preset.nz");
    KINDS
        .iter()
        .map(|(_, app)| family.join(app))
        .chain([family.join("Projects")])
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Document {
    pub id: String,
    pub path: String,
    pub kind: String,
    pub name: String,
    pub size: i64,
    pub modified: DateTime<Utc>,
    pub seen: DateTime<Utc>,
    pub missing_since: Option<DateTime<Utc>>,
    pub problem: Option<String>,
}

/// What a scan did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files opened and read.
    pub read: usize,
    /// Whether the list may look different.
    pub changed: bool,
}

/// Every document the user hasn't removed, the newest save first.
pub fn list(conn: &Connection) -> Result<Vec<Document>> {
    let mut stmt = conn.prepare(
        "SELECT id, path, kind, name, size, modified, seen, missing_since, problem
           FROM documents WHERE removed_at IS NULL ORDER BY modified DESC, path",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Document {
            id: r.get(0)?,
            path: r.get(1)?,
            kind: r.get(2)?,
            name: r.get(3)?,
            size: r.get(4)?,
            modified: r.get(5)?,
            seen: r.get(6)?,
            missing_since: r.get(7)?,
            problem: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One document by id.
pub fn get(conn: &Connection, id: &str) -> Result<Option<Document>> {
    Ok(list(conn)?.into_iter().find(|d| d.id == id))
}

fn set_removed(conn: &Connection, ids: &[String], at: Option<DateTime<Utc>>) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for id in ids {
        tx.execute(
            "UPDATE documents SET removed_at = ? WHERE id = ?",
            params![at, id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Takes documents off Strata's list; the files stay. `None` if none of them
/// was listed.
pub fn remove(conn: &Connection, ids: &[String]) -> Result<Option<Step>> {
    let listed: HashSet<String> = list(conn)?.into_iter().map(|d| d.id).collect();
    let ids: Vec<String> = ids
        .iter()
        .filter(|i| listed.contains(*i))
        .cloned()
        .collect();
    if ids.is_empty() {
        return Ok(None);
    }
    let now = Utc::now();
    set_removed(conn, &ids, Some(now))?;
    let what = match ids.len() {
        1 => "Document".to_string(),
        n => format!("{n} Documents"),
    };
    let (undo, redo) = (ids.clone(), ids);
    Ok(Some(Step {
        label: format!("Remove {what} from Strata"),
        undo: Box::new(move |conn| set_removed(conn, &undo, None)),
        redo: Box::new(move |conn| set_removed(conn, &redo, Some(now))),
    }))
}

/// Scans one at a time. Remembers the files it read and left out, so they
/// aren't read again until they change.
#[derive(Default)]
pub struct Scanner {
    running: Mutex<HashMap<PathBuf, (u64, SystemTime)>>,
    again: AtomicBool,
}

impl Scanner {
    /// Looks through `roots` and brings the table up to date. A call made while
    /// a scan runs returns at once, and that scan goes round once more.
    /// `db` is locked only around the table, never while files are read.
    pub fn scan(&self, db: &Mutex<Connection>, roots: &[PathBuf]) -> Result<Report> {
        self.again.store(true, Ordering::SeqCst);
        let mut report = Report::default();
        while self.again.load(Ordering::SeqCst) {
            let Ok(mut left_out) = self.running.try_lock() else {
                break;
            };
            while self.again.swap(false, Ordering::SeqCst) {
                let one = scan_once(db, roots, &mut left_out)?;
                report.read += one.read;
                report.changed |= one.changed;
            }
        }
        Ok(report)
    }
}

/// Starts the reason of a file that couldn't be opened, which is tried again
/// on every scan: nothing about the file says when it becomes readable.
const UNOPENED: &str = "Strata couldn\u{2019}t open the file";

#[derive(Default)]
struct Walk {
    /// Every document file there is, by path: its size and date.
    files: Vec<(String, &'static str, u64, SystemTime)>,
    /// Folders and files that couldn't be looked at. What is listed under
    /// them may well be there, so it isn't marked missing.
    unseen: Vec<PathBuf>,
    /// An error that didn't say where: nothing is marked missing.
    blind: bool,
}

impl Walk {
    fn hides(&self, path: &Path) -> bool {
        self.blind || self.unseen.iter().any(|u| path.starts_with(u))
    }
}

/// The files of the four kinds under `roots`, hidden folders left out.
/// Symlinks are followed, loops not, and a file reached twice counts once.
fn walk(roots: &[PathBuf]) -> Walk {
    let mut walk = Walk::default();
    let mut reached = HashSet::new();
    for root in roots {
        let entries = WalkDir::new(root)
            .follow_links(true)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    let gone = e
                        .io_error()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound);
                    if !gone && e.loop_ancestor().is_none() {
                        match e.path() {
                            Some(path) => walk.unseen.push(path.to_path_buf()),
                            None => walk.blind = true,
                        }
                    }
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let extension = entry.path().extension().and_then(|e| e.to_str());
            let Some((kind, _)) = KINDS
                .iter()
                .find(|(k, _)| extension.is_some_and(|e| e.eq_ignore_ascii_case(k)))
            else {
                continue;
            };
            let Some(path) = entry.path().to_str() else {
                continue;
            };
            let Ok(Ok((size, modified))) =
                entry.metadata().map(|m| m.modified().map(|t| (m.len(), t)))
            else {
                walk.unseen.push(entry.path().to_path_buf());
                continue;
            };
            let real =
                std::fs::canonicalize(entry.path()).unwrap_or_else(|_| entry.path().to_path_buf());
            if reached.insert(real) {
                walk.files.push((path.to_string(), kind, size, modified));
            }
        }
    }
    walk
}

/// What reading a file says.
enum Contents {
    /// A current document of its kind, with the hash of its bytes.
    Document(String),
    /// Read, and not one Strata lists.
    Other(String),
    Unopened(String),
}

/// The header of a rhizome file. The rest is checked to be JSON and dropped.
#[derive(Deserialize)]
struct Header {
    rhizome: Option<serde_json::Value>,
    app: Option<String>,
}

fn read(path: &str, kind: &str) -> Contents {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => return Contents::Unopened(format!("{UNOPENED}: {e}")),
    };
    let other = |why: &str| Contents::Other(why.to_string());
    let Ok(header) = serde_json::from_slice::<Header>(&bytes) else {
        return other("The file is damaged, or isn\u{2019}t a document Strata knows.");
    };
    match header.rhizome.map(|v| v.as_u64()) {
        None => return other("Saved in an older format, which Strata doesn\u{2019}t list."),
        Some(Some(FORMAT_VERSION)) => {}
        Some(_) => return other("Saved in a newer format than Strata knows."),
    }
    // Files saved before the header carried `app` go by their extension, as
    // in the apps themselves.
    if let Some(app) = header.app.filter(|a| !a.eq_ignore_ascii_case(kind)) {
        let writer = KINDS
            .iter()
            .find(|(k, _)| app.eq_ignore_ascii_case(k))
            .map_or(app.as_str(), |(_, name)| name);
        return Contents::Other(format!("Written by {writer}, but named .{kind}."));
    }
    Contents::Document(hex::encode(Sha256::digest(&bytes)))
}

struct Row {
    id: String,
    path: String,
    kind: String,
    name: String,
    content_hash: String,
    size: i64,
    modified: DateTime<Utc>,
    missing: bool,
    problem: Option<String>,
}

fn rows(conn: &Connection) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT id, path, kind, name, content_hash, size, modified,
                missing_since IS NOT NULL, problem
           FROM documents ORDER BY path",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Row {
            id: r.get(0)?,
            path: r.get(1)?,
            kind: r.get(2)?,
            name: r.get(3)?,
            content_hash: r.get(4)?,
            size: r.get(5)?,
            modified: r.get(6)?,
            missing: r.get(7)?,
            problem: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

struct Found {
    path: String,
    name: String,
    kind: &'static str,
    content_hash: String,
    size: i64,
    modified: DateTime<Utc>,
}

/// A change to the table, gathered while reading and written in one go.
/// None of them touches `removed_at`, which only the user does.
enum Change {
    Read(String, String, i64, DateTime<Utc>),
    Problem(String, String, Option<(i64, DateTime<Utc>)>),
    Back(String),
    Moved(String, Found),
    New(Found),
    Missing(String),
}

fn write(conn: &Connection, changes: Vec<Change>) -> Result<()> {
    let now = Utc::now();
    let tx = conn.unchecked_transaction()?;
    for change in changes {
        match change {
            Change::Read(id, hash, size, modified) => tx.execute(
                "UPDATE documents SET content_hash = ?, size = ?, modified = ?,
                        missing_since = NULL, problem = NULL WHERE id = ?",
                params![hash, size, modified, id],
            )?,
            Change::Problem(id, why, stamp) => tx.execute(
                "UPDATE documents SET problem = ?, size = COALESCE(?, size),
                        modified = COALESCE(?, modified), missing_since = NULL WHERE id = ?",
                params![why, stamp.map(|s| s.0), stamp.map(|s| s.1), id],
            )?,
            Change::Back(id) => tx.execute(
                "UPDATE documents SET missing_since = NULL WHERE id = ?",
                params![id],
            )?,
            Change::Moved(id, f) => tx.execute(
                "UPDATE documents SET path = ?, name = ?, size = ?, modified = ?,
                        missing_since = NULL, problem = NULL WHERE id = ?",
                params![f.path, f.name, f.size, f.modified, id],
            )?,
            Change::New(f) => tx.execute(
                "INSERT INTO documents (id, path, kind, name, content_hash, size, modified, seen)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    uuid::Uuid::new_v4().to_string(),
                    f.path,
                    f.kind,
                    f.name,
                    f.content_hash,
                    f.size,
                    f.modified,
                    now
                ],
            )?,
            Change::Missing(id) => tx.execute(
                "UPDATE documents SET missing_since = ? WHERE id = ?",
                params![now, id],
            )?,
        };
    }
    tx.commit()?;
    Ok(())
}

fn scan_once(
    db: &Mutex<Connection>,
    roots: &[PathBuf],
    left_out: &mut HashMap<PathBuf, (u64, SystemTime)>,
) -> Result<Report> {
    let listed = rows(&db.lock().unwrap())?;
    let by_path: HashMap<&str, &Row> = listed.iter().map(|r| (r.path.as_str(), r)).collect();
    let walk = walk(roots);
    let mut report = Report::default();
    let mut changes = Vec::new();
    let mut new = Vec::new();
    for (path, kind, size, modified) in &walk.files {
        let (kind, stamp) = (*kind, (*size as i64, DateTime::<Utc>::from(*modified)));
        let row = by_path.get(path.as_str());
        match row {
            Some(row)
                if (row.size, row.modified) == stamp
                    && !row
                        .problem
                        .as_ref()
                        .is_some_and(|p| p.starts_with(UNOPENED)) =>
            {
                if row.missing {
                    changes.push(Change::Back(row.id.clone()));
                }
                continue;
            }
            None if left_out.get(Path::new(path)) == Some(&(*size, *modified)) => continue,
            _ => {}
        }
        report.read += 1;
        match (row, read(path, kind)) {
            (Some(row), Contents::Document(hash)) => {
                changes.push(Change::Read(row.id.clone(), hash, stamp.0, stamp.1));
            }
            (Some(row), Contents::Other(why)) => {
                changes.push(Change::Problem(row.id.clone(), why, Some(stamp)));
            }
            (Some(row), Contents::Unopened(why)) => {
                if row.missing || row.problem.as_ref() != Some(&why) {
                    changes.push(Change::Problem(row.id.clone(), why, None));
                }
            }
            (None, Contents::Document(content_hash)) => new.push(Found {
                name: Path::new(path)
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                path: path.clone(),
                kind,
                content_hash,
                size: stamp.0,
                modified: stamp.1,
            }),
            (None, Contents::Other(_)) => {
                left_out.insert(PathBuf::from(path), (*size, *modified));
            }
            (None, Contents::Unopened(_)) => {}
        }
    }

    let there: HashSet<&str> = walk.files.iter().map(|f| f.0.as_str()).collect();
    let mut gone: Vec<&Row> = listed
        .iter()
        .filter(|r| !there.contains(r.path.as_str()) && !walk.hides(Path::new(&r.path)))
        .collect();
    // A new file with the bytes of one that is gone is that document, moved
    // or renamed; one with the same name is taken first.
    for found in new {
        let same = |r: &&Row| r.kind == found.kind && r.content_hash == found.content_hash;
        let at = gone
            .iter()
            .position(|r| same(r) && r.name == found.name)
            .or_else(|| gone.iter().position(same));
        changes.push(match at {
            Some(at) => Change::Moved(gone.remove(at).id.clone(), found),
            None => Change::New(found),
        });
    }
    changes.extend(
        gone.into_iter()
            .filter(|r| !r.missing)
            .map(|r| Change::Missing(r.id.clone())),
    );

    report.changed = !changes.is_empty();
    if report.changed {
        write(&db.lock().unwrap(), changes)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    const PATCH: &str = r#"{"rhizome":1,"app":"shard","nodes":[]}"#;

    /// A Documents folder and a catalogue of its own, removed on drop.
    struct Fixture {
        dir: PathBuf,
        db: Db,
        scanner: Scanner,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("strata-docs-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
            Self {
                dir,
                db,
                scanner: Scanner::default(),
            }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.join("preset.nz").join(rel)
        }

        fn write(&self, rel: &str, text: &str) -> PathBuf {
            let path = self.path(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn rename(&self, from: &str, to: &str) {
            let to = self.path(to);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::rename(self.path(from), to).unwrap();
        }

        fn scan(&self) -> Report {
            self.scanner.scan(&self.db.0, &roots(&self.dir)).unwrap()
        }

        fn list(&self) -> Vec<Document> {
            list(&self.db.0.lock().unwrap()).unwrap()
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = self.list().into_iter().map(|d| d.name).collect();
            names.sort();
            names
        }

        fn only(&self) -> Document {
            let mut all = self.list();
            assert_eq!(all.len(), 1, "{all:?}");
            all.remove(0)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    #[test]
    fn lists_current_documents_in_the_app_and_project_folders_and_changes_none() {
        let f = Fixture::new();
        let files = [
            f.write("Shard/a.shard", PATCH),
            f.write("Oblique/b.oblique", r#"{"rhizome":1,"app":"oblique"}"#),
            f.write("Fault/deep/er/c.fault", r#"{"rhizome":1,"nodes":[]}"#),
            f.write(
                "Map & Territory/d.campaign",
                r#"{"rhizome":1,"app":"campaign"}"#,
            ),
            f.write("Projects/Bark/Shard/e.shard", PATCH),
        ];
        f.write("Shard/old.shard", r#"{"version":3}"#);
        f.write("Shard/broken.shard", "{");
        f.write("Shard/newer.shard", r#"{"rhizome":2}"#);
        f.write("Shard/other.json", PATCH);
        f.write("Shard/.hidden/h.shard", PATCH);
        f.write("Elsewhere/out.shard", PATCH);
        std::os::unix::fs::symlink(f.path("Shard"), f.path("Shard/loop")).unwrap();
        let before: Vec<_> = files.iter().map(|p| stamp_of(p)).collect();

        let report = f.scan();

        assert!(report.changed);
        assert_eq!(
            f.names(),
            ["a.shard", "b.oblique", "c.fault", "d.campaign", "e.shard"]
        );
        let kinds: HashSet<String> = f.list().into_iter().map(|d| d.kind).collect();
        assert_eq!(kinds.len(), 4);
        assert_eq!(
            files.iter().map(|p| stamp_of(p)).collect::<Vec<_>>(),
            before
        );
    }

    fn stamp_of(path: &Path) -> (Vec<u8>, SystemTime) {
        (
            std::fs::read(path).unwrap(),
            std::fs::metadata(path).unwrap().modified().unwrap(),
        )
    }

    #[test]
    fn a_file_is_read_again_only_when_its_size_or_date_changed() {
        let f = Fixture::new();
        let path = f.write("Shard/a.shard", PATCH);
        f.write("Shard/old.shard", r#"{"version":3}"#);
        assert_eq!(f.scan().read, 2);
        assert_eq!(f.scan(), Report::default());

        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let report = f.scan();
        assert_eq!(report.read, 1);
        assert!(report.changed);
        assert_eq!(f.only().modified, DateTime::<Utc>::from(later));
    }

    #[test]
    fn a_moved_or_renamed_file_keeps_its_entry() {
        let f = Fixture::new();
        f.write("Shard/a.shard", PATCH);
        f.scan();
        let before = f.only();

        f.rename("Shard/a.shard", "Projects/Bark/renamed.shard");
        assert!(f.scan().changed);

        let after = f.only();
        assert_eq!(after.id, before.id);
        assert_eq!(after.name, "renamed.shard");
        assert!(after.path.ends_with("Projects/Bark/renamed.shard"));
        assert_eq!(after.missing_since, None);
    }

    #[test]
    fn a_copy_is_a_second_entry() {
        let f = Fixture::new();
        f.write("Shard/a.shard", PATCH);
        f.scan();
        f.write("Shard/a copy.shard", PATCH);
        f.scan();
        assert_eq!(f.names(), ["a copy.shard", "a.shard"]);
    }

    #[test]
    fn a_missing_file_stays_marked_until_it_is_back() {
        let f = Fixture::new();
        let path = f.write("Shard/a.shard", PATCH);
        f.scan();
        let id = f.only().id;

        std::fs::remove_file(&path).unwrap();
        assert!(f.scan().changed);
        let gone = f.only();
        assert_eq!(gone.id, id);
        assert!(gone.missing_since.is_some());
        assert!(!f.scan().changed, "marked once");
        assert_eq!(f.only().missing_since, gone.missing_since);

        f.write("Fault/unrelated.fault", r#"{"rhizome":1}"#);
        f.scan();
        f.write("Shard/a.shard", PATCH);
        assert!(f.scan().changed);
        let back = f.list().into_iter().find(|d| d.id == id).unwrap();
        assert_eq!(back.missing_since, None);
    }

    #[test]
    fn a_removed_document_stays_off_the_list_and_undo_brings_it_back() {
        let f = Fixture::new();
        let path = f.write("Shard/a.shard", PATCH);
        f.scan();
        let step = {
            let conn = f.db.0.lock().unwrap();
            let id = list(&conn).unwrap()[0].id.clone();
            let step = remove(&conn, std::slice::from_ref(&id)).unwrap().unwrap();
            assert!(remove(&conn, &[id]).unwrap().is_none(), "already removed");
            step
        };
        assert_eq!(step.label, "Remove Document from Strata");
        assert!(path.exists(), "the file stays");

        f.write(
            "Shard/a.shard",
            r#"{"rhizome":1,"app":"shard","nodes":[1]}"#,
        );
        f.scan();
        assert!(f.list().is_empty(), "saved again, still removed");
        f.rename("Shard/a.shard", "Shard/b.shard");
        f.scan();
        assert!(f.list().is_empty(), "moved, still removed");

        (step.undo)(&f.db.0.lock().unwrap()).unwrap();
        assert_eq!(f.only().name, "b.shard");
        (step.redo)(&f.db.0.lock().unwrap()).unwrap();
        assert!(f.list().is_empty());
    }

    #[test]
    fn a_listed_file_that_stops_being_readable_keeps_its_entry_and_says_why() {
        let f = Fixture::new();
        f.write("Shard/a.shard", PATCH);
        f.scan();
        for (text, why) in [
            ("{", "damaged"),
            (r#"{"rhizome":2}"#, "newer"),
            (r#"{"version":3}"#, "older"),
            (r#"{"rhizome":1,"app":"fault"}"#, "Fault"),
        ] {
            f.write("Shard/a.shard", text);
            f.scan();
            let problem = f.only().problem.unwrap_or_default();
            assert!(problem.contains(why), "{text}: {problem}");
        }
        f.write("Shard/a.shard", PATCH);
        f.scan();
        assert_eq!(f.only().problem, None);
    }

    #[test]
    fn a_file_another_app_wrote_is_not_listed_as_the_kind_its_name_says() {
        let f = Fixture::new();
        f.write("Shard/a.shard", r#"{"rhizome":1,"app":"fault"}"#);
        f.scan();
        assert!(f.list().is_empty());
    }

    #[test]
    fn a_folder_that_cannot_be_opened_marks_nothing_missing() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        f.write("Shard/sub/a.shard", PATCH);
        f.scan();
        let sub = f.path("Shard/sub");
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        f.scan();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(f.only().missing_since, None);
    }
}
