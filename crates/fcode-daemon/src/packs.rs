// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Signed static pack catalog verification and vertical pack lifecycle.
//!
//! The catalog is a static JSON document signed with a detached Ed25519
//! signature. Verification is fail-closed: a missing, malformed, wrong-key, or
//! invalid signature rejects the whole catalog before any entry is parsed or
//! installed. Every entry pins an HTTPS Git URL, a full 40-character lowercase
//! commit SHA, and the manifest SHA-256 that the existing plugin installer
//! enforces. Installed packs stay disabled until explicitly enabled.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use fcode_provider::ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::extensions;
use crate::schedule;

/// Current catalog schema version.
pub const PACK_CATALOG_VERSION: u32 = 1;

/// Built-in Ed25519 public key for the official pack catalog.
pub const OFFICIAL_CATALOG_PUBKEY_HEX: &str =
    "efb5e6989be19bd255f9b5ae5efe158ab808e94a68ff16cfbc159646890c814b";

/// Environment variable with an explicit catalog JSON path.
pub const ENV_PACKS_CATALOG: &str = "FCODE_PACKS_CATALOG";
/// Environment variable with an explicit detached signature path.
pub const ENV_PACKS_SIG: &str = "FCODE_PACKS_SIG";
/// Environment variable with an explicit public key (hex, base64, or file).
pub const ENV_PACKS_PUBKEY: &str = "FCODE_PACKS_PUBKEY";

/// One catalog entry pinning a pack repository and manifest digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackCatalogEntry {
    /// Pack name (alphanumeric, `-`, or `_`).
    pub name: String,
    /// Pack semantic version that must match the manifest version.
    pub version: String,
    /// Short pack summary.
    pub description: String,
    /// HTTPS Git repository URL.
    pub git_url: String,
    /// Full 40-character lowercase hex commit SHA.
    pub commit: String,
    /// Full 64-character lowercase hex SHA-256 of `fcode-plugin.toml`.
    pub sha256: String,
    /// License identifier.
    pub license: String,
    /// Icon key or asset path.
    pub icon: String,
    /// Pack category.
    pub category: String,
    /// Optional project homepage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

impl PackCatalogEntry {
    fn validate_inner(&self, allow_local: bool) -> Result<(), String> {
        validate_pack_name(&self.name)?;
        if self.version.trim().is_empty() || self.version.chars().any(char::is_whitespace) {
            return Err(format!(
                "pack `{}` must declare a non-empty version without whitespace",
                self.name
            ));
        }
        if self.description.trim().is_empty() {
            return Err(format!(
                "pack `{}` must declare a non-empty description",
                self.name
            ));
        }
        validate_commit_sha(&self.name, &self.commit)?;
        let url_check = if allow_local {
            #[cfg(test)]
            {
                extensions::validate_pinned_source_local(&self.git_url, &self.commit)
            }
            #[cfg(not(test))]
            {
                let _ = allow_local;
                extensions::validate_pinned_source(&self.git_url, &self.commit)
            }
        } else {
            extensions::validate_pinned_source(&self.git_url, &self.commit)
        };
        url_check.map_err(|error| format!("pack `{}` git_url is invalid: {error}", self.name))?;
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(format!(
                "pack `{}` sha256 must be 64 lowercase hex characters",
                self.name
            ));
        }
        if self.license.trim().is_empty() {
            return Err(format!(
                "pack `{}` must declare a non-empty license",
                self.name
            ));
        }
        if self.category.trim().is_empty() {
            return Err(format!(
                "pack `{}` must declare a non-empty category",
                self.name
            ));
        }
        if let Some(homepage) = &self.homepage {
            if homepage.trim().is_empty() || homepage.chars().any(char::is_whitespace) {
                return Err(format!(
                    "pack `{}` homepage must not be empty or contain whitespace",
                    self.name
                ));
            }
            if !homepage.starts_with("https://") {
                return Err(format!(
                    "pack `{}` homepage must be an https:// URL",
                    self.name
                ));
            }
        }
        Ok(())
    }

    /// Validate one catalog entry under production rules.
    ///
    /// # Errors
    ///
    /// Returns a message for an invalid name, URL, pin, digest, or metadata.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_inner(false)
    }
}

/// The signed static pack catalog document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackCatalog {
    /// Schema version, currently `1`.
    pub version: u32,
    /// ISO-8601 timestamp supplied by the catalog publisher.
    pub generated_at: String,
    /// Catalog entries.
    pub packs: Vec<PackCatalogEntry>,
}

impl PackCatalog {
    fn validate_inner(&self, allow_local: bool) -> Result<(), String> {
        if self.version != PACK_CATALOG_VERSION {
            return Err(format!(
                "unsupported pack catalog version {}; expected {PACK_CATALOG_VERSION}",
                self.version
            ));
        }
        if self.generated_at.trim().is_empty() {
            return Err("pack catalog generated_at must not be empty".to_string());
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.packs {
            entry.validate_inner(allow_local)?;
            if !seen.insert(entry.name.as_str()) {
                return Err(format!(
                    "pack catalog contains duplicate entry `{}`",
                    entry.name
                ));
            }
        }
        Ok(())
    }

    /// Validate the catalog version and every entry under production rules.
    ///
    /// # Errors
    ///
    /// Returns the first validation error.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_inner(false)
    }

    /// Find one entry by exact name.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&PackCatalogEntry> {
        self.packs.iter().find(|entry| entry.name == name)
    }

    /// Filter entries by optional query and category.
    #[must_use]
    pub fn search(&self, query: Option<&str>, category: Option<&str>) -> Vec<PackCatalogEntry> {
        let query = query
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);
        let category = category
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);
        self.packs
            .iter()
            .filter(|entry| {
                category
                    .as_ref()
                    .is_none_or(|wanted| entry.category.eq_ignore_ascii_case(wanted))
            })
            .filter(|entry| {
                query.as_ref().is_none_or(|needle| {
                    entry.name.to_ascii_lowercase().contains(needle)
                        || entry.description.to_ascii_lowercase().contains(needle)
                        || entry.category.to_ascii_lowercase().contains(needle)
                        || entry.license.to_ascii_lowercase().contains(needle)
                })
            })
            .cloned()
            .collect()
    }
}

/// Explicit paths for catalog, plugin root, enabled state, and pack metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackPaths {
    /// User plugin installation root.
    pub user_root: PathBuf,
    /// Shared `plugins-enabled.json` path.
    pub state_path: PathBuf,
    /// Installed pack catalog metadata path.
    pub metadata_path: PathBuf,
}

impl PackPaths {
    /// Resolve the default paths under the fcode config directory.
    #[must_use]
    pub fn default_paths() -> Self {
        let config = extensions::config_dir();
        Self {
            user_root: config.join("plugins"),
            state_path: extensions::plugin_state_path(),
            metadata_path: config.join("packs-installed.json"),
        }
    }

    /// Build explicit paths for tests or embedded hosts.
    #[must_use]
    pub fn from_config_dir(config: &Path) -> Self {
        Self {
            user_root: config.join("plugins"),
            state_path: config.join("plugins-enabled.json"),
            metadata_path: config.join("packs-installed.json"),
        }
    }
}

/// Resolved catalog, signature, and public key source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSource {
    /// Catalog JSON file.
    pub catalog_path: PathBuf,
    /// Detached signature file.
    pub signature_path: PathBuf,
    /// Public key as hex, base64, or a file path.
    pub public_key: String,
}

/// Default cached catalog path under the fcode data directory.
#[must_use]
pub fn default_catalog_path() -> PathBuf {
    schedule::data_dir().join("packs-catalog.json")
}

/// Sidecar signature path for a catalog file (`<catalog>.sig`).
#[must_use]
pub fn sidecar_signature_path(catalog_path: &Path) -> PathBuf {
    let mut name = catalog_path.as_os_str().to_os_string();
    name.push(".sig");
    PathBuf::from(name)
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Resolve catalog inputs from explicit CLI flags, environment variables, or
/// the default cache location.
///
/// # Errors
///
/// Never fails itself; callers get a clear error when files or keys are missing.
#[must_use]
pub fn resolve_catalog_source(
    catalog: Option<&str>,
    signature: Option<&str>,
    public_key: Option<&str>,
) -> CatalogSource {
    let catalog_path = catalog
        .map(str::to_string)
        .or_else(|| env_nonempty(ENV_PACKS_CATALOG))
        .map_or_else(default_catalog_path, PathBuf::from);
    let signature_path = signature
        .map(str::to_string)
        .or_else(|| env_nonempty(ENV_PACKS_SIG))
        .map_or_else(|| sidecar_signature_path(&catalog_path), PathBuf::from);
    let public_key = public_key
        .map(str::to_string)
        .or_else(|| env_nonempty(ENV_PACKS_PUBKEY))
        .unwrap_or_else(|| OFFICIAL_CATALOG_PUBKEY_HEX.to_string());
    CatalogSource {
        catalog_path,
        signature_path,
        public_key,
    }
}

fn validate_pack_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(format!(
            "invalid pack name `{name}`: use 1-64 alphanumeric, `-`, or `_` characters"
        ));
    }
    Ok(())
}

fn validate_commit_sha(name: &str, commit: &str) -> Result<(), String> {
    if commit.len() != 40
        || !commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(format!(
            "pack `{name}` commit must be a 40-character lowercase hex commit SHA"
        ));
    }
    Ok(())
}

fn hex_decode(raw: &str) -> Result<Vec<u8>, String> {
    if !raw.len().is_multiple_of(2) {
        return Err("hex value has an odd number of characters".to_string());
    }
    let bytes = raw.as_bytes();
    let mut output = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        output.push((high << 4) | low);
    }
    Ok(output)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("value contains a non-hex character".to_string()),
    }
}

fn decode_fixed_bytes(raw: &str, expected_len: usize, label: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{label} is missing"));
    }
    let decoded = if trimmed.len().is_multiple_of(2)
        && trimmed.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        hex_decode(trimmed).map_err(|error| format!("{label} is invalid hex: {error}"))?
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(trimmed)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
            .map_err(|error| format!("{label} is neither valid hex nor base64: {error}"))?
    };
    if decoded.len() != expected_len {
        return Err(format!(
            "{label} must decode to {expected_len} bytes, got {}",
            decoded.len()
        ));
    }
    Ok(decoded)
}

/// Parse a public key from hex or base64 text.
///
/// # Errors
///
/// Returns an error when the text is missing or does not decode to 32 bytes.
pub fn parse_public_key(raw: &str) -> Result<Vec<u8>, String> {
    decode_fixed_bytes(raw, 32, "pack catalog public key")
}

/// Load a public key from hex, base64, or a file path containing either text
/// form or 32 raw bytes.
///
/// # Errors
///
/// Returns an error when the file cannot be read or the key is not 32 bytes.
pub fn load_public_key(spec: &str) -> Result<Vec<u8>, String> {
    load_public_key_in_dir(None, spec)
}

fn load_public_key_in_dir(base_dir: Option<&Path>, spec: &str) -> Result<Vec<u8>, String> {
    if let Ok(key) = parse_public_key(spec) {
        return Ok(key);
    }
    let path = Path::new(spec);
    let resolved = match (path.is_relative(), base_dir) {
        (true, Some(base)) => base.join(path),
        _ => path.to_path_buf(),
    };
    if resolved.is_file() {
        let bytes = std::fs::read(&resolved).map_err(|error| {
            format!(
                "cannot read public key file {}: {error}",
                resolved.display()
            )
        })?;
        if bytes.len() == 32 {
            return Ok(bytes);
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| "public key file is not UTF-8 text or 32 raw bytes".to_string())?;
        return parse_public_key(&text);
    }
    parse_public_key(spec)
}

