// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Safe Windows Job Object wrapper with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
//!
//! External MCP servers and plugin commands may spawn grandchildren (for
//! example `npx` -> `node`). Assigning the child to a job object held for the
//! child lifetime means closing or dropping the handle terminates the whole
//! tree, matching Unix process-group teardown. The crate is a no-op on
//! non-Windows hosts and isolates the audited Win32 FFI from crates that
//! forbid unsafe code. The `appcontainer` module provides the workspace
//! AppContainer child-process launcher used by the shell sandbox, and
//! [`clear_standard_handle_inheritance`] stops Windows child processes from
//! inheriting the caller's standard handles. On Unix,
//! [`kill_process_group`] is the shared safe wrapper around the kernel
//! process-group `kill` syscall.

pub mod appcontainer;
mod process;
pub mod sandbox_spec;

pub use process::{process_exists, terminate_process};

#[cfg(unix)]
mod process_group;

#[cfg(unix)]
pub use process_group::kill_process_group;

/// Take the inherit flag off this process's own three standard handles.
///
/// On Windows, `std::process::Command` creates children with handle
/// inheritance enabled so they can receive their stdio handles. Any
/// inheritable handle in this process, including its own stdin, stdout and
/// stderr, would therefore also reach every child. Clearing
/// `HANDLE_FLAG_INHERIT` on those three handles right before spawning a
/// detached child keeps unrelated handles such as a caller's pipeline write
/// end out of the child (issue #112).
///
/// This is safe for `std::process::Command` children that need a standard
/// handle: the standard library converts every `Stdio` configuration to a
/// fresh inheritable handle for the child (`Stdio::Inherit` duplicates the
/// current standard handle with inheritance, `Stdio::Null` opens the NUL
/// device with inheritance, and pipes and explicit handles are duplicated
/// or created inheritable too), so they do not depend on the parent's own
/// handle already carrying the inherit flag. Checked against the Windows
/// implementation of `Stdio::to_handle` in the Rust standard library.
///
/// This is a no-op on non-Windows hosts.
///
/// # Errors
///
/// Returns the last OS error when `SetHandleInformation` fails for a live
/// standard handle. `ERROR_INVALID_HANDLE` on a stale, already closed handle
/// means there is nothing to clear and is not an error.
pub fn clear_standard_handle_inheritance() -> std::io::Result<()> {
    platform_inheritance::clear_standard_handle_inheritance()
}

