//! What the describing model is asked, and how its answer is read.
//!
//! The answer is JSON by instruction only: never `response_format`, which
//! makes LM Studio answer empty (agent-kit's `body`). Runaway tag lists are
//! held off by the prompt's "at most 12", `MAX_TOKENS`, and `parse`, which
//! keeps the first `MAX_TAGS`.

use serde::Deserialize;
use serde_json::Value as Json;

/// The English prompt: prompt D of the search eval (describe.md, Search
/// eval, 2026-12-11). Longer than the proof of concept's, with the kind of
/// image, its look and its mood, so searches in a person's own words find
/// it. It goes in the user message beside the image, as it was measured.
pub const PROMPT: &str = "You catalogue an image library so people can find images later by describing them in their own words. \
Look at the image and answer with JSON only, no prose, no code fence:\n\
{\"description\": \"<two or three plain sentences: what is shown and where; \
what kind of image it is (photo, drawing, render, scan, micrograph) and its style; \
the main shapes, colours and textures; the mood or feeling it gives (for example calm, eerie, playful, unsettling)>\", \
\"tags\": [\"<at most 12 lowercase single words or short nouns a person might search for: \
objects, animals, people (by role, never by name), materials, place, season, activity, colours, text visible>\"], \
\"kind\": \"<the kind of image in one or two plain words, such as photo, screenshot, document, illustration, render, scan, micrograph>\"}\n\
Name only what you can see. Write in English.";

/// The German description, from the English one: the proof of concept's
/// route C (describe.md, 2026-12-09), asked for as plain text. The English
/// description follows the prompt.
pub const TRANSLATE_PROMPT: &str = "Translate this photo catalogue description from English into natural German, \
as a German native speaker would write it. Use common everyday words, never invented compounds; \
if unsure of a word, choose a more general common one. Keep names, brands and text that appears \
in the photo exactly as they are. Answer with the German text only: no quotation marks, no notes.\n\n";

/// The German tags, from the English ones: route D, an English-to-German map
/// with one entry per tag. The tags, as a JSON array, follow the prompt.
pub const TAG_MAP_PROMPT: &str =
    "Give the German word a German speaker would type into a photo search for each English \
search tag below. Use common everyday German, lowercase, one or two words; never leave \
an English word unless it is a name, brand or text printed in the photo. Answer with a \
JSON object only, mapping each English tag to its German tag: {\"<english>\": \"<deutsch>\"}\n\n";

/// A translation of a two-to-three-sentence description is about 150
/// tokens; room for the tags' map too.
pub const TRANSLATE_MAX_TOKENS: u32 = 500;

/// A description with its tags is about 150 tokens; 650 leaves room (the
/// eval saw no reply cut short) and still stops a runaway tag list.
pub const MAX_TOKENS: u32 = 650;

/// Tags kept from an answer, in the model's order.
pub const MAX_TAGS: usize = 12;

/// What the model said about one image, cleaned up.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    pub description: String,
    pub tags: Vec<String>,
    /// The kind of image in the model's own words, lowercased; may be empty.
    /// An open word: a fixed list failed images whose kind fell outside it.
    pub kind: String,
}

/// Why an answer couldn't be used. Each is retried once.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ParseError {
    #[error("the answer was cut off at the token limit")]
    Truncated,
    #[error("the answer wasn't JSON: {0}")]
    NotJson(String),
    #[error("the answer had no description")]
    NoDescription,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    description: Json,
    #[serde(default)]
    tags: Json,
    #[serde(default)]
    kind: Json,
}

/// Reads a reply. `finish` is the server's finish reason: `length` means
/// the answer was cut off, and a cut-off tag list is not kept.
pub fn parse(reply: &str, finish: Option<&str>) -> Result<Described, ParseError> {
    if finish == Some("length") {
        return Err(ParseError::Truncated);
    }
    let text = strip_fence(reply.trim());
    let raw: Raw = serde_json::from_str(text).map_err(|e| ParseError::NotJson(e.to_string()))?;
    let description = raw.description.as_str().unwrap_or_default().trim();
    if description.is_empty() {
        return Err(ParseError::NoDescription);
    }
    let kind = raw.kind.as_str().unwrap_or_default().trim().to_lowercase();
    let mut tags: Vec<String> = Vec::new();
    for tag in raw.tags.as_array().into_iter().flatten() {
        let Some(tag) = tag.as_str() else { continue };
        let tag = tag.trim().to_lowercase();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
        if tags.len() == MAX_TAGS {
            break;
        }
    }
    Ok(Described {
        description: description.to_string(),
        tags,
        kind,
    })
}

/// The text inside a Markdown code fence, or the text as it is.
pub fn strip_fence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    // Drop the language tag line (```json).
    let rest = rest.split_once('\n').map_or("", |(_, body)| body);
    rest.trim_end().strip_suffix("```").unwrap_or(rest).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"description":"Two dolphins near a boat.","tags":["Dolphins","boat"," sea "],"kind":"Photo"}"#;

    #[test]
    fn a_valid_answer_is_cleaned_up() {
        let d = parse(GOOD, Some("stop")).unwrap();
        assert_eq!(d.description, "Two dolphins near a boat.");
        assert_eq!(d.tags, ["dolphins", "boat", "sea"]);
        assert_eq!(d.kind, "photo");
    }

    #[test]
    fn a_fenced_answer_is_read() {
        let fenced = format!("```json\n{GOOD}\n```");
        assert_eq!(parse(&fenced, None).unwrap().tags.len(), 3);
    }

    #[test]
    fn a_truncated_answer_fails() {
        assert_eq!(parse(GOOD, Some("length")), Err(ParseError::Truncated));
    }

    #[test]
    fn any_kind_is_kept_and_none_is_empty() {
        let reply = r#"{"description":"Cells.","tags":[],"kind":" Micrograph "}"#;
        assert_eq!(parse(reply, None).unwrap().kind, "micrograph");
        let reply = r#"{"description":"A cat.","tags":[]}"#;
        assert_eq!(parse(reply, None).unwrap().kind, "");
    }

    #[test]
    fn forty_tags_are_capped_and_deduplicated() {
        let tags: Vec<String> = (0..40).map(|n| format!("\"Tag{}\"", n % 5)).collect();
        let mut tags = tags.join(",");
        tags.push_str(",\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"");
        let reply = format!(r#"{{"description":"x","tags":[{tags}],"kind":"render"}}"#);
        let d = parse(&reply, None).unwrap();
        assert_eq!(
            d.tags,
            ["tag0", "tag1", "tag2", "tag3", "tag4", "a", "b", "c", "d", "e", "f", "g"]
        );
    }

    #[test]
    fn an_empty_answer_fails() {
        assert!(matches!(parse("", None), Err(ParseError::NotJson(_))));
        assert_eq!(
            parse(r#"{"description":" ","kind":"photo"}"#, None),
            Err(ParseError::NoDescription)
        );
    }
}
