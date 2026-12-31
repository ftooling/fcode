// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode packs` subcommands: search, info, install, update, and remove.

use std::io::{BufRead, Write};

use serde_json::json;

use crate::extensions::display_path;
use crate::packs;

#[derive(Default)]
struct CatalogFlags {
    catalog: Option<String>,
    signature: Option<String>,
    pubkey: Option<String>,
    json: bool,
}

impl CatalogFlags {
    fn parse_option(
        &mut self,
        arg: &str,
        iter: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (arg, None),
        };
        fn take(
            inline: Option<String>,
            iter: &mut impl Iterator<Item = String>,
            label: &str,
        ) -> Result<String, String> {
            match inline {
                Some(value) => Ok(value),
                None => iter
                    .next()
                    .ok_or_else(|| format!("{label} requires a value")),
            }
        }
        match flag {
            "--catalog" => self.catalog = Some(take(inline, iter, "--catalog")?),
            "--signature" => self.signature = Some(take(inline, iter, "--signature")?),
            "--pubkey" => self.pubkey = Some(take(inline, iter, "--pubkey")?),
            "--json" => {
                if inline.is_some() {
                    return Err("--json does not take a value".to_string());
                }
                self.json = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn source(&self) -> packs::CatalogSource {
        packs::resolve_catalog_source(
            self.catalog.as_deref(),
            self.signature.as_deref(),
            self.pubkey.as_deref(),
        )
    }
}

type ParsedCatalogFlags = (CatalogFlags, Vec<String>, Option<String>, bool, bool);

fn parse_catalog_flags(
    args: Vec<String>,
    allow_category: bool,
    allow_enable: bool,
    allow_yes: bool,
) -> Result<ParsedCatalogFlags, String> {
    let mut flags = CatalogFlags::default();
    let mut positionals = Vec::new();
    let mut category = None;
    let mut enable = false;
    let mut yes = false;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--category" && allow_category {
            category = Some(
                iter.next()
                    .ok_or_else(|| "--category requires a value".to_string())?,
            );
            continue;
        }
        if let Some(value) = arg.strip_prefix("--category=")
            && allow_category
        {
            category = Some(value.to_string());
            continue;
        }
        if arg == "--enable" && allow_enable {
            enable = true;
            continue;
        }
        if arg == "--yes" && allow_yes {
            yes = true;
            continue;
        }
        if arg.starts_with('-') {
            if flags.parse_option(&arg, &mut iter)? {
                continue;
            }
            return Err(format!("unknown packs option `{arg}`"));
        }
        positionals.push(arg);
    }
    Ok((flags, positionals, category, enable, yes))
}

fn print_json(value: &serde_json::Value) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn search_output(
    catalog: &packs::PackCatalog,
    entries: &[packs::PackCatalogEntry],
    json: bool,
) -> Result<(), String> {
    if json {
        return print_json(&json!({
            "version": catalog.version,
            "generated_at": catalog.generated_at,
            "packs": entries,
        }));
    }
    if entries.is_empty() {
        println!("no packs found");
        return Ok(());
    }
    for entry in entries {
        println!(
            "{}  {}  {}  {}\n  {}",
            entry.name, entry.version, entry.category, entry.license, entry.description
        );
    }
    Ok(())
}

fn info_output(entry: &packs::PackCatalogEntry, json: bool) -> Result<(), String> {
    if json {
        return print_json(&packs::entry_json(entry));
    }
    println!("name:        {}", entry.name);
    println!("version:     {}", entry.version);
    println!("description: {}", entry.description);
    println!("category:    {}", entry.category);
    println!("license:     {}", entry.license);
    println!("icon:        {}", entry.icon);
    println!("git_url:     {}", entry.git_url);
    println!("commit:      {}", entry.commit);
    println!("sha256:      {}", entry.sha256);
    if let Some(homepage) = &entry.homepage {
        println!("homepage:    {homepage}");
    }
    Ok(())
}

fn resolve_packs_command(args: &mut Vec<String>) -> String {
    match args.first() {
        Some(first) if !first.starts_with('-') => args.remove(0),
        _ => "search".to_string(),
    }
}