#[cfg(windows)]
mod platform_inheritance {
    use std::io;

    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    pub(super) fn clear_standard_handle_inheritance() -> io::Result<()> {
        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: GetStdHandle is side-effect free for these constants
            // and does not transfer ownership of the handle.
            let handle = unsafe { GetStdHandle(id) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                continue;
            }
            // SAFETY: the handle is one of this process's own standard
            // handles; only its inherit flag changes and ownership stays
            // with the process.
            let cleared = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
            if cleared == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_INVALID_HANDLE as i32) {
                    // A stale handle is already closed and cannot be inherited.
                    continue;
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform_inheritance {
    use std::io;

    pub(super) fn clear_standard_handle_inheritance() -> io::Result<()> {
        Ok(())
    }
}

/// A Windows Job Object configured to kill all assigned processes when the
/// last handle closes.
#[cfg(windows)]
pub struct JobObject {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

/// Placeholder on non-Windows hosts so callers can keep a uniform import.
#[cfg(not(windows))]
pub struct JobObject;

#[cfg(windows)]
impl JobObject {
    /// Create a job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    ///
    /// # Errors
    ///
    /// Returns the last OS error when job creation or configuration fails.
    pub fn create() -> std::io::Result<Self> {
        use std::io;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        // SAFETY: null security attributes and name create an unnamed job.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: limits is a valid initialized structure of the requested info class.
        let configured = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            let error = io::Error::last_os_error();
            // SAFETY: closing our owned handle.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            return Err(error);
        }
        Ok(Self { handle })
    }

    /// Assign an already-spawned process handle to this job.
    ///
    /// # Errors
    ///
    /// Returns the last OS error when assignment fails.
    pub fn assign(&self, process: std::os::windows::io::RawHandle) -> std::io::Result<()> {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: both handles are valid for the call; the OS duplicates what it needs.
        let assigned = unsafe {
            AssignProcessToJobObject(
                self.handle,
                process as windows_sys::Win32::Foundation::HANDLE,
            )
        };
        if assigned == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Terminate every process currently assigned to the job.
    ///
    /// # Errors
    ///
    /// Returns the last OS error when termination fails.
    pub fn terminate(&self) -> std::io::Result<()> {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: handle is owned and valid for the lifetime of self.
        let terminated = unsafe { TerminateJobObject(self.handle, 1) };
        if terminated == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Assign a process that was created with `CREATE_SUSPENDED` to this
    /// job, then resume it.
    ///
    /// The suspended process cannot run or create descendants before it
    /// belongs to the job, closing the race where a child spawned in the
    /// gap between spawn and assignment would escape teardown. On failure
    /// the caller still owns the process and must terminate it.
    ///
    /// # Errors
    ///
    /// Returns the OS error when job assignment or resume fails.
    pub fn assign_and_resume(
        &self,
        process: std::os::windows::io::RawHandle,
    ) -> std::io::Result<()> {
        self.assign(process)?;
        resume_process(process)
    }

    /// Spawn a suspended command, assign it to this job, then resume it.
    ///
    /// The child starts with `CREATE_NO_WINDOW | CREATE_SUSPENDED`, so it
    /// cannot run or create descendants before it belongs to the job. On
    /// failure the suspended or spawned child is terminated before returning.
    ///
    /// # Errors
    ///
    /// Returns the OS error when process creation, job assignment, or resume
    /// fails.
    pub fn spawn_suspended(
        &self,
        command: &mut std::process::Command,
    ) -> std::io::Result<std::process::Child> {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        if let Err(error) = self.assign_and_resume(child.as_raw_handle()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(child)
    }
}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtResumeProcess(process_handle: windows_sys::Win32::Foundation::HANDLE) -> i32;
}

/// Resumes every thread of a process created with `CREATE_SUSPENDED`.
///
/// `ResumeThread` needs the initial-thread handle, which `std` and `tokio`
/// process handles do not expose, so this uses `ntdll!NtResumeProcess` on
/// the process handle instead. A failure is surfaced, never ignored: the
/// caller kills the still-suspended child.
#[cfg(windows)]
fn resume_process(process: std::os::windows::io::RawHandle) -> std::io::Result<()> {
    // SAFETY: the handle is a live process handle owned by the child.
    let status = unsafe { NtResumeProcess(process as windows_sys::Win32::Foundation::HANDLE) };
    if status < 0 {
        return Err(std::io::Error::other(format!(
            "NtResumeProcess failed with status 0x{:08x}",
            status as u32
        )));
    }
    Ok(())
}

// SAFETY: JobObject owns a single kernel handle. Win32 job assignment and
// termination APIs accept the handle from any thread, and the handle is closed
// exactly once when the owning value is dropped.
#[cfg(windows)]
unsafe impl Send for JobObject {}

// SAFETY: shared access (&self) only performs thread-safe kernel calls on the
// owned handle; mutation is limited to Drop, which requires exclusive ownership.
#[cfg(windows)]
unsafe impl Sync for JobObject {}

#[cfg(windows)]
impl Drop for JobObject {
    fn drop(&mut self) {
        // SAFETY: handle is owned by this value and closed exactly once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
impl JobObject {
    /// Create a no-op placeholder on non-Windows hosts.
    ///
    /// # Errors
    ///
    /// Never returns an error on non-Windows hosts.
    pub fn create() -> std::io::Result<Self> {
        Ok(Self)
    }
}

/// Create an NTFS directory junction at `link` pointing at `target`.
///
/// `link` must not already exist as a path entry; this function creates the
/// empty directory that becomes the reparse point. On failure after directory
/// creation, the empty directory is removed.
///
/// # Errors
///
/// Returns an OS error when path canonicalization, directory creation, handle
/// creation, or the reparse-point `DeviceIoControl` call fails.
#[cfg(windows)]
pub fn create_directory_junction(
    link: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;

    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    fn to_wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn plain_windows_path(raw: &str) -> String {
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            if let Some(unc) = rest.strip_prefix(r"UNC\") {
                format!(r"\\{unc}")
            } else {
                rest.to_string()
            }
        } else {
            raw.to_string()
        }
    }

    let canonical_target = std::fs::canonicalize(target)?;
    let plain = plain_windows_path(&canonical_target.to_string_lossy());
    let substitute_name = if let Some(unc) = plain.strip_prefix(r"\\") {
        format!(r"\??\UNC\{}", &unc[2..])
    } else {
        format!(r"\??\{plain}")
    };
    let print_name = plain;

    let substitute: Vec<u16> = OsStr::new(&substitute_name).encode_wide().collect();
    let print: Vec<u16> = OsStr::new(&print_name).encode_wide().collect();
    let substitute_name_length = u16::try_from(substitute.len() * 2).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "junction target path is too long",
        )
    })?;
    let print_name_length = u16::try_from(print.len() * 2).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "junction target path is too long",
        )
    })?;

    let reparse_data_length = 8u16
        .checked_add(substitute_name_length)
        .and_then(|value| value.checked_add(2))
        .and_then(|value| value.checked_add(print_name_length))
        .and_then(|value| value.checked_add(2))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "junction target path is too long",
            )
        })?;
    let total_len = 8usize + usize::from(reparse_data_length);
    let mut buffer = vec![0u8; total_len];
    buffer[0..4].copy_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer[4..6].copy_from_slice(&reparse_data_length.to_le_bytes());
    // Reserved u16 at 6..8 stays zero.
    // SubstituteNameOffset
    buffer[8..10].copy_from_slice(&0u16.to_le_bytes());
    buffer[10..12].copy_from_slice(&substitute_name_length.to_le_bytes());
    let print_name_offset = substitute_name_length.checked_add(2).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "junction target path is too long",
        )
    })?;
    buffer[12..14].copy_from_slice(&print_name_offset.to_le_bytes());
    buffer[14..16].copy_from_slice(&print_name_length.to_le_bytes());

    let mut cursor = 16usize;
    for value in &substitute {
        buffer[cursor..cursor + 2].copy_from_slice(&value.to_le_bytes());
        cursor += 2;
    }
    cursor += 2; // NUL terminator for substitute name
    for value in &print {
        buffer[cursor..cursor + 2].copy_from_slice(&value.to_le_bytes());
        cursor += 2;
    }
    // trailing NUL for print name already zeroed

    std::fs::create_dir(link)?;
    let link_wide = to_wide(link.as_os_str());
    // SAFETY: link_wide is a NUL-terminated UTF-16 path and the returned
    // handle is closed exactly once on every path below.
    let handle = unsafe {
        CreateFileW(
            link_wide.as_ptr(),
            FILE_GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = std::io::Error::last_os_error();
        let _ = std::fs::remove_dir(link);
        return Err(error);
    }

    let mut bytes_returned = 0u32;
    // SAFETY: handle is a valid open directory handle, buffer points to a live
    // reparse payload of total_len bytes, and bytes_returned is writable.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            u32::try_from(total_len).map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "junction target path is too long",
                )
            })?,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
        )
    };
    // SAFETY: handle is owned by this scope and closed exactly once.
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        let _ = std::fs::remove_dir(link);
        return Err(error);
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    const LAUNCHER_ENV: &str = "FCODE_WINJOB_LAUNCHER_CHILD";
    const WORKER_ENV: &str = "FCODE_WINJOB_WORKER_CHILD";
    const PID_FILE_ENV: &str = "FCODE_WINJOB_WORKER_PID_FILE";

    fn process_alive(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess only queries the identified process.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        // SAFETY: handle is owned and code is a valid out pointer.
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
        // SAFETY: handle was opened above and is closed once here.
        unsafe {
            CloseHandle(handle);
        }
        ok != 0 && code == STILL_ACTIVE as u32
    }

    #[test]
    fn spawn_suspended_assigns_launcher_and_worker_to_job() {
        let pid_file = std::env::temp_dir().join(format!(
            "fcode-winjob-{}-{}.pid",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        let job = JobObject::create().expect("job");
        let mut command = Command::new(std::env::current_exe().expect("current exe"));
        command
            .args(["--exact", "tests::launcher_child", "--nocapture"])
            .env(LAUNCHER_ENV, "1")
            .env(PID_FILE_ENV, &pid_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut launcher = job.spawn_suspended(&mut command).expect("spawn launcher");
        let deadline = Instant::now() + Duration::from_secs(10);
        let worker_pid: u32 = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "launcher never wrote worker pid");
            std::thread::sleep(Duration::from_millis(25));
        };
        assert_ne!(worker_pid, launcher.id());
        assert!(process_alive(worker_pid), "worker should be running");
        let _ = launcher.wait();
        job.terminate().expect("terminate job");
        let deadline = Instant::now() + Duration::from_secs(5);
        while process_alive(worker_pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            !process_alive(worker_pid),
            "worker started by launcher escaped the job"
        );
        let _ = std::fs::remove_file(&pid_file);
    }

    #[test]
    fn launcher_child() {
        if std::env::var(LAUNCHER_ENV).as_deref() != Ok("1") {
            return;
        }
        let pid_file = std::env::var(PID_FILE_ENV).expect("pid file env");
        let worker = Command::new(std::env::current_exe().expect("current exe"))
            .args(["--exact", "tests::worker_child", "--nocapture"])
            .env(WORKER_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn worker");
        std::fs::write(&pid_file, worker.id().to_string()).expect("write worker pid");
        // The launcher exits immediately, leaving the worker running: the
        // test proves the job terminates a descendant that outlives the
        // assigned process. The child handle is deliberately leaked instead
        // of waited on, because waiting here would defeat the scenario.
        std::mem::forget(worker);
    }

    #[test]
    fn worker_child() {
        if std::env::var(WORKER_ENV).as_deref() != Ok("1") {
            return;
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}
