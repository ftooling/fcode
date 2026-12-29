// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Regression test for issue #112: a CLI command that starts the daemon
//! must reach the end of its own piped output once the command itself ends.
//!
//! On Windows a spawned child inherits every inheritable handle of its
//! parent, so the daemon used to keep the caller's stdout/stderr pipe ends
//! open and `fcode doctor | Out-Null` never saw the end of the output. The
//! daemon must inherit no standard handle of the caller, must read stdin
//! from the null device, must be detached the same way the desktop app
//! detaches it (own process group on Unix, hidden console in a new process
//! group on Windows), and the daemon must write its own pid file once it
//! holds the port and IPC listener so exactly that daemon can be stopped.
//! A second daemon on the same port must exit without replacing that pid.
//!
//! Isolation: the test runs the CLI with its own temporary data and config
//! directories, its own profile, a free ephemeral port and its own IPC
//! socket or Windows named pipe through `FCODE_IPC_SOCKET`, and stops only
//! the daemon it started, by the pid recorded in that temporary data
//! directory. It never contacts a daemon on a profile, pipe or port a real
//! user could be running.

use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Bound for the daemon to start and for the piped output to end. Windows
/// hosts under load need well over a minute for the first daemon start.
const START_DEADLINE: Duration = Duration::from_secs(120);
/// Bound for the recorded daemon pid to disappear after the stop request.
const STOP_DEADLINE: Duration = Duration::from_secs(20);

