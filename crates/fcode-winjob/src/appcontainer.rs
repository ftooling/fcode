// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Windows AppContainer workspace sandbox launcher.
//!
//! Creates (or reuses) a per-workspace AppContainer profile, grants the
//! workspace and scoped temp directory write access plus read/execute access
//! to the program and selected toolchain roots, then launches the child with
//! `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` inside a kill-on-close Job
//! Object. Network capability is granted only when requested.

use std::io;
use std::path::{Path, PathBuf};

/// Parameters for one AppContainer sandbox launch.
pub struct SandboxRequest<'a> {
    /// Program name or path to launch.
    pub program: &'a str,
    /// Program arguments.
    pub args: &'a [String],
    /// Workspace root that receives write access.
    pub workspace: &'a Path,
    /// Current working directory inside the workspace.
    pub cwd: &'a Path,
    /// Scoped temp directory that receives write access.
    pub temp_dir: &'a Path,
    /// Read-only toolchain/system roots to grant read/execute access.
    pub read_only: &'a [PathBuf],
    /// Whether to grant the `internetClient` capability.
    pub allow_network: bool,
    /// Extra environment variables for the child.
    pub extra_env: &'a [(&'a str, String)],
}

/// Run a program inside a Windows AppContainer scoped to `workspace`.
///
/// Returns the child exit code. On non-Windows hosts this fails with
/// `Unsupported`.
///
/// # Errors
///
/// Returns the OS error when profile creation, ACL updates, or process
/// creation fail.
#[cfg(windows)]
pub fn run(request: SandboxRequest<'_>) -> io::Result<i32> {
    imp::run(request)
}

/// Non-Windows placeholder for the AppContainer launcher.
///
/// # Errors
///
/// Always returns `Unsupported` outside Windows.
#[cfg(not(windows))]
pub fn run(_request: SandboxRequest<'_>) -> io::Result<i32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows AppContainer is only available on Windows",
    ))
}

#[cfg(windows)]
mod imp {
    use std::collections::BTreeMap;
    use std::io;
    use std::path::{Path, PathBuf};

    use crate::JobObject;
    use sha2::{Digest, Sha256};
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        NtOpenDirectoryObject, NtOpenSymbolicLinkObject, NtSetSecurityObject,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, OBJ_CASE_INSENSITIVE,
        UNICODE_STRING, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::{
        EXPLICIT_ACCESS_W, GRANT_ACCESS, GetExplicitEntriesFromAclW, GetNamedSecurityInfoW,
        GetSecurityInfo, SE_FILE_OBJECT, SE_KERNEL_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW,
        TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    };
    use windows_sys::Win32::Security::Isolation::{
        CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, EqualSid, FreeSid, GetSecurityDescriptorControl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_AUTO_INHERITED,
        SE_DACL_PROTECTED, SECURITY_CAPABILITIES, SECURITY_DESCRIPTOR_CONTROL, SID_AND_ATTRIBUTES,
        SUB_CONTAINERS_AND_OBJECTS_INHERIT, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Security::{
        InitializeSecurityDescriptor, MakeSelfRelativeSD, SECURITY_DESCRIPTOR, SetFileSecurityW,
        SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_TRAVERSE, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateMutexW,
        CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
        GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ReleaseMutex,
        ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
        WaitForSingleObject,
    };

    const SE_GROUP_ENABLED_ATTRIBUTE: u32 = 0x0000_0004;
    const INTERNET_CLIENT_CAPABILITY: &str = "S-1-15-3-1";
    const DACL_MUTEX_NAME: &str = r"Local\fcode-appcontainer-dacl";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Cross-process guard serializing read-merge-write DACL updates across
    /// concurrent sandbox helper processes.
    struct DaclUpdateGuard {
        handle: HANDLE,
    }

    impl DaclUpdateGuard {
        fn acquire() -> io::Result<Self> {
            let name = wide(DACL_MUTEX_NAME);
            // SAFETY: null security attributes and a NUL-terminated name.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: handle is a valid mutex handle created above.
            let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                let error = io::Error::last_os_error();
                // SAFETY: handle is owned and no longer needed after failed wait.
                unsafe {
                    CloseHandle(handle);
                }
                return Err(error);
            }
            Ok(Self { handle })
        }
    }

    impl Drop for DaclUpdateGuard {
        fn drop(&mut self) {
            // SAFETY: handle is owned and locked by this guard.
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }

    fn clean_path(path: &Path) -> String {
        let text = path.to_string_lossy().into_owned();
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
    }

    struct OwnedSid(PSID);

