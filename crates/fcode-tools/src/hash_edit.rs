// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Hash-anchored `LINE#HASH` read/edit contract.
//!
//! Every line is addressed as `line#hash`, where the hash is the first eight
//! lowercase hex characters of SHA-256 over the line content (without the line
//! ending). Edits are atomic: every anchor is validated before any byte is
//! written, and the new content is written to a temporary file and renamed.

use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::ToolsError;

/// Maximum file size accepted by read/edit (16 MiB).
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Number of hex characters in a line hash.
pub const HASH_CHARS: usize = 8;

/// A line number plus its 8-character content hash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HashAnchor {
    /// 1-based line number.
    pub line: u32,
    /// 8 lowercase hex characters.
    pub hash: String,
}

impl HashAnchor {
    /// Build and validate an anchor.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::InvalidAnchor`] for a zero line or a hash that is
    /// not exactly eight lowercase hex characters.
    pub fn new(line: u32, hash: impl Into<String>) -> Result<Self, ToolsError> {
        let hash = hash.into();
        if line == 0 {
            return Err(ToolsError::InvalidAnchor(
                "line numbers start at 1".to_string(),
            ));
        }
        if hash.len() != HASH_CHARS || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ToolsError::InvalidAnchor(format!(
                "hash `{hash}` must be {HASH_CHARS} hex characters"
            )));
        }
        Ok(Self {
            line,
            hash: hash.to_ascii_lowercase(),
        })
    }
}

impl fmt::Display for HashAnchor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}#{}", self.line, self.hash)
    }
}

impl FromStr for HashAnchor {
    type Err = ToolsError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (line, hash) = value
            .split_once('#')
            .ok_or_else(|| ToolsError::InvalidAnchor(value.to_string()))?;
        let line: u32 = line
            .parse()
            .map_err(|_| ToolsError::InvalidAnchor(value.to_string()))?;
        Self::new(line, hash)
    }
}

/// The 8-character hash of one line.
#[must_use]
pub fn line_hash(line: &str) -> String {
    let digest = Sha256::digest(line.as_bytes());
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

/// A file read with line anchors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchoredFile {
    path: PathBuf,
    lines: Vec<String>,
    crlf: bool,
    trailing_newline: bool,
}

