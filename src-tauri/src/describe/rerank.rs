//! The second pass over meaning-only hits. The embedder finds the images
//! nearest a query by cosine; the reranker reads the query and each
//! description together and says which really match. A search for something
//! the library lacks then shows nothing, instead of the nearest few.
//!
//! Only meaning-only hits come here (`describe::meaning_tier`): exact-word
//! hits are never sent and never dropped (`search::fuse`).
//!
//! Without a rerank model, or on a server with no rerank route, the meaning
//! tier keeps the hits at or above a fixed cosine (`FALLBACK_CUTOFF`).

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use preset_agent_kit::client::{Http, Reranked};

use super::vector::ModelRef;

/// A meaning hit stays at this rerank score or above. Measured with
/// Qwen3-Reranker-0.6B (guidance describe.md, Empty-search eval,
/// 2026-12-12); another reranker's scores may sit on another scale.
pub const RERANK_KEEP: f32 = 0.01;

/// Without a reranker, a meaning hit stays at this cosine or above.
pub const FALLBACK_CUTOFF: f32 = 0.5;

/// How long a search waits for the scores before it falls back. A late
/// answer still lands in the cache, so the next search of the same text has it.
pub const RERANK_BUDGET: Duration = Duration::from_secs(4);

/// Score lists kept for the session.
const CACHE_SIZE: usize = 32;

/// Whatever scores documents against a query; the agent kit's client in the
/// app, a script in tests.
pub trait Reranker {
    fn rerank(&self, model: &str, query: &str, documents: &[&str]) -> Result<Reranked, String>;
}

impl Reranker for Http {
    fn rerank(&self, model: &str, query: &str, documents: &[&str]) -> Result<Reranked, String> {
        Http::rerank(self, model, query, documents)
    }
}

/// A meaning-only hit with what the reranker reads: the text `embed_image`
/// embedded, so it judges what the embedder saw.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub cosine: f32,
    pub document: String,
}

/// Server, model, query and the documents scored.
type Key = (String, String, String, Vec<String>);

/// What the session remembers about reranking.
#[derive(Default)]
pub struct RerankState {
    scores: Mutex<HashMap<Key, Vec<f32>>>,
    /// (server, model) pairs the server has no rerank route for.
    unsupported: Mutex<HashSet<(String, String)>>,
    /// One request at a time, so the grid and the count of one search make
    /// one request between them: the second finds the first's scores.
    gate: Mutex<()>,
}

impl RerankState {
    fn cached(&self, key: &Key) -> Option<Vec<f32>> {
        self.scores.lock().unwrap().get(key).cloned()
    }

    fn keep(&self, key: Key, scores: Vec<f32>) {
        let mut map = self.scores.lock().unwrap();
        if map.len() >= CACHE_SIZE {
            map.clear();
        }
        map.insert(key, scores);
    }

    fn is_unsupported(&self, model: &ModelRef) -> bool {
        self.unsupported
            .lock()
            .unwrap()
            .contains(&(model.server.clone(), model.name.clone()))
    }

    fn mark_unsupported(&self, model: &ModelRef) {
        self.unsupported
            .lock()
            .unwrap()
            .insert((model.server.clone(), model.name.clone()));
    }
}

/// The candidates the reranker keeps, best score first, the nearer by cosine
/// first among equal scores. `scores[i]` belongs to `candidates[i]`.
pub fn kept(candidates: &[Candidate], scores: &[f32]) -> Vec<String> {
    let mut hits: Vec<(&Candidate, f32)> = candidates
        .iter()
        .zip(scores.iter().copied())
        .filter(|(_, s)| *s >= RERANK_KEEP)
        .collect();
    hits.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cosine.total_cmp(&a.0.cosine)));
    hits.into_iter().map(|(c, _)| c.id.clone()).collect()
}

/// The candidates at or above `FALLBACK_CUTOFF`, in the order given.
pub fn fallback(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .filter(|c| c.cosine >= FALLBACK_CUTOFF)
        .map(|c| c.id.clone())
        .collect()
}

/// The ids the reranker keeps, best first, or `None` when the caller should
/// fall back: the server has no rerank route (remembered for the session),
/// it failed, or it didn't answer within `budget` (this search only).
pub fn rerank_meaning(
    state: &Arc<RerankState>,
    reranker: Arc<dyn Reranker + Send + Sync>,
    model: &ModelRef,
    query: &str,
    candidates: &[Candidate],
    budget: Duration,
) -> Option<Vec<String>> {
    if candidates.is_empty() {
        return Some(Vec::new());
    }
    if state.is_unsupported(model) {
        return None;
    }
    let key: Key = (
        model.server.clone(),
        model.name.clone(),
        query.to_string(),
        candidates.iter().map(|c| c.document.clone()).collect(),
    );
    if let Some(scores) = state.cached(&key) {
        return Some(kept(candidates, &scores));
    }
    let (tx, rx) = mpsc::channel();
    let (state, model) = (state.clone(), model.clone());
    std::thread::spawn(move || {
        let _one_at_a_time = state.gate.lock().unwrap();
        if let Some(scores) = state.cached(&key) {
            let _ = tx.send(Some(scores));
            return;
        }
        if state.is_unsupported(&model) {
            let _ = tx.send(None);
            return;
        }
        let documents: Vec<&str> = key.3.iter().map(String::as_str).collect();
        let scores = match reranker.rerank(&model.name, &key.2, &documents) {
            Ok(Reranked::Scores(scores)) if scores.len() == documents.len() => {
                state.keep(key.clone(), scores.clone());
                Some(scores)
            }
            Ok(Reranked::Unsupported) => {
                state.mark_unsupported(&model);
                None
            }
            _ => None,
        };
        let _ = tx.send(scores);
    });
    let scores = rx.recv_timeout(budget).ok().flatten()?;
    Some(kept(candidates, &scores))
}

#[cfg(test)]
mod tests;
