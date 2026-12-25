//! Strata's preference declaration. The mechanics (file, validation,
//! commands, event) are `preset-preferences`; this file is only what Strata
//! has knobs for and what they default to.
//!
//! Ids are `section.key` and are the wire format the frontend uses too.

use std::path::Path;

use preset_preferences::{options, pref, section, Kind, Preferences, Schema};

pub const RETENTION_DAYS: &str = "library.retention_days";
pub const DEFAULT_SORT: &str = "library.default_sort";
pub const CONCURRENCY: &str = "ingest.concurrency";
pub const EXTENSION_ALLOW_LIST: &str = "ingest.extension_allow_list";
pub const KEEP_SOURCE_FILES: &str = "ingest.keep_source_files";
pub const STORE_ROOT: &str = "catalog.store_root";
pub const DB_PATH: &str = "catalog.db_path";
pub const THEME: &str = "appearance.theme";
pub const DESCRIBE_BASE_URL: &str = "describe.base_url";
pub const DESCRIBE_API_KEY: &str = "describe.api_key";
pub const DESCRIBE_MODEL: &str = "describe.model";
pub const DESCRIBE_EMBEDDING_MODEL: &str = "describe.embedding_model";
pub const DESCRIBE_RERANK_MODEL: &str = "describe.rerank_model";
pub const DESCRIBE_LANGUAGE: &str = "describe.language";
pub const DESCRIBE_AUTO: &str = "describe.auto";

pub const FILE_VERSION: u32 = 1;

/// Built at startup because the catalog paths are resolved then.
pub fn schema(store_root: &Path, db_path: &Path) -> Schema {
    let cpus = num_cpus::get() as i64;
    Schema {
        version: FILE_VERSION,
        pages: vec![],
        sections: vec![
            section("library", "Library"),
            section("ingest", "Ingest"),
            section("catalog", "Catalog"),
            section("appearance", "Appearance"),
            // The Description page in Settings draws these as dropdowns (the
            // custom fields in src/features/describe); the plain inputs sit
            // behind Advanced.
            section("describe", "Description values").advanced(),
        ],
        prefs: vec![
            pref(
                RETENTION_DAYS,
                "Keep trashed images for",
                Kind::Int { min: Some(1), max: Some(365) },
                30,
            )
            .help("Days before the Trash is emptied for good. Checked at launch."),
            pref(
                DEFAULT_SORT,
                "Default sort",
                Kind::Select {
                    options: options(&[
                        ("imported", "Imported"),
                        ("filename", "Filename"),
                        ("created", "Created"),
                        ("updated", "Updated"),
                        ("colour", "Colour"),
                        ("orientation", "Orientation"),
                    ]),
                },
                "imported",
            )
            .help("Sort the Library opens with. Changing the sort in the rail is remembered separately."),
            pref(
                CONCURRENCY,
                "Parallel imports",
                Kind::Int { min: Some(1), max: Some(cpus.max(1)) },
                (cpus / 2).max(1),
            )
            .help("Files processed at once. Takes effect on the next import."),
            pref(
                EXTENSION_ALLOW_LIST,
                "File types",
                Kind::List,
                &["jpg", "jpeg", "png", "exr"][..],
            )
            .help("Extensions an import picks up. Only JPEG, PNG and EXR can be read, so this narrows, it does not widen."),
            pref(
                KEEP_SOURCE_FILES,
                "Leave source files in place",
                Kind::Bool,
                true,
            )
            .help("Off: a source file moves to the system Trash once it is imported or found to be a duplicate."),
            pref(
                STORE_ROOT,
                "Library store",
                Kind::ReadonlyPath,
                store_root.to_string_lossy().as_ref(),
            ),
            pref(
                DB_PATH,
                "Library catalog",
                Kind::ReadonlyPath,
                db_path.to_string_lossy().as_ref(),
            ),
            pref(
                THEME,
                "Theme",
                Kind::Select {
                    options: options(&[("system", "System"), ("light", "Light"), ("dark", "Dark")]),
                },
                "system",
            ),
            pref(
                DESCRIBE_BASE_URL,
                "Model server",
                Kind::Text,
                preset_agent_kit::client::KNOWN_SERVERS[0].1,
            ),
            pref(DESCRIBE_API_KEY, "API key", Kind::Text, "")
                .help("Only for a server that asks for one. Kept as plain text in the preferences file."),
            pref(DESCRIBE_MODEL, "Model", Kind::Text, "")
                .help("The vision model that describes images. Empty means not set."),
            pref(DESCRIBE_EMBEDDING_MODEL, "Search model", Kind::Text, "")
                .help("The embedding model that finds images by meaning. Empty means not set."),
            pref(DESCRIBE_RERANK_MODEL, "Rerank model", Kind::Text, "").help(
                "The model that decides which meaning matches are real. Measured with Qwen3-Reranker-0.6B. Empty means not set.",
            ),
            pref(
                DESCRIBE_LANGUAGE,
                "Language",
                Kind::Select {
                    options: options(&[("en", "English"), ("de", "Deutsch")]),
                },
                crate::describe::default_language(),
            ),
            pref(
                DESCRIBE_AUTO,
                "Describe new images automatically",
                Kind::Bool,
                false,
            )
            .help("On: the pass describes the library and each import, at launch and as images arrive."),
        ],
    }
}