/// Verify a detached Ed25519 signature over raw catalog bytes.
///
/// # Errors
///
/// Missing, malformed, wrong-key, or invalid signatures all fail closed.
pub fn verify_catalog_signature(
    catalog_raw: &[u8],
    signature: &str,
    public_key: &[u8],
) -> Result<(), String> {
    let signature_bytes = decode_fixed_bytes(signature, 64, "catalog signature")?;
    if public_key.len() != 32 {
        return Err(format!(
            "pack catalog public key must be 32 bytes, got {}",
            public_key.len()
        ));
    }
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(catalog_raw, &signature_bytes)
        .map_err(|_| {
            "pack catalog signature verification failed: signature does not match the catalog and public key"
                .to_string()
        })
}

fn verify_signed_catalog_impl(
    catalog_raw: &[u8],
    signature: &str,
    public_key: &[u8],
    allow_local: bool,
) -> Result<PackCatalog, String> {
    verify_catalog_signature(catalog_raw, signature, public_key)?;
    let catalog: PackCatalog = serde_json::from_slice(catalog_raw)
        .map_err(|error| format!("pack catalog JSON is invalid: {error}"))?;
    catalog.validate_inner(allow_local)?;
    Ok(catalog)
}

/// Verify a detached signature and parse plus validate a catalog with a
/// public key supplied as hex or base64 text.
///
/// # Errors
///
/// Returns an error for any signature, JSON, or entry validation failure.
pub fn verify_signed_catalog(
    catalog_raw: &[u8],
    signature: &str,
    public_key: &str,
) -> Result<PackCatalog, String> {
    let key = parse_public_key(public_key)?;
    verify_signed_catalog_impl(catalog_raw, signature, &key, false)
}

/// Verify and parse a catalog against an already decoded public key.
///
/// # Errors
///
/// Returns an error for any signature, JSON, or entry validation failure.
pub fn verify_signed_catalog_with_key(
    catalog_raw: &[u8],
    signature: &str,
    public_key: &[u8],
) -> Result<PackCatalog, String> {
    verify_signed_catalog_impl(catalog_raw, signature, public_key, false)
}

#[cfg(test)]
pub(crate) fn verify_signed_catalog_local(
    catalog_raw: &[u8],
    signature: &str,
    public_key: &[u8],
) -> Result<PackCatalog, String> {
    verify_signed_catalog_impl(catalog_raw, signature, public_key, true)
}

fn load_catalog_impl(source: &CatalogSource, allow_local: bool) -> Result<PackCatalog, String> {
    let catalog_raw = std::fs::read(&source.catalog_path).map_err(|error| {
        format!(
            "cannot read pack catalog {}: {error}",
            source.catalog_path.display()
        )
    })?;
    let signature = std::fs::read_to_string(&source.signature_path).map_err(|error| {
        format!(
            "pack catalog signature is missing or unreadable at {}: {error}",
            source.signature_path.display()
        )
    })?;
    let public_key = load_public_key(&source.public_key)?;
    verify_signed_catalog_impl(&catalog_raw, &signature, &public_key, allow_local)
}

/// Load and verify a signed catalog from disk. Fails closed when the catalog,
/// signature, public key, JSON, or any entry is invalid.
///
/// # Errors
///
/// Returns a clear error before returning any catalog data.
pub fn load_verified_catalog(source: &CatalogSource) -> Result<PackCatalog, String> {
    load_catalog_impl(source, false)
}

#[cfg(test)]
pub(crate) fn load_verified_catalog_local(source: &CatalogSource) -> Result<PackCatalog, String> {
    load_catalog_impl(source, true)
}

/// Catalog metadata recorded for one installed pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPack {
    /// Full signed catalog entry that produced this installation.
    #[serde(flatten)]
    pub entry: PackCatalogEntry,
    /// Pack name declared by the installed `fcode-plugin.toml`.
    pub manifest_name: String,
    /// Installed plugin directory on disk.
    pub installed_path: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct InstalledPacksDocument {
    #[serde(default)]
    packs: BTreeMap<String, InstalledPack>,
}

fn load_installed_map(path: &Path) -> Result<BTreeMap<String, InstalledPack>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => {
            return Err(format!(
                "cannot read installed pack metadata {}: {error}",
                path.display()
            ));
        }
    };
    let document: InstalledPacksDocument = serde_json::from_str(&text).map_err(|error| {
        format!(
            "installed pack metadata {} is invalid JSON: {error}",
            path.display()
        )
    })?;
    Ok(document.packs)
}

fn save_installed_map(path: &Path, packs: &BTreeMap<String, InstalledPack>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let document = InstalledPacksDocument {
        packs: packs.clone(),
    };
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    crate::config_raw::atomic_write(path, &text)
}

fn installed_map_lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

struct InstalledMapLock {
    file: std::fs::File,
}

impl Drop for InstalledMapLock {
    fn drop(&mut self) {
        use fs2::FileExt;
        let _ = FileExt::unlock(&self.file);
    }
}

fn lock_installed_map(path: &Path) -> Result<InstalledMapLock, String> {
    use fs2::FileExt;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(installed_map_lock_path(path))
        .map_err(|error| format!("cannot open installed pack metadata lock: {error}"))?;
    file.lock_exclusive()
        .map_err(|error| format!("cannot lock installed pack metadata: {error}"))?;
    Ok(InstalledMapLock { file })
}

/// Read the installed pack metadata for one catalog name.
///
/// # Errors
///
/// Returns an error when the metadata file exists but is invalid.
pub fn load_installed_pack(paths: &PackPaths, name: &str) -> Result<Option<InstalledPack>, String> {
    let map = load_installed_map(&paths.metadata_path)?;
    Ok(map.get(name).cloned())
}

fn parse_installed_manifest_name(path: &Path) -> Result<String, String> {
    let manifest_path = path.join("fcode-plugin.toml");
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
    let manifest = fcode_plugin::parse_manifest(&text).map_err(|error| error.to_string())?;
    Ok(manifest.name)
}

fn ensure_manifest_name_available_for(
    workspace: &Path,
    paths: &PackPaths,
    manifest_name: &str,
    allowed_paths: &[&Path],
) -> Result<(), String> {
    let discovery = extensions::discover_plugins_in(workspace, &paths.user_root, &paths.state_path);
    let allowed: Vec<PathBuf> = allowed_paths
        .iter()
        .filter_map(|path| dunce::canonicalize(path).ok())
        .collect();
    for plugin in &discovery.plugins {
        if plugin.scope != "user" || plugin.manifest.name != manifest_name {
            continue;
        }
        let root = dunce::canonicalize(&plugin.root).ok();
        if !root.is_some_and(|root| allowed.contains(&root)) {
            return Err(format!(
                "another user plugin already declares manifest name `{manifest_name}`; refusing to change its enabled state"
            ));
        }
    }
    Ok(())
}

fn ensure_manifest_name_available(
    workspace: &Path,
    paths: &PackPaths,
    manifest_name: &str,
    allowed_path: &Path,
) -> Result<(), String> {
    ensure_manifest_name_available_for(workspace, paths, manifest_name, &[allowed_path])
}

fn install_catalog_entry(
    entry: &PackCatalogEntry,
    root: &Path,
    allow_local: bool,
) -> Result<PathBuf, String> {
    if allow_local {
        #[cfg(test)]
        {
            return extensions::install_plugin_verified_local_at(
                &entry.git_url,
                &entry.commit,
                root,
                Some(&entry.version),
                Some(&entry.sha256),
            );
        }
        #[cfg(not(test))]
        {
            let _ = (entry, root);
            return Err("local pack sources are only available in tests".to_string());
        }
    }
    extensions::install_plugin_verified_at(
        &entry.git_url,
        &entry.commit,
        root,
        Some(&entry.version),
        Some(&entry.sha256),
    )
}

fn stage_catalog_entry(
    entry: &PackCatalogEntry,
    root: &Path,
    allow_local: bool,
) -> Result<extensions::StagedPlugin, String> {
    if allow_local {
        #[cfg(test)]
        {
            return extensions::stage_plugin_verified_local_at(
                &entry.git_url,
                &entry.commit,
                root,
                Some(&entry.version),
                Some(&entry.sha256),
            );
        }
        #[cfg(not(test))]
        {
            let _ = (entry, root);
            return Err("local pack sources are only available in tests".to_string());
        }
    }
    extensions::stage_plugin_verified_at(
        &entry.git_url,
        &entry.commit,
        root,
        Some(&entry.version),
        Some(&entry.sha256),
    )
}

/// Outcome of one successful pack installation.
#[derive(Debug, Clone)]
pub struct InstallOutcome {
    /// Catalog name.
    pub name: String,
    /// Manifest name used by the plugin runtime and enabled-state file.
    pub manifest_name: String,
    /// Installed version.
    pub version: String,
    /// Pinned commit SHA.
    pub commit: String,
    /// Pinned manifest SHA-256.
    pub sha256: String,
    /// Whether the pack is enabled after installation.
    pub enabled: bool,
    /// Installed directory.
    pub path: PathBuf,
}

fn install_pack_impl(
    catalog: &PackCatalog,
    paths: &PackPaths,
    workspace: &Path,
    name: &str,
    enable: bool,
    allow_local: bool,
) -> Result<InstallOutcome, String> {
    catalog.validate_inner(allow_local)?;
    let entry = catalog
        .find(name)
        .cloned()
        .ok_or_else(|| format!("pack `{name}` is not present in the verified catalog"))?;
    let _metadata_lock = lock_installed_map(&paths.metadata_path)?;
    let mut installed = load_installed_map(&paths.metadata_path)?;
    if installed.contains_key(&entry.name) {
        return Err(format!(
            "pack `{}` is already installed; run `fcode packs update {}` to change its pin",
            entry.name, entry.name
        ));
    }
    let path = install_catalog_entry(&entry, &paths.user_root, allow_local)?;
    let manifest_name = match parse_installed_manifest_name(&path) {
        Ok(name) => name,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&path);
            return Err(error);
        }
    };
    if let Err(error) = ensure_manifest_name_available(workspace, paths, &manifest_name, &path) {
        let _ = std::fs::remove_dir_all(&path);
        return Err(error);
    }
    if let Err(error) = extensions::set_plugin_enabled_in(
        workspace,
        &paths.user_root,
        &paths.state_path,
        &manifest_name,
        enable,
    ) {
        let _ = std::fs::remove_dir_all(&path);
        return Err(error);
    }
    let record = InstalledPack {
        entry: entry.clone(),
        manifest_name: manifest_name.clone(),
        installed_path: path.display().to_string(),
    };
    installed.insert(entry.name.clone(), record);
    if let Err(error) = save_installed_map(&paths.metadata_path, &installed) {
        let _ = extensions::persist_plugin_enabled(&paths.state_path, &manifest_name, false);
        let _ = std::fs::remove_dir_all(&path);
        return Err(error);
    }
    Ok(InstallOutcome {
        name: entry.name,
        manifest_name,
        version: entry.version,
        commit: entry.commit,
        sha256: entry.sha256,
        enabled: enable,
        path,
    })
}