impl AnchoredFile {
    /// Build an anchored view from an in-memory byte buffer.
    ///
    /// Callers that already read the file can use this so the anchors, the
    /// rendered content, and any recorded hash all derive from the same bytes.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::TooLarge`] or [`ToolsError::NotUtf8`].
    pub fn from_bytes(path: impl Into<PathBuf>, bytes: &[u8]) -> Result<Self, ToolsError> {
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(ToolsError::TooLarge {
                size: bytes.len() as u64,
                limit: MAX_FILE_BYTES,
            });
        }
        let text =
            std::str::from_utf8(bytes).map_err(|error| ToolsError::NotUtf8(error.to_string()))?;
        let crlf = text.contains("\r\n");
        let normalized = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_string()
        };
        let trailing_newline = normalized.ends_with('\n');
        let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
        let lines = if body.is_empty() && !trailing_newline {
            Vec::new()
        } else {
            body.split('\n').map(str::to_string).collect()
        };
        Ok(Self {
            path: path.into(),
            lines,
            crlf,
            trailing_newline,
        })
    }

    /// Path that was read.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Number of anchored lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether the file has no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Anchor for one 1-based line.
    #[must_use]
    pub fn anchor(&self, line: u32) -> Option<HashAnchor> {
        let index = usize::try_from(line).ok()?.checked_sub(1)?;
        self.lines.get(index).map(|text| HashAnchor {
            line,
            hash: line_hash(text),
        })
    }

    /// Raw line text.
    #[must_use]
    pub fn line(&self, line: u32) -> Option<&str> {
        let index = usize::try_from(line).ok()?.checked_sub(1)?;
        self.lines.get(index).map(String::as_str)
    }

    /// Render the `LINE#HASH|text` view used by the read tool.
    #[must_use]
    pub fn render(&self) -> String {
        self.lines
            .iter()
            .enumerate()
            .map(|(index, text)| format!("{:>4}#{}|{}", index + 1, line_hash(text), text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether `render()` would exceed `limit` bytes, without building it.
    ///
    /// Counts the exact `LINE#HASH|text` formatting (`{:>4}` padded line
    /// number, `#`, `HASH_CHARS`, `|`, text) plus `"\n"` separators and stops
    /// as soon as the running byte length exceeds `limit`.
    #[must_use]
    pub fn rendered_len_exceeds(&self, limit: usize) -> bool {
        let mut total = 0_usize;
        for (index, text) in self.lines.iter().enumerate() {
            let digits = (index + 1).to_string().len().max(4);
            let prefix = digits + 1 + HASH_CHARS + 1;
            total = total
                .saturating_add(usize::from(index > 0))
                .saturating_add(prefix)
                .saturating_add(text.len());
            if total > limit {
                return true;
            }
        }
        false
    }

    /// Reconstruct the original text.
    #[must_use]
    pub fn content(&self) -> String {
        let mut content = self.lines.join(if self.crlf { "\r\n" } else { "\n" });
        if self.trailing_newline {
            content.push_str(if self.crlf { "\r\n" } else { "\n" });
        }
        content
    }
}

/// One atomic edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOp {
    /// Replace the anchored line with one or more lines.
    Replace {
        /// Anchor from the read view.
        anchor: HashAnchor,
        /// Replacement text; may contain newlines. Empty text deletes the line.
        text: String,
    },
    /// Delete the anchored line.
    Delete {
        /// Anchor from the read view.
        anchor: HashAnchor,
    },
    /// Insert text after the anchored line.
    InsertAfter {
        /// Anchor from the read view.
        anchor: HashAnchor,
        /// Inserted text; may contain newlines.
        text: String,
    },
}

impl EditOp {
    /// Anchor addressed by this edit.
    #[must_use]
    pub fn anchor(&self) -> &HashAnchor {
        match self {
            Self::Replace { anchor, .. }
            | Self::Delete { anchor }
            | Self::InsertAfter { anchor, .. } => anchor,
        }
    }
}

/// Result of an atomic edit batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditReceipt {
    /// Edited path.
    pub path: PathBuf,
    /// Line count before the edit.
    pub lines_before: usize,
    /// Line count after the edit.
    pub lines_after: usize,
    /// Number of operations applied.
    pub applied: usize,
}

/// Read a file with anchors, returning both the anchored view and exact bytes.
///
/// The metadata check runs against `fs::metadata` before opening the file and
/// rejects anything that is not a regular file, so a named pipe, device, or
/// directory cannot block a blocking-pool worker forever. The read uses
/// `take(MAX_FILE_BYTES + 1)` from the single opened handle so sparse, growing,
/// or racing files cannot trigger an unbounded allocation or split the anchors
/// from the recorded bytes.
///
/// # Errors
///
/// Returns [`ToolsError::TooLarge`], [`ToolsError::NotUtf8`], or an I/O error.
pub fn read_anchored_with_bytes(
    path: impl AsRef<Path>,
) -> Result<(AnchoredFile, Vec<u8>), ToolsError> {
    let path = path.as_ref();
    let metadata = fs::metadata(path)?;
    if !metadata.file_type().is_file() {
        return Err(ToolsError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        )));
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(ToolsError::TooLarge {
            size: metadata.len(),
            limit: MAX_FILE_BYTES,
        });
    }
    let file = fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ToolsError::TooLarge {
            size: bytes.len() as u64,
            limit: MAX_FILE_BYTES,
        });
    }
    let anchored = AnchoredFile::from_bytes(path, &bytes)?;
    Ok((anchored, bytes))
}

/// Read a file with anchors.
///
/// # Errors
///
/// Returns [`ToolsError::TooLarge`], [`ToolsError::NotUtf8`], or an I/O error.
pub fn read_anchored(path: impl AsRef<Path>) -> Result<AnchoredFile, ToolsError> {
    read_anchored_with_bytes(path).map(|(file, _)| file)
}