    impl Drop for OwnedSid {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: SID was allocated by CreateAppContainerProfile/Derive.
                unsafe {
                    FreeSid(self.0);
                }
            }
        }
    }

    struct OwnedCapabilitySid(PSID);

    impl Drop for OwnedCapabilitySid {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: SID was allocated by ConvertStringSidToSidW (LocalAlloc).
                unsafe {
                    LocalFree(self.0 as HLOCAL);
                }
            }
        }
    }

    fn create_or_derive_profile(name: &str) -> io::Result<OwnedSid> {
        let name_w = wide(name);
        let display = wide("fcode sandbox");
        let description = wide("fcode workspace AppContainer sandbox");
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: valid UTF-16 strings, zero capabilities, valid out pointer.
        let hr = unsafe {
            CreateAppContainerProfile(
                name_w.as_ptr(),
                display.as_ptr(),
                description.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };
        if hr >= 0 && !sid.is_null() {
            return Ok(OwnedSid(sid));
        }
        let mut derived: PSID = std::ptr::null_mut();
        // SAFETY: valid name and out pointer.
        let derived_hr =
            unsafe { DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &mut derived) };
        if derived_hr >= 0 && !derived.is_null() {
            return Ok(OwnedSid(derived));
        }
        Err(io::Error::other(format!(
            "AppContainer profile setup failed (0x{:08x} / 0x{:08x})",
            hr as u32, derived_hr as u32
        )))
    }

    #[derive(Debug, Clone, Copy)]
    struct DaclControl {
        protected: bool,
        auto_inherited: bool,
    }

    impl DaclControl {
        fn read(descriptor: PSECURITY_DESCRIPTOR) -> Option<Self> {
            if descriptor.is_null() {
                return None;
            }
            let mut control: SECURITY_DESCRIPTOR_CONTROL = 0;
            let mut revision = 0u32;
            // SAFETY: descriptor is a valid security descriptor and out pointers are valid.
            let ok =
                unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) };
            if ok == 0 {
                return None;
            }
            Some(Self {
                protected: control & SE_DACL_PROTECTED != 0,
                auto_inherited: control & SE_DACL_AUTO_INHERITED != 0,
            })
        }

        fn security_information(self) -> u32 {
            DACL_SECURITY_INFORMATION
                | if self.protected {
                    PROTECTED_DACL_SECURITY_INFORMATION
                } else {
                    UNPROTECTED_DACL_SECURITY_INFORMATION
                }
        }

        fn apply_to_descriptor(self, descriptor: &mut SECURITY_DESCRIPTOR) -> bool {
            let bits = (if self.protected { SE_DACL_PROTECTED } else { 0 })
                | (if self.auto_inherited {
                    SE_DACL_AUTO_INHERITED
                } else {
                    0
                });
            if bits == 0 {
                return true;
            }
            // SAFETY: descriptor is valid and initialized; setting only bits
            // that were observed on the original descriptor preserves them.
            let ok = unsafe {
                SetSecurityDescriptorControl(
                    std::ptr::from_mut(descriptor).cast::<std::ffi::c_void>(),
                    bits,
                    bits,
                )
            };
            ok != 0
        }
    }

    /// Whether `dacl` already grants at least `permissions` to `sid`.
    ///
    /// Checking the existing explicit ACEs keeps repeated sandbox launches
    /// deterministic and prevents unbounded duplicate ACE growth.
    fn dacl_has_grant(dacl: *const ACL, sid: PSID, permissions: u32) -> bool {
        if dacl.is_null() || sid.is_null() {
            return false;
        }
        let mut count = 0u32;
        let mut entries: *mut EXPLICIT_ACCESS_W = std::ptr::null_mut();
        // SAFETY: dacl is a valid ACL and the returned buffer is freed below.
        let error = unsafe { GetExplicitEntriesFromAclW(dacl, &mut count, &mut entries) };
        if error != 0 || entries.is_null() {
            return false;
        }
        let mut found = false;
        for index in 0..count {
            // SAFETY: index is bounded by the entry count returned with the buffer.
            let entry = unsafe { &*entries.add(index as usize) };
            if entry.grfAccessMode == GRANT_ACCESS
                && entry.Trustee.TrusteeForm == TRUSTEE_IS_SID
                && !entry.Trustee.ptstrName.is_null()
                && (entry.grfAccessPermissions & permissions) == permissions
            {
                // SAFETY: both pointers reference valid SID values.
                let equal =
                    unsafe { EqualSid(entry.Trustee.ptstrName.cast::<std::ffi::c_void>(), sid) };
                if equal != 0 {
                    found = true;
                    break;
                }
            }
        }
        // SAFETY: entries was allocated by GetExplicitEntriesFromAclW.
        unsafe {
            LocalFree(entries.cast::<std::ffi::c_void>());
        }
        found
    }

    fn self_relative_dacl_descriptor(new_dacl: *mut ACL, control: DaclControl) -> Option<Vec<u8>> {
        // SAFETY: absolute security descriptor is plain old Win32 storage.
        let mut absolute: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let initialized = unsafe {
            InitializeSecurityDescriptor(
                std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                1,
            )
        };
        if initialized == 0 {
            return None;
        }
        // SAFETY: absolute descriptor is initialized and new_dacl is valid.
        let dacl_set = unsafe {
            SetSecurityDescriptorDacl(
                std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                1,
                new_dacl,
                0,
            )
        };
        if dacl_set == 0 || !control.apply_to_descriptor(&mut absolute) {
            return None;
        }
        let mut relative_len = 0u32;
        // SAFETY: sizing call with null pointer is expected to report the size.
        unsafe {
            MakeSelfRelativeSD(
                std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                std::ptr::null_mut(),
                &mut relative_len,
            );
        }
        if relative_len == 0 {
            return None;
        }
        let mut relative = vec![0u8; relative_len as usize];
        // SAFETY: buffer is sized by the previous MakeSelfRelativeSD call.
        let converted = unsafe {
            MakeSelfRelativeSD(
                std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                &mut relative_len,
            )
        };
        (converted != 0).then_some(relative)
    }

    fn grant_access(
        path: &Path,
        sid: PSID,
        permissions: u32,
        inheritance: u32,
        required: bool,
    ) -> io::Result<()> {
        let _guard = match DaclUpdateGuard::acquire() {
            Ok(guard) => guard,
            Err(error) if required => return Err(error),
            Err(_) => return Ok(()),
        };
        let path_w = wide(&clean_path(path));
        let mut old_dacl: *mut ACL = std::ptr::null_mut();
        let mut security_descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid path and out pointers; returned descriptor freed below.
        let error = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut old_dacl,
                std::ptr::null_mut(),
                &mut security_descriptor,
            )
        };
        if error != 0 {
            return if required {
                Err(io::Error::other(format!(
                    "GetNamedSecurityInfoW {} failed: {error}",
                    path.display()
                )))
            } else {
                Ok(())
            };
        }
        let result = if old_dacl.is_null() {
            // A NULL DACL grants full access (a present NULL DACL is distinct
            // from an allocated empty ACL). Never merge against null: doing so
            // would replace full access with a restrictive single-SID ACL.
            Ok(())
        } else if let Some(control) = DaclControl::read(security_descriptor) {
            // SAFETY: EXPLICIT_ACCESS_W is a plain-old-data Win32 struct.
            let mut entry: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
            entry.grfAccessPermissions = permissions;
            entry.grfAccessMode = GRANT_ACCESS;
            entry.grfInheritance = inheritance;
            entry.Trustee.TrusteeForm = TRUSTEE_IS_SID;
            entry.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
            entry.Trustee.ptstrName = sid.cast::<u16>();
            let mut new_dacl: *mut ACL = std::ptr::null_mut();
            // SAFETY: one valid entry, existing DACL may be null, out pointer valid.
            let merge = unsafe { SetEntriesInAclW(1, &entry, old_dacl, &mut new_dacl) };
            let result = if merge == 0 {
                // SAFETY: valid path and new DACL; owner/group/SACL omitted.
                let set_error = unsafe {
                    SetNamedSecurityInfoW(
                        path_w.as_ptr(),
                        SE_FILE_OBJECT,
                        control.security_information(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        new_dacl,
                        std::ptr::null(),
                    )
                };
                if set_error == 0 || !required {
                    Ok(())
                } else {
                    Err(io::Error::other(format!(
                        "SetNamedSecurityInfoW {} failed: {set_error}",
                        path.display()
                    )))
                }
            } else if required {
                Err(io::Error::other(format!(
                    "SetEntriesInAclW {} failed: {merge}",
                    path.display()
                )))
            } else {
                Ok(())
            };
            // SAFETY: pointer allocated by SetEntriesInAclW.
            unsafe {
                if !new_dacl.is_null() {
                    LocalFree(new_dacl as HLOCAL);
                }
            }
            result
        } else if required {
            Err(io::Error::other(format!(
                "GetSecurityDescriptorControl {} failed",
                path.display()
            )))
        } else {
            Ok(())
        };
        // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
        unsafe {
            if !security_descriptor.is_null() {
                LocalFree(security_descriptor as HLOCAL);
            }
        }
        result
    }

    /// Set one ACE on an already-open kernel/device handle without Win32
    /// inheritance propagation.
    fn set_handle_dacl(handle: HANDLE, object_type: i32, sid: PSID, permissions: u32) -> bool {
        let Ok(_guard) = DaclUpdateGuard::acquire() else {
            return false;
        };
        let mut old_dacl: *mut ACL = std::ptr::null_mut();
        let mut security_descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid handle and out pointers; descriptor freed below.
        let error = unsafe {
            GetSecurityInfo(
                handle,
                object_type,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut old_dacl,
                std::ptr::null_mut(),
                &mut security_descriptor,
            )
        };
        if error != 0 {
            return false;
        }
        let Some(control) = DaclControl::read(security_descriptor) else {
            // SAFETY: descriptor allocated by GetSecurityInfo.
            unsafe {
                if !security_descriptor.is_null() {
                    LocalFree(security_descriptor as HLOCAL);
                }
            }
            return false;
        };
        let applied = if old_dacl.is_null() || dacl_has_grant(old_dacl, sid, permissions) {
            // NULL DACLs already grant full access; preserve them intact.
            true
        } else {
            // SAFETY: EXPLICIT_ACCESS_W is a plain-old-data Win32 struct.
            let mut entry: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
            entry.grfAccessPermissions = permissions;
            entry.grfAccessMode = GRANT_ACCESS;
            entry.grfInheritance = 0;
            entry.Trustee.TrusteeForm = TRUSTEE_IS_SID;
            entry.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
            entry.Trustee.ptstrName = sid.cast::<u16>();
            let mut new_dacl: *mut ACL = std::ptr::null_mut();
            // SAFETY: one valid entry and valid old DACL/out pointer.
            let merge = unsafe { SetEntriesInAclW(1, &entry, old_dacl, &mut new_dacl) };
            let mut result = false;
            if merge == 0 && !new_dacl.is_null() {
                if let Some(mut relative) = self_relative_dacl_descriptor(new_dacl, control) {
                    // SAFETY: valid handle and self-relative security descriptor.
                    let status = unsafe {
                        NtSetSecurityObject(
                            handle,
                            control.security_information(),
                            relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                        )
                    };
                    result = status >= 0;
                }
                // SAFETY: pointer allocated by SetEntriesInAclW.
                unsafe {
                    LocalFree(new_dacl as HLOCAL);
                }
            }
            result
        };
        // SAFETY: descriptor allocated by GetSecurityInfo.
        unsafe {
            if !security_descriptor.is_null() {
                LocalFree(security_descriptor as HLOCAL);
            }
        }
        applied
    }

    fn open_object_for_dacl(path: &str, symbolic_link: bool) -> Option<HANDLE> {
        let mut name: Vec<u16> = path.encode_utf16().collect();
        let unicode = UNICODE_STRING {
            Length: u16::try_from(name.len() * 2).ok()?,
            MaximumLength: u16::try_from((name.len() + 1) * 2).ok()?,
            Buffer: name.as_mut_ptr(),
        };
        let mut attributes: OBJECT_ATTRIBUTES = unsafe { std::mem::zeroed() };
        attributes.Length = u32::try_from(std::mem::size_of::<OBJECT_ATTRIBUTES>()).ok()?;
        attributes.ObjectName = &raw const unicode;
        attributes.Attributes = OBJ_CASE_INSENSITIVE;
        let mut handle: HANDLE = std::ptr::null_mut();
        let desired = 0x0002_0000 | 0x0004_0000; // READ_CONTROL | WRITE_DAC
        // SAFETY: valid object attributes/name buffers stay alive across call.
        let status = unsafe {
            if symbolic_link {
                NtOpenSymbolicLinkObject(&mut handle, desired, &raw const attributes)
            } else {
                NtOpenDirectoryObject(&mut handle, desired, &raw const attributes)
            }
        };
        if status >= 0 && !handle.is_null() {
            Some(handle)
        } else {
            None
        }
    }

    /// Best-effort AppContainer grants for the NT object namespace so
    /// `GetFinalPathNameByHandleW(VOLUME_NAME_DOS)` can resolve DOS paths.
    ///
    /// Some Windows builds omit AppContainer package SID access from the mount
    /// manager objects, which makes Git for Windows and other MSYS2 tools fail
    /// to read their current working directory. The ACEs below grant only
    /// read/query namespace metadata for this workspace's AppContainer SID:
    /// directory/symbolic-link query and READ_CONTROL on `\GLOBAL??` and the
    /// drive/MountPointManager links plus FILE_GENERIC_READ on the
    /// MountPointManager device. They grant no filesystem list, read, write, or
    /// traverse rights, and workspace isolation remains strictly intact: file
    /// data is still reachable only through the explicit workspace/toolchain
    /// grants in `run`. Repeated launches reuse an existing matching ACE
    /// instead of appending duplicates.
    fn grant_mount_manager_access(sid: PSID, workspace: &Path) {
        if let Some(handle) = open_object_for_dacl(r"\GLOBAL??", false) {
            let _ = set_handle_dacl(
                handle,
                SE_KERNEL_OBJECT,
                sid,
                0x0000_0001 | 0x0000_0002 | 0x0002_0000,
            );
            // SAFETY: handle opened above.
            unsafe { CloseHandle(handle) };
        }
        let mut links = vec![r"\GLOBAL??\MountPointManager".to_string()];
        // Cover the system drive and the workspace drive letter.
        if let Some(drive) = workspace.drive_letter() {
            links.push(format!(r"\GLOBAL??\{}:", drive.to_ascii_uppercase()));
        }
        if let Ok(system_drive) = std::env::var("SystemDrive") {
            let trimmed = system_drive.trim().trim_end_matches(['\\', '/']);
            if !trimmed.is_empty() {
                links.push(format!(r"\GLOBAL??\{}", trimmed.to_ascii_uppercase()));
            }
        }
        links.sort();
        links.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        for link in links {
            if let Some(handle) = open_object_for_dacl(&link, true) {
                let _ = set_handle_dacl(handle, SE_KERNEL_OBJECT, sid, 0x0000_0001 | 0x0002_0000);
                // SAFETY: handle opened above.
                unsafe { CloseHandle(handle) };
            }
        }
        let device = wide(r"\\.\MountPointManager");
        // SAFETY: path is NUL-terminated and outputs are valid handles.
        let handle = unsafe {
            CreateFileW(
                device.as_ptr(),
                READ_CONTROL | WRITE_DAC,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            let _ = set_handle_dacl(handle, SE_KERNEL_OBJECT, sid, FILE_GENERIC_READ);
            // SAFETY: handle opened above.
            unsafe { CloseHandle(handle) };
        }
    }

    trait WorkspaceDrive {
        fn drive_letter(&self) -> Option<char>;
    }

    impl WorkspaceDrive for Path {
        fn drive_letter(&self) -> Option<char> {
            let text = clean_path(self);
            let mut chars = text.chars();
            let letter = chars.next()?;
            (letter.is_ascii_alphabetic() && chars.next() == Some(':')).then_some(letter)
        }
    }

    /// Best-effort grant of NUL device access for this AppContainer SID.
    ///
    /// Some Windows builds ship a `\Device\Null` DACL without entries for
    /// AppContainer package SIDs, which makes Git for Windows and compiler
    /// subprocesses fail with `Permission denied` when they open NUL or
    /// `/dev/null`. NUL accepts no persistent data and exposes no filesystem
    /// state, so granting only this workspace's SID read/write/synchronize
    /// access affects nothing beyond discarding/null input; workspace isolation
    /// remains strictly intact because file data is still governed exclusively
    /// by the explicit workspace and toolchain ACLs. The mask omits the
    /// unnecessary `0x20` FILE_EXECUTE/FILE_TRAVERSE bit and existing matching
    /// ACEs are reused by `set_handle_dacl` rather than appended again. When
    /// the caller lacks WRITE_DAC the helper leaves host configuration untouched
    /// and the sandbox keeps its default policy.
    fn ensure_null_device_access(sid: PSID) {
        let path = wide(r"\\.\NUL");
        // SAFETY: path is NUL-terminated and outputs are valid handles.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                READ_CONTROL | WRITE_DAC,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return;
        }
        let access = FILE_GENERIC_READ | FILE_GENERIC_WRITE;
        let _ = set_handle_dacl(handle, SE_KERNEL_OBJECT, sid, access);
        // SAFETY: handle is owned and was opened above.
        unsafe { CloseHandle(handle) };
    }

    /// Add a non-inheriting ACE using the low-level `SetFileSecurityW` path so
    /// the system does not propagate unrelated inheritable ACEs across the
    /// entire ancestor subtree (which would stall on system directories).
    fn grant_access_no_propagate(path: &Path, sid: PSID, permissions: u32) -> io::Result<()> {
        let _guard = DaclUpdateGuard::acquire()?;
        let path_w = wide(&clean_path(path));
        let mut old_dacl: *mut ACL = std::ptr::null_mut();
        let mut security_descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid path and out pointers; descriptor freed below.
        let error = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut old_dacl,
                std::ptr::null_mut(),
                &mut security_descriptor,
            )
        };
        if error != 0 {
            return Err(io::Error::other(format!(
                "GetNamedSecurityInfoW {} failed: {error}",
                path.display()
            )));
        }
        let Some(control) = DaclControl::read(security_descriptor) else {
            // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
            unsafe {
                if !security_descriptor.is_null() {
                    LocalFree(security_descriptor as HLOCAL);
                }
            }
            return Err(io::Error::other(format!(
                "GetSecurityDescriptorControl {} failed",
                path.display()
            )));
        };
        let result = (|| {
            if old_dacl.is_null() || dacl_has_grant(old_dacl, sid, permissions) {
                // A NULL DACL allows full access; leave it untouched instead of
                // replacing it with a restrictive single-SID ACL.
                return Ok(());
            }
            // SAFETY: EXPLICIT_ACCESS_W is a plain-old-data Win32 struct.
            let mut entry: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
            entry.grfAccessPermissions = permissions;
            entry.grfAccessMode = GRANT_ACCESS;
            entry.grfInheritance = 0;
            entry.Trustee.TrusteeForm = TRUSTEE_IS_SID;
            entry.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
            entry.Trustee.ptstrName = sid.cast::<u16>();
            let mut new_dacl: *mut ACL = std::ptr::null_mut();
            // SAFETY: one valid entry and valid old DACL/out pointer.
            let merge = unsafe { SetEntriesInAclW(1, &entry, old_dacl, &mut new_dacl) };
            if merge != 0 || new_dacl.is_null() {
                return Err(io::Error::other(format!(
                    "SetEntriesInAclW {} failed: {merge}",
                    path.display()
                )));
            }
            let Some(mut relative) = self_relative_dacl_descriptor(new_dacl, control) else {
                // SAFETY: pointer allocated by SetEntriesInAclW.
                unsafe {
                    LocalFree(new_dacl as HLOCAL);
                }
                return Err(io::Error::other(format!(
                    "security descriptor init failed for {}",
                    path.display()
                )));
            };
            // SAFETY: relative descriptor was built from the new DACL and control bits.
            let applied = unsafe {
                SetFileSecurityW(
                    path_w.as_ptr(),
                    control.security_information(),
                    relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                )
            } != 0;
            // SAFETY: pointer allocated by SetEntriesInAclW.
            unsafe {
                LocalFree(new_dacl as HLOCAL);
            }
            if applied {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        })();
        // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
        unsafe {
            if !security_descriptor.is_null() {
                LocalFree(security_descriptor as HLOCAL);
            }
        }
        result
    }

    /// Grant minimal traverse and metadata rights on every ancestor directory.
    ///
    /// Git for Windows and other MSYS2 tools resolve the current directory
    /// through the parent chain. Granting `FILE_TRAVERSE` and
    /// `FILE_READ_ATTRIBUTES` without inheritance or list/data rights lets the
    /// AppContainer reach the granted workspace without exposing sibling
    /// contents. Failures on ancestors the user cannot modify are ignored.
    fn grant_ancestor_traverse(workspace: &Path, sid: PSID) {
        for ancestor in workspace.ancestors().skip(1) {
            if ancestor.as_os_str().is_empty() {
                continue;
            }
            let _ = grant_access_no_propagate(ancestor, sid, FILE_TRAVERSE | FILE_READ_ATTRIBUTES);
        }
    }

    fn profile_name_for_workspace(workspace: &Path) -> String {
        let normalized = clean_path(workspace).replace('\\', "/");
        #[cfg(windows)]
        let normalized = normalized.to_ascii_lowercase();
        let digest = Sha256::digest(normalized.as_bytes());
        let mut hex = String::with_capacity(24);
        for byte in digest.iter().take(12) {
            hex.push_str(&format!("{byte:02x}"));
        }
        format!("fcode-ws-{hex}")
    }

    fn resolve_program(program: &str, env: &BTreeMap<String, String>) -> io::Result<PathBuf> {
        let direct = PathBuf::from(program);
        if direct.is_absolute() || program.contains(['/', '\\']) {
            return if direct.is_file() {
                Ok(direct)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("program not found: {program}"),
                ))
            };
        }
        let path_value = env
            .get("PATH")
            .or_else(|| {
                env.iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
                    .map(|(_, value)| value)
            })
            .cloned()
            .unwrap_or_default();
        for dir in path_value.split(';').filter(|dir| !dir.trim().is_empty()) {
            for extension in ["", ".exe", ".com"] {
                let candidate = Path::new(dir.trim()).join(format!("{program}{extension}"));
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("program not found on PATH: {program}"),
        ))
    }

    fn quote_windows_arg(arg: &str) -> String {
        if arg.is_empty() {
            return "\"\"".to_string();
        }
        if !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        let mut out = String::from("\"");
        let mut backslashes = 0usize;
        for ch in arg.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    out.push_str(&"\\".repeat(backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                other => {
                    if backslashes > 0 {
                        out.push_str(&"\\".repeat(backslashes));
                        backslashes = 0;
                    }
                    out.push(other);
                }
            }
        }
        out.push_str(&"\\".repeat(backslashes * 2));
        out.push('"');
        out
    }

    fn build_environment_block(temp_dir: &Path, extra_env: &[(&str, String)]) -> Vec<u16> {
        let mut map: BTreeMap<String, String> = std::env::vars().collect();
        let temp = clean_path(temp_dir);
        map.insert("TEMP".to_string(), temp.clone());
        map.insert("TMP".to_string(), temp);
        for (key, value) in extra_env {
            map.insert((*key).to_string(), value.clone());
        }
        let mut entries: Vec<(String, String)> = map.into_iter().collect();
        entries.sort_by_key(|(key, _)| key.to_ascii_uppercase());
        let mut block = Vec::new();
        for (key, value) in entries {
            block.extend(format!("{key}={value}").encode_utf16());
            block.push(0);
        }
        block.push(0);
        block
    }

    pub(super) fn run(request: super::SandboxRequest<'_>) -> io::Result<i32> {
        let super::SandboxRequest {
            program,
            args,
            workspace,
            cwd,
            temp_dir,
            read_only,
            allow_network,
            extra_env,
        } = request;
        let workspace = std::fs::canonicalize(workspace)?;
        if !workspace.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("workspace is not a directory: {}", workspace.display()),
            ));
        }
        let cwd = std::fs::canonicalize(cwd).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot canonicalize cwd {}: {error}", cwd.display()),
            )
        })?;
        if !cwd.is_dir() || !cwd.starts_with(&workspace) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("cwd is outside the sandbox workspace: {}", cwd.display()),
            ));
        }
        std::fs::create_dir_all(temp_dir)?;
        let temp_dir = std::fs::canonicalize(temp_dir)?;
        let env_map: BTreeMap<String, String> = std::env::vars().collect();
        let program_path = resolve_program(program, &env_map)?;
        let program_path = std::fs::canonicalize(&program_path).unwrap_or(program_path);

        let profile_name = profile_name_for_workspace(&workspace);
        let sid = create_or_derive_profile(&profile_name)?;
        ensure_null_device_access(sid.0);
        grant_mount_manager_access(sid.0, &workspace);
        grant_ancestor_traverse(&workspace, sid.0);
        grant_access(
            &workspace,
            sid.0,
            FILE_ALL_ACCESS,
            SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            true,
        )?;
        grant_access(
            &temp_dir,
            sid.0,
            FILE_ALL_ACCESS,
            SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            true,
        )?;
        grant_access(
            &program_path,
            sid.0,
            FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            0,
            false,
        )?;
        for root in read_only {
            if root.exists() && !root.starts_with(&workspace) {
                let inheritance = if root.is_dir() {
                    SUB_CONTAINERS_AND_OBJECTS_INHERIT
                } else {
                    0
                };
                grant_access(
                    root,
                    sid.0,
                    FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
                    inheritance,
                    false,
                )?;
            }
        }

        let program_text = clean_path(&program_path);
        let mut command_line = quote_windows_arg(&program_text);
        for arg in args {
            command_line.push(' ');
            command_line.push_str(&quote_windows_arg(arg));
        }
        let program_w = wide(&program_text);
        let mut command_line_w: Vec<u16> = command_line
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let cwd_w = wide(&clean_path(&cwd));
        let env_w = build_environment_block(&temp_dir, extra_env);

        let mut capability_sid = OwnedCapabilitySid(std::ptr::null_mut());
        let mut capability_entries: Vec<SID_AND_ATTRIBUTES> = Vec::new();
        if allow_network {
            let sid_string = wide(INTERNET_CLIENT_CAPABILITY);
            let mut cap: PSID = std::ptr::null_mut();
            // SAFETY: valid SID string and out pointer.
            let ok = unsafe {
                windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
                    sid_string.as_ptr(),
                    &mut cap,
                )
            };
            if ok == 0 || cap.is_null() {
                return Err(io::Error::last_os_error());
            }
            capability_sid.0 = cap;
            capability_entries.push(SID_AND_ATTRIBUTES {
                Sid: cap,
                Attributes: SE_GROUP_ENABLED_ATTRIBUTE,
            });
        }
        let security_capabilities = SECURITY_CAPABILITIES {
            AppContainerSid: sid.0,
            Capabilities: if capability_entries.is_empty() {
                std::ptr::null_mut()
            } else {
                capability_entries.as_mut_ptr()
            },
            CapabilityCount: capability_entries.len() as u32,
            Reserved: 0,
        };

        let mut attribute_size = 0usize;
        // SAFETY: sizing call with null pointer is documented to fail with the required size.
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attribute_size);
        }
        if attribute_size == 0 {
            return Err(io::Error::other(
                "InitializeProcThreadAttributeList returned zero size",
            ));
        }
        // The attribute list is pointer-aligned Win32 storage, so backing it
        // with u64 words avoids an unaligned pointer while keeping enough bytes.
        let mut attribute_buffer = vec![0u64; attribute_size.div_ceil(8)];
        let attribute_list = attribute_buffer.as_mut_ptr().cast();
        // SAFETY: buffer is sized by the previous call.
        let initialized =
            unsafe { InitializeProcThreadAttributeList(attribute_list, 1, 0, &mut attribute_size) };
        if initialized == 0 {
            return Err(io::Error::last_os_error());
        }
        let attribute_result = unsafe {
            UpdateProcThreadAttribute(
                attribute_list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                (&raw const security_capabilities).cast(),
                std::mem::size_of::<SECURITY_CAPABILITIES>(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if attribute_result == 0 {
            let error = io::Error::last_os_error();
            // SAFETY: attribute_list initialized above.
            unsafe {
                DeleteProcThreadAttributeList(attribute_list);
            }
            return Err(error);
        }

        // SAFETY: STARTUPINFOEXW is plain Win32 struct zeroed before initialization.
        let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        // SAFETY: GetStdHandle is side-effect free for these constants.
        unsafe {
            startup.StartupInfo.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
            startup.StartupInfo.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
            startup.StartupInfo.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        }
        if startup.StartupInfo.hStdInput == INVALID_HANDLE_VALUE {
            startup.StartupInfo.hStdInput = std::ptr::null_mut();
        }
        if startup.StartupInfo.hStdOutput == INVALID_HANDLE_VALUE {
            startup.StartupInfo.hStdOutput = std::ptr::null_mut();
        }
        if startup.StartupInfo.hStdError == INVALID_HANDLE_VALUE {
            startup.StartupInfo.hStdError = std::ptr::null_mut();
        }
        startup.lpAttributeList = attribute_list;

        let job = JobObject::create()?;
        // SAFETY: all buffers remain alive until CreateProcessW returns.
        let mut process_info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let created = unsafe {
            CreateProcessW(
                program_w.as_ptr(),
                command_line_w.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_UNICODE_ENVIRONMENT
                    | CREATE_SUSPENDED
                    | CREATE_NO_WINDOW,
                env_w.as_ptr().cast(),
                cwd_w.as_ptr(),
                &raw const startup.StartupInfo,
                &mut process_info,
            )
        };
        // SAFETY: attribute_list initialized above and no longer needed after CreateProcessW.
        unsafe {
            DeleteProcThreadAttributeList(attribute_list);
        }
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        let assign_result = job.assign(process_info.hProcess as std::os::windows::io::RawHandle);
        if let Err(error) = assign_result {
            // SAFETY: child is suspended and owned here; terminate before closing.
            unsafe {
                windows_sys::Win32::System::Threading::TerminateProcess(process_info.hProcess, 1);
                CloseHandle(process_info.hThread);
                CloseHandle(process_info.hProcess);
            }
            return Err(error);
        }
        // SAFETY: thread handle is valid and suspended since CREATE_SUSPENDED.
        let resumed = unsafe { ResumeThread(process_info.hThread) };
        if resumed == u32::MAX {
            let error = io::Error::last_os_error();
            // SAFETY: closing owned handles; dropping job terminates child.
            unsafe {
                CloseHandle(process_info.hThread);
                CloseHandle(process_info.hProcess);
            }
            return Err(error);
        }
        // SAFETY: process handle is valid; INFINITE waits for exit.
        let wait = unsafe { WaitForSingleObject(process_info.hProcess, INFINITE) };
        if wait != WAIT_OBJECT_0 {
            let error = io::Error::last_os_error();
            // SAFETY: closing owned handles.
            unsafe {
                CloseHandle(process_info.hThread);
                CloseHandle(process_info.hProcess);
            }
            return Err(error);
        }
        let mut exit_code: u32 = 1;
        // SAFETY: process handle is valid and exited.
        let got_code = unsafe { GetExitCodeProcess(process_info.hProcess, &mut exit_code) };
        // SAFETY: closing owned handles; job handle closes on drop.
        unsafe {
            CloseHandle(process_info.hThread);
            CloseHandle(process_info.hProcess);
        }
        if got_code == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(exit_code as i32)
    }
}
