//! Describe: a local model writes a description and tags for each image, and
//! another embeds them for search by meaning. This module holds what the
//! user set in Settings ▸ Description and starts the describing pass
//! (`pass`); the stage itself is `ingest::stages::description`.
//!
//! `settings` and `auto` are the only readers of the `describe.*`
//! preference ids.

pub mod edit;
pub mod pass;
pub mod prompt;
pub mod properties;
pub mod rerank;
#[cfg(test)]
pub mod test_server;
pub mod translate;
pub mod vector;

use std::sync::Arc;

use preset_agent_kit::client::{self, Http, ModelEntry};
use preset_preferences::Preferences;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::preferences::{
    DESCRIBE_API_KEY, DESCRIBE_AUTO, DESCRIBE_BASE_URL, DESCRIBE_EMBEDDING_MODEL,
    DESCRIBE_LANGUAGE, DESCRIBE_MODEL, DESCRIBE_RERANK_MODEL,
};
use crate::store::StoreRoot;
use pass::{Control, HeavyJob, Pass, Start, Timing};

/// The language the descriptions and tags are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    German,
}

impl Language {
    /// The preference value (`describe.language`).
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::German => "de",
        }
    }

    fn from_code(code: &str) -> Self {
        if code == "de" {
            Language::German
        } else {
            Language::English
        }
    }
}

/// Everything the user set. `embedding_model` is empty until they pick one:
/// describing works without it, search by meaning doesn't.
#[derive(Debug, Clone)]
pub struct DescribeSettings {
    /// Server, key and model, in the form the agent kit's client takes.
    pub client: client::Settings,
    pub embedding_model: String,
    pub language: Language,
}

/// The language Settings starts on: German for a German system, else English.
pub fn default_language() -> &'static str {
    language_for_locale(sys_locale::get_locale().as_deref())
}

fn language_for_locale(locale: Option<&str>) -> &'static str {
    match locale {
        Some(l) if l.to_ascii_lowercase().starts_with("de") => Language::German.code(),
        _ => Language::English.code(),
    }
}

/// The saved settings, or `None` until a server and a model are set. An
/// empty model means not set, never "whatever is loaded".
pub fn settings(prefs: &Preferences) -> Option<DescribeSettings> {
    let text = |id: &str| prefs.get_text(id).unwrap_or_default().trim().to_string();
    let base_url = text(DESCRIBE_BASE_URL);
    let model = text(DESCRIBE_MODEL);
    if base_url.is_empty() || model.is_empty() {
        return None;
    }
    Some(DescribeSettings {
        client: client::Settings {
            base_url,
            model,
            api_key: text(DESCRIBE_API_KEY),
            ..client::Settings::default()
        },
        embedding_model: text(DESCRIBE_EMBEDDING_MODEL),
        language: Language::from_code(&text(DESCRIBE_LANGUAGE)),
    })
}

/// Whether new images are described without being asked for.
pub fn auto(prefs: &Preferences) -> bool {
    prefs.get_bool(DESCRIBE_AUTO).unwrap_or(false)
}

/// What the first-run question needs to say.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FirstRun {
    /// Library images waiting for a description.
    pub pending: usize,
    /// `pending` times the configured model's kept median, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

/// The first-run question, or `None` when `describe.auto` is already on, no
/// model is set, or nothing is pending.
pub fn first_run(
    prefs: &Preferences,
    conn: &rusqlite::Connection,
) -> anyhow::Result<Option<FirstRun>> {
    if auto(prefs) {
        return Ok(None);
    }
    let Some(s) = settings(prefs) else {
        return Ok(None);
    };
    let pending = pass::pending(conn)?.len();
    if pending == 0 {
        return Ok(None);
    }
    // With Deutsch set the rate (the vision call) is multiplied by the calls
    // an image takes.
    let calls = if s.language == Language::German {
        pass::CALLS_WITH_GERMAN
    } else {
        1
    };
    let seconds = pass::kept_rate(conn, &s.client.model)?
        .map(|ms| (ms * calls * pending as u64).div_ceil(1000));
    Ok(Some(FirstRun { pending, seconds }))
}

/// The language Properties and the pass use now; English until a model is set.
pub fn language(prefs: &Preferences) -> Language {
    settings(prefs).map_or(Language::English, |s| s.language)
}

