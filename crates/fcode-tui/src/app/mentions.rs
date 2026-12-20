// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Fuzzy `@` file-mention matching and token helpers for the TUI.

/// Return matched character indices for a case-insensitive fuzzy subsequence.
#[must_use]
pub fn fuzzy_indices(file: &str, query: &str) -> Option<Vec<usize>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Some(Vec::new());
    }
    let hay = file.to_lowercase();
    let base_start = hay.rfind('/').map_or(0, |index| index + 1);
    let base = &hay[base_start..];
    if let Some(direct) = base.find(&needle) {
        return Some((base_start + direct..base_start + direct + needle.len()).collect());
    }
    if let Some(mut indices) = subsequence_indices(base, &needle) {
        for index in &mut indices {
            *index += base_start;
        }
        return Some(indices);
    }
    if let Some(direct) = hay.find(&needle) {
        return Some((direct..direct + needle.len()).collect());
    }
    subsequence_indices(&hay, &needle)
}

fn subsequence_indices(hay: &str, needle: &str) -> Option<Vec<usize>> {
    let mut indices = Vec::new();
    let mut cursor = 0;
    for ch in needle.chars() {
        let found = hay[cursor..]
            .char_indices()
            .find(|(_, candidate)| *candidate == ch || (ch == ' ' && *candidate == '-'))
            .map(|(offset, _)| cursor + offset);
        let found = found?;
        indices.push(found);
        cursor = found + ch.len_utf8();
    }
    Some(indices)
}

/// Fuzzy-rank workspace files for the mention picker.
#[must_use]
pub fn fuzzy_match_files(files: &[String], query: &str, limit: usize) -> Vec<String> {
    let needle = query.trim().to_lowercase();
    let mut matches: Vec<(i64, String)> = files
        .iter()
        .filter_map(|file| {
            let indices = fuzzy_indices(file, query)?;
            let lower = file.to_lowercase();
            let slash = lower.rfind('/');
            let base_start = slash.map_or(0, |index| index + 1);
            let base = lower.rsplit('/').next().unwrap_or(&lower);
            let mut score: i64 = if needle.is_empty() {
                0
            } else if base.starts_with(&needle) {
                120
            } else if base.contains(&needle) {
                80
            } else if lower.contains(&needle) {
                55
            } else if indices.first().is_some_and(|index| *index >= base_start) {
                72
            } else {
                0
            };
            for pair in indices.windows(2) {
                if pair[1] == pair[0] + 1 {
                    score += 8;
                }
            }
            score -= i64::try_from(lower.len() / 25).unwrap_or(0);
            Some((score, file.clone()))
        })
        .collect();
    matches.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.len().cmp(&right.1.len()))
            .then_with(|| left.1.cmp(&right.1))
    });
    matches
        .into_iter()
        .take(limit)
        .map(|(_, file)| file)
        .collect()
}

/// Extract the active `@query` token ending at the cursor.
#[must_use]
pub fn mention_query(input: &str, cursor_chars: usize) -> Option<String> {
    let before: String = input.chars().take(cursor_chars).collect();
    let token = before
        .rsplit(|ch: char| ch.is_whitespace())
        .next()
        .unwrap_or("");
    token.strip_prefix('@').map(|query| {
        query
            .replace("\\@", "@")
            .replace("\\.", ".")
            .replace("\\ ", " ")
    })
}

/// Replace the active `@query` token with the chosen file mention.
#[must_use]
pub fn apply_mention(input: &str, cursor_chars: usize, file: &str) -> (String, usize) {
    let chars: Vec<char> = input.chars().collect();
    let cursor = cursor_chars.min(chars.len());
    let before: String = chars[..cursor].iter().collect();
    let after: String = chars[cursor..].iter().collect();
    let token_start = before
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let prefix = &before[..token_start];
    let escaped = file
        .replace('\\', "\\\\")
        .replace(' ', "\\ ")
        .replace('@', "\\@");
    let replaced = format!("{prefix}@{escaped} ");
    let cursor_chars = replaced.chars().count();
    (format!("{replaced}{after}"), cursor_chars)
}

/// Unique referenced files matching known workspace files.
#[must_use]
pub fn parse_mention_paths(text: &str, files: &[String]) -> Vec<String> {
    let known = files
        .iter()
        .map(String::as_str)
        .collect::<std::collections::HashSet<_>>();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let Some(raw) = token.strip_prefix('@') else {
            continue;
        };
        let path = raw
            .replace("\\@", "@")
            .replace("\\.", ".")
            .replace("\\ ", " ");
        if known.contains(path.as_str()) && seen.insert(path.clone()) {
            out.push(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<String> {
        vec![
            "src/main.rs".to_string(),
            "src/components/composer.ts".to_string(),
            "README.md".to_string(),
            "docs/architecture.md".to_string(),
        ]
    }

    #[test]
    fn fuzzy_matches_prefer_basename_and_preserve_order() {
        let matched = fuzzy_match_files(&files(), "cmps", 10);
        assert_eq!(
            matched.first().map(String::as_str),
            Some("src/components/composer.ts")
        );
        let matched = fuzzy_match_files(&files(), "readme", 10);
        assert_eq!(matched, vec!["README.md".to_string()]);
        assert!(fuzzy_match_files(&files(), "zzzz", 10).is_empty());
    }

    #[test]
    fn mention_query_and_apply_replace_only_active_token() {
        let input = "check @comp and more";
        let cursor = "check @comp".chars().count();
        assert_eq!(mention_query(input, cursor).as_deref(), Some("comp"));
        let (next, next_cursor) =
            apply_mention("check @comp", cursor, "src/components/composer.ts");
        assert_eq!(next, "check @src/components/composer.ts ");
        assert_eq!(next_cursor, next.chars().count());
        assert!(mention_query("plain text", 4).is_none());
    }

    #[test]
    fn parse_paths_returns_only_known_unique_files() {
        let text = "read @src/main.rs and @missing.rs and @src/main.rs again";
        assert_eq!(
            parse_mention_paths(text, &files()),
            vec!["src/main.rs".to_string()]
        );
    }

    #[test]
    fn mention_tokens_escape_at_and_reject_mid_word_at() {
        let input = "check @comp";
        let cursor = input.chars().count();
        let (next, _) = apply_mention(input, cursor, "src/email@handler.rs");
        assert_eq!(next, "check @src/email\\@handler.rs ");
        assert_eq!(
            parse_mention_paths(&next, &["src/email@handler.rs".to_string()]),
            vec!["src/email@handler.rs".to_string()]
        );
        assert!(mention_query("mail user@comp", 14).is_none());
    }
}
