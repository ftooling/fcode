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
//! AppContainer child-process launcher used by the shell sandbox. On Unix,
//! [`kill_process_group`] is the shared safe wrapper around the kernel
//! process-group `kill` syscall.

pub mod appcontainer;

#[cfg(unix)]
mod process_group;

#[cfg(unix)]
pub use process_group::kill_process_group;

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