/// Locate a binary of this package.
///
/// `CARGO_BIN_EXE_*` is a host-native path baked by cargo. A cross-built
/// Windows test binary executed on the Windows host (WSL interop) cannot
/// see those paths, so fall back to the sibling binaries next to the
/// running test executable.
fn binary(baked: PathBuf, name: &str) -> PathBuf {
    if baked.exists() {
        return baked;
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let exe = std::env::current_exe().expect("current exe");
    for dir in exe.ancestors().skip(1).take(2) {
        let candidate = dir.join(&file);
        if candidate.exists() {
            return candidate;
        }
    }
    panic!(
        "cannot find {name}: cargo path {} is not visible from this host and no sibling of {}",
        baked.display(),
        exe.display()
    );
}

fn cli_binary() -> PathBuf {
    binary(PathBuf::from(env!("CARGO_BIN_EXE_fcode")), "fcode")
}

fn daemon_binary() -> PathBuf {
    binary(
        PathBuf::from(env!("CARGO_BIN_EXE_fcode-daemon")),
        "fcode-daemon",
    )
}

/// Stops exactly the daemon this test started, by its recorded pid.
struct StartedDaemon {
    pid: Option<u32>,
    pid_path: PathBuf,
    finished: bool,
}

impl StartedDaemon {
    fn new(pid_path: PathBuf) -> Self {
        Self {
            pid: None,
            pid_path,
            finished: false,
        }
    }

    fn claim(&mut self, pid: u32) {
        self.pid = Some(pid);
    }

    /// Return the pid handed over directly or written by the daemon. Reading
    /// the file also covers a panic before the test learned the pid: the
    /// daemon is already running and must not leak.
    fn take_pid(&mut self) -> Option<u32> {
        if self.pid.is_none() && !self.finished {
            let text = std::fs::read_to_string(&self.pid_path).ok()?;
            let pid = text.trim().parse::<u32>().ok()?;
            if pid > 1 {
                self.pid = Some(pid);
            }
        }
        self.pid.take()
    }

    /// Stop the daemon and assert that it is gone.
    fn stop(mut self) {
        let Some(pid) = self.take_pid() else {
            self.finished = true;
            return;
        };
        fcode_winjob::terminate_process(pid)
            .unwrap_or_else(|error| panic!("cannot stop the test daemon {pid}: {error}"));
        let deadline = Instant::now() + STOP_DEADLINE;
        while fcode_winjob::process_exists(pid) {
            assert!(
                Instant::now() < deadline,
                "the test daemon {pid} outlived the stop request"
            );
            thread::sleep(Duration::from_millis(50));
        }
        self.finished = true;
    }
}

impl Drop for StartedDaemon {
    fn drop(&mut self) {
        // Safety net for failing assertions. Never panic while unwinding.
        if let Some(pid) = self.take_pid() {
            let _ = fcode_winjob::terminate_process(pid);
            self.finished = true;
            eprintln!("stopped leaked test daemon {pid}");
        }
    }
}

fn spawn_reader(pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = pipe;
        let mut bytes = Vec::new();
        let _ = reader.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    receiver
}

#[test]
fn command_starting_the_daemon_leaves_no_writer_on_its_piped_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data = temp.path().join("data");
    let config = temp.path().join("config");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&config).expect("config dir");

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("free port");
    let port = listener.local_addr().expect("free port number").port();
    drop(listener);

    let ipc_dir = data.join("ipc");
    let first_socket = if cfg!(windows) {
        PathBuf::from(format!(
            r"\\.\pipe\fcode-daemon-test-{}-{port}-first",
            std::process::id()
        ))
    } else {
        ipc_dir.join("first.sock")
    };
    let second_socket = if cfg!(windows) {
        PathBuf::from(format!(
            r"\\.\pipe\fcode-daemon-test-{}-{port}-second",
            std::process::id()
        ))
    } else {
        ipc_dir.join("second.sock")
    };

    let mut child = Command::new(cli_binary())
        .arg("doctor")
        // Own profile, data dir, config dir, IPC sock/pipe and ephemeral
        // port: a daemon a real user runs on another profile, pipe or port
        // is never contacted.
        .env("FCODE_PROFILE", "rc")
        .env("FCODE_DATA_DIR", &data)
        .env("FCODE_CONFIG_DIR", &config)
        .env("FCODE_IPC_SOCKET", &first_socket)
        .env("FCODE_HTTP_PORT", port.to_string())
        .env("FCODE_DAEMON_URL", format!("http://127.0.0.1:{port}"))
        // Non-null stdin so an inherited stdin would differ from /dev/null.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `fcode doctor` with piped output");
    let caller_pid = child.id();
    // Close the write end: the CLI sees a non-null stdin at EOF.
    drop(child.stdin.take());
    let stdout = spawn_reader(child.stdout.take().expect("stdout pipe"));
    let stderr = spawn_reader(child.stderr.take().expect("stderr pipe"));

    let pid_path = data.join("daemon.pid");
    let mut daemon = StartedDaemon::new(pid_path.clone());

    // Both pipes must reach their end shortly after the CLI command ends.
    // A daemon that inherited any pipe end keeps the reader waiting
    // forever: exactly the hang from issue #112.
    let stdout_text = String::from_utf8_lossy(
        &stdout.recv_timeout(START_DEADLINE).unwrap_or_else(|_| {
            panic!(
                "`fcode doctor` stdout never reached its end within {}s: a started daemon must inherit no standard handle of the caller (issue #112)",
                START_DEADLINE.as_secs()
            )
        }),
    )
    .into_owned();
    let stderr_text = String::from_utf8_lossy(
        &stderr.recv_timeout(START_DEADLINE).unwrap_or_else(|_| {
            panic!(
                "`fcode doctor` stderr never reached its end within {}s: a started daemon must inherit no standard handle of the caller (issue #112)",
                START_DEADLINE.as_secs()
            )
        }),
    )
    .into_owned();
    // doctor may report missing credentials; only the pipes matter here.
    let _status = child.wait().expect("`fcode doctor` exited");

    // The daemon writes its own pid once it holds the port and IPC listener,
    // so this test can stop exactly that process.
    let deadline = Instant::now() + START_DEADLINE;
    let daemon_pid: u32 = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_path) {
            let pid = text.trim().parse().unwrap_or_else(|error| {
                panic!("{}: `{text}` is not a pid: {error}", pid_path.display())
            });
            assert!(
                pid > 1,
                "the recorded daemon pid {pid} must be a real process"
            );
            assert_ne!(
                pid, caller_pid,
                "the daemon must not be the CLI process itself"
            );
            daemon.claim(pid);
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "the daemon wrote no pid file in {}: doctor stdout:\n{stdout_text}\ndoctor stderr:\n{stderr_text}",
            pid_path.display()
        );
        thread::sleep(Duration::from_millis(50));
    };

    // The daemon became live on this test's free port (and only there).
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let deadline = Instant::now() + START_DEADLINE;
    loop {
        if TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the daemon started by `fcode doctor` never listened on port {port}"
        );
        thread::sleep(Duration::from_millis(50));
    }

    // Detached like the desktop app's daemon: it outlived the CLI command,
    // and on Unix it leads its own process group so Ctrl+C in the caller's
    // terminal cannot stop a shared daemon.
    assert!(
        fcode_winjob::process_exists(daemon_pid),
        "the daemon must outlive the CLI command that started it"
    );
    #[cfg(target_os = "linux")]
    {
        let stdin = std::fs::read_link(format!("/proc/{daemon_pid}/fd/0"))
            .unwrap_or_else(|error| panic!("cannot inspect daemon stdin: {error}"));
        assert_eq!(
            stdin,
            std::path::Path::new("/dev/null"),
            "the daemon's stdin must be the null device"
        );
    }
    #[cfg(unix)]
    {
        use rustix::process::{Pid, getpgid};
        let raw = i32::try_from(daemon_pid).expect("daemon pid fits i32 on unix");
        let pid = Pid::from_raw(raw).expect("nonzero daemon pid");
        let pgid = getpgid(Some(pid)).unwrap_or_else(|error| {
            panic!("cannot read the process group of daemon {daemon_pid}: {error}")
        });
        assert_eq!(
            pgid.as_raw_pid(),
            raw,
            "the CLI-started daemon must lead its own process group"
        );
    }

    // A second daemon started at the same time on the same port must fail to
    // bind and exit without replacing the running daemon's pid file.
    let mut second = Command::new(daemon_binary());
    second
        .arg("--db")
        .arg(data.join("fcode.sqlite3"))
        .arg("--http")
        .arg(format!("127.0.0.1:{port}"))
        .env("FCODE_PROFILE", "rc")
        .env("FCODE_DATA_DIR", &data)
        .env("FCODE_CONFIG_DIR", &config)
        .env("FCODE_IPC_SOCKET", &second_socket)
        .env("FCODE_HTTP_PORT", port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut second = second
        .spawn()
        .expect("spawn a second fcode-daemon on the same port");
    let deadline = Instant::now() + START_DEADLINE;
    let status = loop {
        if let Some(status) = second.try_wait().expect("poll second daemon") {
            break status;
        }
        if Instant::now() >= deadline {
            let second_pid = second.id();
            let _ = fcode_winjob::terminate_process(second_pid);
            panic!(
                "the second daemon on port {port} did not exit within {}s",
                START_DEADLINE.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(50));
    };
    assert!(
        !status.success(),
        "the second daemon on port {port} must fail to start"
    );
    let recorded = std::fs::read_to_string(&pid_path).expect("pid file still exists");
    assert_eq!(
        recorded.trim(),
        daemon_pid.to_string(),
        "the losing daemon must not overwrite the running daemon's pid file"
    );
    assert!(
        fcode_winjob::process_exists(daemon_pid),
        "the first daemon must still be running after the second exits"
    );

    daemon.stop();
}