/// Whether the pass writes German now, and from when. Read by the pass
/// before each image, so the setting applies at once.
pub fn translation(prefs: &Preferences, db: &Db) -> pass::Translate {
    pass::Translate {
        on: language(prefs) == Language::German,
        since: since(&db.0.lock().unwrap()),
    }
}

/// The key in `describe_state` that holds the answer to the language question.
const TRANSLATE_SINCE: &str = "translate_since";

/// When the language question was answered, kept in the library's
/// `describe_state`; missing or unreadable means no limit.
fn since(conn: &rusqlite::Connection) -> Option<chrono::DateTime<chrono::Utc>> {
    let text: String = conn
        .query_row(
            "SELECT value FROM describe_state WHERE key = ?",
            [TRANSLATE_SINCE],
            |r| r.get(0),
        )
        .ok()?;
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
}

/// The language question's numbers: how many images already have an English
/// description and no German one, and how long the model would need.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LanguageInfo {
    pub missing: usize,
    /// `missing` times the model's kept rate times `CALLS_WITH_GERMAN`; absent
    /// when the model has no rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

/// The question "Describe N images in Deutsch too?": what Describe would
/// translate (no limit by time). Hours only when a model is set and has a
/// kept rate.
pub fn language_info(
    prefs: &Preferences,
    conn: &rusqlite::Connection,
) -> anyhow::Result<LanguageInfo> {
    let missing = pass::pending_german(conn, None)?.len();
    let seconds = match settings(prefs) {
        Some(s) => pass::kept_rate(conn, &s.client.model)?
            .map(|ms| (ms * pass::CALLS_WITH_GERMAN * missing as u64).div_ceil(1000)),
        None => None,
    };
    Ok(LanguageInfo { missing, seconds })
}