/// Install a catalog pack, pinned to its commit and manifest digest, disabled
/// by default unless `enable` is true.
///
/// # Errors
///
/// Returns a catalog, pin, plugin validation, or Git error.
pub fn install_pack(
    catalog: &PackCatalog,
    paths: &PackPaths,
    workspace: &Path,
    name: &str,
    enable: bool,
) -> Result<InstallOutcome, String> {
    install_pack_impl(catalog, paths, workspace, name, enable, false)
}

#[cfg(test)]
pub(crate) fn install_pack_local(
    catalog: &PackCatalog,
    paths: &PackPaths,
    workspace: &Path,
    name: &str,
    enable: bool,
) -> Result<InstallOutcome, String> {
    install_pack_impl(catalog, paths, workspace, name, enable, true)
}

/// Planned update between the installed pin and the verified catalog pin.
#[derive(Debug, Clone)]
pub struct UpdatePlan {
    /// Catalog name.
    pub name: String,
    /// Installed catalog version.
    pub old_version: String,
    /// Verified catalog version.
    pub new_version: String,
    /// Installed commit SHA.
    pub old_commit: String,
    /// Verified catalog commit SHA.
    pub new_commit: String,
    /// Installed manifest SHA-256.
    pub old_sha256: String,
    /// Verified catalog manifest SHA-256.
    pub new_sha256: String,
    /// True when the installed pin differs from the catalog pin.
    pub changed: bool,
    /// Current installed record.
    pub record: InstalledPack,
    /// Verified target entry.
    pub entry: PackCatalogEntry,
    /// Whether the pack is currently enabled.
    pub enabled: bool,
}

fn plan_pack_update_impl(
    catalog: &PackCatalog,
    paths: &PackPaths,
    name: &str,
    allow_local: bool,
) -> Result<UpdatePlan, String> {
    catalog.validate_inner(allow_local)?;
    let entry = catalog
        .find(name)
        .cloned()
        .ok_or_else(|| format!("pack `{name}` is not present in the verified catalog"))?;
    let installed = load_installed_map(&paths.metadata_path)?;
    let record = installed
        .get(name)
        .cloned()
        .ok_or_else(|| format!("pack `{name}` is not installed from a signed catalog"))?;
    let changed = record.entry.commit != entry.commit
        || record.entry.sha256 != entry.sha256
        || record.entry.version != entry.version;
    let enabled = extensions::load_plugin_enable_state(&paths.state_path)
        .enables("user", &record.manifest_name);
    Ok(UpdatePlan {
        name: entry.name.clone(),
        old_version: record.entry.version.clone(),
        new_version: entry.version.clone(),
        old_commit: record.entry.commit.clone(),
        new_commit: entry.commit.clone(),
        old_sha256: record.entry.sha256.clone(),
        new_sha256: entry.sha256.clone(),
        changed,
        record,
        entry,
        enabled,
    })
}

/// Plan a pack update without mutating anything.
///
/// # Errors
///
/// Returns an error when the pack is not installed or not in the catalog.
pub fn plan_pack_update(
    catalog: &PackCatalog,
    paths: &PackPaths,
    name: &str,
) -> Result<UpdatePlan, String> {
    plan_pack_update_impl(catalog, paths, name, false)
}

#[cfg(test)]
pub(crate) fn plan_pack_update_local(
    catalog: &PackCatalog,
    paths: &PackPaths,
    name: &str,
) -> Result<UpdatePlan, String> {
    plan_pack_update_impl(catalog, paths, name, true)
}

/// Outcome of one pack update attempt.
#[derive(Debug, Clone)]
pub struct UpdateOutcome {
    /// Catalog name.
    pub name: String,
    /// Manifest name after update.
    pub manifest_name: String,
    /// Previous version.
    pub old_version: String,
    /// New version.
    pub new_version: String,
    /// Previous commit SHA.
    pub old_commit: String,
    /// New commit SHA.
    pub new_commit: String,
    /// Previous manifest SHA-256.
    pub old_sha256: String,
    /// New manifest SHA-256.
    pub new_sha256: String,
    /// Whether the update actually changed the pin.
    pub changed: bool,
    /// Enabled state preserved across the update.
    pub enabled: bool,
    /// Installed directory after the operation.
    pub path: PathBuf,
}

fn backup_destination(root: &Path, old_root: &Path) -> PathBuf {
    let leaf = old_root
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "pack".to_string());
    root.join(format!(".pack-backup-{leaf}"))
}

fn remove_directory_if_present(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove {}: {error}", path.display())),
    }
}

fn combine_failures(primary: String, failures: Vec<String>) -> String {
    if failures.is_empty() {
        primary
    } else {
        format!("{primary}; rollback failed: {}", failures.join("; "))
    }
}

fn restore_pack_backup(backup: &Path, old_root: &Path) -> Result<(), String> {
    std::fs::rename(backup, old_root).map_err(|error| {
        format!(
            "cannot restore previous pack from {} to {}: {error}",
            backup.display(),
            old_root.display()
        )
    })
}

fn cleanup_staging_failure(staging: &Path, error: String) -> String {
    match remove_directory_if_present(staging) {
        Ok(()) => error,
        Err(cleanup_error) => {
            format!("{error}; additionally failed to remove staging directory: {cleanup_error}")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum PackUpdatePhase {
    Swapping,
    CommittedSwap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackUpdateJournal {
    name: String,
    old_root: PathBuf,
    backup_path: PathBuf,
    new_path: PathBuf,
    new_entry: PackCatalogEntry,
    old_manifest_name: String,
    new_manifest_name: String,
    #[serde(default)]
    was_enabled: bool,
    phase: PackUpdatePhase,
}

fn update_journal_path(paths: &PackPaths) -> PathBuf {
    paths
        .metadata_path
        .with_file_name("packs-update-journal.json")
}

fn write_update_journal(paths: &PackPaths, journal: &PackUpdateJournal) -> Result<(), String> {
    let text = serde_json::to_string_pretty(journal)
        .map_err(|error| format!("cannot serialize pack update journal: {error}"))?;
    crate::config_raw::atomic_write(&update_journal_path(paths), &format!("{text}\n"))
}

fn load_update_journal(paths: &PackPaths) -> Result<Option<PackUpdateJournal>, String> {
    let path = update_journal_path(paths);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot read pack update journal {}: {error}",
                path.display()
            ));
        }
    };
    let journal = serde_json::from_str::<PackUpdateJournal>(&text).map_err(|error| {
        format!(
            "pack update journal {} is invalid JSON: {error}",
            path.display()
        )
    })?;
    Ok(Some(journal))
}

fn clear_update_journal(paths: &PackPaths) -> Result<(), String> {
    let path = update_journal_path(paths);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "cannot remove pack update journal {}: {error}",
            path.display()
        )),
    }
}

fn validate_journal_path(canonical_user: &Path, path: &Path, label: &str) -> Result<(), String> {
    use std::path::Component;

    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
        || path.file_name().is_none()
    {
        return Err(format!("pack update journal {label} is not a safe path"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("pack update journal {label} has no parent directory"))?;
    let canonical_parent = dunce::canonicalize(parent)
        .map_err(|error| format!("invalid pack update journal {label} parent: {error}"))?;
    if canonical_parent != canonical_user {
        return Err(format!(
            "pack update journal {label} escapes the plugins root"
        ));
    }
    Ok(())
}

fn validate_update_journal(paths: &PackPaths, journal: &PackUpdateJournal) -> Result<(), String> {
    validate_pack_name(&journal.name)?;
    if journal.new_entry.name != journal.name {
        return Err("pack update journal entry does not match its pack name".to_string());
    }
    let canonical_user = dunce::canonicalize(&paths.user_root)
        .map_err(|error| format!("invalid plugins root: {error}"))?;
    validate_journal_path(&canonical_user, &journal.old_root, "old root")?;
    validate_journal_path(&canonical_user, &journal.backup_path, "backup path")?;
    validate_journal_path(&canonical_user, &journal.new_path, "new path")?;
    if journal.old_root == journal.backup_path || journal.backup_path == journal.new_path {
        return Err("pack update journal paths overlap".to_string());
    }
    Ok(())
}

fn recover_swapping_update(paths: &PackPaths, journal: &PackUpdateJournal) -> Result<(), String> {
    let backup = &journal.backup_path;
    let backup_exists = match std::fs::symlink_metadata(backup) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "pack update backup {} is not a safe directory",
                    backup.display()
                ));
            }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(format!(
                "cannot inspect pack update backup {}: {error}",
                backup.display()
            ));
        }
    };
    if backup_exists {
        match std::fs::symlink_metadata(&journal.new_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(format!(
                        "pack update destination {} is not a safe directory",
                        journal.new_path.display()
                    ));
                }
                remove_directory_if_present(&journal.new_path)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot inspect pack update destination {}: {error}",
                    journal.new_path.display()
                ));
            }
        }
        match std::fs::symlink_metadata(&journal.old_root) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("installed plugin root is not a safe directory".to_string());
                }
                remove_directory_if_present(backup)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                restore_pack_backup(backup, &journal.old_root)?;
            }
            Err(error) => {
                return Err(format!("cannot inspect installed plugin: {error}"));
            }
        }
    }
    if journal.old_manifest_name != journal.new_manifest_name {
        extensions::rollback_plugin_enabled_migration(
            &paths.state_path,
            &journal.old_manifest_name,
            &journal.new_manifest_name,
        )?;
    }
    Ok(())
}

fn recover_committed_update(paths: &PackPaths, journal: &PackUpdateJournal) -> Result<(), String> {
    match std::fs::symlink_metadata(&journal.new_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "pack update destination {} is not a safe directory",
                    journal.new_path.display()
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "pack update destination {} is missing",
                journal.new_path.display()
            ));
        }
        Err(error) => {
            return Err(format!(
                "cannot inspect pack update destination {}: {error}",
                journal.new_path.display()
            ));
        }
    }
    let mut installed = load_installed_map(&paths.metadata_path)?;
    installed.insert(
        journal.name.clone(),
        InstalledPack {
            entry: journal.new_entry.clone(),
            manifest_name: journal.new_manifest_name.clone(),
            installed_path: journal.new_path.display().to_string(),
        },
    );
    save_installed_map(&paths.metadata_path, &installed)?;
    match std::fs::symlink_metadata(&journal.backup_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "pack update backup {} is not a safe directory",
                    journal.backup_path.display()
                ));
            }
            remove_directory_if_present(&journal.backup_path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "cannot inspect pack update backup {}: {error}",
                journal.backup_path.display()
            ));
        }
    }
    Ok(())
}