/// The read-only catalog paths always show where the library is, even when
/// the preferences file still names an older location.
pub fn restate_catalog_paths(prefs: &Preferences, store_root: &Path, db_path: &Path) {
    for (id, path) in [(STORE_ROOT, store_root), (DB_PATH, db_path)] {
        let current = path.to_string_lossy().into_owned();
        if prefs.get_text(id).as_deref() != Some(current.as_str()) {
            if let Err(e) = prefs.set(id, current) {
                eprintln!("preferences: could not restate {id}: {e}");
            }
        }
    }
}

/// Adds `exr` to a saved list of file types that is still the old default, or
/// an import would pass EXR files over. Once: `marker` records it, so a list
/// narrowed again afterwards stays narrowed.
pub fn add_exr_once(prefs: &Preferences, marker: &Path) {
    if marker.exists() {
        return;
    }
    let old = ["jpg", "jpeg", "png"];
    if prefs
        .get_list(EXTENSION_ALLOW_LIST)
        .is_some_and(|l| l == old)
    {
        let new: Vec<String> = old.iter().chain(&["exr"]).map(|s| s.to_string()).collect();
        if let Err(e) = prefs.set(EXTENSION_ALLOW_LIST, new) {
            eprintln!("preferences: could not add exr: {e}");
            return;
        }
    }
    if let Err(e) = std::fs::write(marker, "") {
        eprintln!("preferences: could not record that exr was added: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_catalog_paths_are_restated() {
        let dir = std::env::temp_dir().join(format!("strata-prefs-{}", uuid::Uuid::new_v4()));
        let file = dir.join("preferences.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &file,
            "version = 1\n[catalog]\ndb_path = \"/old/strata.duckdb\"\nstore_root = \"/old/store\"\n",
        )
        .unwrap();
        let (store, db) = (Path::new("/new/store"), Path::new("/new/catalog.sqlite"));
        let prefs = Preferences::open(schema(store, db), &file);
        assert_eq!(
            prefs.get_text(DB_PATH).as_deref(),
            Some("/old/strata.duckdb")
        );
        restate_catalog_paths(&prefs, store, db);
        assert_eq!(
            prefs.get_text(DB_PATH).as_deref(),
            Some("/new/catalog.sqlite")
        );
        assert_eq!(prefs.get_text(STORE_ROOT).as_deref(), Some("/new/store"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn declaration_is_well_formed() {
        schema(Path::new("/tmp/store"), Path::new("/tmp/catalog.sqlite")).assert_valid();
    }

    #[test]
    fn exr_joins_the_old_default_list_once() {
        let dir = std::env::temp_dir().join(format!("strata-prefs-{}", uuid::Uuid::new_v4()));
        let file = dir.join("preferences.toml");
        std::fs::create_dir_all(&dir).unwrap();
        let old = "version = 1\n[ingest]\nextension_allow_list = [\"jpg\", \"jpeg\", \"png\"]\n";
        std::fs::write(&file, old).unwrap();
        let (store, db) = (Path::new("/s"), Path::new("/c.sqlite"));
        let marker = dir.join("exr-added");
        let list = |p: &Preferences| p.get_list(EXTENSION_ALLOW_LIST).unwrap();

        let prefs = Preferences::open(schema(store, db), &file);
        add_exr_once(&prefs, &marker);
        assert_eq!(list(&prefs), ["jpg", "jpeg", "png", "exr"]);

        // Narrowed again by hand: it stays.
        std::fs::write(&file, old).unwrap();
        let prefs = Preferences::open(schema(store, db), &file);
        add_exr_once(&prefs, &marker);
        assert_eq!(list(&prefs), ["jpg", "jpeg", "png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
