//! German by translation (describe.md, "German by translation"): the model
//! has already described the image in English; the same model, text only,
//! translates the description and maps the tags, and the result is the
//! image's `'de'` row. Two calls, with no image and no tools; the English
//! row stays and is indexed beside it.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::Result;
use preset_agent_kit::client::{self, Failure, Model};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value as Json};

use crate::db::Db;
use crate::describe::prompt::{
    strip_fence, Described, ParseError, MAX_TAGS, TAG_MAP_PROMPT, TRANSLATE_MAX_TOKENS,
    TRANSLATE_PROMPT,
};
use crate::ingest::stages::description::{
    write_described_in, write_failed_in, Config, Outcome, Stop, LANGUAGE, LANGUAGE_DE, PRESET,
    SEED, STAGE_VERSION_DE, TOO_SLOW, UNREADABLE,
};

/// What a call came to: the answer, or why it was unusable twice; a `Stop`
/// is the server or the user, and records nothing.
type Answer<T> = Result<Result<T, &'static str>, Stop>;

/// A text-only request: no image, no tools, greedy, seeded.
pub fn request(model: &str, prompt: &str, input: &str) -> Json {
    let message = json!({ "role": "user", "content": format!("{prompt}{input}") });
    let mut body = client::body(
        model,
        &[message],
        &Json::Null,
        true,
        TRANSLATE_MAX_TOKENS,
        &PRESET,
    );
    body["seed"] = json!(SEED);
    body
}

/// Asks, reads the reply with `read`, and asks once more when it isn't
/// usable: a reply cut off at the token limit, or one `read` refuses.
fn ask<M: Model, T>(
    model: &mut M,
    cfg: &Config,
    body: &Json,
    cancel: &AtomicBool,
    read: impl Fn(&str) -> Option<T>,
) -> Answer<T> {
    let mut reason = UNREADABLE;
    for _attempt in 0..2 {
        let deadline = Instant::now() + cfg.budget;
        match model.turn(body, deadline, cancel, &mut |_| {}) {
            Ok(turn) => {
                let usable = turn.finish.as_deref() != Some("length");
                match usable.then(|| read(&turn.text)).flatten() {
                    Some(answer) => return Ok(Ok(answer)),
                    None => reason = UNREADABLE,
                }
            }
            Err(Failure::Looping) => reason = UNREADABLE,
            Err(Failure::Time) => reason = TOO_SLOW,
            Err(Failure::Cancelled) => return Err(Stop::Cancelled),
            Err(Failure::Http(message) | Failure::Unreachable(message)) => {
                return Err(Stop::Server(message))
            }
            Err(_) => reason = UNREADABLE,
        }
    }
    Ok(Err(reason))
}

/// The German description: the model's plain-text reply, trimmed. An empty
/// reply, or one cut off at the token limit, is a failure.
pub fn translate_description<M: Model>(
    model: &mut M,
    cfg: &Config,
    cancel: &AtomicBool,
    english: &str,
) -> Answer<String> {
    let body = request(&cfg.model, TRANSLATE_PROMPT, english);
    ask(model, cfg, &body, cancel, |text| {
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    })
}

/// The German tags, one per English tag, in the English order. No tags, no
/// call.
pub fn map_tags<M: Model>(
    model: &mut M,
    cfg: &Config,
    cancel: &AtomicBool,
    tags: &[String],
) -> Answer<Vec<String>> {
    if tags.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let input = serde_json::to_string(tags).unwrap_or_default();
    let body = request(&cfg.model, TAG_MAP_PROMPT, &input);
    ask(model, cfg, &body, cancel, |text| {
        parse_tag_map(text, tags).ok()
    })
}

/// Reads `{english: german}`. A tag the reply lacks or leaves empty keeps its
/// English word; entries for tags that weren't asked about are ignored. The
/// result is lower-cased, free of repeats and capped at `MAX_TAGS`.
pub fn parse_tag_map(reply: &str, tags: &[String]) -> Result<Vec<String>, ParseError> {
    let map: Map<String, Json> = serde_json::from_str(strip_fence(reply.trim()))
        .map_err(|e| ParseError::NotJson(e.to_string()))?;
    let lookup = |tag: &str| -> Option<String> {
        let found = map.get(tag).or_else(|| {
            map.iter()
                .find(|(k, _)| k.trim().eq_ignore_ascii_case(tag))
                .map(|(_, v)| v)
        });
        let german = found?.as_str()?.trim().to_lowercase();
        (!german.is_empty()).then_some(german)
    };
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let german = lookup(tag).unwrap_or_else(|| tag.clone());
        if !out.contains(&german) {
            out.push(german);
        }
        if out.len() == MAX_TAGS {
            break;
        }
    }
    Ok(out)
}

