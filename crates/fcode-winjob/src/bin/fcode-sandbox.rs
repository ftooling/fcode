// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Small sandbox helper binary.
//!
//! It speaks the same command line as `fcode-daemon sandbox-exec` but links
//! only the AppContainer launcher, so the executable is megabytes instead of
//! tens of megabytes. Every sandboxed call pays for loading (and any
//! antivirus scanning of) the helper image before the first instruction
//! runs; a measurement on a development machine put a 34 MB debug daemon at
//! 229 ms per launch against 28 ms for a small binary, and CI runners pay a
//! larger multiple of the same cost. The daemon keeps its own `sandbox-exec`
//! subcommand for callers that predate this binary, and the resolution in
//! [`fcode_winjob::sandbox_spec`] prefers this one when it is installed next
//! to the daemon.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    workspace: PathBuf,
    extra_writable: Vec<PathBuf>,
    extra_read_only: Vec<PathBuf>,
    allow_network: bool,
    quiet: bool,
    program: OsString,
    program_args: Vec<OsString>,
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("fcode-sandbox: {message}");
    ExitCode::from(126)
}

/// Parse the `sandbox-exec` grammar: an optional leading `sandbox-exec`
/// token (callers built for `fcode-daemon sandbox-exec` pass it), then
/// `--no-network`, `--quiet`, `--rw <path>` / `--rw=<path>` options, one
/// workspace path, `--`, the program, and its arguments. Mirrors the daemon
/// subcommand so both entry points accept the same argv. Operands stay in
/// `OsString`: managed calls pass repository paths byte-for-byte, and those
/// bytes are guaranteed valid only on the host filesystem, not as UTF-8.
fn parse(argv: Vec<OsString>) -> Result<Invocation, String> {
    let mut argv = argv;
    if argv.first().is_some_and(|arg| arg == "sandbox-exec") {
        argv.remove(0);
    }
    let mut workspace: Option<OsString> = None;
    let mut extra_writable = Vec::new();
    let mut extra_read_only = Vec::new();
    let mut allow_network = true;
    let mut quiet = false;
    let mut index = 0;
    while index < argv.len() {
        // Option tokens are ASCII, so matching lossy text against them
        // cannot alias a non-UTF-8 operand.
        let text = argv[index].to_string_lossy().into_owned();
        if text == "--" {
            index += 1;
            break;
        } else if text == "--no-network" {
            allow_network = false;
        } else if text == "--quiet" {
            // Lifecycle hooks capture stderr for their own error reporting,
            // so the startup diagnostic must not pollute it.
            quiet = true;
        } else if text == "--rw" {
            index += 1;
            let Some(path) = argv.get(index) else {
                return Err("--rw requires a path".to_string());
            };
            extra_writable.push(PathBuf::from(path));
        } else if let Some(rest) = text.strip_prefix("--rw=") {
            extra_writable.push(PathBuf::from(rest));
        } else if text == "--ro" {
            index += 1;
            let Some(path) = argv.get(index) else {
                return Err("--ro requires a path".to_string());
            };
            extra_read_only.push(PathBuf::from(path));
        } else if let Some(rest) = text.strip_prefix("--ro=") {
            extra_read_only.push(PathBuf::from(rest));
        } else if text.starts_with("--") {
            return Err(format!("unknown option `{text}`"));
        } else {
            if workspace.is_some() {
                return Err("expected `--` before the program".to_string());
            }
            workspace = Some(argv[index].clone());
        }
        index += 1;
    }
    let Some(workspace) = workspace else {
        return Err("workspace is required".to_string());
    };
    let Some(program) = argv.get(index) else {
        return Err("program is required".to_string());
    };
    Ok(Invocation {
        workspace: PathBuf::from(workspace),
        extra_writable,
        extra_read_only,
        allow_network,
        quiet,
        program: program.clone(),
        program_args: argv[index + 1..].to_vec(),
    })
}

#[cfg(windows)]
fn run(invocation: Invocation) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => return usage_error(&format!("cannot read cwd: {error}")),
    };
    // Windows argv is UTF-16; the OS round-trips every path the managed
    // calls pass, so the lossy conversion cannot mangle it here.
    let program = invocation.program.to_string_lossy().into_owned();
    let program_args: Vec<String> = invocation
        .program_args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let temp_dir = invocation
        .workspace
        .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
    let mut read_only = fcode_winjob::sandbox_spec::default_read_only_roots();
    read_only.extend(invocation.extra_read_only);
    let no_env: &[(&str, String)] = &[];
    match fcode_winjob::appcontainer::run(fcode_winjob::appcontainer::SandboxRequest {
        program: &program,
        args: &program_args,
        workspace: &invocation.workspace,
        extra_writable: &invocation.extra_writable,
        cwd: &cwd,
        temp_dir: &temp_dir,
        read_only: &read_only,
        allow_network: invocation.allow_network,
        extra_env: no_env,
    }) {
        Ok(code) => {
            if !invocation.quiet {
                eprintln!("fcode sandbox: AppContainer");
            }
            std::process::exit(code);
        }
        Err(error) => usage_error(&error.to_string()),
    }
}

