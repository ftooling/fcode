// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode-acp` standalone ACP server.
//!
//! JSON-RPC uses stdout; diagnostics use stderr.

use std::sync::Arc;

use fcode_acp::{AcpProtocol, EchoExecutor, UnconfiguredExecutor, serve_stdio};

const HELP: &str = "\
fcode-acp: Agent Client Protocol v1/v2 server

USAGE:
    fcode-acp [OPTIONS]

OPTIONS:
    --protocol <1|2>   ACP protocol version (default: 1)
    --executor <NAME>  `unconfigured` (default, fail closed) or `echo`
                       (deterministic protocol fixture for tests)
    --setup            Run interactive provider setup through `fcode acp --setup`
    --version          Print the version and exit
    -h, --help         Print this help and exit

The daemon will inject the real event-sourced executor through
`fcode acp`; this binary exists for editor/registry integration and tests.
";

struct Options {
    protocol: AcpProtocol,
    executor: ExecutorChoice,
    setup: bool,
}

#[derive(Clone, Copy)]
enum ExecutorChoice {
    Echo,
    Unconfigured,
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut args = std::env::args().skip(1);
    let mut protocol = AcpProtocol::V1;
    let mut executor = ExecutorChoice::Unconfigured;
    let mut setup = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--setup" => setup = true,
            "--protocol" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--protocol requires 1 or 2".to_string())?;
                protocol = value.parse()?;
            }
            "--executor" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--executor requires a name".to_string())?;
                executor = match value.as_str() {
                    "echo" => ExecutorChoice::Echo,
                    "unconfigured" => ExecutorChoice::Unconfigured,
                    other => return Err(format!("unknown executor `{other}`")),
                };
            }
            "--version" => {
                println!(
                    "fcode-acp {} (commit {})",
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
        protocol,
        executor,
        setup,
    }))
}

fn run_setup() -> std::process::ExitCode {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .map(|dir| dir.join(format!("fcode{}", std::env::consts::EXE_SUFFIX)));
    let candidate = sibling.filter(|path| path.is_file());
    let program = candidate.unwrap_or_else(|| std::path::PathBuf::from("fcode"));
    match std::process::Command::new(&program)
        .args(["acp", "--setup"])
        .status()
    {
        Ok(status) if status.success() => std::process::ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("fcode-acp: provider setup failed with {status}");
            std::process::ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!(
                "fcode-acp: cannot run `fcode acp --setup` ({error}); install fcode or run `fcode providers connect <id>`"
            );
            std::process::ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fcode-acp: {message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if options.setup {
        return run_setup();
    }
    let executor: Arc<dyn fcode_acp::PromptExecutor> = match options.executor {
        ExecutorChoice::Echo => Arc::new(EchoExecutor::new("fcode")),
        ExecutorChoice::Unconfigured => Arc::new(UnconfiguredExecutor),
    };
    match serve_stdio(options.protocol, executor).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fcode-acp: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
