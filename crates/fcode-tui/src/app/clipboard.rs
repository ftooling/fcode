// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Dependency-free clipboard bridge for `/copy`.
//!
//! The TUI cannot link a system clipboard crate without widening its runtime
//! dependencies, so copying uses the standard OSC 52 terminal escape sequence
//! (supported by most modern terminals and multiplexers). The write is always
//! best-effort: a headless or restricted terminal never fails the command.
//! A module-level "last copied" slot records the exact text so the behaviour
//! is deterministic and testable without a real terminal.

use std::io::Write;
use std::sync::Mutex;

/// Last text accepted by [`copy_text`], retained for deterministic tests and
/// for reporting what `/copy` placed on the clipboard.
static LAST_COPIED: Mutex<Option<String>> = Mutex::new(None);

/// Outcome of a clipboard write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyOutcome {
    /// Text was accepted and an OSC 52 sequence was emitted to the terminal.
    Osc52,
    /// Text was accepted but no terminal could be reached; the in-memory
    /// fallback still holds it (headless/test environments).
    Buffered,
}

impl CopyOutcome {
    /// Short status fragment for the TUI footer.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Osc52 => "clipboard",
            Self::Buffered => "clipboard buffer",
        }
    }
}

/// Copy `text` to the OS clipboard via OSC 52, best-effort.
///
/// The text is always recorded in the in-memory fallback first, so callers
/// (and tests) can observe the exact payload even when no terminal is present.
pub fn copy_text(text: &str) -> Result<CopyOutcome, String> {
    if text.trim().is_empty() {
        return Err("nothing to copy".to_string());
    }
    if let Ok(mut slot) = LAST_COPIED.lock() {
        *slot = Some(text.to_string());
    }
    let sequence = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
    if write_osc52(&sequence) {
        Ok(CopyOutcome::Osc52)
    } else {
        Ok(CopyOutcome::Buffered)
    }
}

/// The most recent text accepted by [`copy_text`].
#[must_use]
pub fn last_copied() -> Option<String> {
    LAST_COPIED.lock().ok().and_then(|slot| slot.clone())
}

/// Clear the recorded text (used by tests to isolate cases).
pub fn clear() {
    if let Ok(mut slot) = LAST_COPIED.lock() {
        *slot = None;
    }
}

fn write_osc52(sequence: &str) -> bool {
    // /dev/tty is the controlling terminal even when stdout is redirected by
    // a test harness. Falling back to stdout covers platforms without it.
    #[cfg(unix)]
    if let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty")
        && tty.write_all(sequence.as_bytes()).is_ok()
        && tty.flush().is_ok()
    {
        return true;
    }
    let mut stdout = std::io::stdout();
    stdout.write_all(sequence.as_bytes()).is_ok() && stdout.flush().is_ok()
}

/// Standard base64 encoder (RFC 4648) used by the OSC 52 payload.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn copy_text_records_the_exact_payload_without_a_terminal() {
        clear();
        let text = "**answer**\nsecond line";
        assert!(copy_text(text).is_ok());
        assert_eq!(last_copied().as_deref(), Some(text));
        assert!(copy_text("   ").is_err(), "blank text is rejected");
        assert_eq!(
            last_copied().as_deref(),
            Some(text),
            "rejected text is not recorded"
        );
        clear();
    }
}
