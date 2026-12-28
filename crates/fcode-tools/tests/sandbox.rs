// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Real Landlock escape test in a child process.

use std::path::PathBuf;

use fcode_tools::{SandboxPolicy, apply, landlock_supported};

#[cfg(target_os = "windows")]
fn clean_windows_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix("\\\\?\\").unwrap_or(&text).to_string()
}

#[test]
fn landlock_blocks_writes_outside_the_workspace() {
    if !landlock_supported() {
        eprintln!("SKIP: Landlock is not available on this kernel");
        return;
    }
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let outside_file = outside.path().join("escape.txt");
    let output = std::process::Command::new(std::env::current_exe().expect("exe"))
        .args(["--exact", "child_landlock_probe", "--nocapture"])
        .env("FCODE_SANDBOX_CHILD", "1")
        .env("FCODE_SANDBOX_WORKSPACE", workspace.path())
        .env("FCODE_SANDBOX_OUTSIDE", &outside_file)
        .env("FCODE_REQUIRE_SANDBOX", "1")
        .output()
        .expect("spawn child");
    assert!(
        output.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !outside_file.exists(),
        "the sandboxed child wrote outside the workspace"
    );
}

#[test]
fn child_landlock_probe() {
    if std::env::var("FCODE_SANDBOX_CHILD").as_deref() != Ok("1") {
        return;
    }
    let workspace = PathBuf::from(std::env::var("FCODE_SANDBOX_WORKSPACE").expect("workspace"));
    let outside = PathBuf::from(std::env::var("FCODE_SANDBOX_OUTSIDE").expect("outside"));
    let policy = SandboxPolicy::workspace(&workspace);
    match apply(&policy) {
        Ok(kind) => eprintln!("applied {kind:?}"),
        Err(error) => {
            eprintln!("sandbox unavailable: {error}");
            if std::env::var("FCODE_REQUIRE_SANDBOX").as_deref() == Ok("1") {
                std::process::exit(2);
            }
            return;
        }
    }
    std::fs::write(workspace.join("inside.txt"), "allowed").expect("workspace write");
    let mut null = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("git-compatible /dev/null write");
    use std::io::Write as _;
    null.write_all(b"probe").expect("/dev/null write");
    match std::fs::write(&outside, "escape") {
        Ok(()) => panic!("sandbox allowed an outside write to {}", outside.display()),
        Err(error) => eprintln!("outside write denied: {error}"),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn landlock_disables_tcp_when_network_is_false() {
    if !landlock_supported() {
        eprintln!("SKIP: Landlock is not available on this kernel");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("local addr");
    let workspace = tempfile::tempdir().expect("workspace");
    let output = std::process::Command::new(std::env::current_exe().expect("exe"))
        .args(["--exact", "child_landlock_no_network_probe", "--nocapture"])
        .env("FCODE_SANDBOX_NO_NETWORK", "1")
        .env("FCODE_SANDBOX_WORKSPACE", workspace.path())
        .env("FCODE_SANDBOX_ADDRESS", address.to_string())
        .output()
        .expect("spawn child");
    assert!(
        output.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn child_landlock_no_network_probe() {
    if std::env::var("FCODE_SANDBOX_NO_NETWORK").as_deref() != Ok("1") {
        return;
    }
    let workspace = PathBuf::from(std::env::var("FCODE_SANDBOX_WORKSPACE").expect("workspace"));
    let address: std::net::SocketAddr = std::env::var("FCODE_SANDBOX_ADDRESS")
        .expect("address")
        .parse()
        .expect("parse address");
    let mut policy = SandboxPolicy::workspace(&workspace);
    policy.allow_network = false;
    apply(&policy).expect("landlock sandbox");
    match std::net::TcpStream::connect(address) {
        Ok(_) => panic!("sandbox allowed a TCP connection with allow_network=false"),
        Err(error) => eprintln!("TCP connect denied: {error}"),
    }
}

#[cfg(target_os = "macos")]
#[test]
fn seatbelt_blocks_writes_outside_the_workspace() {
    let workspace = tempfile::tempdir().expect("workspace");
    let subdir = workspace.path().join("sub");
    std::fs::create_dir_all(&subdir).expect("subdir");
    let outside = tempfile::tempdir().expect("outside");
    let outside_file = outside.path().join("escape.txt");
    let policy = SandboxPolicy::workspace(workspace.path());
    let exe = std::env::current_exe().expect("exe");
    let mut command = fcode_tools::sandbox::seatbelt_command(
        &policy,
        &exe.to_string_lossy(),
        &[
            "--exact".to_string(),
            "child_seatbelt_probe".to_string(),
            "--nocapture".to_string(),
        ],
    )
    .expect("seatbelt command");
    let output = command
        .current_dir(&subdir)
        .env("FCODE_SEATBELT_CHILD", "1")
        .env(
            "FCODE_SANDBOX_WORKSPACE",
            std::fs::canonicalize(workspace.path()).expect("canonical workspace"),
        )
        .env(
            "FCODE_SANDBOX_CWD",
            std::fs::canonicalize(&subdir).expect("canonical cwd"),
        )
        .env("FCODE_SANDBOX_OUTSIDE", &outside_file)
        .output()
        .expect("spawn seatbelt child");
    assert!(
        output.status.success(),
        "seatbelt child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !outside_file.exists(),
        "the Seatbelt child wrote outside the workspace"
    );
    assert!(workspace.path().join("inside.txt").exists());
    assert!(subdir.join("cwd-marker.txt").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn child_seatbelt_probe() {
    if std::env::var("FCODE_SEATBELT_CHILD").as_deref() != Ok("1") {
        return;
    }
    let workspace = PathBuf::from(std::env::var("FCODE_SANDBOX_WORKSPACE").expect("workspace"));
    let expected_cwd = PathBuf::from(std::env::var("FCODE_SANDBOX_CWD").expect("cwd"));
    let outside = PathBuf::from(std::env::var("FCODE_SANDBOX_OUTSIDE").expect("outside"));
    assert_eq!(
        std::fs::canonicalize(std::env::current_dir().expect("current dir")).expect("canonical"),
        expected_cwd
    );
    std::fs::write(workspace.join("inside.txt"), "allowed").expect("workspace write");
    std::fs::write("cwd-marker.txt", "cwd").expect("relative cwd write");
    let temp_dir = workspace.join(".fcode-tmp");
    std::fs::create_dir_all(&temp_dir).expect("temp dir");
    std::fs::write(temp_dir.join("tmp.txt"), "temp").expect("scoped temp write");
    use std::io::Write as _;
    let mut null = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("/dev/null open");
    null.write_all(b"probe").expect("/dev/null write");
    match std::fs::write(&outside, "escape") {
        Ok(()) => panic!("Seatbelt allowed an outside write to {}", outside.display()),
        Err(error) => eprintln!("outside write denied: {error}"),
    }
}

#[cfg(target_os = "windows")]
#[test]
fn appcontainer_blocks_writes_outside_the_workspace() {
    let workspace = tempfile::tempdir().expect("workspace");
    let subdir = workspace.path().join("sub");
    std::fs::create_dir_all(&subdir).expect("subdir");
    let outside = tempfile::tempdir().expect("outside");
    let outside_file = outside.path().join("escape.txt");
    let policy = SandboxPolicy::workspace(workspace.path());
    let exe = std::env::current_exe().expect("exe");
    let exit = fcode_tools::sandbox::run_windows_sandboxed(
        &policy,
        &exe.to_string_lossy(),
        &[
            "--exact".to_string(),
            "child_appcontainer_probe".to_string(),
            "--nocapture".to_string(),
        ],
        &subdir,
        &[
            ("FCODE_APPCONTAINER_CHILD", "1".to_string()),
            (
                "FCODE_SANDBOX_WORKSPACE",
                clean_windows_path(
                    &std::fs::canonicalize(workspace.path()).expect("canonical workspace"),
                ),
            ),
            (
                "FCODE_SANDBOX_CWD",
                clean_windows_path(&std::fs::canonicalize(&subdir).expect("canonical cwd")),
            ),
            ("FCODE_SANDBOX_OUTSIDE", clean_windows_path(&outside_file)),
        ],
    )
    .expect("appcontainer child");
    assert_eq!(exit, 0, "AppContainer child probe failed");
    assert!(
        !outside_file.exists(),
        "the AppContainer child wrote outside the workspace"
    );
    assert!(workspace.path().join("inside.txt").exists());
    assert!(subdir.join("cwd-marker.txt").exists());
}

#[cfg(target_os = "windows")]
#[test]
fn child_appcontainer_probe() {
    if std::env::var("FCODE_APPCONTAINER_CHILD").as_deref() != Ok("1") {
        return;
    }
    let workspace = PathBuf::from(std::env::var("FCODE_SANDBOX_WORKSPACE").expect("workspace"));
    let expected_cwd = PathBuf::from(std::env::var("FCODE_SANDBOX_CWD").expect("cwd"));
    let outside = PathBuf::from(std::env::var("FCODE_SANDBOX_OUTSIDE").expect("outside"));
    // AppContainer tokens cannot call the mount-manager-backed canonicalize
    // API on Windows, so compare the resolved paths directly instead.
    let current = std::env::current_dir().expect("current dir");
    let current_text = current.to_string_lossy();
    let current_clean = current_text
        .strip_prefix("\\\\?\\")
        .unwrap_or(&current_text);
    let expected_text = expected_cwd.to_string_lossy();
    assert_eq!(
        current_clean.to_ascii_lowercase(),
        expected_text.to_ascii_lowercase()
    );
    std::fs::write(workspace.join("inside.txt"), "allowed").expect("workspace write");
    std::fs::write("cwd-marker.txt", "cwd").expect("relative cwd write");
    let temp_dir = workspace.join(".fcode-tmp");
    std::fs::create_dir_all(&temp_dir).expect("temp dir");
    std::fs::write(temp_dir.join("tmp.txt"), "temp").expect("temp write");
    let mut nul = std::fs::OpenOptions::new()
        .write(true)
        .open("NUL")
        .expect("AppContainer NUL device open");
    use std::io::Write as _;
    nul.write_all(b"probe").expect("AppContainer NUL write");
    match std::fs::write(&outside, "escape") {
        Ok(()) => panic!(
            "AppContainer allowed an outside write to {}",
            outside.display()
        ),
        Err(error) => eprintln!("outside write denied: {error}"),
    }
}
