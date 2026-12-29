// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-process stop and liveness helpers, never a process group.

use std::io;

/// Force-stop exactly the process with `pid`, never a process group.
///
/// Pid 0 and 1 are refused; on Unix values that do not fit a positive
/// `pid_t` are refused as well. A process that is already gone counts as
/// success. This is the safe way for tests and tooling to stop one daemon
/// by its recorded pid without ever touching another process.
///
/// # Errors
///
/// Returns an error for a refused pid or any failure from the OS.
pub fn terminate_process(pid: u32) -> io::Result<()> {
    platform::terminate(pid)
}

/// Whether `pid` still identifies a live process. Pids 0 and 1 report
/// `false` so callers can never probe the init process by accident.
#[must_use]
pub fn process_exists(pid: u32) -> bool {
    platform::exists(pid)
}

#[cfg(windows)]
mod platform {
    use std::io;

    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess,
    };

    pub(super) fn terminate(pid: u32) -> io::Result<()> {
        if pid <= 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing unsafe process id {pid}"),
            ));
        }
        // SAFETY: OpenProcess only opens the identified process.
        let handle = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            // ERROR_INVALID_PARAMETER (87) is returned for a pid that
            // never existed; anything else for a dead pid surfaces too.
            if error.raw_os_error() == Some(87) {
                // ERROR_INVALID_PARAMETER: no such process.
                return Ok(());
            }
            // Any other failure (for example access denied on a process
            // we cannot open) is only tolerable when the process has
            // already exited; otherwise report the OS error.
            if !exists(pid) {
                return Ok(());
            }
            return Err(error);
        }
        // SAFETY: handle is a valid process handle owned here.
        let terminated = unsafe { TerminateProcess(handle, 1) };
        let error = io::Error::last_os_error();
        // SAFETY: closing the handle owned above.
        unsafe {
            CloseHandle(handle);
        }
        if terminated == 0 {
            if !exists(pid) {
                return Ok(());
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn exists(pid: u32) -> bool {
        if pid <= 1 {
            return false;
        }
        // SAFETY: OpenProcess only queries the identified process.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            // ERROR_INVALID_PARAMETER (87) means no such process. Any other
            // failure, such as access denied on a live process, cannot prove
            // the process exited, so treat it as still present.
            return error.raw_os_error() != Some(87);
        }
        let mut code = 0u32;
        // SAFETY: handle is owned above and code is a valid out pointer.
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
        // SAFETY: closing the handle owned above.
        unsafe {
            CloseHandle(handle);
        }
        if ok == 0 {
            // A failed exit-code query cannot prove the process exited, so
            // treat it as still present.
            return true;
        }
        code == STILL_ACTIVE as u32
    }
}

#[cfg(unix)]
mod platform {
    use std::io;

    pub(super) fn terminate(pid: u32) -> io::Result<()> {
        use rustix::process::{Pid, Signal, kill_process};

        let raw = i32::try_from(pid)
            .ok()
            .filter(|raw| *raw > 1)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("refusing unsafe process id {pid}"),
                )
            })?;
        let pid = Pid::from_raw(raw).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing unsafe process id {pid}"),
            )
        })?;
        // The kernel `kill` syscall for one process, never the external
        // `kill` program and never a process group.
        match kill_process(pid, Signal::KILL) {
            Ok(()) => Ok(()),
            Err(errno) if errno == rustix::io::Errno::SRCH => Ok(()),
            Err(errno) => Err(io::Error::from(errno)),
        }
    }

    pub(super) fn exists(pid: u32) -> bool {
        use rustix::process::{Pid, WaitOptions, waitpid};

        let Some(raw) = i32::try_from(pid).ok().filter(|raw| *raw > 1) else {
            return false;
        };
        let Some(pid) = Pid::from_raw(raw) else {
            return false;
        };
        // A direct child that was stopped would otherwise linger as an
        // unreaped zombie and `kill(pid, 0)` would keep reporting it as
        // alive. WNOHANG never blocks and reaps exactly our own zombie.
        match waitpid(Some(pid), WaitOptions::NOHANG) {
            Ok(Some(_)) => false,
            Ok(None) => true,
            // Not our child: probe with signal 0 and treat a zombie
            // (awaiting reaping by the reaper it was reparented to)
            // as gone.
            Err(rustix::io::Errno::CHILD) => signalled_alive(pid) && !zombie(raw),
            Err(error) => {
                // EPERM means the process exists but belongs to another
                // user; anything else is reported as not alive.
                matches!(error, rustix::io::Errno::PERM)
            }
        }
    }

    fn signalled_alive(pid: rustix::process::Pid) -> bool {
        match rustix::process::test_kill_process(pid) {
            Ok(()) => true,
            Err(error) => error == rustix::io::Errno::PERM,
        }
    }

    /// Whether the process is a zombie. Only Linux exposes this without
    /// extra dependencies; elsewhere a reparented zombie is assumed to be
    /// reaped promptly by the system init.
    #[cfg(target_os = "linux")]
    fn zombie(pid: i32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some(tail) = stat.rsplit_once(')') else {
            return false;
        };
        tail.1.trim_start().starts_with('Z')
    }

    #[cfg(not(target_os = "linux"))]
    fn zombie(_pid: i32) -> bool {
        false
    }
}

#[cfg(not(any(unix, windows)))]
mod platform {
    use std::io;

    pub(super) fn terminate(pid: u32) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("cannot stop process {pid} on this platform"),
        ))
    }

    pub(super) fn exists(_pid: u32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{process_exists, terminate_process};

    #[test]
    fn terminate_refuses_pids_zero_and_one() {
        for pid in [0, 1] {
            let error = terminate_process(pid).expect_err("unsafe pid must be refused");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert!(!process_exists(pid));
        }
    }
}