/// Apply a validated edit batch atomically, returning the pre-edit bytes read
/// from the validated buffer alongside the receipt and the exact bytes written.
///
/// # Errors
///
/// Returns [`ToolsError::StaleAnchor`] or [`ToolsError::LineOutOfRange`] when
/// an anchor is invalid, and an I/O error when writing fails. No file bytes are
/// changed unless every anchor validates.
pub fn apply_edits_with_bytes(
    path: impl AsRef<Path>,
    edits: &[EditOp],
) -> Result<(EditReceipt, Vec<u8>, Vec<u8>), ToolsError> {
    if edits.is_empty() {
        return Err(ToolsError::EmptyEdit);
    }
    let path = path.as_ref();
    let (file, pre_bytes) = read_anchored_with_bytes(path)?;
    let mut seen = std::collections::BTreeSet::new();
    for edit in edits {
        let anchor = edit.anchor();
        if !seen.insert(anchor.line) {
            return Err(ToolsError::DuplicateEdit(anchor.line));
        }
        let index = usize::try_from(anchor.line)
            .ok()
            .and_then(|line| line.checked_sub(1))
            .ok_or(ToolsError::LineOutOfRange {
                line: anchor.line,
                max: u32::try_from(file.len()).unwrap_or(u32::MAX),
            })?;
        let line = file.lines.get(index).ok_or(ToolsError::LineOutOfRange {
            line: anchor.line,
            max: u32::try_from(file.len()).unwrap_or(u32::MAX),
        })?;
        let actual = line_hash(line);
        if actual != anchor.hash {
            return Err(ToolsError::StaleAnchor {
                expected: anchor.clone(),
                actual,
            });
        }
    }

    let mut lines = file.lines.clone();
    let mut ordered: Vec<&EditOp> = edits.iter().collect();
    ordered.sort_by_key(|edit| std::cmp::Reverse(edit.anchor().line));
    let applied = ordered.len();
    for edit in ordered {
        let index = usize::try_from(edit.anchor().line)
            .ok()
            .and_then(|line| line.checked_sub(1))
            .ok_or(ToolsError::LineOutOfRange {
                line: edit.anchor().line,
                max: u32::try_from(file.len()).unwrap_or(u32::MAX),
            })?;
        match edit {
            EditOp::Replace { text, .. } => {
                let replacement = split_text(text);
                lines.splice(index..=index, replacement);
            }
            EditOp::Delete { .. } => {
                lines.remove(index);
            }
            EditOp::InsertAfter { text, .. } => {
                let inserted = split_text(text);
                lines.splice(index + 1..index + 1, inserted);
            }
        }
    }

    let content = lines.join(if file.crlf { "\r\n" } else { "\n" });
    let mut content = content;
    if file.trailing_newline && !lines.is_empty() {
        content.push_str(if file.crlf { "\r\n" } else { "\n" });
    }
    let permissions = fs::metadata(path)?.permissions();
    let bytes = content.into_bytes();
    write_atomic(path, &bytes, permissions)?;
    Ok((
        EditReceipt {
            path: path.to_path_buf(),
            lines_before: file.len(),
            lines_after: lines.len(),
            applied,
        },
        pre_bytes,
        bytes,
    ))
}

/// Apply a validated edit batch atomically.
///
/// # Errors
///
/// Returns [`ToolsError::StaleAnchor`] or [`ToolsError::LineOutOfRange`] when
/// an anchor is invalid, and an I/O error when writing fails. No file bytes are
/// changed unless every anchor validates.
pub fn apply_edits(path: impl AsRef<Path>, edits: &[EditOp]) -> Result<EditReceipt, ToolsError> {
    apply_edits_with_bytes(path, edits).map(|(receipt, _, _)| receipt)
}

fn split_text(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n");
    let trimmed = normalized.strip_suffix('\n').unwrap_or(&normalized);
    if trimmed.is_empty() && text.is_empty() {
        return Vec::new();
    }
    trimmed.split('\n').map(str::to_string).collect()
}

