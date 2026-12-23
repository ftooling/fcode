// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-session notes stored beside the append-only journal.
//!
//! Notes are user-authored annotations attached to one session. They are kept
//! in the same SQLite database as the journal so session deletion cascades,
//! backup and recovery stay atomic, and exports can include them with the
//! transcript without a second store.

use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};

/// Maximum note title length in Unicode scalar values.
pub const MAX_NOTE_TITLE_CHARS: usize = 120;
/// Maximum note body length in characters.
pub const MAX_NOTE_BODY_CHARS: usize = 10_000;

/// One persisted per-session note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionNote {
    /// Stable note identifier.
    pub id: String,
    /// Owning session.
    pub session_id: SessionId,
    /// Single-line title (1..=120 characters).
    pub title: String,
    /// Optional multi-line note body.
    pub body: String,
    /// Creation timestamp.
    pub created_at: jiff::Timestamp,
}

/// Strips terminal escape sequences and disallowed control characters while
/// normalizing line endings. Tabs and newlines are preserved.
#[must_use]
pub fn clean_note_text(value: &str) -> String {
    let mut normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    // Remove CSI and OSC terminal escapes without a regex dependency.
    let mut without_escapes = String::with_capacity(normalized.len());
    let mut chars = normalized.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        without_escapes.push(ch);
    }
    normalized.clear();
    for ch in without_escapes.chars() {
        let code = ch as u32;
        let disallowed =
            (code <= 0x08) || (0x0b..=0x1f).contains(&code) || (0x7f..=0x9f).contains(&code);
        if !disallowed {
            normalized.push(ch);
        }
    }
    normalized
}

/// Normalizes raw title/body input using the session-notes compatibility rules.
///
/// The title collapses to one line. An empty title borrows the first body
/// line. An overlong title is shortened to 120 characters and its full text is
/// preserved at the top of the body. Returns an error when both are empty or
/// the body exceeds [`MAX_NOTE_BODY_CHARS`].
///
/// # Errors
///
/// Returns a human-readable validation message.
pub fn normalize_note_content(raw_title: &str, raw_body: &str) -> Result<(String, String), String> {
    let mut title = clean_note_text(raw_title)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut body = clean_note_text(raw_body)
        .trim_start_matches('\n')
        .trim_end()
        .to_string();

    if title.is_empty() {
        let mut lines = body.trim_start().splitn(2, '\n');
        title = lines.next().unwrap_or("").trim().to_string();
        body = lines
            .next()
            .unwrap_or("")
            .trim_start_matches('\n')
            .trim_end()
            .to_string();
    }
    if title.is_empty() {
        return Err("note title must not be empty".to_string());
    }

    let title_chars: Vec<char> = title.chars().collect();
    if title_chars.len() > MAX_NOTE_TITLE_CHARS {
        let full_title = title.clone();
        body = if body.is_empty() {
            full_title
        } else {
            format!("{full_title}\n\n{body}")
        };
        title = format!(
            "{}...",
            title_chars[..MAX_NOTE_TITLE_CHARS - 3]
                .iter()
                .collect::<String>()
        );
    }

    let body_chars = body.chars().count();
    if body_chars > MAX_NOTE_BODY_CHARS {
        return Err(format!(
            "note body exceeds {MAX_NOTE_BODY_CHARS} characters"
        ));
    }
    Ok((title, body))
}

/// Render notes as a Markdown section suitable for transcript exports.
#[must_use]
pub fn render_notes_markdown(session_id: SessionId, notes: &[SessionNote]) -> String {
    let mut out = String::new();
    out.push_str("## Session Notes\n\n");
    if notes.is_empty() {
        out.push_str("_No notes for this session._\n");
        return out;
    }
    out.push_str(&format!("- Session: `{session_id}`\n\n"));
    for note in notes {
        out.push_str(&format!("### {}\n\n", note.title));
        out.push_str(&format!("- Created: {}\n", note.created_at));
        out.push_str(&format!("- Note id: `{}`\n\n", note.id));
        if !note.body.is_empty() {
            out.push_str(note.body.trim_end());
            out.push_str("\n\n");
        }
    }
    out.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_control_and_escape_sequences() {
        let cleaned = clean_note_text("a\u{1b}[31mred\u{1b}[0m\u{0}b\r\nc");
        assert_eq!(cleaned, "aredb\nc");
        assert_eq!(clean_note_text("tab\tok"), "tab\tok");
    }

    #[test]
    fn normalizes_title_and_body_like_session_notes() {
        let (title, body) =
            normalize_note_content("  hello   world ", "\n\nbody line\n\n").expect("valid");
        assert_eq!(title, "hello world");
        assert_eq!(body, "body line");
        let (title, body) = normalize_note_content("", "first line\nsecond line").expect("valid");
        assert_eq!(title, "first line");
        assert_eq!(body, "second line");
        assert!(normalize_note_content("  ", "   ").is_err());
    }

    #[test]
    fn long_titles_are_shortened_and_preserved_in_body() {
        let long = "x".repeat(140);
        let (title, body) = normalize_note_content(&long, "detail").expect("valid");
        assert_eq!(title.chars().count(), 120);
        assert!(title.ends_with("..."));
        assert!(body.starts_with(&long));
        assert!(body.ends_with("detail"));
        let too_long = "y".repeat(MAX_NOTE_BODY_CHARS + 1);
        assert!(normalize_note_content("t", &too_long).is_err());
    }

    #[test]
    fn markdown_export_lists_notes() {
        let session = SessionId::new();
        let note = SessionNote {
            id: "n1".to_string(),
            session_id: session,
            title: "Stopped here".to_string(),
            body: "Continue with tests".to_string(),
            created_at: jiff::Timestamp::now(),
        };
        let markdown = render_notes_markdown(session, &[note]);
        assert!(markdown.contains("## Session Notes"));
        assert!(markdown.contains("### Stopped here"));
        assert!(markdown.contains("Continue with tests"));
    }
}
