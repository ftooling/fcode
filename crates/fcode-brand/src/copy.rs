// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared product copy embedded from `shared/brand-copy.json`.
//!
//! This is the single source of truth for product name, tagline, mode labels
//! and descriptions, onboarding privacy copy, navigation labels, and spend-cap
//! status messages used across the CLI, TUI, and desktop app.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::Value;

/// Localized copy map for a single locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleCopy {
    /// Locale code (e.g. `"en"`, `"tr"`).
    pub locale: String,
    /// Canonical key-to-string copy entries.
    pub entries: BTreeMap<String, String>,
}

impl LocaleCopy {
    /// Returns the string for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }
}

/// Central brand wordmark contract shared by Desktop, TUI, website, and org site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wordmark {
    /// Resting crisp product wordmark (`fcode`).
    pub formal: String,
    /// Optional playful reveal (`f*ckcode`). Never contains a double `c`.
    pub playful: String,
    /// Resting parent organization wordmark (`ftooling`).
    pub org: String,
    /// Optional playful reveal for the parent organization (`f*cktooling`).
    pub org_playful: String,
}

impl Wordmark {
    /// Resting wordmark used on hover-out, reduced motion, and formal mode.
    #[must_use]
    pub fn formal(&self) -> &str {
        &self.formal
    }

    /// Playful reveal used on deliberate hover/click/focus.
    #[must_use]
    pub fn playful(&self) -> &str {
        &self.playful
    }

    /// Resting org wordmark.
    #[must_use]
    pub fn org(&self) -> &str {
        &self.org
    }

    /// Playful org reveal.
    #[must_use]
    pub fn org_playful(&self) -> &str {
        &self.org_playful
    }
}

/// Parsed brand copy loaded from `shared/brand-copy.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrandCopy {
    /// Canonical product name.
    pub product_name: String,
    /// Central wordmark behavior and strings.
    pub wordmark: Wordmark,
    /// Localized copy, keyed by locale code.
    pub locales: BTreeMap<String, LocaleCopy>,
}

impl BrandCopy {
    /// Returns the localized copy bundle for `locale`, if present.
    pub fn locale(&self, locale: &str) -> Option<&LocaleCopy> {
        self.locales.get(locale)
    }

    /// Returns the localized string for `locale` and `key`, if present.
    pub fn get(&self, locale: &str, key: &str) -> Option<&str> {
        self.locale(locale).and_then(|l| l.get(key))
    }
}

const BRAND_COPY_JSON: &str = include_str!("../../../shared/brand-copy.json");

fn parse_brand_copy(json: &str) -> Result<BrandCopy, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "brand copy must be a JSON object".to_string())?;

    let product_name = obj
        .get("productName")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing or invalid `productName`".to_string())?
        .to_string();

    let wordmark_obj = obj
        .get("wordmark")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing or invalid `wordmark` object".to_string())?;
    let wordmark_field = |key: &str| -> Result<String, String> {
        wordmark_obj
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .ok_or_else(|| format!("missing or invalid `wordmark.{key}`"))
    };
    let wordmark = Wordmark {
        formal: wordmark_field("formal")?,
        playful: wordmark_field("playful")?,
        org: wordmark_field("org")?,
        org_playful: wordmark_field("orgPlayful")?,
    };
    if wordmark.playful.contains("f*ccode") || wordmark.org_playful.contains("f*ccotooling") {
        return Err("wordmark contains the legacy double-c typo".to_string());
    }

    let locales_value = obj
        .get("locales")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing or invalid `locales` object".to_string())?;

    let mut locales = BTreeMap::new();
    for (locale, entries_value) in locales_value {
        let entries_obj = entries_value
            .as_object()
            .ok_or_else(|| format!("locale `{locale}` must be an object"))?;
        let mut entries = BTreeMap::new();
        for (key, text) in entries_obj {
            let text = text
                .as_str()
                .ok_or_else(|| format!("locale `{locale}` key `{key}` must be a string"))?
                .to_string();
            entries.insert(key.clone(), text);
        }
        locales.insert(
            locale.clone(),
            LocaleCopy {
                locale: locale.clone(),
                entries,
            },
        );
    }

    Ok(BrandCopy {
        product_name,
        wordmark,
        locales,
    })
}