/// The English row's text, when it is `ok`.
fn english(conn: &Connection, image_id: &str) -> Result<Option<Described>> {
    let row = conn
        .query_row(
            "SELECT description, tags, kind FROM image_description
              WHERE image_id = ? AND language = ? AND status = 'ok'",
            params![image_id, LANGUAGE],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?;
    Ok(row.map(|(description, tags, kind)| Described {
        description: description.unwrap_or_default(),
        tags: tags
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        kind: kind.unwrap_or_default(),
    }))
}

/// Translates one image's English row into its German row: the description,
/// then the tags, the kind copied (the five kind words stay as they are, so
/// the search finds them either way). A bad answer twice stores a failed
/// German row and leaves the English one `ok`. A field the user edited in
/// German keeps its text. The catalog is not locked while the model works.
pub fn run<M: Model>(
    model: &mut M,
    cfg: &Config,
    db: &Db,
    image_id: &str,
    cancel: &AtomicBool,
) -> Result<Outcome, Stop> {
    let Some(en) = english(&db.0.lock().unwrap(), image_id)? else {
        return Ok(Outcome::Failed("There is no English description".into()));
    };
    let fail = |reason: &'static str| -> Result<Outcome, Stop> {
        write_failed_in(
            &db.0.lock().unwrap(),
            image_id,
            LANGUAGE_DE,
            STAGE_VERSION_DE,
            &cfg.model,
            reason,
        )?;
        Ok(Outcome::Failed(reason.into()))
    };
    let description = match translate_description(model, cfg, cancel, &en.description)? {
        Ok(d) => d,
        Err(reason) => return fail(reason),
    };
    let tags = match map_tags(model, cfg, cancel, &en.tags)? {
        Ok(t) => t,
        Err(reason) => return fail(reason),
    };
    let german = Described {
        description,
        tags,
        kind: en.kind,
    };
    write_described_in(
        &db.0.lock().unwrap(),
        image_id,
        LANGUAGE_DE,
        STAGE_VERSION_DE,
        &cfg.model,
        &german,
    )?;
    Ok(Outcome::Described)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_tag_mapped() {
        let t = tags(&["dolphins", "boat"]);
        let got = parse_tag_map(r#"{"dolphins":"Delfine","boat":"boot"}"#, &t).unwrap();
        assert_eq!(got, ["delfine", "boot"]);
    }

    #[test]
    fn a_missing_or_empty_entry_keeps_the_english_tag() {
        let t = tags(&["dolphins", "boat", "sea"]);
        let got = parse_tag_map(r#"{"dolphins":"delfine","sea":"  "}"#, &t).unwrap();
        assert_eq!(got, ["delfine", "boat", "sea"]);
    }

    #[test]
    fn extras_are_ignored_and_case_and_repeats_are_cleaned() {
        let t = tags(&["Dog", "puppy", "beach"]);
        let reply = "```json\n{\"dog\":\"Hund\",\"puppy\":\"hund\",\"beach\":\"Strand\",\"cat\":\"katze\"}\n```";
        let got = parse_tag_map(reply, &t).unwrap();
        assert_eq!(got, ["hund", "strand"]);
    }

    #[test]
    fn a_reply_that_is_not_a_json_object_is_an_error() {
        let t = tags(&["dog"]);
        assert!(matches!(
            parse_tag_map("Hund", &t),
            Err(ParseError::NotJson(_))
        ));
        assert!(parse_tag_map(r#"["hund"]"#, &t).is_err());
    }

    #[test]
    fn the_request_has_no_image_and_no_tools() {
        let body = request("m", TRANSLATE_PROMPT, "A dog.");
        assert_eq!(body["seed"], 7);
        assert_eq!(body["temperature"], 0.0);
        assert!(body.get("tools").is_none());
        let content = body["messages"][0]["content"].as_str().unwrap();
        assert!(content.starts_with("Translate this photo"));
        assert!(content.ends_with("A dog."));
    }
}