/// Keeps the answer: German from the epoch (every described image) or from
/// now (images described from now on).
fn record_answer(conn: &rusqlite::Connection, all: bool) -> Result<(), String> {
    let since = if all {
        chrono::DateTime::UNIX_EPOCH
    } else {
        chrono::Utc::now()
    };
    conn.execute(
        "INSERT INTO describe_state (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![TRANSLATE_SINCE, since.to_rfc3339()],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The answer to the language question. Describe (`all`) translates every
/// described image and starts the pass; Only New Images leaves the existing
/// ones and translates what is described from now on. Returns how many
/// images the pass takes on.
pub fn answer_language(
    app: &AppHandle,
    prefs: &Preferences,
    state: &DescribeState,
    all: bool,
) -> Result<usize, String> {
    record_answer(&state.db().0.lock().unwrap(), all)?;
    if !all || settings(prefs).is_none() {
        return Ok(0);
    }
    let n = pass::pending_german(&state.db().0.lock().unwrap(), None)
        .map_err(|e| e.to_string())?
        .len();
    let start = state.control().enqueue(Vec::new(), false);
    spawn(app, start);
    Ok(n)
}

/// The describing pass's state, managed by Tauri. One pass at a time.
pub struct DescribeState {
    pass: Arc<Pass>,
}

impl DescribeState {
    /// `embedding_model` reads the Search model as it is now, so the pass
    /// embeds with a model picked while it runs.
    pub fn new(
        db: Arc<Db>,
        store: StoreRoot,
        heavy: HeavyJob,
        embedding_model: pass::ModelNow,
        translate: pass::TranslateNow,
    ) -> Self {
        Self {
            pass: Arc::new(Pass {
                db,
                store,
                embedding_model,
                translate,
                control: Arc::new(Control::default()),
                heavy,
                timing: Timing::default(),
            }),
        }
    }

    pub fn control(&self) -> &Control {
        &self.pass.control
    }

    pub fn db(&self) -> &Db {
        &self.pass.db
    }
}

/// Starts a pass thread when `start` says so.
pub fn spawn(app: &AppHandle, start: Start) {
    if !start.0 {
        return;
    }
    let pass = app.state::<DescribeState>().pass.clone();
    let prefs = app.state::<Preferences>().inner().clone();
    let app = app.clone();
    std::thread::spawn(move || {
        pass.run(
            || settings(&prefs).map(|s| s.client),
            |p| {
                let _ = app.emit(pass::PROGRESS_EVENT, p);
            },
        );
    });
}

/// At launch: picks up where the last session stopped, when it describes
/// by itself.
pub fn schedule(app: &AppHandle) {
    kick(app);
}

/// New images arrived (an import finished): wakes the pass or starts one,
/// when a model is set and `describe.auto` is on.
pub fn kick(app: &AppHandle) {
    let (Some(state), Some(prefs)) = (
        app.try_state::<DescribeState>(),
        app.try_state::<Preferences>(),
    ) else {
        return;
    };
    if !auto(&prefs) || settings(&prefs).is_none() {
        return;
    }
    let start = state.control().kick();
    spawn(app, start);
}

/// A model server the Settings dropdown offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownServer {
    pub name: String,
    pub base_url: String,
    /// Host and port, for a second line of text.
    pub address: String,
}

/// The agent kit's `KNOWN_SERVERS`, the one list.
pub fn servers() -> Vec<KnownServer> {
    client::KNOWN_SERVERS
        .iter()
        .map(|(name, url)| KnownServer {
            name: (*name).to_string(),
            base_url: (*url).to_string(),
            address: client::address(url),
        })
        .collect()
}

fn http(base_url: String, api_key: String) -> Http {
    Http::new(&client::Settings {
        base_url,
        api_key,
        ..client::Settings::default()
    })
}

/// The vision models the server at `base_url` offers: a text-only, speech
/// or embedding model can't describe an image. Blocking.
pub fn chat_models(base_url: String, api_key: String) -> Result<Vec<ModelEntry>, String> {
    http(base_url, api_key).vision_models()
}

/// The embedding models the server offers. Blocking.
pub fn embedding_models(base_url: String, api_key: String) -> Result<Vec<ModelEntry>, String> {
    http(base_url, api_key).embedding_models()
}

/// The rerankers the server offers. Blocking.
pub fn rerank_models(base_url: String, api_key: String) -> Result<Vec<ModelEntry>, String> {
    http(base_url, api_key).rerank_models()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::schema;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;

    fn prefs() -> (Preferences, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("strata-describe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Preferences::open(
            schema(Path::new("/tmp/store"), Path::new("/tmp/catalog.sqlite")),
            dir.join("preferences.toml"),
        );
        (p, dir)
    }

    #[test]
    fn settings_are_none_until_a_model_is_set() {
        let (p, dir) = prefs();
        assert!(settings(&p).is_none());
        p.set(DESCRIBE_MODEL, "qwen3-vl-8b").unwrap();
        let s = settings(&p).expect("server and model are set");
        assert_eq!(s.client.model, "qwen3-vl-8b");
        assert_eq!(s.client.base_url, client::KNOWN_SERVERS[0].1);
        assert!(s.embedding_model.is_empty());
        p.set(DESCRIBE_EMBEDDING_MODEL, "qwen3-embedding").unwrap();
        p.set(DESCRIBE_API_KEY, " k ").unwrap();
        p.set(DESCRIBE_LANGUAGE, "de").unwrap();
        let s = settings(&p).unwrap();
        assert_eq!(s.embedding_model, "qwen3-embedding");
        assert_eq!(s.client.api_key, "k");
        assert_eq!(s.language, Language::German);
        p.set(DESCRIBE_BASE_URL, "").unwrap();
        assert!(settings(&p).is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn german_is_on_with_deutsch_and_from_the_recorded_answer() {
        let (p, dir) = prefs();
        let db = Db::open(&dir.join("catalog.sqlite")).unwrap();
        p.set(DESCRIBE_MODEL, "qwen3-vl-8b").unwrap();
        assert_eq!(
            translation(&p, &db),
            pass::Translate {
                on: false,
                since: None
            }
        );
        p.set(DESCRIBE_LANGUAGE, "de").unwrap();
        assert_eq!(
            translation(&p, &db),
            pass::Translate {
                on: true,
                since: None
            }
        );
        record_answer(&db.0.lock().unwrap(), true).unwrap();
        assert_eq!(
            translation(&p, &db).since,
            Some(chrono::DateTime::UNIX_EPOCH)
        );
        record_answer(&db.0.lock().unwrap(), false).unwrap();
        let since = translation(&p, &db).since.unwrap();
        assert!(chrono::Utc::now() - since < chrono::Duration::seconds(5));
        p.set(DESCRIBE_LANGUAGE, "en").unwrap();
        assert!(
            !translation(&p, &db).on,
            "back to English stops translating"
        );
        assert_eq!(language(&p), Language::English);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn language_follows_the_locale() {
        assert_eq!(language_for_locale(Some("de-DE")), "de");
        assert_eq!(language_for_locale(Some("en-NZ")), "en");
        assert_eq!(language_for_locale(None), "en");
    }

    #[test]
    fn servers_are_the_known_ones() {
        let s = servers();
        assert_eq!(s.len(), client::KNOWN_SERVERS.len());
        assert_eq!(s[0].name, "oMLX");
        assert_eq!(s[0].address, "localhost:8000");
        assert_eq!(s[1].name, "LM Studio");
    }

    /// Answers every request with `body` until the process ends; returns the base URL.
    fn stub(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        format!("http://127.0.0.1:{port}/v1")
    }

    // LM Studio's listing: chat, vision and embedding models with a type.
    const LM_STUDIO: &str = r#"{"data":[
        {"id":"qwen3-vl-8b-instruct","type":"vlm","state":"loaded"},
        {"id":"qwen/qwen3-8b","type":"llm","state":"loaded"},
        {"id":"text-embedding-qwen3-embedding-0.6b","type":"embeddings","state":"not-loaded"}]}"#;

    #[test]
    fn models_are_split_by_kind() {
        let url = stub(LM_STUDIO);
        let chat: Vec<_> = chat_models(url.clone(), String::new())
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(chat, ["qwen3-vl-8b-instruct"]);
        let embed: Vec<_> = embedding_models(url, String::new())
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(embed, ["text-embedding-qwen3-embedding-0.6b"]);
    }

    #[test]
    fn a_dead_address_says_nothing_answers() {
        // Bind, note the port, drop: nothing listens there any more.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let err = chat_models(format!("http://127.0.0.1:{port}/v1"), String::new()).unwrap_err();
        assert!(err.contains("Nothing answers"), "{err}");
    }
}

/// The Search model as saved now, with the server it is asked on; an empty
/// name means search by meaning is off.
pub fn embedding_model(prefs: &Preferences) -> vector::ModelRef {
    let text = |id: &str| prefs.get_text(id).unwrap_or_default().trim().to_string();
    vector::ModelRef::new(text(DESCRIBE_EMBEDDING_MODEL), text(DESCRIBE_BASE_URL))
}

/// The Rerank model as saved now, with the server it is asked on; an empty
/// name means meaning hits are kept by cosine alone (`rerank::fallback`).
pub fn rerank_model(prefs: &Preferences) -> vector::ModelRef {
    let text = |id: &str| prefs.get_text(id).unwrap_or_default().trim().to_string();
    vector::ModelRef::new(text(DESCRIBE_RERANK_MODEL), text(DESCRIBE_BASE_URL))
}

/// The images that match `typed` by meaning with their cosine, nearest
/// first, or none when search by meaning is off, nothing is embedded yet,
/// the query is shorter than three characters, or the server doesn't answer
/// in time. Never an error: search carries on with words alone. Only images
/// that pass `filters` count towards the cap.
///
/// After a change of Search model, the vectors of the model that was in use
/// keep answering until the new one covers every described image
/// (`vector::serving`); the query is embedded with that model, on its server.
pub fn meaning_hits(
    db: &Db,
    prefs: &Preferences,
    cache: &Arc<vector::QueryCache>,
    typed: &str,
    filters: vector::Filters,
) -> Vec<(String, f32)> {
    let typed = typed.trim();
    let Some(s) = settings(prefs) else {
        return Vec::new();
    };
    if s.embedding_model.is_empty() || typed.chars().count() < 3 {
        return Vec::new();
    }
    let wanted = embedding_model(prefs);
    let serving = match vector::serving(&db.0.lock().unwrap(), &wanted) {
        Ok(Some(serving)) => serving,
        _ => return Vec::new(),
    };
    let mut client = s.client.clone();
    if !serving.server.is_empty() {
        client.base_url = serving.server.clone();
    }
    let embedder = Arc::new(Http::new(&client));
    let style = vector::query_style(&serving.name);
    let Some(query) = vector::query_vector(
        cache,
        embedder,
        serving.id,
        &serving.name,
        &format!("{}{typed}", style.prefix),
        vector::QUERY_BUDGET,
    ) else {
        return Vec::new();
    };
    let conn = db.0.lock().unwrap();
    vector::nearest(
        &conn,
        serving.id,
        &query,
        style.floor,
        vector::MEANING_CAP,
        filters,
    )
    .unwrap_or_default()
}

/// The meaning tier of a search: the images that match `typed` only by
/// meaning (`word_hits` are taken out, so the reranker never sees them),
/// kept by the reranker and ordered by its score; or, with no Rerank model
/// or a reranker that can't answer, those at or above `rerank::FALLBACK_CUTOFF`
/// by cosine. Never an error.
pub fn meaning_tier(
    db: &Db,
    prefs: &Preferences,
    queries: &Arc<vector::QueryCache>,
    reranks: &Arc<rerank::RerankState>,
    typed: &str,
    filters: vector::Filters,
    word_hits: &[String],
) -> Vec<String> {
    let words: std::collections::HashSet<&str> = word_hits.iter().map(String::as_str).collect();
    let hits: Vec<(String, f32)> = meaning_hits(db, prefs, queries, typed, filters)
        .into_iter()
        .filter(|(id, _)| !words.contains(id.as_str()))
        .collect();
    let Some(s) = settings(prefs).filter(|_| !hits.is_empty()) else {
        return Vec::new();
    };
    let candidates: Vec<rerank::Candidate> = {
        let conn = db.0.lock().unwrap();
        hits.into_iter()
            .filter_map(|(id, cosine)| {
                let document = vector::embedding_text(&conn, &id).ok().flatten()?;
                Some(rerank::Candidate {
                    id,
                    cosine,
                    document,
                })
            })
            .collect()
    };
    let model = rerank_model(prefs);
    if !model.is_empty() {
        let reranker = Arc::new(Http::new(&s.client));
        if let Some(ids) = rerank::rerank_meaning(
            reranks,
            reranker,
            &model,
            typed.trim(),
            &candidates,
            rerank::RERANK_BUDGET,
        ) {
            return ids;
        }
    }
    rerank::fallback(&candidates)
}

/// After an edit: makes the image's vector again, on its own thread and
/// best effort. A failure leaves the old vector until the next catch-up.
pub fn embed_in_background(db: Arc<Db>, prefs: &Preferences, image_id: String) {
    let Some(s) = settings(prefs) else { return };
    let model = embedding_model(prefs);
    if model.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let http = Http::new(&s.client);
        if let Err(e) = vector::embed_image(&db, &http, &model, &image_id) {
            eprintln!("describe: embedding {image_id} failed: {e}");
        }
    });
}

