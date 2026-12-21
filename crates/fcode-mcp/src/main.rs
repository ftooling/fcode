// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode-mcp` stdio entry point.
//!
//! Protocol traffic uses stdout; diagnostics must go to stderr so a JSON-RPC
//! client never sees a corrupted frame.

use std::path::PathBuf;

use fcode_mcp::{FcodeMcpServer, Preset, serve_stdio};

const HELP: &str = "\
fcode-mcp: native MCP server for fcode repository tools

USAGE:
    fcode-mcp [OPTIONS]

OPTIONS:
    --root <PATH>    Workspace root (default: current directory)
    --read-only      Reject every mutating edit
    --preset <NAME>  Run a native preset: fcode-filesystem, fcode-git,
                     fcode-memory, fcode-web, fcode-diagnostics, fcode-docs
    --list-presets   Print the native presets and exit
    --version        Print the version and exit
    -h, --help       Print this help and exit
";

struct Options {
    root: PathBuf,
    read_only: bool,
    preset: Option<Preset>,
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut args = std::env::args().skip(1);
    let mut root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut read_only = false;
    let mut preset = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--root requires a path".to_string())?;
                root = PathBuf::from(value);
            }
            "--read-only" => read_only = true,
            "--preset" => {
                let name = args
                    .next()
                    .ok_or_else(|| "--preset requires a name".to_string())?;
                preset = Some(name.parse::<Preset>()?);
            }
            "--list-presets" => {
                for preset in Preset::all() {
                    println!("{:<20} {}", preset.as_str(), preset.description());
                }
                return Ok(None);
            }
            "--version" => {
                println!(
                    "fcode-mcp {} (commit {})",
                    fcode_protocol::PROTOCOL_VERSION,
                    fcode_protocol::BUILD_COMMIT
                );
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument `{other}`; try --help")),
        }
    }
    Ok(Some(Options {
        root,
        read_only,
        preset,
    }))
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fcode-mcp: {message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let server = match options.preset {
        Some(preset) => FcodeMcpServer::preset(&options.root, preset),
        None => FcodeMcpServer::new(&options.root),
    };
    let server = match server {
        Ok(server) => {
            if options.read_only {
                server.read_only()
            } else {
                server
            }
        }
        Err(error) => {
            eprintln!("fcode-mcp: cannot open workspace: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match serve_stdio(server).await {
        Ok(_) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fcode-mcp: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