#[cfg(not(windows))]
fn run(_invocation: Invocation) -> ExitCode {
    usage_error("this helper is only supported on Windows; use `fcode-daemon sandbox-exec`")
}

fn main() -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    if argv
        .first()
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        // The release fidelity gate verifies this line against every other
        // shipped binary, so it carries the workspace version and the baked
        // commit like `fcode-daemon --version` does.
        println!(
            "fcode-sandbox {} (commit {})",
            env!("CARGO_PKG_VERSION"),
            env!("FCODE_GIT_COMMIT")
        );
        return ExitCode::SUCCESS;
    }
    match parse(argv) {
        Ok(invocation) => run(invocation),
        Err(message) => usage_error(&message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<OsString> {
        items.iter().map(|item| OsString::from(*item)).collect()
    }

    #[test]
    fn parses_the_daemon_subcommand_grammar() {
        let invocation = parse(words(&[
            "sandbox-exec",
            "--no-network",
            "--rw",
            "/extra",
            "--rw=/other",
            "/workspace",
            "--",
            "git",
            "status",
            "--porcelain",
        ]))
        .expect("parses");
        assert_eq!(invocation.workspace, PathBuf::from("/workspace"));
        assert_eq!(
            invocation.extra_writable,
            vec![PathBuf::from("/extra"), PathBuf::from("/other")]
        );
        assert!(invocation.extra_read_only.is_empty());
        assert!(!invocation.allow_network);
        assert_eq!(invocation.program, "git");
        assert_eq!(invocation.program_args, words(&["status", "--porcelain"]));
    }

    #[test]
    fn works_without_the_subcommand_token() {
        let invocation = parse(words(&["/workspace", "--", "git", "status"])).expect("parses");
        assert!(invocation.allow_network);
        assert!(invocation.extra_writable.is_empty());
        assert!(invocation.extra_read_only.is_empty());
        assert!(!invocation.quiet);
    }

    #[test]
    fn accepts_the_quiet_option() {
        let invocation = parse(words(&[
            "sandbox-exec",
            "--quiet",
            "/workspace",
            "--",
            "git",
            "status",
        ]))
        .expect("parses");
        assert!(invocation.quiet);
    }

    #[test]
    fn accepts_read_only_roots() {
        let invocation = parse(words(&[
            "sandbox-exec",
            "--ro",
            "/cargo",
            "--ro=/rustup",
            "/workspace",
            "--",
            "git",
            "status",
        ]))
        .expect("parses");
        assert_eq!(
            invocation.extra_read_only,
            vec![PathBuf::from("/cargo"), PathBuf::from("/rustup")]
        );
    }

    #[test]
    fn rejects_usage_errors() {
        assert_eq!(
            parse(words(&["--no-network", "--", "git"])).expect_err("workspace required"),
            "workspace is required"
        );
        assert_eq!(
            parse(words(&["/ws"])).expect_err("program required"),
            "program is required"
        );
        assert_eq!(
            parse(words(&["/ws", "--rw"])).expect_err("path required"),
            "--rw requires a path"
        );
        assert_eq!(
            parse(words(&["/ws", "--ro"])).expect_err("path required"),
            "--ro requires a path"
        );
        assert_eq!(
            parse(words(&["/ws", "--bogus"])).expect_err("unknown option"),
            "unknown option `--bogus`"
        );
        assert_eq!(
            parse(words(&["/ws", "/other"])).expect_err("second positional"),
            "expected `--` before the program"
        );
    }

    #[cfg(unix)]
    #[test]
    fn passes_non_utf8_operands_through_untouched() {
        use std::os::unix::ffi::OsStringExt;
        let latin1_name = OsString::from_vec(vec![b'c', b'a', b'f', 0xe9, b'.', b't', b'x', b't']);
        let mut argv = words(&["/workspace", "--", "git", "diff", "--no-index"]);
        argv.push(latin1_name.clone());
        let invocation = parse(argv).expect("non-UTF-8 operand parses");
        assert_eq!(invocation.program_args.last(), Some(&latin1_name));
    }
}
