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
    --executor <NAME>  `unconfigured` (fail closed) or `echo` (deterministic
                       protocol fixture for tests); when omitted, launch the
                       real `fcode acp --protocol <1|2>` server so setup
                       persists and later prompts use the configured model
    --setup            Run interactive provider setup through `fcode acp --setup`
    --version          Print the version and exit
    -h, --help         Print this help and exit

Plain launches delegate to the sibling `fcode` binary. `--executor` selects a
protocol fixture for tests and does not use the configured model.
";

struct Options {
    protocol: AcpProtocol,
    executor: Option<ExecutorChoice>,
    setup: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExecutorChoice {
    Echo,
    Unconfigured,
}

fn parse_args() -> Result<Option<Options>, String> {
    parse_args_from(std::env::args().skip(1))
}

fn parse_args_from(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut args = args.into_iter();
    let mut protocol = AcpProtocol::V1;
    let mut executor = None;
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
                executor = Some(match value.as_str() {
                    "echo" => ExecutorChoice::Echo,
                    "unconfigured" => ExecutorChoice::Unconfigured,
                    other => return Err(format!("unknown executor `{other}`")),
                });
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

fn fcode_program() -> std::path::PathBuf {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .map(|dir| dir.join(format!("fcode{}", std::env::consts::EXE_SUFFIX)));
    sibling
        .filter(|path| path.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("fcode"))
}

fn run_fcode(args: &[&str], context: &str, install_hint: &str) -> std::process::ExitCode {
    let mut command = std::process::Command::new(fcode_program());
    command.args(args);
    run_command(command, context, install_hint)
}

#[cfg(unix)]
fn run_command(
    mut command: std::process::Command,
    context: &str,
    install_hint: &str,
) -> std::process::ExitCode {
    use std::os::unix::process::CommandExt;
    // Replace this process so the delegated server keeps the launcher's pid,
    // stdio handles, signal delivery, and exit status without an orphan.
    let error = command.exec();
    eprintln!("fcode-acp: cannot run `{context}` ({error}); {install_hint}");
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn run_command(
    mut command: std::process::Command,
    context: &str,
    install_hint: &str,
) -> std::process::ExitCode {
    let job = match fcode_winjob::JobObject::create() {
        Ok(job) => job,
        Err(error) => {
            eprintln!(
                "fcode-acp: cannot create job object for `{context}` ({error}); {install_hint}"
            );
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut child = match job.spawn_suspended(&mut command) {
        Ok(child) => child,
        Err(error) => {
            eprintln!("fcode-acp: cannot run `{context}` ({error}); {install_hint}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match child.wait() {
        Ok(status) => {
            // Dropping the kill-on-close job also ends descendants the server
            // may have left behind once this launcher returns.
            drop(job);
            match status.code() {
                Some(code) => std::process::exit(code),
                None => {
                    eprintln!("fcode-acp: `{context}` ended without an exit code");
                    std::process::ExitCode::FAILURE
                }
            }
        }
        Err(error) => {
            eprintln!("fcode-acp: `{context}` wait failed ({error}); {install_hint}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn run_command(
    mut command: std::process::Command,
    context: &str,
    install_hint: &str,
) -> std::process::ExitCode {
    match command.status() {
        Ok(status) => match status.code() {
            Some(code) => std::process::ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => {
                eprintln!("fcode-acp: `{context}` ended without an exit code");
                std::process::ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("fcode-acp: cannot run `{context}` ({error}); {install_hint}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run_setup() -> std::process::ExitCode {
    run_fcode(
        &["acp", "--setup"],
        "fcode acp --setup",
        "install fcode or run `fcode providers connect <id>`",
    )
}

fn protocol_arg(protocol: AcpProtocol) -> &'static str {
    match protocol {
        AcpProtocol::V1 => "1",
        AcpProtocol::V2 => "2",
    }
}

fn delegate_args(protocol: AcpProtocol) -> [&'static str; 3] {
    ["acp", "--protocol", protocol_arg(protocol)]
}

fn run_acp_delegate(protocol: AcpProtocol) -> std::process::ExitCode {
    let args = delegate_args(protocol);
    run_fcode(
        &args,
        &format!("fcode acp --protocol {}", protocol_arg(protocol)),
        "install fcode next to fcode-acp or pass `--executor` for a protocol fixture",
    )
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
    let Some(choice) = options.executor else {
        return run_acp_delegate(options.protocol);
    };
    let executor: Arc<dyn fcode_acp::PromptExecutor> = match choice {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Options {
        parse_args_from(args.iter().map(|arg| (*arg).to_string()))
            .expect("parse")
            .expect("options")
    }

    #[test]
    fn plain_launch_delegates_to_fcode_acp_with_protocol() {
        let options = parse(&["--protocol", "2"]);
        assert!(options.executor.is_none());
        assert_eq!(options.protocol, AcpProtocol::V2);
        assert_eq!(delegate_args(options.protocol), ["acp", "--protocol", "2"]);
        assert_eq!(delegate_args(AcpProtocol::V1), ["acp", "--protocol", "1"]);
    }

    #[test]
    fn explicit_executor_stays_a_protocol_fixture() {
        let options = parse(&["--protocol", "1", "--executor", "echo"]);
        assert_eq!(options.executor, Some(ExecutorChoice::Echo));
        let options = parse(&["--executor", "unconfigured"]);
        assert_eq!(options.executor, Some(ExecutorChoice::Unconfigured));
    }
}
