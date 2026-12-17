// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Gitignore-aware repository search with nucleo fuzzy matching.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ignore::WalkBuilder;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};

use crate::error::ToolsError;
use crate::policy::{Access, Policy};

/// Maximum file size scanned by search (2 MiB).
pub const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Default result cap.
pub const DEFAULT_SEARCH_LIMIT: usize = 100;
/// Hard result cap.
pub const MAX_SEARCH_LIMIT: usize = 500;

/// Whether a hit matched file content or only its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    /// Matched a line.
    Content,
    /// Matched the file path but no line.
    Path,
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// Matched file, relative to the search root when possible.
    pub path: PathBuf,
    /// 1-based line number for content hits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Matched line text for content hits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Match kind.
    pub kind: SearchKind,
    /// Nucleo score; higher is better.
    pub score: u32,
}

/// Repository search engine.
#[derive(Debug, Clone)]
pub struct SearchEngine {
    root: PathBuf,
    limit: usize,
    policy: Option<Arc<Policy>>,
}

impl SearchEngine {
    /// Build an engine rooted at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            limit: DEFAULT_SEARCH_LIMIT,
            policy: None,
        }
    }

    /// Gate every candidate file through a workspace policy before reading it.
    ///
    /// Search is read-only, but a symlink or a file swapped between the walk
    /// and the read must not escape the workspace. With a policy attached the
    /// canonical candidate is re-authorized for every file and reads use the
    /// resolved path.
    #[must_use]
    pub fn with_policy(mut self, policy: Arc<Policy>) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Override the result limit, clamped to [`MAX_SEARCH_LIMIT`].
    #[must_use]
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.clamp(1, MAX_SEARCH_LIMIT);
        self
    }

    /// Search tracked/unignored files for a fuzzy query.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::InvalidQuery`] for an empty query and
    /// [`ToolsError::Walk`] for traversal failures.
    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>, ToolsError> {
        if query.trim().is_empty() {
            return Err(ToolsError::InvalidQuery(
                "search query must not be empty".to_string(),
            ));
        }
        let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut buffer = Vec::new();
        let mut hits = Vec::new();

        let walker = WalkBuilder::new(&self.root)
            .hidden(false)
            .git_ignore(true)
            .git_global(false)
            .require_git(false)
            .build();
        for entry in walker {
            let entry = entry.map_err(|error| ToolsError::Walk(error.to_string()))?;
            if !entry
                .file_type()
                .is_some_and(|file_type| file_type.is_file())
            {
                continue;
            }
            let entry_path = entry.path();
            let path = if let Some(policy) = &self.policy {
                match policy.authorize_path(entry_path, Access::Read) {
                    Ok(resolved) => resolved,
                    Err(_) => continue,
                }
            } else {
                entry_path.to_path_buf()
            };
            let path = path.as_path();
            let metadata = match fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            if metadata.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(path) else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let display = path.strip_prefix(&self.root).unwrap_or(path);
            let display_text = display.to_string_lossy();
            let path_score = pattern
                .score(Utf32Str::new(&display_text, &mut buffer), &mut matcher)
                .unwrap_or(0);
            let mut line_hit = false;
            for (index, line) in text.lines().enumerate() {
                if let Some(score) = pattern.score(Utf32Str::new(line, &mut buffer), &mut matcher) {
                    line_hit = true;
                    hits.push(SearchHit {
                        path: display.to_path_buf(),
                        line: u32::try_from(index + 1).ok(),
                        text: Some(line.chars().take(400).collect()),
                        kind: SearchKind::Content,
                        score: score.saturating_add(path_score / 4),
                    });
                }
            }
            if path_score > 0 && !line_hit {
                hits.push(SearchHit {
                    path: display.to_path_buf(),
                    line: None,
                    text: None,
                    kind: SearchKind::Path,
                    score: path_score,
                });
            }
        }

        hits.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.path.cmp(&right.path))
                .then_with(|| left.line.cmp(&right.line))
        });
        hits.truncate(self.limit);
        Ok(hits)
    }

    /// Search root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(dir.path().join("src")).expect("src");
        fs::create_dir_all(dir.path().join("docs")).expect("docs");
        fs::write(dir.path().join(".gitignore"), "ignored.txt\n").expect("gitignore");
        fs::write(
            dir.path().join("src/main.rs"),
            "fn main() {\n    let memory_leak = true;\n}\n",
        )
        .expect("main");
        fs::write(dir.path().join("docs/memory.md"), "notes\n").expect("docs");
        fs::write(dir.path().join("ignored.txt"), "memory leak\n").expect("ignored");
        let mut binary = fs::File::create(dir.path().join("binary.bin")).expect("binary");
        binary.write_all(&[0, 1, 2, 3]).expect("binary write");
        dir
    }

    #[test]
    fn search_respects_gitignore_and_finds_content_and_paths() {
        let dir = repo();
        let hits = SearchEngine::new(dir.path())
            .search("memory")
            .expect("search");
        assert!(hits.iter().all(|hit| hit.path != Path::new("ignored.txt")));
        assert!(hits.iter().any(|hit| hit.path == Path::new("src/main.rs")
            && hit.line == Some(2)
            && hit.kind == SearchKind::Content));
        assert!(
            hits.iter()
                .any(|hit| hit.path == Path::new("docs/memory.md") && hit.kind == SearchKind::Path)
        );
        assert!(hits.iter().all(|hit| hit.path != Path::new("binary.bin")));
    }

    #[test]
    fn fuzzy_matching_is_case_insensitive() {
        let dir = repo();
        let hits = SearchEngine::new(dir.path())
            .search("MMRY")
            .expect("search");
        assert!(
            hits.iter()
                .any(|hit| hit.path == Path::new("docs/memory.md"))
        );
        assert!(
            hits.iter()
                .any(|hit| hit.text.as_deref() == Some("    let memory_leak = true;"))
        );
    }

    #[test]
    fn policy_gate_skips_files_outside_the_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).expect("inner");
        std::fs::write(inner.join("inside.txt"), "needle inside\n").expect("inside");
        std::fs::write(dir.path().join("outside.txt"), "needle outside\n").expect("outside");
        let policy = Arc::new(Policy::new(&inner).expect("policy"));
        let engine = SearchEngine::new(dir.path()).with_policy(policy);
        let hits = engine.search("needle").expect("search");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("inside.txt"));
    }

    #[test]
    fn limit_is_clamped_and_empty_queries_are_rejected() {
        let dir = repo();
        let hits = SearchEngine::new(dir.path())
            .with_limit(1)
            .search("e")
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert!(matches!(
            SearchEngine::new(dir.path()).search("  "),
            Err(ToolsError::InvalidQuery(_))
        ));
        assert_eq!(
            SearchEngine::new(dir.path()).with_limit(9999).limit,
            MAX_SEARCH_LIMIT
        );
    }
}
