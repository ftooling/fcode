// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode remote` CLI: one-time pairing offers, device list, and revocation.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fcode_remote::{
    DEFAULT_PAIRING_TTL, DeviceRegistry, MAX_PAIRING_TTL, MIN_PAIRING_TTL, PairingStore,
    RemoteScope,
};

use super::*;

const DEFAULT_LABEL: &str = "remote device";

struct PairOptions {
    scope: RemoteScope,
    ttl: Duration,
    endpoint: String,
    label: String,
    json: bool,
}

pub(super) fn cmd_remote(args: Vec<String>) -> Result<(), String> {
    let command = args
        .first()
        .cloned()
        .unwrap_or_else(|| "devices".to_string());
    let rest = args.into_iter().skip(1).collect::<Vec<_>>();
    let config_dir = fcode_protocol::paths::config_dir();
    let output = match command.as_str() {
        "pair" => cmd_pair(&rest, now_unix_ms())?,
        "devices" | "list" | "ls" => cmd_devices(&rest, &config_dir)?,
        "revoke" => cmd_revoke(&rest, &config_dir)?,
        other => {
            return Err(format!(
                "unknown remote command `{other}`; use pair, devices, or revoke"
            ));
        }
    };
    println!("{output}");
    Ok(())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn take_value(
    flag: &str,
    inline: Option<String>,
    iter: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    match inline {
        Some(value) if !value.is_empty() => Ok(value),
        Some(_) => Err(format!("{flag} requires a value")),
        None => iter
            .next()
            .ok_or_else(|| format!("{flag} requires a value")),
    }
}

fn parse_pair_args(args: &[String], default_endpoint: &str) -> Result<PairOptions, String> {
    let mut options = PairOptions {
        scope: RemoteScope::Read,
        ttl: DEFAULT_PAIRING_TTL,
        endpoint: default_endpoint.to_string(),
        label: DEFAULT_LABEL.to_string(),
        json: false,
    };
    let mut iter = args.iter().cloned().peekable();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        match flag {
            "--scope" => {
                let value = take_value("--scope", inline, &mut iter)?;
                options.scope = RemoteScope::parse(&value).ok_or_else(|| {
                    format!("invalid scope `{value}`; use read, prompt, or approval")
                })?;
            }
            "--ttl" => {
                let value = take_value("--ttl", inline, &mut iter)?;
                let seconds = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --ttl `{value}`: expected seconds"))?;
                let ttl = Duration::from_secs(seconds);
                if ttl < MIN_PAIRING_TTL || ttl > MAX_PAIRING_TTL {
                    return Err(format!(
                        "--ttl must be between {} and {} seconds",
                        MIN_PAIRING_TTL.as_secs(),
                        MAX_PAIRING_TTL.as_secs()
                    ));
                }
                options.ttl = ttl;
            }
            "--endpoint" => {
                options.endpoint = take_value("--endpoint", inline, &mut iter)?;
            }
            "--label" => {
                options.label = take_value("--label", inline, &mut iter)?;
            }
            "--json" => {
                if inline.is_some() {
                    return Err("--json does not take a value".to_string());
                }
                options.json = true;
            }
            other => return Err(format!("unknown remote pair option `{other}`")),
        }
    }
    Ok(options)
}

fn cmd_pair(args: &[String], now_ms: u64) -> Result<String, String> {
    let options = parse_pair_args(args, &fcode_protocol::profile::default_daemon_url())?;
    let mut store = PairingStore::new();
    let offer = store
        .create_pairing(
            &options.endpoint,
            options.scope,
            Some(&options.label),
            options.ttl,
            now_ms,
        )
        .map_err(|error| error.to_string())?;
    if options.json {
        let payload = json!({
            "pairing_id": offer.pairing_id,
            "endpoint": offer.endpoint,
            "link": offer.link,
            "code": offer.code,
            "scope": offer.scope,
            "label": offer.label,
            "created_at_ms": offer.created_at_ms,
            "expires_at_ms": offer.expires_at_ms,
            "confirmation_required": true,
        });
        return serde_json::to_string_pretty(&payload).map_err(|error| error.to_string());
    }
    let ttl_seconds = offer.expires_at_ms.saturating_sub(offer.created_at_ms) / 1_000;
    Ok(format!(
        "Pairing link: {}\nPairing code: {}\nScope: {}\nLabel: {}\nExpires: {} (in {} s)\nHost confirmation: open the link on the remote device, enter the 8-digit code there, compare the 6-digit confirmation fingerprint, then confirm on the host before the device is registered. The link does not contain the code.",
        offer.link, offer.code, offer.scope, offer.label, offer.expires_at_ms, ttl_seconds
    ))
}