fn recover_interrupted_update(paths: &PackPaths, old_root: &Path) -> Result<(), String> {
    if let Some(journal) = load_update_journal(paths)? {
        validate_update_journal(paths, &journal)?;
        match journal.phase {
            PackUpdatePhase::Swapping => recover_swapping_update(paths, &journal)?,
            PackUpdatePhase::CommittedSwap => recover_committed_update(paths, &journal)?,
        }
        clear_update_journal(paths)?;
        return Ok(());
    }
    let backup = backup_destination(&paths.user_root, old_root);
    let backup_meta = match std::fs::symlink_metadata(&backup) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "cannot inspect pack update backup {}: {error}",
                backup.display()
            ));
        }
    };
    if backup_meta.file_type().is_symlink() || !backup_meta.is_dir() {
        return Err(format!(
            "pack update backup {} is not a safe directory",
            backup.display()
        ));
    }
    match std::fs::symlink_metadata(old_root) {
        Ok(_) => remove_directory_if_present(&backup).map_err(|error| {
            format!(
                "cannot clean stale pack update backup {}: {error}",
                backup.display()
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = old_root
                .parent()
                .ok_or_else(|| "installed plugin root is not a safe directory".to_string())?;
            let canonical_parent = dunce::canonicalize(parent)
                .map_err(|error| format!("invalid installed plugin parent: {error}"))?;
            let canonical_user = dunce::canonicalize(&paths.user_root)
                .map_err(|error| format!("invalid plugins root: {error}"))?;
            if canonical_parent != canonical_user {
                return Err("installed plugin root escapes the plugins root".to_string());
            }
            restore_pack_backup(&backup, old_root)
        }
        Err(error) => Err(format!("cannot inspect installed plugin: {error}")),
    }
}

fn cleanup_stale_pack_staging(user_root: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(user_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("cannot read plugins root: {error}")),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read plugins root: {error}"))?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".pack-stage-")
        {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect stale staging {}: {error}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            remove_directory_if_present(&path)?;
        } else {
            std::fs::remove_file(&path).map_err(|error| {
                format!("cannot remove stale staging {}: {error}", path.display())
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
type AfterStagingHook = Box<dyn FnOnce(&PackPaths) + Send>;

#[cfg(test)]
static AFTER_STAGING_HOOK: std::sync::Mutex<Option<(PathBuf, AfterStagingHook)>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn run_after_staging_hook(paths: &PackPaths) {
    let hook = {
        let mut guard = AFTER_STAGING_HOOK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .as_ref()
            .is_some_and(|(metadata_path, _)| metadata_path == &paths.metadata_path)
        {
            guard.take().map(|(_, hook)| hook)
        } else {
            None
        }
    };
    if let Some(hook) = hook {
        hook(paths);
    }
}

fn apply_pack_update_impl(
    plan: &UpdatePlan,
    paths: &PackPaths,
    workspace: &Path,
    confirmed: bool,
    allow_local: bool,
) -> Result<UpdateOutcome, String> {
    plan.entry.validate_inner(allow_local)?;
    if !plan.changed {
        let _metadata_lock = lock_installed_map(&paths.metadata_path)?;
        let mut path = PathBuf::from(&plan.record.installed_path);
        let mut manifest_name = plan.record.manifest_name.clone();
        let mut enabled = plan.enabled;
        recover_interrupted_update(paths, &path)?;
        let installed = load_installed_map(&paths.metadata_path)?;
        if let Some(current) = installed.get(&plan.name) {
            if current.entry != plan.entry {
                return Err(format!(
                    "pack `{}` changed during update recovery; re-run update",
                    plan.name
                ));
            }
            path = PathBuf::from(&current.installed_path);
            manifest_name = current.manifest_name.clone();
            enabled = extensions::load_plugin_enable_state(&paths.state_path)
                .enables("user", &manifest_name);
        }
        cleanup_stale_pack_staging(&paths.user_root)?;
        return Ok(UpdateOutcome {
            name: plan.name.clone(),
            manifest_name,
            old_version: plan.old_version.clone(),
            new_version: plan.new_version.clone(),
            old_commit: plan.old_commit.clone(),
            new_commit: plan.new_commit.clone(),
            old_sha256: plan.old_sha256.clone(),
            new_sha256: plan.new_sha256.clone(),
            changed: false,
            enabled,
            path,
        });
    }
    if !confirmed {
        return Err(format!(
            "pack `{}` update from {} to {} requires explicit confirmation; rerun with --yes",
            plan.name, plan.old_commit, plan.new_commit
        ));
    }
    let _metadata_lock = lock_installed_map(&paths.metadata_path)?;
    let mut installed = load_installed_map(&paths.metadata_path)?;
    let current = installed
        .get(&plan.name)
        .cloned()
        .ok_or_else(|| format!("pack `{}` is not installed", plan.name))?;
    if current.entry.commit != plan.old_commit || current.entry.sha256 != plan.old_sha256 {
        return Err(format!(
            "pack `{}` changed after the update plan was created; re-run update",
            plan.name
        ));
    }
    let old_root = PathBuf::from(&current.installed_path);
    recover_interrupted_update(paths, &old_root)?;
    installed = load_installed_map(&paths.metadata_path)?;
    let current = installed
        .get(&plan.name)
        .cloned()
        .ok_or_else(|| format!("pack `{}` is not installed", plan.name))?;
    if current.entry == plan.entry {
        let enabled = extensions::load_plugin_enable_state(&paths.state_path)
            .enables("user", &current.manifest_name);
        return Ok(UpdateOutcome {
            name: plan.name.clone(),
            manifest_name: current.manifest_name,
            old_version: plan.old_version.clone(),
            new_version: plan.new_version.clone(),
            old_commit: plan.old_commit.clone(),
            new_commit: plan.new_commit.clone(),
            old_sha256: plan.old_sha256.clone(),
            new_sha256: plan.new_sha256.clone(),
            changed: true,
            enabled,
            path: PathBuf::from(&current.installed_path),
        });
    }
    if current.entry.commit != plan.old_commit || current.entry.sha256 != plan.old_sha256 {
        return Err(format!(
            "pack `{}` changed after the update plan was created; re-run update",
            plan.name
        ));
    }
    let old_root = PathBuf::from(&current.installed_path);
    cleanup_stale_pack_staging(&paths.user_root)?;
    let metadata = std::fs::symlink_metadata(&old_root)
        .map_err(|error| format!("cannot inspect installed plugin: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("installed plugin root is not a safe directory".to_string());
    }
    let canonical_old =
        dunce::canonicalize(&old_root).map_err(|error| format!("invalid plugin root: {error}"))?;
    let canonical_user = dunce::canonicalize(&paths.user_root)
        .map_err(|error| format!("invalid plugins root: {error}"))?;
    if canonical_old == canonical_user || !canonical_old.starts_with(&canonical_user) {
        return Err("installed plugin root escapes the plugins root".to_string());
    }
    let old_manifest_name = current.manifest_name.clone();
    let staged = stage_catalog_entry(&plan.entry, &paths.user_root, allow_local)?;
    let new_manifest_name = match parse_installed_manifest_name(&staged.staging) {
        Ok(name) => name,
        Err(error) => return Err(cleanup_staging_failure(&staged.staging, error)),
    };
    if let Err(error) = ensure_manifest_name_available_for(
        workspace,
        paths,
        &new_manifest_name,
        &[staged.staging.as_path(), old_root.as_path()],
    ) {
        return Err(cleanup_staging_failure(&staged.staging, error));
    }
    let destination_matches_old = staged
        .destination
        .file_name()
        .is_some_and(|name| canonical_old == canonical_user.join(name));
    if !destination_matches_old {
        match std::fs::symlink_metadata(&staged.destination) {
            Ok(_) => {
                return Err(cleanup_staging_failure(
                    &staged.staging,
                    format!(
                        "plugin destination {} already exists",
                        staged.destination.display()
                    ),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(cleanup_staging_failure(
                    &staged.staging,
                    format!(
                        "cannot inspect plugin destination {}: {error}",
                        staged.destination.display()
                    ),
                ));
            }
        }
    }
    let backup = backup_destination(&paths.user_root, &old_root);
    let new_path = staged.destination.clone();
    let mut journal = PackUpdateJournal {
        name: plan.name.clone(),
        old_root: old_root.clone(),
        backup_path: backup.clone(),
        new_path: new_path.clone(),
        new_entry: plan.entry.clone(),
        old_manifest_name: old_manifest_name.clone(),
        new_manifest_name: new_manifest_name.clone(),
        was_enabled: false,
        phase: PackUpdatePhase::Swapping,
    };
    if let Err(error) = write_update_journal(paths, &journal) {
        let mut failures = Vec::new();
        if let Err(cleanup_error) = remove_directory_if_present(&staged.staging) {
            failures.push(cleanup_error);
        }
        return Err(combine_failures(
            format!("cannot record pack update journal: {error}"),
            failures,
        ));
    }

    #[cfg(test)]
    run_after_staging_hook(paths);

    if let Err(error) = std::fs::rename(&old_root, &backup) {
        let mut failures = Vec::new();
        if let Err(cleanup_error) = remove_directory_if_present(&staged.staging) {
            failures.push(cleanup_error);
        }
        if let Err(journal_error) = clear_update_journal(paths) {
            failures.push(journal_error);
        }
        return Err(combine_failures(
            format!("cannot move installed plugin aside for update: {error}"),
            failures,
        ));
    }
    if let Err(error) = std::fs::rename(&staged.staging, &new_path) {
        let mut failures = Vec::new();
        if let Err(cleanup_error) = remove_directory_if_present(&staged.staging) {
            failures.push(cleanup_error);
        }
        if let Err(restore_error) = restore_pack_backup(&backup, &old_root) {
            failures.push(restore_error);
        }
        if let Err(journal_error) = clear_update_journal(paths) {
            failures.push(journal_error);
        }
        return Err(combine_failures(
            format!("cannot move staged plugin into place: {error}"),
            failures,
        ));
    }
    let manifest_name_changed = new_manifest_name != old_manifest_name;
    let enabled_after_update = if manifest_name_changed {
        match extensions::migrate_plugin_enabled_state(
            &paths.state_path,
            &old_manifest_name,
            &new_manifest_name,
        ) {
            Ok(enabled) => enabled,
            Err(error) => {
                let mut failures = Vec::new();
                if let Err(cleanup_error) = remove_directory_if_present(&new_path) {
                    failures.push(cleanup_error);
                }
                if let Err(restore_error) = restore_pack_backup(&backup, &old_root) {
                    failures.push(restore_error);
                }
                if let Err(journal_error) = clear_update_journal(paths) {
                    failures.push(journal_error);
                }
                return Err(combine_failures(error, failures));
            }
        }
    } else {
        extensions::load_plugin_enable_state(&paths.state_path).enables("user", &new_manifest_name)
    };
    journal.was_enabled = enabled_after_update;
    journal.phase = PackUpdatePhase::CommittedSwap;
    if let Err(error) = write_update_journal(paths, &journal) {
        let mut failures = Vec::new();
        if let Err(cleanup_error) = remove_directory_if_present(&new_path) {
            failures.push(cleanup_error);
        }
        if let Err(restore_error) = restore_pack_backup(&backup, &old_root) {
            failures.push(restore_error);
        }
        if manifest_name_changed
            && let Err(restore_error) = extensions::rollback_plugin_enabled_migration(
                &paths.state_path,
                &old_manifest_name,
                &new_manifest_name,
            )
        {
            failures.push(format!(
                "cannot restore enabled state for `{old_manifest_name}`: {restore_error}"
            ));
        }
        if let Err(journal_error) = clear_update_journal(paths) {
            failures.push(journal_error);
        }
        return Err(combine_failures(error, failures));
    }
    let new_record = InstalledPack {
        entry: plan.entry.clone(),
        manifest_name: new_manifest_name.clone(),
        installed_path: new_path.display().to_string(),
    };
    installed.insert(plan.name.clone(), new_record);
    if let Err(error) = save_installed_map(&paths.metadata_path, &installed) {
        let mut failures = Vec::new();
        if let Err(cleanup_error) = remove_directory_if_present(&new_path) {
            failures.push(cleanup_error);
        }
        if let Err(restore_error) = restore_pack_backup(&backup, &old_root) {
            failures.push(restore_error);
        }
        if manifest_name_changed
            && let Err(restore_error) = extensions::rollback_plugin_enabled_migration(
                &paths.state_path,
                &old_manifest_name,
                &new_manifest_name,
            )
        {
            failures.push(format!(
                "cannot restore enabled state for `{old_manifest_name}`: {restore_error}"
            ));
        }
        if let Err(journal_error) = clear_update_journal(paths) {
            failures.push(journal_error);
        }
        return Err(combine_failures(error, failures));
    }
    remove_directory_if_present(&backup).map_err(|error| {
        format!(
            "pack `{}` was updated but its previous backup could not be removed: {error}",
            plan.name
        )
    })?;
    if let Err(error) = clear_update_journal(paths) {
        return Err(format!(
            "pack `{}` was updated but its update journal could not be removed: {error}",
            plan.name
        ));
    }
    Ok(UpdateOutcome {
        name: plan.name.clone(),
        manifest_name: new_manifest_name,
        old_version: plan.old_version.clone(),
        new_version: plan.new_version.clone(),
        old_commit: plan.old_commit.clone(),
        new_commit: plan.new_commit.clone(),
        old_sha256: plan.old_sha256.clone(),
        new_sha256: plan.new_sha256.clone(),
        changed: true,
        enabled: enabled_after_update,
        path: new_path,
    })
}

/// Apply a planned pack update. When the pin changed, `confirmed` must be
/// true or the call fails without touching the installed plugin.
///
/// # Errors
///
/// Returns confirmation, install, or rollback errors.
pub fn apply_pack_update(
    plan: &UpdatePlan,
    paths: &PackPaths,
    workspace: &Path,
    confirmed: bool,
) -> Result<UpdateOutcome, String> {
    apply_pack_update_impl(plan, paths, workspace, confirmed, false)
}

#[cfg(test)]
pub(crate) fn apply_pack_update_local(
    plan: &UpdatePlan,
    paths: &PackPaths,
    workspace: &Path,
    confirmed: bool,
) -> Result<UpdateOutcome, String> {
    apply_pack_update_impl(plan, paths, workspace, confirmed, true)
}

/// Plan and apply a pack update in one step, gated by confirmation.
///
/// # Errors
///
/// Returns plan, confirmation, install, or rollback errors.
pub fn update_pack(
    catalog: &PackCatalog,
    paths: &PackPaths,
    workspace: &Path,
    name: &str,
    confirmed: bool,
) -> Result<UpdateOutcome, String> {
    let plan = plan_pack_update(catalog, paths, name)?;
    apply_pack_update(&plan, paths, workspace, confirmed)
}

#[cfg(test)]
pub(crate) fn update_pack_local(
    catalog: &PackCatalog,
    paths: &PackPaths,
    workspace: &Path,
    name: &str,
    confirmed: bool,
) -> Result<UpdateOutcome, String> {
    let plan = plan_pack_update_local(catalog, paths, name)?;
    apply_pack_update_local(&plan, paths, workspace, confirmed)
}

/// Outcome of removing one installed pack.
#[derive(Debug, Clone)]
pub struct RemoveOutcome {
    /// Catalog name.
    pub name: String,
    /// Manifest name that was removed.
    pub manifest_name: String,
    /// Removed plugin directory.
    pub removed_path: PathBuf,
}

/// Remove an installed pack directory, clear its enabled state, and delete
/// its recorded catalog metadata.
///
/// # Errors
///
/// Returns an error when the pack is not installed or cannot be removed safely.
pub fn remove_pack(
    paths: &PackPaths,
    _workspace: &Path,
    name: &str,
) -> Result<RemoveOutcome, String> {
    let _metadata_lock = lock_installed_map(&paths.metadata_path)?;
    let mut installed = load_installed_map(&paths.metadata_path)?;
    let record = installed
        .get(name)
        .cloned()
        .ok_or_else(|| format!("pack `{name}` is not installed from a signed catalog"))?;
    let manifest_name = record.manifest_name.clone();
    let removed_path = extensions::remove_user_plugin_in(
        &paths.user_root,
        &paths.state_path,
        Path::new(&record.installed_path),
        &manifest_name,
    )?;
    installed.remove(name);
    save_installed_map(&paths.metadata_path, &installed)?;
    Ok(RemoveOutcome {
        name: name.to_string(),
        manifest_name,
        removed_path,
    })
}

/// Render a catalog entry as the CLI JSON object.
#[must_use]
pub fn entry_json(entry: &PackCatalogEntry) -> Value {
    serde_json::to_value(entry).unwrap_or_else(|_| json!({}))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use fcode_provider::ring::signature::{Ed25519KeyPair, KeyPair};

    use super::*;

    const COMMIT_ONE: &str = "0123456789abcdef0123456789abcdef01234567";
    const SHA_ONE: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn key_pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).expect("ed25519 key pair")
    }

    fn sign_hex(key: &Ed25519KeyPair, raw: &[u8]) -> String {
        hex_encode(key.sign(raw).as_ref())
    }

    fn strict_entry(name: &str) -> PackCatalogEntry {
        PackCatalogEntry {
            name: name.to_string(),
            version: "0.1.0".to_string(),
            description: "A fixture pack".to_string(),
            git_url: format!("https://github.com/example/{name}.git"),
            commit: COMMIT_ONE.to_string(),
            sha256: SHA_ONE.to_string(),
            license: "AGPL-3.0-or-later".to_string(),
            icon: "shield".to_string(),
            category: "security".to_string(),
            homepage: Some(format!("https://example.com/{name}")),
        }
    }

    fn strict_catalog(entries: Vec<PackCatalogEntry>) -> PackCatalog {
        PackCatalog {
            version: PACK_CATALOG_VERSION,
            generated_at: "2026-12-31T00:00:00Z".to_string(),
            packs: entries,
        }
    }

    fn strict_catalog_bytes(entries: Vec<PackCatalogEntry>) -> Vec<u8> {
        serde_json::to_vec_pretty(&strict_catalog(entries)).expect("catalog json")
    }

    fn write_source(
        dir: &Path,
        catalog_raw: &[u8],
        signature: &str,
        pubkey: &str,
    ) -> CatalogSource {
        let catalog_path = dir.join("packs-catalog.json");
        let signature_path = dir.join("packs-catalog.json.sig");
        std::fs::write(&catalog_path, catalog_raw).expect("write catalog");
        std::fs::write(&signature_path, signature).expect("write signature");
        CatalogSource {
            catalog_path,
            signature_path,
            public_key: pubkey.to_string(),
        }
    }

    fn named_manifest(name: &str, version: &str) -> String {
        format!(
            "name = \"{name}\"\nversion = \"{version}\"\ndescription = \"Fixture pack\"\ncapabilities = [\"commands.register\", \"process\"]\n\n[[commands]]\nname = \"status\"\ndescription = \"Return fixture status\"\nexecutable = \"echo\"\nargs = [\"ok\"]\n"
        )
    }

    fn manifest_text(version: &str) -> String {
        named_manifest("demo-pack", version)
    }

    fn run_git(cwd: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-c")
            .arg("core.autocrlf=false")
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    struct FixtureRepo {
        work: PathBuf,
        url: String,
    }

    impl FixtureRepo {
        fn new(root: &Path) -> Self {
            Self::named(root, "demo-pack")
        }

        fn named(root: &Path, repository: &str) -> Self {
            let bare = root.join(format!("{repository}.git"));
            let work = root.join(format!("{repository}-work"));
            std::fs::create_dir_all(&work).expect("create work");
            run_git(root, &["init", "--bare", bare.to_str().expect("utf8")]);
            run_git(&work, &["init", "-b", "main"]);
            run_git(&work, &["config", "core.autocrlf", "false"]);
            run_git(&work, &["config", "user.name", "Fcode Test"]);
            run_git(&work, &["config", "user.email", "test@example.invalid"]);
            run_git(
                &work,
                &["remote", "add", "origin", bare.to_str().expect("utf8")],
            );
            let url = url::Url::from_file_path(&bare)
                .expect("file url")
                .to_string();
            Self { work, url }
        }

        fn publish(&self, version: &str) -> (String, String) {
            self.publish_named("demo-pack", version)
        }

        fn publish_named(&self, manifest_name: &str, version: &str) -> (String, String) {
            let manifest = named_manifest(manifest_name, version);
            std::fs::write(self.work.join("fcode-plugin.toml"), &manifest).expect("write manifest");
            run_git(&self.work, &["add", "fcode-plugin.toml"]);
            run_git(&self.work, &["commit", "-m", &format!("release {version}")]);
            run_git(&self.work, &["push", "origin", "HEAD:refs/heads/main"]);
            let commit = run_git(&self.work, &["rev-parse", "HEAD"]);
            let sha256 = extensions::sha256_hex(manifest.as_bytes());
            (commit, sha256)
        }
    }

    fn fixture_entry(repo: &FixtureRepo, commit: &str, sha256: &str) -> PackCatalogEntry {
        let version = if sha256 == extensions::sha256_hex(manifest_text("0.1.0").as_bytes()) {
            "0.1.0"
        } else {
            "0.2.0"
        };
        fixture_entry_for(repo, version, commit, sha256)
    }

    fn fixture_entry_for(
        repo: &FixtureRepo,
        version: &str,
        commit: &str,
        sha256: &str,
    ) -> PackCatalogEntry {
        PackCatalogEntry {
            name: "demo-pack".to_string(),
            version: version.to_string(),
            description: "Local fixture vertical pack".to_string(),
            git_url: repo.url.clone(),
            commit: commit.to_string(),
            sha256: sha256.to_string(),
            license: "AGPL-3.0-or-later".to_string(),
            icon: "shape".to_string(),
            category: "fixtures".to_string(),
            homepage: Some("https://example.com/demo-pack".to_string()),
        }
    }

    #[test]
    fn missing_signature_fails_closed() {
        let key = key_pair(7);
        let public_key = key.public_key().as_ref().to_vec();
        let raw = strict_catalog_bytes(vec![strict_entry("demo-pack")]);
        let missing = verify_catalog_signature(&raw, "", &public_key)
            .expect_err("missing signature must fail");
        assert!(missing.contains("missing"), "{missing}");
        let missing = verify_signed_catalog(&raw, "", &hex_encode(&public_key))
            .expect_err("missing signature must fail closed");
        assert!(missing.contains("missing"), "{missing}");

        let dir = tempfile::tempdir().expect("tempdir");
        let source = write_source(
            dir.path(),
            &raw,
            &sign_hex(&key, &raw),
            &hex_encode(&public_key),
        );
        std::fs::remove_file(&source.signature_path).expect("remove signature");
        let error = load_verified_catalog(&source).expect_err("missing signature file must fail");
        assert!(error.contains("signature is missing"), "{error}");
    }

    #[test]
    fn tampered_catalog_and_wrong_keys_fail_closed() {
        let key = key_pair(7);
        let other = key_pair(9);
        let public_key = key.public_key().as_ref().to_vec();
        let raw = strict_catalog_bytes(vec![strict_entry("demo-pack")]);
        let signature = sign_hex(&key, &raw);

        verify_signed_catalog(&raw, &signature, &hex_encode(&public_key))
            .expect("valid signature verifies");

        let mut tampered = raw.clone();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'}' { b' ' } else { b'}' };
        let error = verify_signed_catalog(&tampered, &signature, &hex_encode(&public_key))
            .expect_err("tampered bytes must fail");
        assert!(error.contains("verification failed"), "{error}");

        let wrong_signature = sign_hex(&other, &raw);
        let error = verify_signed_catalog(&raw, &wrong_signature, &hex_encode(&public_key))
            .expect_err("wrong signature must fail");
        assert!(error.contains("verification failed"), "{error}");

        let wrong_public_key = other.public_key().as_ref().to_vec();
        let error = verify_signed_catalog(&raw, &signature, &hex_encode(&wrong_public_key))
            .expect_err("wrong public key must fail");
        assert!(error.contains("verification failed"), "{error}");

        for malformed in ["abcd", "not-base64!!!", &"00".repeat(63)] {
            let error = verify_catalog_signature(&raw, malformed, &public_key)
                .expect_err("malformed signature must fail");
            assert!(error.contains("catalog signature"), "{malformed}: {error}");
        }
        let error = parse_public_key("deadbeef").expect_err("short public key must fail");
        assert!(error.contains("32 bytes"), "{error}");
    }

    #[test]
    fn base64_signature_and_public_key_files_are_accepted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key = key_pair(11);
        let raw = strict_catalog_bytes(vec![strict_entry("demo-pack")]);
        let signature = key.sign(&raw);
        let signature_b64 = base64::engine::general_purpose::STANDARD.encode(signature.as_ref());
        let pubkey_raw = key.public_key().as_ref().to_vec();
        let pubkey_hex = hex_encode(&pubkey_raw);
        let pubkey_b64 = base64::engine::general_purpose::STANDARD.encode(&pubkey_raw);

        verify_signed_catalog(&raw, &signature_b64, &pubkey_hex)
            .expect("base64 signature verifies");
        verify_signed_catalog(&raw, &hex_encode(signature.as_ref()), &pubkey_b64)
            .expect("base64 public key verifies");

        let pubkey_file = dir.path().join("release.pub");
        std::fs::write(&pubkey_file, &pubkey_hex).expect("write pubkey");
        let source = write_source(
            dir.path(),
            &raw,
            &signature_b64,
            pubkey_file.to_str().expect("utf8"),
        );
        load_verified_catalog(&source).expect("public key file loads");

        let raw_key_file = dir.path().join("release.raw");
        std::fs::write(&raw_key_file, &pubkey_raw).expect("write raw key");
        assert_eq!(
            load_public_key(raw_key_file.to_str().expect("utf8")).unwrap(),
            pubkey_raw
        );
    }

    #[test]
    fn catalog_entry_validation_fails_closed() {
        let key = key_pair(7);
        let public_key = key.public_key().as_ref().to_vec();
        let pubkey_hex = hex_encode(&public_key);

        let mut branch = strict_entry("demo-pack");
        branch.commit = "main".to_string();
        let raw = strict_catalog_bytes(vec![branch]);
        let sig = sign_hex(&key, &raw);
        let error = verify_signed_catalog(&raw, &sig, &pubkey_hex)
            .expect_err("branch name commit must fail");
        assert!(error.contains("40-character lowercase hex"), "{error}");

        let mut tag = strict_entry("demo-pack");
        tag.commit = "v1.0.0".to_string();
        let raw = strict_catalog_bytes(vec![tag]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("tag commit must fail");
        assert!(error.contains("40-character lowercase hex"), "{error}");

        let mut uppercase = strict_entry("demo-pack");
        uppercase.commit = COMMIT_ONE.to_ascii_uppercase();
        let raw = strict_catalog_bytes(vec![uppercase]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("uppercase commit must fail");
        assert!(error.contains("lowercase hex"), "{error}");

        let mut bad_sha = strict_entry("demo-pack");
        bad_sha.sha256 = "deadbeef".to_string();
        let raw = strict_catalog_bytes(vec![bad_sha]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("short sha256 must fail");
        assert!(error.contains("64 lowercase hex"), "{error}");

        let mut bad_name = strict_entry("demo-pack");
        bad_name.name = "../escape".to_string();
        let raw = strict_catalog_bytes(vec![bad_name]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("invalid name must fail");
        assert!(error.contains("invalid pack name"), "{error}");

        let mut bad_url = strict_entry("demo-pack");
        bad_url.git_url = "http://example.com/demo-pack.git".to_string();
        let raw = strict_catalog_bytes(vec![bad_url]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("non-https url must fail");
        assert!(error.contains("https://"), "{error}");

        let mut no_license = strict_entry("demo-pack");
        no_license.license.clear();
        let raw = strict_catalog_bytes(vec![no_license]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("empty license must fail");
        assert!(error.contains("license"), "{error}");

        let raw = strict_catalog_bytes(vec![strict_entry("demo-pack"), strict_entry("demo-pack")]);
        let sig = sign_hex(&key, &raw);
        let error =
            verify_signed_catalog(&raw, &sig, &pubkey_hex).expect_err("duplicate names must fail");
        assert!(error.contains("duplicate"), "{error}");

        let mut catalog = strict_catalog(vec![strict_entry("demo-pack")]);
        catalog.version = 2;
        let raw = serde_json::to_vec_pretty(&catalog).unwrap();
        let sig = sign_hex(&key, &raw);
        let error = verify_signed_catalog(&raw, &sig, &pubkey_hex)
            .expect_err("unsupported version must fail");
        assert!(
            error.contains("unsupported pack catalog version"),
            "{error}"
        );
    }

    #[test]
    fn local_fixture_urls_require_the_test_helper_and_never_weaken_production() {
        let key = key_pair(7);
        let public_key = key.public_key().as_ref().to_vec();
        let pubkey_hex = hex_encode(&public_key);
        let mut entry = strict_entry("demo-pack");
        entry.git_url = "file:///tmp/fixture/demo-pack.git".to_string();
        let raw = strict_catalog_bytes(vec![entry]);
        let sig = sign_hex(&key, &raw);
        let error = verify_signed_catalog(&raw, &sig, &pubkey_hex)
            .expect_err("production verification must reject file:// urls");
        assert!(error.contains("https://"), "{error}");
        verify_signed_catalog_local(&raw, &sig, &public_key)
            .expect("local test helper accepts file:// fixtures");
    }

    #[test]
    fn search_and_info_use_verified_catalog_entries() {
        let mut security = strict_entry("fsecurity");
        security.category = "security".to_string();
        let mut math = strict_entry("fmath");
        math.category = "math".to_string();
        math.description = "Exact arithmetic and proofs".to_string();
        let catalog = strict_catalog(vec![security, math]);

        assert_eq!(catalog.find("fmath").unwrap().version, "0.1.0");
        assert!(catalog.find("missing").is_none());
        let found = catalog.search(Some("proof"), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "fmath");
        let security_only = catalog.search(None, Some("SECURITY"));
        assert_eq!(security_only.len(), 1);
        assert_eq!(security_only[0].name, "fsecurity");
        assert_eq!(catalog.search(None, None).len(), 2);
    }

    #[test]
    fn pinned_install_preserves_lf_bytes_when_repo_sets_autocrlf_true() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);

        let repo = FixtureRepo::new(dir.path());
        run_git(&repo.work, &["config", "core.autocrlf", "true"]);
        run_git(&repo.work, &["config", "core.eol", "crlf"]);
        let (commit, sha) = repo.publish("0.1.0");
        let manifest = manifest_text("0.1.0");
        assert!(!manifest.contains('\r'));
        assert_eq!(sha, extensions::sha256_hex(manifest.as_bytes()));

        let blob = run_git(&repo.work, &["cat-file", "-p", "HEAD:fcode-plugin.toml"]);
        assert_eq!(blob, manifest.trim_end_matches('\n'));

        let entry = fixture_entry(&repo, &commit, &sha);
        let catalog = strict_catalog(vec![entry]);
        let installed = install_pack_local(&catalog, &paths, &workspace, "demo-pack", false)
            .expect("install pinned fixture pack");
        let installed_manifest =
            std::fs::read(installed.path.join("fcode-plugin.toml")).expect("read manifest");
        assert_eq!(installed_manifest, manifest.as_bytes());
        assert!(!installed_manifest.contains(&b'\r'));
    }

    #[test]
    fn signed_fixture_catalog_round_trip_search_info_install_update_remove() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);

        let repo = FixtureRepo::new(dir.path());
        let key = key_pair(21);
        let pubkey_hex = hex_encode(key.public_key().as_ref());

        let (commit_one, sha_one) = repo.publish("0.1.0");
        let entry_one = fixture_entry(&repo, &commit_one, &sha_one);
        let raw_one = strict_catalog_bytes(vec![entry_one.clone()]);
        let sig_one = sign_hex(&key, &raw_one);
        std::fs::create_dir_all(dir.path().join("catalog-v1")).expect("catalog dir");
        let source_one = write_source(
            &dir.path().join("catalog-v1"),
            &raw_one,
            &sig_one,
            &pubkey_hex,
        );

        let catalog_one = load_verified_catalog_local(&source_one).expect("verified catalog");

        let search = catalog_one.search(Some("fixture"), Some("fixtures"));
        assert_eq!(search.len(), 1);
        assert_eq!(search[0].name, "demo-pack");
        assert_eq!(search[0].commit, commit_one);
        let info = catalog_one.find("demo-pack").expect("info entry");
        assert_eq!(info.sha256, sha_one);
        assert_eq!(info.git_url, repo.url);

        let installed = install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", false)
            .expect("install disabled");
        assert!(!installed.enabled);
        assert_eq!(installed.commit, commit_one);
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-pack")
            .expect("installed plugin discovered");
        assert!(!plugin.enabled, "pack must be disabled by default");
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(!state.enables("user", "demo-pack"));
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_one);
        assert_eq!(record.entry.sha256, sha_one);
        assert_eq!(record.manifest_name, "demo-pack");

        let removed = remove_pack(&paths, &workspace, "demo-pack").expect("remove disabled");
        assert_eq!(removed.manifest_name, "demo-pack");
        assert!(!removed.removed_path.exists());
        assert!(load_installed_pack(&paths, "demo-pack").unwrap().is_none());
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        assert!(discovery.plugins.is_empty());

        let enabled = install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", true)
            .expect("install enabled");
        assert!(enabled.enabled);
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-pack")
            .expect("enabled plugin discovered");
        assert!(plugin.enabled, "--enable must enable the pack");

        let (commit_two, sha_two) = repo.publish("0.2.0");
        assert_ne!(commit_one, commit_two);
        let entry_two = fixture_entry(&repo, &commit_two, &sha_two);
        let raw_two = strict_catalog_bytes(vec![entry_two]);
        let sig_two = sign_hex(&key, &raw_two);
        std::fs::create_dir_all(dir.path().join("catalog-v2")).expect("catalog v2 dir");
        let source_two = write_source(
            &dir.path().join("catalog-v2"),
            &raw_two,
            &sig_two,
            &pubkey_hex,
        );
        let catalog_two = load_verified_catalog_local(&source_two).expect("verified catalog v2");

        let plan = plan_pack_update_local(&catalog_two, &paths, "demo-pack").expect("update plan");
        assert!(plan.changed);
        assert_eq!(plan.old_commit, commit_one);
        assert_eq!(plan.new_commit, commit_two);
        assert_eq!(plan.old_version, "0.1.0");
        assert_eq!(plan.new_version, "0.2.0");

        let error = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", false)
            .expect_err("update without confirmation must not mutate");
        assert!(error.contains("confirmation"), "{error}");
        assert!(error.contains(&commit_one), "{error}");
        assert!(error.contains(&commit_two), "{error}");
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(
            record.entry.commit, commit_one,
            "unconfirmed update must keep the old pin"
        );
        let installed_manifest =
            std::fs::read_to_string(paths.user_root.join("demo-pack").join("fcode-plugin.toml"))
                .expect("old manifest still present");
        assert!(installed_manifest.contains("version = \"0.1.0\""));

        let outcome = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", true)
            .expect("confirmed update");
        assert!(outcome.changed);
        assert_eq!(outcome.old_commit, commit_one);
        assert_eq!(outcome.new_commit, commit_two);
        assert_eq!(outcome.old_sha256, sha_one);
        assert_eq!(outcome.new_sha256, sha_two);
        assert!(outcome.enabled, "update preserves enabled state");
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_two);
        assert_eq!(record.entry.sha256, sha_two);
        let updated_manifest =
            std::fs::read_to_string(paths.user_root.join("demo-pack").join("fcode-plugin.toml"))
                .expect("new manifest present");
        assert!(updated_manifest.contains("version = \"0.2.0\""));
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-pack")
            .expect("updated plugin discovered");
        assert_eq!(plugin.manifest.version, "0.2.0");
        assert!(plugin.enabled);

        let up_to_date = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", false)
            .expect("same pin needs no confirmation or mutation");
        assert!(!up_to_date.changed);

        let removed = remove_pack(&paths, &workspace, "demo-pack").expect("final remove");
        assert!(!removed.removed_path.exists());
        assert!(load_installed_pack(&paths, "demo-pack").unwrap().is_none());
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        assert!(discovery.plugins.is_empty());
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(!state.enables("user", "demo-pack"));
    }

    #[test]
    fn update_failure_keeps_existing_pack_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let repo = FixtureRepo::new(dir.path());

        let (commit_one, sha_one) = repo.publish("0.1.0");
        let catalog_one = strict_catalog(vec![fixture_entry(&repo, &commit_one, &sha_one)]);
        let installed = install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", true)
            .expect("install fixture pack");
        assert_eq!(installed.commit, commit_one);

        let (commit_two, _sha_two) = repo.publish("0.2.0");
        let bad_sha = "0".repeat(64);
        let bad_entry = fixture_entry(&repo, &commit_two, &bad_sha);
        assert_eq!(bad_entry.version, "0.2.0");
        let catalog_bad = strict_catalog(vec![bad_entry]);
        let error = update_pack_local(&catalog_bad, &paths, &workspace, "demo-pack", true)
            .expect_err("sha256 mismatch must fail the update");
        assert!(error.contains("sha256 mismatch"), "{error}");

        let old_root = paths.user_root.join("demo-pack");
        let manifest = std::fs::read_to_string(old_root.join("fcode-plugin.toml"))
            .expect("old manifest remains");
        assert!(manifest.contains("version = \"0.1.0\""));
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_one);
        assert_eq!(record.entry.sha256, sha_one);
        assert_eq!(record.manifest_name, "demo-pack");
        assert!(
            extensions::load_plugin_enable_state(&paths.state_path).enables("user", "demo-pack"),
            "failed update must keep enabled state"
        );
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-pack")
            .expect("old plugin remains discoverable");
        assert_eq!(plugin.manifest.version, "0.1.0");
        assert!(plugin.enabled);
        let leftovers: Vec<String> = std::fs::read_dir(&paths.user_root)
            .expect("read user root")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(".pack-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "unexpected pack remnants: {leftovers:?}"
        );
    }

    #[test]
    fn interrupted_update_backup_recovers_on_retry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let repo = FixtureRepo::new(dir.path());

        let (commit_one, sha_one) = repo.publish("0.1.0");
        let catalog_one = strict_catalog(vec![fixture_entry(&repo, &commit_one, &sha_one)]);
        install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", false)
            .expect("install fixture pack");

        let old_root = paths.user_root.join("demo-pack");
        let backup = backup_destination(&paths.user_root, &old_root);
        std::fs::rename(&old_root, &backup).expect("simulate interrupted swap");
        let stale_stage = paths.user_root.join(".pack-stage-stale");
        std::fs::create_dir_all(&stale_stage).expect("stale staging dir");
        std::fs::write(stale_stage.join("partial"), "partial clone").expect("stale staging file");

        let recovered = update_pack_local(&catalog_one, &paths, &workspace, "demo-pack", false)
            .expect("unchanged update recovers interrupted swap");
        assert!(!recovered.changed);
        assert!(old_root.join("fcode-plugin.toml").is_file());
        assert!(!backup.exists(), "recovered backup must be moved back");
        assert!(!stale_stage.exists(), "stale staging must be cleaned");
        let manifest =
            std::fs::read_to_string(old_root.join("fcode-plugin.toml")).expect("restored manifest");
        assert!(manifest.contains("version = \"0.1.0\""));
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-pack")
            .expect("restored plugin discoverable");
        assert_eq!(plugin.manifest.version, "0.1.0");

        let (commit_two, sha_two) = repo.publish("0.2.0");
        let catalog_two = strict_catalog(vec![fixture_entry(&repo, &commit_two, &sha_two)]);
        let updated = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", true)
            .expect("retried update after recovery succeeds");
        assert!(updated.changed);
        assert_eq!(updated.new_commit, commit_two);
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_two);
        let manifest =
            std::fs::read_to_string(old_root.join("fcode-plugin.toml")).expect("updated manifest");
        assert!(manifest.contains("version = \"0.2.0\""));
        let leftovers: Vec<String> = std::fs::read_dir(&paths.user_root)
            .expect("read user root")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(".pack-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "unexpected pack remnants: {leftovers:?}"
        );
    }

    #[test]
    fn interrupted_nested_promotion_scratch_is_cleaned_as_stale_pack_staging() {
        let dir = tempfile::tempdir().expect("tempdir");
        let user_root = dir.path().join("plugins");
        std::fs::create_dir_all(&user_root).expect("plugins root");
        let staging = user_root.join(format!(".pack-stage-demo-pack-{}-1", std::process::id()));
        let scratch = extensions::promotion_scratch_path(&staging).expect("scratch path");
        let scratch_name = scratch
            .file_name()
            .expect("scratch name")
            .to_string_lossy()
            .to_string();
        assert!(scratch_name.starts_with(".pack-stage-"), "{scratch_name}");
        std::fs::create_dir_all(&scratch).expect("simulate interrupted promotion scratch");
        std::fs::write(scratch.join("fcode-plugin.toml"), "name = \"demo-pack\"\n")
            .expect("write scratch manifest");

        cleanup_stale_pack_staging(&user_root).expect("clean stale pack staging");
        assert!(
            !scratch.exists(),
            "interrupted promotion scratch must be cleaned"
        );
    }

    #[test]
    fn inline_public_key_is_parsed_before_filesystem_lookup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let attacker = key_pair(99);
        let attacker_raw = attacker.public_key().as_ref().to_vec();
        std::fs::write(dir.path().join(OFFICIAL_CATALOG_PUBKEY_HEX), &attacker_raw)
            .expect("plant official-name key file");
        let custom_key = key_pair(5);
        let custom_hex = hex_encode(custom_key.public_key().as_ref());
        std::fs::write(dir.path().join(&custom_hex), &attacker_raw)
            .expect("plant custom-name key file");
        std::fs::write(dir.path().join("custom.pub"), &attacker_raw)
            .expect("write custom key file");

        let official = load_public_key_in_dir(Some(dir.path()), OFFICIAL_CATALOG_PUBKEY_HEX)
            .expect("official inline key loads");
        assert_eq!(
            official,
            parse_public_key(OFFICIAL_CATALOG_PUBKEY_HEX).expect("official key bytes")
        );
        assert_ne!(official, attacker_raw);

        let custom =
            load_public_key_in_dir(Some(dir.path()), &custom_hex).expect("custom inline key loads");
        assert_eq!(custom, custom_key.public_key().as_ref());
        assert_ne!(custom, attacker_raw);

        let file_key =
            load_public_key_in_dir(Some(dir.path()), "custom.pub").expect("custom key file loads");
        assert_eq!(file_key, attacker_raw);
    }

    #[test]
    fn remove_requires_an_installed_pack_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let manual_dir = paths.user_root.join("manual");
        std::fs::create_dir_all(&manual_dir).expect("manual plugin dir");
        std::fs::write(
            manual_dir.join("fcode-plugin.toml"),
            named_manifest("manual", "0.1.0"),
        )
        .expect("write manual manifest");

        let error = remove_pack(&paths, &workspace, "manual")
            .expect_err("manual plugins are not pack removals");
        assert!(error.contains("not installed"), "{error}");
        assert!(manual_dir.join("fcode-plugin.toml").is_file());
    }

    #[test]
    fn remove_uses_recorded_path_and_removes_broken_packs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);

        let broken_dir = paths.user_root.join("broken-pack");
        std::fs::create_dir_all(&broken_dir).expect("broken dir");
        std::fs::write(broken_dir.join("fcode-plugin.toml"), "name = [broken")
            .expect("write broken manifest");
        extensions::persist_plugin_enabled(&paths.state_path, "broken-pack", true)
            .expect("enable state");
        let entry = strict_entry("broken-pack");
        let map = BTreeMap::from([(
            entry.name.clone(),
            InstalledPack {
                entry,
                manifest_name: "broken-pack".to_string(),
                installed_path: broken_dir.display().to_string(),
            },
        )]);
        save_installed_map(&paths.metadata_path, &map).expect("write metadata");

        let removed = remove_pack(&paths, &workspace, "broken-pack").expect("broken pack removed");
        assert_eq!(removed.manifest_name, "broken-pack");
        assert!(!broken_dir.exists());
        assert!(
            load_installed_pack(&paths, "broken-pack")
                .unwrap()
                .is_none()
        );
        assert!(
            !extensions::load_plugin_enable_state(&paths.state_path).enables("user", "broken-pack")
        );
    }

    #[test]
    fn remove_binds_to_recorded_path_not_duplicate_manifest_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let other_dir = paths.user_root.join("a-other");
        let recorded_dir = paths.user_root.join("z-recorded");
        for plugin_dir in [&other_dir, &recorded_dir] {
            std::fs::create_dir_all(plugin_dir).expect("plugin dir");
            std::fs::write(
                plugin_dir.join("fcode-plugin.toml"),
                named_manifest("shared", "0.1.0"),
            )
            .expect("write manifest");
        }
        let entry = strict_entry("shared-pack");
        let map = BTreeMap::from([(
            entry.name.clone(),
            InstalledPack {
                entry,
                manifest_name: "shared".to_string(),
                installed_path: recorded_dir.display().to_string(),
            },
        )]);
        save_installed_map(&paths.metadata_path, &map).expect("write metadata");

        remove_pack(&paths, &workspace, "shared-pack").expect("recorded path removed");
        assert!(!recorded_dir.exists());
        assert!(other_dir.join("fcode-plugin.toml").is_file());
        assert!(
            load_installed_pack(&paths, "shared-pack")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn remove_cleans_metadata_when_recorded_directory_is_already_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        std::fs::create_dir_all(&paths.user_root).expect("user root");
        extensions::persist_plugin_enabled(&paths.state_path, "gone-manifest", true)
            .expect("enable state");
        let entry = strict_entry("gone-pack");
        let recorded_dir = paths.user_root.join("gone-pack");
        let map = BTreeMap::from([(
            entry.name.clone(),
            InstalledPack {
                entry,
                manifest_name: "gone-manifest".to_string(),
                installed_path: recorded_dir.display().to_string(),
            },
        )]);
        save_installed_map(&paths.metadata_path, &map).expect("write metadata");

        let removed = remove_pack(&paths, &workspace, "gone-pack").expect("stale record removed");
        assert_eq!(removed.manifest_name, "gone-manifest");
        assert!(!recorded_dir.exists());
        assert!(load_installed_pack(&paths, "gone-pack").unwrap().is_none());
        assert!(
            !extensions::load_plugin_enable_state(&paths.state_path)
                .enables("user", "gone-manifest")
        );
    }

    #[test]
    fn install_rejects_an_already_installed_catalog_name_before_cloning() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let entry = strict_entry("demo-pack");
        let map = BTreeMap::from([(
            entry.name.clone(),
            InstalledPack {
                entry: entry.clone(),
                manifest_name: "demo-pack".to_string(),
                installed_path: paths.user_root.join("demo-pack").display().to_string(),
            },
        )]);
        save_installed_map(&paths.metadata_path, &map).expect("write metadata");
        let catalog = strict_catalog(vec![entry]);

        let error = install_pack_local(&catalog, &paths, &workspace, "demo-pack", false)
            .expect_err("existing catalog name must go through update");
        assert!(error.contains("already installed"), "{error}");
        assert!(error.contains("update"), "{error}");
        assert!(!paths.user_root.join("demo-pack").exists());
    }

    #[test]
    fn manifest_collision_and_catalog_name_state_are_preserved() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let repo = FixtureRepo::new(dir.path());
        let (commit, sha) = repo.publish("0.1.0");

        let manual_dir = paths.user_root.join("other");
        std::fs::create_dir_all(&manual_dir).expect("manual dir");
        std::fs::write(
            manual_dir.join("fcode-plugin.toml"),
            named_manifest("demo-pack", "0.1.0"),
        )
        .expect("write manual manifest");
        extensions::persist_plugin_enabled(&paths.state_path, "tools", true)
            .expect("catalog name state");
        extensions::persist_plugin_enabled(&paths.state_path, "demo-pack", true)
            .expect("collision state");

        let mut entry = fixture_entry(&repo, &commit, &sha);
        entry.name = "tools".to_string();
        let catalog = strict_catalog(vec![entry]);

        let error = install_pack_local(&catalog, &paths, &workspace, "tools", false)
            .expect_err("duplicate manifest name must be rejected");
        assert!(error.contains("another user plugin"), "{error}");
        assert!(!paths.user_root.join("demo-pack").exists());
        assert!(manual_dir.join("fcode-plugin.toml").is_file());
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(state.enables("user", "tools"));
        assert!(state.enables("user", "demo-pack"));

        std::fs::remove_dir_all(&manual_dir).expect("remove manual duplicate");
        let installed = install_pack_local(&catalog, &paths, &workspace, "tools", false)
            .expect("install after collision cleared");
        assert_eq!(installed.name, "tools");
        assert_eq!(installed.manifest_name, "demo-pack");
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(
            state.enables("user", "tools"),
            "catalog name must not change unrelated enabled state"
        );

        let error = install_pack_local(&catalog, &paths, &workspace, "tools", false)
            .expect_err("installed catalog name rejected");
        assert!(error.contains("already installed"), "{error}");

        remove_pack(&paths, &workspace, "tools").expect("remove namespaced pack");
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(
            state.enables("user", "tools"),
            "removal must not clear state under the catalog name"
        );
    }

    #[test]
    fn installed_map_lock_waits_for_the_cross_process_lock() {
        use fs2::FileExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("config");
        let paths = PackPaths::from_config_dir(&config);
        std::fs::create_dir_all(&config).expect("config dir");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(installed_map_lock_path(&paths.metadata_path))
            .expect("open lock");
        lock.lock_exclusive().expect("hold lock");

        let (sender, receiver) = std::sync::mpsc::channel();
        let metadata_path = paths.metadata_path.clone();
        let worker = std::thread::spawn(move || {
            let result = lock_installed_map(&metadata_path).map(|_guard| ());
            let _ = sender.send(result);
        });
        assert!(
            receiver
                .recv_timeout(std::time::Duration::from_millis(150))
                .is_err(),
            "metadata lock must wait for the cross-process lock"
        );
        FileExt::unlock(&lock).expect("unlock");
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("worker finished")
            .expect("lock acquired");
        worker.join().expect("worker thread");
    }

    #[test]
    fn interrupted_swap_with_changed_directory_rolls_back_and_retries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);

        let repo_one = FixtureRepo::named(dir.path(), "demo-pack");
        let (commit_one, sha_one) = repo_one.publish("0.1.0");
        let catalog_one = strict_catalog(vec![fixture_entry(&repo_one, &commit_one, &sha_one)]);
        install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", true)
            .expect("install fixture pack");

        let repo_two = FixtureRepo::named(dir.path(), "demo-pack-next");
        let (commit_two, sha_two) = repo_two.publish("0.2.0");
        let entry_two = fixture_entry(&repo_two, &commit_two, &sha_two);
        let catalog_two = strict_catalog(vec![entry_two.clone()]);

        let old_root = paths.user_root.join("demo-pack");
        let new_path = paths.user_root.join("demo-pack-next");
        assert_ne!(old_root, new_path);
        let backup = backup_destination(&paths.user_root, &old_root);
        std::fs::rename(&old_root, &backup).expect("simulate first swap rename");
        std::fs::create_dir_all(&new_path).expect("new path directory");
        std::fs::write(new_path.join("fcode-plugin.toml"), manifest_text("0.2.0"))
            .expect("write new manifest");
        let journal = PackUpdateJournal {
            name: "demo-pack".to_string(),
            old_root: old_root.clone(),
            backup_path: backup.clone(),
            new_path: new_path.clone(),
            new_entry: entry_two,
            old_manifest_name: "demo-pack".to_string(),
            new_manifest_name: "demo-pack".to_string(),
            was_enabled: true,
            phase: PackUpdatePhase::Swapping,
        };
        write_update_journal(&paths, &journal).expect("write swapping journal");

        let updated = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", true)
            .expect("retry recovers rollback and applies update");
        assert!(updated.changed);
        assert_eq!(updated.new_commit, commit_two);
        assert!(updated.enabled);
        assert!(
            !old_root.exists(),
            "old directory must be removed after swap"
        );
        assert!(new_path.join("fcode-plugin.toml").is_file());
        assert!(!backup.exists(), "backup must be cleaned after commit");
        assert!(!update_journal_path(&paths).exists());
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_two);
        assert_eq!(record.manifest_name, "demo-pack");
        assert_eq!(PathBuf::from(&record.installed_path), new_path);
        let manifest =
            std::fs::read_to_string(new_path.join("fcode-plugin.toml")).expect("updated manifest");
        assert!(manifest.contains("version = \"0.2.0\""));
        assert!(
            extensions::load_plugin_enable_state(&paths.state_path).enables("user", "demo-pack")
        );
        let leftovers: Vec<String> = std::fs::read_dir(&paths.user_root)
            .expect("read user root")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with(".pack-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "unexpected pack remnants: {leftovers:?}"
        );
    }

    #[test]
    fn committed_swap_journal_finishes_metadata_for_changed_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);

        let repo_one = FixtureRepo::named(dir.path(), "demo-pack");
        let (commit_one, sha_one) = repo_one.publish("0.1.0");
        let catalog_one = strict_catalog(vec![fixture_entry(&repo_one, &commit_one, &sha_one)]);
        install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", true)
            .expect("install fixture pack");

        let repo_two = FixtureRepo::named(dir.path(), "demo-pack-next");
        let (commit_two, sha_two) = repo_two.publish("0.2.0");
        let entry_two = fixture_entry(&repo_two, &commit_two, &sha_two);
        let catalog_two = strict_catalog(vec![entry_two.clone()]);

        let old_root = paths.user_root.join("demo-pack");
        let new_path = paths.user_root.join("demo-pack-next");
        let backup = backup_destination(&paths.user_root, &old_root);
        std::fs::rename(&old_root, &backup).expect("simulate first swap rename");
        std::fs::create_dir_all(&new_path).expect("new path directory");
        std::fs::write(new_path.join("fcode-plugin.toml"), manifest_text("0.2.0"))
            .expect("write new manifest");
        let journal = PackUpdateJournal {
            name: "demo-pack".to_string(),
            old_root: old_root.clone(),
            backup_path: backup.clone(),
            new_path: new_path.clone(),
            new_entry: entry_two,
            old_manifest_name: "demo-pack".to_string(),
            new_manifest_name: "demo-pack".to_string(),
            was_enabled: true,
            phase: PackUpdatePhase::CommittedSwap,
        };
        write_update_journal(&paths, &journal).expect("write committed journal");

        let recovered = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", true)
            .expect("recovery finishes committed swap");
        assert!(recovered.changed);
        assert_eq!(recovered.new_commit, commit_two);
        assert!(recovered.enabled);
        assert_eq!(PathBuf::from(&recovered.path), new_path);
        assert!(new_path.join("fcode-plugin.toml").is_file());
        assert!(!backup.exists(), "committed recovery deletes backup");
        assert!(!update_journal_path(&paths).exists());
        let record = load_installed_pack(&paths, "demo-pack")
            .expect("metadata")
            .expect("record");
        assert_eq!(record.entry.commit, commit_two);
        assert_eq!(PathBuf::from(&record.installed_path), new_path);
    }

    #[test]
    fn enable_added_after_staging_survives_manifest_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let paths = PackPaths::from_config_dir(&config);
        let repo = FixtureRepo::new(dir.path());

        let (commit_one, sha_one) = repo.publish_named("demo-old", "0.1.0");
        let entry_one = fixture_entry_for(&repo, "0.1.0", &commit_one, &sha_one);
        let catalog_one = strict_catalog(vec![entry_one]);
        let installed = install_pack_local(&catalog_one, &paths, &workspace, "demo-pack", false)
            .expect("install disabled fixture pack");
        assert_eq!(installed.manifest_name, "demo-old");

        let (commit_two, sha_two) = repo.publish_named("demo-new", "0.2.0");
        let entry_two = fixture_entry_for(&repo, "0.2.0", &commit_two, &sha_two);
        let catalog_two = strict_catalog(vec![entry_two]);

        let state_path = paths.state_path.clone();
        let metadata_path = paths.metadata_path.clone();
        *AFTER_STAGING_HOOK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
            metadata_path,
            Box::new(move |_paths| {
                extensions::persist_plugin_enabled(&state_path, "demo-old", true)
                    .expect("enable old manifest during update staging");
            }),
        ));

        let updated = update_pack_local(&catalog_two, &paths, &workspace, "demo-pack", true)
            .expect("update renames manifest and migrates state");
        assert!(updated.changed);
        assert_eq!(updated.manifest_name, "demo-new");
        assert!(
            updated.enabled,
            "enable added during staging must carry over"
        );
        let state = extensions::load_plugin_enable_state(&paths.state_path);
        assert!(state.enables("user", "demo-new"));
        assert!(!state.enables("user", "demo-old"));
        assert!(
            AFTER_STAGING_HOOK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_none()
        );
        let discovery =
            extensions::discover_plugins_in(&workspace, &paths.user_root, &paths.state_path);
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "demo-new")
            .expect("renamed plugin discovered");
        assert!(plugin.enabled);
    }
}