/// Returns the embedded brand copy, parsed once.
pub fn brand_copy() -> &'static BrandCopy {
    static COPY: OnceLock<BrandCopy> = OnceLock::new();
    COPY.get_or_init(|| {
        parse_brand_copy(BRAND_COPY_JSON).expect("embedded shared/brand-copy.json must be valid")
    })
}

/// Returns the central wordmark contract.
#[must_use]
pub fn wordmark() -> &'static Wordmark {
    &brand_copy().wordmark
}

/// Returns the localized string for `locale` and `key` from the embedded copy.
pub fn copy_for(locale: &str, key: &str) -> Option<&'static str> {
    brand_copy().get(locale, key)
}

/// Returns the localized tagline for `locale`, falling back to English, then the
/// product name.
pub fn tagline(locale: &str) -> &'static str {
    copy_for(locale, "brand.tagline")
        .or_else(|| copy_for("en", "brand.tagline"))
        .unwrap_or_else(|| brand_copy().product_name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_keys(locale: &LocaleCopy) -> Vec<String> {
        locale.entries.keys().cloned().collect()
    }

    #[test]
    fn embedded_brand_copy_parses() {
        let copy = brand_copy();
        assert_eq!(copy.product_name, "fcode");
        assert!(copy.locale("en").is_some());
        assert!(copy.locale("tr").is_some());
    }

    #[test]
    fn locales_have_identical_key_sets_and_non_empty_values() {
        let copy = brand_copy();
        let en = copy.locale("en").expect("en locale");
        let tr = copy.locale("tr").expect("tr locale");
        assert_eq!(collect_keys(en), collect_keys(tr));
        for (locale_name, locale) in [("en", en), ("tr", tr)] {
            assert!(
                !locale.entries.is_empty(),
                "{locale_name} must not be empty"
            );
            for (key, value) in &locale.entries {
                assert!(
                    !value.trim().is_empty(),
                    "{locale_name}.{key} must not be empty"
                );
            }
        }
    }

    #[test]
    fn no_personal_provider_names_appear() {
        let forbidden = ["vultr", "posthog", "localhost:4318"];
        let lower = BRAND_COPY_JSON.to_lowercase();
        for needle in forbidden {
            assert!(
                !lower.contains(needle),
                "shared/brand-copy.json must not contain `{needle}`"
            );
        }
    }

    #[test]
    fn copy_for_and_tagline_work() {
        assert_eq!(copy_for("en", "chrome.appTitle"), Some("fcode"));
        assert_eq!(copy_for("tr", "nav.settings"), Some("Ayarlar"));
        assert_eq!(tagline("en"), "Native Rust coding-agent harness");
        assert_eq!(tagline("tr"), "Yerel Rust kodlama ajanı altyapısı");
        assert_eq!(copy_for("en", "missing.key"), None);
    }

    #[test]
    fn parse_rejects_invalid_shapes() {
        assert!(parse_brand_copy("not json").is_err());
        assert!(parse_brand_copy(r#"{"productName":"x"}"#).is_err());
        assert!(
            parse_brand_copy(
                r#"{"productName":"x","wordmark":{"formal":"x","playful":"x","org":"o","orgPlayful":"o"},"locales":{"en":"nope"}}"#
            )
            .is_err()
        );
        assert!(
            parse_brand_copy(
                r#"{"productName":"x","wordmark":{"formal":"x","playful":"x","org":"o","orgPlayful":"o"},"locales":{"en":{"a":1}}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn wordmark_contract_is_exact_and_typo_free() {
        let mark = wordmark();
        assert_eq!(mark.formal(), "fcode");
        assert_eq!(mark.playful(), "f*ckcode");
        assert_eq!(mark.org(), "ftooling");
        assert_eq!(mark.org_playful(), "f*cktooling");
        assert!(!mark.playful().contains("f*ccode"));
        assert!(!mark.org_playful().contains("f*ccotooling"));
    }

    #[test]
    fn parse_rejects_legacy_double_c_typo() {
        let raw = r#"{"productName":"x","wordmark":{"formal":"fcode","playful":"f*ccode","org":"ftooling","orgPlayful":"f*cktooling"},"locales":{"en":{}}}"#;
        assert!(parse_brand_copy(raw).is_err());
    }
}