/// What the re-embed question needs: the Search model, how many descriptions
/// have no vector from it, and the model whose vectors search keeps using
/// until they have (`None` when there is none).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmbedStatus {
    pub model: String,
    pub pending: usize,
    pub keeps: Option<String>,
}

/// `None` when no Search model is set or nothing waits for a vector.
pub fn embed_status(prefs: &Preferences, conn: &rusqlite::Connection) -> Option<EmbedStatus> {
    let wanted = embedding_model(prefs);
    if wanted.is_empty() || settings(prefs).is_none() {
        return None;
    }
    let pending = vector::pending(conn, &wanted).ok()?.len();
    if pending == 0 {
        return None;
    }
    let keeps = vector::serving(conn, &wanted)
        .ok()
        .flatten()
        .filter(|s| s.name != wanted.name || (!s.server.is_empty() && s.server != wanted.server))
        .map(|s| s.name);
    Some(EmbedStatus {
        model: wanted.name,
        pending,
        keeps,
    })
}

/// Makes every missing vector with the saved Search model, and switches
/// search over to it once it covers every described image.
pub fn reembed(db: &Db, prefs: &Preferences) -> Result<usize, String> {
    let s = settings(prefs).ok_or("No model server is set up.")?;
    if s.embedding_model.is_empty() {
        return Err("No Search model is set.".into());
    }
    vector::embed_pending(db, &Http::new(&s.client), &embedding_model(prefs))
}