fn cmd_devices(args: &[String], config_dir: &Path) -> Result<String, String> {
    let mut json_output = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_output = true,
            other => return Err(format!("unknown remote devices option `{other}`")),
        }
    }
    let registry = DeviceRegistry::load(config_dir.join("remote-devices.json"))
        .map_err(|error| error.to_string())?;
    let devices = registry.devices();
    if json_output {
        let payload = json!({ "devices": devices });
        return serde_json::to_string_pretty(&payload).map_err(|error| error.to_string());
    }
    if devices.is_empty() {
        return Ok("no paired remote devices".to_string());
    }
    let lines = devices
        .iter()
        .map(|device| {
            format!(
                "{}  label={}  scope={}  revoked={}  created_at_ms={}  last_seen_ms={}",
                device.device_id,
                device.label,
                device.scope,
                device.revoked,
                device.created_at_ms,
                device.last_seen_at_ms
            )
        })
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

fn cmd_revoke(args: &[String], config_dir: &Path) -> Result<String, String> {
    let mut json_output = false;
    let mut device_id: Option<String> = None;
    for arg in args {
        if arg == "--json" {
            json_output = true;
        } else if arg.starts_with("--") {
            return Err(format!("unknown remote revoke option `{arg}`"));
        } else if device_id.is_none() {
            device_id = Some(arg.clone());
        } else {
            return Err(format!("unexpected extra argument `{arg}`"));
        }
    }
    let device_id = device_id.ok_or("usage: fcode remote revoke <device-id> [--json]")?;
    let mut registry = DeviceRegistry::load(config_dir.join("remote-devices.json"))
        .map_err(|error| error.to_string())?;
    let record = registry
        .revoke_device(&device_id)
        .map_err(|error| error.to_string())?;
    if json_output {
        return serde_json::to_string_pretty(&record).map_err(|error| error.to_string());
    }
    Ok(format!(
        "Revoked device {} ({}). Future connections are blocked; pair again with a fresh key to restore access.",
        record.device_id, record.label
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_remote::generate_device_keypair;

    #[test]
    fn pair_cli_prints_link_without_code_and_separate_code() {
        let output = cmd_pair(
            &[
                "--scope".to_string(),
                "prompt".to_string(),
                "--ttl".to_string(),
                "120".to_string(),
                "--endpoint".to_string(),
                "100.64.0.2:8899".to_string(),
                "--label".to_string(),
                "laptop".to_string(),
                "--json".to_string(),
            ],
            1_000,
        )
        .expect("pair output");
        let value: Value = serde_json::from_str(&output).expect("json");
        let link = value["link"].as_str().expect("link");
        let code = value["code"].as_str().expect("code");
        let pairing_id = value["pairing_id"].as_str().expect("pairing id");
        assert_eq!(
            link,
            format!("fcode://100.64.0.2:8899?pairing={pairing_id}")
        );
        assert_eq!(code.len(), 8);
        assert!(code.chars().all(|ch| ch.is_ascii_digit()));
        assert!(!link.contains(code));
        assert_eq!(value["scope"], json!("prompt"));
        assert_eq!(value["label"], json!("laptop"));
        assert_eq!(value["expires_at_ms"], json!(121_000));
        assert_eq!(value["confirmation_required"], json!(true));
    }

    #[test]
    fn pair_cli_text_output_keeps_code_out_of_link_line() {
        let output = cmd_pair(
            &[
                "--endpoint=127.0.0.1:8899".to_string(),
                "--scope=read".to_string(),
            ],
            5_000,
        )
        .expect("pair text");
        let link_line = output
            .lines()
            .find(|line| line.starts_with("Pairing link:"))
            .expect("link line");
        let code_line = output
            .lines()
            .find(|line| line.starts_with("Pairing code:"))
            .expect("code line");
        let code = code_line.trim_start_matches("Pairing code:").trim();
        assert_eq!(code.len(), 8);
        assert!(link_line.starts_with("Pairing link: fcode://127.0.0.1:8899?pairing="));
        assert!(!link_line.contains(code));
        assert!(output.contains("Expires: 305000"));
        assert!(output.contains("Host confirmation:"));
    }

    #[test]
    fn pair_cli_rejects_invalid_arguments() {
        assert!(cmd_pair(&["--scope=admin".to_string()], 0).is_err());
        assert!(cmd_pair(&["--ttl".to_string(), "5".to_string()], 0).is_err());
        assert!(cmd_pair(&["--ttl".to_string(), "901".to_string()], 0).is_err());
        assert!(cmd_pair(&["--scope".to_string()], 0).is_err());
        assert!(cmd_pair(&["--bogus".to_string()], 0).is_err());
    }

    #[test]
    fn devices_and_revoke_are_persisted_in_config_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first_key = generate_device_keypair().expect("keypair").public_key_hex();
        let second_key = generate_device_keypair().expect("keypair").public_key_hex();
        {
            let mut registry =
                DeviceRegistry::load(dir.path().join("remote-devices.json")).expect("registry");
            registry
                .register_device("dev-1", "laptop", &first_key, RemoteScope::Prompt, 1_000)
                .expect("register first");
            registry
                .register_device("dev-2", "phone", &second_key, RemoteScope::Read, 2_000)
                .expect("register second");
        }

        let json_output = cmd_devices(&["--json".to_string()], dir.path()).expect("devices json");
        let parsed: Value = serde_json::from_str(&json_output).expect("json");
        let devices = parsed["devices"].as_array().expect("devices array");
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["device_id"], json!("dev-1"));
        assert_eq!(devices[0]["scope"], json!("prompt"));
        assert_eq!(devices[0]["revoked"], json!(false));
        assert_eq!(devices[0]["created_at_ms"], json!(1_000));
        assert_eq!(devices[0]["last_seen_at_ms"], json!(0));

        let text = cmd_devices(&[], dir.path()).expect("devices text");
        assert!(text.contains("dev-1"));
        assert!(text.contains("scope=prompt"));
        assert!(text.contains("revoked=false"));

        let revoked_json = cmd_revoke(&["dev-1".to_string(), "--json".to_string()], dir.path())
            .expect("revoke json");
        let revoked: Value = serde_json::from_str(&revoked_json).expect("revoke json");
        assert_eq!(revoked["device_id"], json!("dev-1"));
        assert_eq!(revoked["revoked"], json!(true));

        let reloaded =
            DeviceRegistry::load(dir.path().join("remote-devices.json")).expect("reload");
        let record = reloaded.get("dev-1").expect("record");
        assert!(record.revoked);
        assert!(matches!(
            reloaded.authorize_scope("dev-1", RemoteScope::Read),
            Err(fcode_remote::RemoteError::DeviceRevoked(_))
        ));
        let text_after = cmd_devices(&[], dir.path()).expect("devices after revoke");
        assert!(text_after.contains("dev-1"));
        assert!(text_after.contains("revoked=true"));
        assert!(text_after.contains("dev-2"));

        let confirmation = cmd_revoke(&["dev-2".to_string()], dir.path()).expect("revoke text");
        assert!(confirmation.contains("Revoked device dev-2"));
        assert!(cmd_revoke(&["missing".to_string()], dir.path()).is_err());
    }

    #[test]
    fn devices_cli_reports_empty_registry() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            cmd_devices(&[], dir.path()).expect("empty"),
            "no paired remote devices"
        );
        let empty_json = cmd_devices(&["--json".to_string()], dir.path()).expect("empty json");
        let parsed: Value = serde_json::from_str(&empty_json).expect("json");
        assert_eq!(parsed["devices"], json!([]));
    }
}