fn write_atomic(path: &Path, bytes: &[u8], permissions: fs::Permissions) -> Result<(), ToolsError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(".fcode-edit-{}.tmp", Uuid::now_v7()));
    fs::write(&temp, bytes)?;
    fs::set_permissions(&temp, permissions)?;
    if let Err(error) = fs::rename(&temp, path) {
        // Never delete the original on a failed rename: propagate and clean up
        // only the temporary file. Windows needs an atomic replace primitive
        // that std does not expose; edits there fail closed instead of risking
        // the original.
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_file(content: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        let mut file = fs::File::create(&path).expect("create");
        file.write_all(content).expect("write");
        (dir, path)
    }

    #[test]
    fn hash_is_eight_lowercase_hex_chars_and_stable() {
        let first = line_hash("alpha");
        assert_eq!(first.len(), HASH_CHARS);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(first, line_hash("alpha"));
        assert_ne!(first, line_hash("beta"));
        assert_eq!(
            "12#ABCDEF01".parse::<HashAnchor>().expect("anchor"),
            HashAnchor::new(12, "abcdef01").expect("anchor")
        );
        assert!("0#abcd".parse::<HashAnchor>().is_err());
        assert!("1#zzzz".parse::<HashAnchor>().is_err());
    }

    #[test]
    fn rendered_len_exceeds_matches_render_length_boundary() {
        let empty = AnchoredFile::from_bytes("empty.txt", b"").expect("empty");
        assert_eq!(empty.render().len(), 0);
        assert!(!empty.rendered_len_exceeds(0));
        assert!(!empty.rendered_len_exceeds(1));

        // Includes 9999 -> 10000 transition so padding and separator widths match.
        let body = (1..=10_050)
            .map(|line| format!("line {line} some unicode \u{00e9}"))
            .collect::<Vec<_>>()
            .join("\n");
        let large = AnchoredFile::from_bytes("large.txt", body.as_bytes()).expect("large");
        let exact = large.render().len();
        assert!(large.rendered_len_exceeds(exact - 1));
        assert!(!large.rendered_len_exceeds(exact));
        assert!(!large.rendered_len_exceeds(exact + 1));
        assert!(large.rendered_len_exceeds(0));

        // Single- and two-line files exercise the separator and padding widths.
        for bytes in [b"alpha\n".as_slice(), b"alpha\nbeta\n".as_slice()] {
            let file = AnchoredFile::from_bytes("small.txt", bytes).expect("small");
            let exact = file.render().len();
            assert!(file.rendered_len_exceeds(exact - 1));
            assert!(!file.rendered_len_exceeds(exact));
            assert!(!file.rendered_len_exceeds(exact + 1));
        }
    }

    #[test]
    fn read_renders_line_hash_anchors() {
        let (_dir, path) = temp_file(b"alpha\nbeta\n");
        let file = read_anchored(&path).expect("read");
        assert_eq!(file.len(), 2);
        assert_eq!(
            file.render(),
            format!(
                "   1#{}|alpha\n   2#{}|beta",
                line_hash("alpha"),
                line_hash("beta")
            )
        );
        assert_eq!(file.content(), "alpha\nbeta\n");
    }

    #[test]
    fn replace_delete_and_insert_are_atomic_and_preserve_crlf() {
        let (_dir, path) = temp_file(b"one\r\ntwo\r\nthree\r\n");
        let file = read_anchored(&path).expect("read");
        let edits = vec![
            EditOp::Replace {
                anchor: file.anchor(1).expect("anchor 1"),
                text: "ONE\nuno".to_string(),
            },
            EditOp::Delete {
                anchor: file.anchor(2).expect("anchor 2"),
            },
            EditOp::InsertAfter {
                anchor: file.anchor(3).expect("anchor 3"),
                text: "four".to_string(),
            },
        ];
        let receipt = apply_edits(&path, &edits).expect("apply");
        assert_eq!(receipt.lines_before, 3);
        assert_eq!(receipt.lines_after, 4);
        assert_eq!(
            fs::read_to_string(&path).expect("content"),
            "ONE\r\nuno\r\nthree\r\nfour\r\n"
        );
    }

    #[test]
    fn stale_anchor_rejects_the_whole_batch_without_writing() {
        let (_dir, path) = temp_file(b"alpha\nbeta\n");
        let file = read_anchored(&path).expect("read");
        let edits = vec![
            EditOp::Replace {
                anchor: file.anchor(1).expect("anchor"),
                text: "changed".to_string(),
            },
            EditOp::Replace {
                anchor: HashAnchor::new(2, "00000000").expect("fake"),
                text: "other".to_string(),
            },
        ];
        assert!(matches!(
            apply_edits(&path, &edits),
            Err(ToolsError::StaleAnchor { .. })
        ));
        assert_eq!(fs::read_to_string(&path).expect("content"), "alpha\nbeta\n");
    }

    #[test]
    fn apply_edits_with_bytes_returns_pre_and_post_edit_bytes() {
        let original = b"alpha\nbeta\n".to_vec();
        let (_dir, path) = temp_file(&original);
        let anchor = line_hash("alpha");
        let edits = vec![EditOp::Replace {
            anchor: HashAnchor::new(1, anchor).expect("anchor"),
            text: "ALPHA".to_string(),
        }];
        let (receipt, pre_bytes, written) = apply_edits_with_bytes(&path, &edits).expect("apply");
        assert_eq!(receipt.applied, 1);
        assert_eq!(pre_bytes, original, "pre-edit bytes match validated buffer");
        assert_eq!(written, b"ALPHA\nbeta\n".to_vec());
        assert_eq!(fs::read(&path).expect("read back"), written);
    }

    #[test]
    fn duplicate_and_out_of_range_edits_are_rejected() {
        let (_dir, path) = temp_file(b"alpha\n");
        let file = read_anchored(&path).expect("read");
        let anchor = file.anchor(1).expect("anchor");
        assert!(matches!(
            apply_edits(
                &path,
                &[
                    EditOp::Delete {
                        anchor: anchor.clone()
                    },
                    EditOp::Delete { anchor }
                ]
            ),
            Err(ToolsError::DuplicateEdit(1))
        ));
        assert!(matches!(
            apply_edits(
                &path,
                &[EditOp::Delete {
                    anchor: HashAnchor::new(9, "00000000").expect("anchor")
                }]
            ),
            Err(ToolsError::LineOutOfRange { .. })
        ));
        assert!(matches!(
            apply_edits(&path, &[]),
            Err(ToolsError::EmptyEdit)
        ));
    }

    #[test]
    fn invalid_utf8_and_oversized_files_are_rejected() {
        let (_dir, path) = temp_file(&[0xff, 0xfe, 0xfd]);
        assert!(matches!(read_anchored(&path), Err(ToolsError::NotUtf8(_))));

        let (_dir, path) = temp_file(b"small");
        let handle = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        handle.set_len(MAX_FILE_BYTES + 1).expect("set len");
        assert!(matches!(
            read_anchored(&path),
            Err(ToolsError::TooLarge { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn read_anchored_rejects_named_pipe_without_blocking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo = dir.path().join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success(), "mkfifo failed: {status}");
        let error = read_anchored_with_bytes(&fifo).expect_err("FIFO must be rejected");
        assert!(
            error.to_string().contains("not a regular file"),
            "unexpected error: {error}"
        );
        assert!(
            read_anchored(&fifo).is_err(),
            "FIFO must be rejected before open"
        );
    }

    #[test]
    fn read_anchored_with_bytes_returns_matching_bytes_and_rejects_oversized_files() {
        let (_dir, path) = temp_file(b"alpha\nbeta\n");
        let (file, bytes) = read_anchored_with_bytes(&path).expect("read");
        assert_eq!(bytes, b"alpha\nbeta\n");
        assert_eq!(file.content().as_bytes(), bytes);
        assert_eq!(
            file.render(),
            read_anchored(&path).expect("anchored").render()
        );

        let (_dir, path) = temp_file(b"small");
        let handle = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        let size = MAX_FILE_BYTES + 1;
        handle.set_len(size).expect("set len");
        assert!(matches!(
            read_anchored_with_bytes(&path),
            Err(ToolsError::TooLarge { size: actual, limit: MAX_FILE_BYTES }) if actual == size
        ));
    }

    #[test]
    fn empty_and_blank_files_have_stable_content_round_trips() {
        let (_dir, path) = temp_file(b"");
        let file = read_anchored(&path).expect("read");
        assert!(file.is_empty());
        assert_eq!(file.render(), "");
        assert_eq!(file.content(), "");

        let (_dir, path) = temp_file(b"\n");
        let file = read_anchored(&path).expect("read");
        assert_eq!(file.len(), 1);
        assert_eq!(file.line(1), Some(""));
        assert_eq!(file.content(), "\n");
    }
}
