// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Deterministic local reranking for hybrid memory search.
//!
//! The default reranker is fully offline and uses character trigram TF-IDF-like
//! cosine similarity. No network calls are made.

use std::collections::BTreeMap;

/// Search mode for memory queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// Existing exact/FTS behavior (default). Deterministic and unchanged.
    #[default]
    Exact,
    /// FTS5 candidate retrieval plus deterministic local reranking.
    Hybrid,
}

/// Optional local reranker hook.
///
/// Implementations must be deterministic for the same inputs and must not make
/// remote network calls unless the user explicitly configured that behavior.
pub trait LocalReranker: Send + Sync {
    /// Score similarity in the 0.0..=1.0 range (higher is better).
    fn score(&self, query: &str, document: &str) -> f64;
}

/// Default offline trigram reranker.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrigramReranker;

impl LocalReranker for TrigramReranker {
    fn score(&self, query: &str, document: &str) -> f64 {
        trigram_cosine_similarity(query, document)
    }
}

/// Compute deterministic character trigram cosine similarity.
#[must_use]
pub fn trigram_cosine_similarity(left: &str, right: &str) -> f64 {
    let left = vectorize(left);
    let right = vectorize(right);
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut left_norm = 0.0_f64;
    for value in left.values() {
        left_norm += value * value;
    }
    let mut right_norm = 0.0_f64;
    for (key, value) in &right {
        right_norm += value * value;
        if let Some(left_value) = left.get(key) {
            dot += left_value * value;
        }
    }
    if left_norm <= f64::EPSILON || right_norm <= f64::EPSILON {
        return 0.0;
    }
    (dot / (left_norm.sqrt() * right_norm.sqrt())).clamp(0.0, 1.0)
}

fn vectorize(input: &str) -> BTreeMap<String, f64> {
    let normalized = normalize(input);
    if normalized.is_empty() {
        return BTreeMap::new();
    }
    let chars: Vec<char> = normalized.chars().collect();
    let mut counts: BTreeMap<String, f64> = BTreeMap::new();
    if chars.len() < 3 {
        let token: String = chars.into_iter().collect();
        counts.insert(token, 1.0);
        return counts;
    }
    for window in chars.windows(3) {
        let gram: String = window.iter().collect();
        *counts.entry(gram).or_insert(0.0) += 1.0;
    }
    // Lightweight TF smoothing: 1 + ln(tf)
    for value in counts.values_mut() {
        *value = 1.0 + (*value).ln();
    }
    counts
}

fn normalize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_space = true;
    for ch in input.chars().flat_map(char::to_lowercase) {
        let mapped = if ch.is_alphanumeric() { ch } else { ' ' };
        if mapped == ' ' {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(mapped);
            last_space = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigram_similarity_is_deterministic_and_offline() {
        let query = "allocator memory leak";
        let doc = "memory leak in the allocator";
        let a = trigram_cosine_similarity(query, doc);
        let b = trigram_cosine_similarity(query, doc);
        assert_eq!(a.to_bits(), b.to_bits());
        assert!(a > 0.6);
    }

    #[test]
    fn unrelated_text_scores_low() {
        let score = trigram_cosine_similarity("allocator memory leak", "banana pancake recipe");
        assert!(score < 0.15);
    }
}