pub(super) fn cmd_packs(args: Vec<String>) -> Result<(), String> {
    let mut args = args;
    let command = resolve_packs_command(&mut args);
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    match command.as_str() {
        "search" => {
            let (flags, positionals, category, _, _) =
                parse_catalog_flags(args, true, false, false)?;
            if positionals.len() > 1 {
                return Err("packs search accepts at most one query".to_string());
            }
            let query = positionals.first().map(String::as_str);
            let catalog = packs::load_verified_catalog(&flags.source())?;
            let entries = catalog.search(query, category.as_deref());
            search_output(&catalog, &entries, flags.json)?;
        }
        "info" => {
            let (flags, positionals, _, _, _) = parse_catalog_flags(args, false, false, false)?;
            let name = positionals
                .first()
                .ok_or("packs info requires a pack name")?;
            if positionals.len() > 1 {
                return Err("packs info accepts one pack name".to_string());
            }
            let catalog = packs::load_verified_catalog(&flags.source())?;
            let entry = catalog
                .find(name)
                .ok_or_else(|| format!("pack `{name}` is not present in the verified catalog"))?;
            info_output(entry, flags.json)?;
        }
        "install" => {
            let (flags, positionals, _, enable, _) = parse_catalog_flags(args, false, true, false)?;
            let name = positionals
                .first()
                .ok_or("packs install requires a pack name")?;
            if positionals.len() > 1 {
                return Err("packs install accepts one pack name".to_string());
            }
            let catalog = packs::load_verified_catalog(&flags.source())?;
            let paths = packs::PackPaths::default_paths();
            let outcome = packs::install_pack(&catalog, &paths, &cwd, name, enable)?;
            if flags.json {
                print_json(&json!({
                    "ok": true,
                    "name": outcome.name,
                    "manifest_name": outcome.manifest_name,
                    "version": outcome.version,
                    "commit": outcome.commit,
                    "sha256": outcome.sha256,
                    "enabled": outcome.enabled,
                    "path": display_path(&outcome.path),
                }))?;
            } else {
                println!(
                    "installed pack {} {} (commit {}) at {} [{}]",
                    outcome.name,
                    outcome.version,
                    outcome.commit,
                    display_path(&outcome.path),
                    if outcome.enabled {
                        "enabled"
                    } else {
                        "disabled"
                    }
                );
                if !outcome.enabled {
                    println!(
                        "run `fcode plugins enable {}` to enable it",
                        outcome.manifest_name
                    );
                }
            }
        }
        "update" => {
            let (flags, positionals, _, _, yes) = parse_catalog_flags(args, false, false, true)?;
            let name = positionals
                .first()
                .ok_or("packs update requires a pack name")?;
            if positionals.len() > 1 {
                return Err("packs update accepts one pack name".to_string());
            }
            let catalog = packs::load_verified_catalog(&flags.source())?;
            let paths = packs::PackPaths::default_paths();
            let plan = packs::plan_pack_update(&catalog, &paths, name)?;
            if !plan.changed {
                let outcome = packs::apply_pack_update(&plan, &paths, &cwd, true)?;
                if flags.json {
                    print_json(&json!({
                        "ok": true,
                        "changed": false,
                        "name": outcome.name,
                        "version": outcome.new_version,
                        "commit": outcome.new_commit,
                        "enabled": outcome.enabled,
                        "path": display_path(&outcome.path),
                    }))?;
                } else {
                    println!(
                        "pack {} is up to date at {}",
                        outcome.name, outcome.new_commit
                    );
                }
                return Ok(());
            }
            let summary = format!(
                "update {name} {old_version} -> {new_version}\ncommit {old_commit} -> {new_commit}\nsha256 {old_sha256} -> {new_sha256}\n",
                old_version = plan.old_version,
                new_version = plan.new_version,
                old_commit = plan.old_commit,
                new_commit = plan.new_commit,
                old_sha256 = plan.old_sha256,
                new_sha256 = plan.new_sha256,
            );
            let confirmed = if yes {
                true
            } else {
                if flags.json {
                    eprint!("{summary}");
                    eprint!("apply update? [y/N] ");
                    let _ = std::io::stderr().flush();
                } else {
                    print!("{summary}");
                    print!("apply update? [y/N] ");
                    let _ = std::io::stdout().flush();
                }
                let mut line = String::new();
                let read = std::io::stdin()
                    .lock()
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                read > 0 && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
            };
            if !confirmed {
                return Err(format!(
                    "pack `{name}` update was not confirmed; no changes were made"
                ));
            }
            let outcome = packs::apply_pack_update(&plan, &paths, &cwd, true)?;
            if flags.json {
                print_json(&json!({
                    "ok": true,
                    "changed": outcome.changed,
                    "name": outcome.name,
                    "manifest_name": outcome.manifest_name,
                    "old_version": outcome.old_version,
                    "new_version": outcome.new_version,
                    "old_commit": outcome.old_commit,
                    "new_commit": outcome.new_commit,
                    "old_sha256": outcome.old_sha256,
                    "new_sha256": outcome.new_sha256,
                    "enabled": outcome.enabled,
                    "path": display_path(&outcome.path),
                }))?;
            } else {
                println!(
                    "updated pack {} {} -> {}",
                    outcome.name, outcome.old_version, outcome.new_version
                );
                println!("commit {} -> {}", outcome.old_commit, outcome.new_commit);
            }
        }
        "remove" => {
            let (flags, positionals, _, _, _) = parse_catalog_flags(args, false, false, false)?;
            let name = positionals
                .first()
                .ok_or("packs remove requires a pack name")?;
            if positionals.len() > 1 {
                return Err("packs remove accepts one pack name".to_string());
            }
            let paths = packs::PackPaths::default_paths();
            let outcome = packs::remove_pack(&paths, &cwd, name)?;
            if flags.json {
                print_json(&json!({
                    "ok": true,
                    "name": outcome.name,
                    "manifest_name": outcome.manifest_name,
                    "removed": display_path(&outcome.removed_path),
                }))?;
            } else {
                println!(
                    "removed pack {} ({})",
                    outcome.name,
                    display_path(&outcome.removed_path)
                );
            }
        }
        other => return Err(format!("unknown packs command `{other}`")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_catalog_flags_accepts_inline_and_separate_values() {
        let (flags, positionals, category, enable, yes) = parse_catalog_flags(
            vec![
                "demo".to_string(),
                "--catalog".to_string(),
                "catalog.json".to_string(),
                "--signature=catalog.json.sig".to_string(),
                "--pubkey".to_string(),
                "aa".to_string(),
                "--category".to_string(),
                "security".to_string(),
                "--json".to_string(),
            ],
            true,
            false,
            false,
        )
        .expect("parse flags");
        assert_eq!(positionals, vec!["demo"]);
        assert_eq!(flags.catalog.as_deref(), Some("catalog.json"));
        assert_eq!(flags.signature.as_deref(), Some("catalog.json.sig"));
        assert_eq!(flags.pubkey.as_deref(), Some("aa"));
        assert_eq!(category.as_deref(), Some("security"));
        assert!(flags.json);
        assert!(!enable);
        assert!(!yes);

        let (_, positionals, _, enable, yes) = parse_catalog_flags(
            vec![
                "demo".to_string(),
                "--enable".to_string(),
                "--yes".to_string(),
            ],
            false,
            true,
            true,
        )
        .expect("parse toggles");
        assert_eq!(positionals, vec!["demo"]);
        assert!(enable);
        assert!(yes);
    }

    #[test]
    fn leading_options_default_to_search_and_keep_options() {
        let mut args = vec![
            "--json".to_string(),
            "--catalog".to_string(),
            "fixture.json".to_string(),
        ];
        assert_eq!(resolve_packs_command(&mut args), "search");
        assert_eq!(args, vec!["--json", "--catalog", "fixture.json"]);
        let (flags, positionals, _, _, _) =
            parse_catalog_flags(args, true, false, false).expect("parse default search flags");
        assert!(flags.json);
        assert_eq!(flags.catalog.as_deref(), Some("fixture.json"));
        assert!(positionals.is_empty());

        let mut explicit = vec!["install".to_string(), "demo".to_string()];
        assert_eq!(resolve_packs_command(&mut explicit), "install");
        assert_eq!(explicit, vec!["demo"]);

        let mut unknown = vec!["bogus".to_string()];
        assert_eq!(resolve_packs_command(&mut unknown), "bogus");
        assert!(unknown.is_empty());

        let mut empty: Vec<String> = Vec::new();
        assert_eq!(resolve_packs_command(&mut empty), "search");
        assert!(empty.is_empty());
    }

    #[test]
    fn parse_catalog_flags_rejects_unknown_and_unsupported_options() {
        assert!(
            parse_catalog_flags(
                vec!["demo".to_string(), "--bogus".to_string()],
                false,
                false,
                false,
            )
            .is_err()
        );
        assert!(
            parse_catalog_flags(
                vec!["demo".to_string(), "--enable".to_string()],
                false,
                false,
                false,
            )
            .is_err()
        );
        assert!(
            parse_catalog_flags(
                vec!["demo".to_string(), "--category".to_string()],
                true,
                false,
                false,
            )
            .is_err()
        );
    }
}
