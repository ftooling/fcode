// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

mod en;
mod tr;

pub use en::EN;
pub use tr::TR;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Tr,
}

impl Locale {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "eng" | "en-us" | "en-usa" | "english" => Some(Locale::En),
            "tr" | "tr-tr" | "türkçe" | "turkish" => Some(Locale::Tr),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Tr => "tr",
        }
    }
}

pub struct Strings {
    pub tagline: &'static str,
    pub welcome_hint_1: &'static str,
    pub welcome_hint_2: &'static str,
    pub prompt_placeholder: &'static str,
    pub status_idle: &'static str,
    pub status_thinking: &'static str,
    pub status_working: &'static str,
    pub status_swarm: &'static str,
    pub status_awaiting_approval: &'static str,
    pub status_verified: &'static str,
    pub status_not_checked: &'static str,
    pub status_verification_failed: &'static str,
    pub verification_not_checked: &'static str,
    pub verification_passed: &'static str,
    pub verification_failed: &'static str,
    pub status_error: &'static str,
    pub draft_note: &'static str,
    pub approve_once: &'static str,
    pub approve_session: &'static str,
    pub deny: &'static str,
    pub inspect: &'static str,
    pub swarm_title: &'static str,
    pub diff_title: &'static str,
    pub help_title: &'static str,
    pub providers_title: &'static str,
    pub models_title: &'static str,
    pub automations_title: &'static str,
    pub plugins_title: &'static str,
    pub usage_title: &'static str,
    pub language_switched: &'static str,
    pub no_swarm: &'static str,
    pub footer_chat: &'static str,
    pub footer_esc: &'static str,
    pub nl_automation_hint: &'static str,
    pub global_scope: &'static str,
    pub workspace_scope: &'static str,
    pub healthy: &'static str,
    pub cooldown: &'static str,
    pub auth_failed: &'static str,
    pub disabled: &'static str,
    pub mode_switched: &'static str,
    pub theme_switched: &'static str,
    pub update_title: &'static str,
    pub repos_title: &'static str,
    pub env_title: &'static str,
    pub import_title: &'static str,
    pub artifacts_title: &'static str,
    pub telemetry_title: &'static str,
    pub bug_report_title: &'static str,
    pub cap_session_exceeded: &'static str,
    pub cap_turn_exceeded: &'static str,
    pub cost_line: &'static str,
    pub attach_usage: &'static str,
    pub attach_done: &'static str,
    pub attach_failed: &'static str,
}

pub fn strings(locale: Locale) -> &'static Strings {
    match locale {
        Locale::En => &EN,
        Locale::Tr => &TR,
    }
}

/// Parse the stable `($X.XXXX >= $Y.YYYY)` amounts out of the English core
/// spend-cap message format produced by `check_spend_cap`.
fn spend_cap_amounts(message: &str) -> Option<(&str, &str)> {
    let rest = message.get(message.find("($")? + 1..)?;
    let close = rest.find(" >= ")?;
    let spent = rest.get(1..close)?;
    let after = rest.get(close + 4..)?;
    let end = after.find(')')?;
    let cap = after.get(1..end)?;
    if spent.is_empty() || cap.is_empty() {
        return None;
    }
    Some((spent, cap))
}

/// Localize a spend-cap failure from the stable English core message format.
///
/// Returns `None` for every other failure so callers can keep their existing
/// fallback text.
pub fn localize_spend_cap(locale: Locale, message: &str) -> Option<String> {
    let template = if message.contains("session spend cap reached") {
        strings(locale).cap_session_exceeded
    } else if message.contains("turn spend cap reached") {
        strings(locale).cap_turn_exceeded
    } else {
        return None;
    };
    let (spent, cap) = spend_cap_amounts(message)?;
    Some(
        template
            .replace("{spent}", &format!("${spent}"))
            .replace("{cap}", &format!("${cap}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(s: &Strings) -> [&'static str; 55] {
        [
            s.tagline,
            s.welcome_hint_1,
            s.welcome_hint_2,
            s.prompt_placeholder,
            s.status_idle,
            s.status_thinking,
            s.status_working,
            s.status_swarm,
            s.status_awaiting_approval,
            s.status_verified,
            s.status_not_checked,
            s.status_verification_failed,
            s.verification_not_checked,
            s.verification_passed,
            s.verification_failed,
            s.status_error,
            s.draft_note,
            s.approve_once,
            s.approve_session,
            s.deny,
            s.inspect,
            s.swarm_title,
            s.diff_title,
            s.help_title,
            s.providers_title,
            s.models_title,
            s.automations_title,
            s.plugins_title,
            s.usage_title,
            s.language_switched,
            s.no_swarm,
            s.footer_chat,
            s.footer_esc,
            s.nl_automation_hint,
            s.global_scope,
            s.workspace_scope,
            s.healthy,
            s.cooldown,
            s.auth_failed,
            s.disabled,
            s.mode_switched,
            s.theme_switched,
            s.update_title,
            s.repos_title,
            s.env_title,
            s.import_title,
            s.artifacts_title,
            s.telemetry_title,
            s.bug_report_title,
            s.cap_session_exceeded,
            s.cap_turn_exceeded,
            s.cost_line,
            s.attach_usage,
            s.attach_done,
            s.attach_failed,
        ]
    }

    #[test]
    fn en_and_tr_strings_are_complete_and_distinct() {
        let en = fields(&EN);
        let tr = fields(&TR);

        for (locale, values) in [("en", en), ("tr", tr)] {
            for (i, value) in values.iter().enumerate() {
                assert!(
                    !value.trim().is_empty(),
                    "{locale} string at index {i} is empty"
                );
            }
        }

        // Representative user-facing labels must be localized, not copied verbatim.
        let key_indices = [
            0, 1, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14, 15, 18, 24, 25, 30, 31, 32, 34, 35, 36, 37, 38,
            39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
        ];
        for i in key_indices {
            assert_ne!(
                en[i], tr[i],
                "string at index {i} should differ across locales"
            );
        }
    }

    #[test]
    fn spend_cap_messages_localize_with_amounts_and_keep_other_errors() {
        let session = "session spend cap reached ($1.2000 >= $1.0000); raise max_session_cost_usd or start a new session";
        let en = localize_spend_cap(Locale::En, session).expect("en session cap");
        assert!(en.contains("$1.2000"), "{en}");
        assert!(en.contains("$1.0000"), "{en}");
        assert!(en.contains("max_session_cost_usd"), "{en}");
        let tr = localize_spend_cap(Locale::Tr, session).expect("tr session cap");
        assert_ne!(en, tr, "cap status must be localized, not copied");
        assert!(tr.contains("$1.2000"), "{tr}");

        let turn = "turn spend cap reached ($0.6000 >= $0.5000); raise max_turn_cost_usd or start a new turn";
        let en_turn = localize_spend_cap(Locale::En, turn).expect("en turn cap");
        assert!(en_turn.contains("turn spend cap reached"), "{en_turn}");
        assert!(en_turn.contains("$0.6000"), "{en_turn}");
        assert!(en_turn.contains("$0.5000"), "{en_turn}");

        assert!(
            localize_spend_cap(Locale::En, "provider unavailable").is_none(),
            "unrelated errors must keep their original text"
        );
    }
}
