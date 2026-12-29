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
    /// Additional writable roots scoped to this launch.
    pub extra_writable: &'a [PathBuf],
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

/// Whether the filesystem owner of `path` is the user of the current process.
///
/// This mirrors the ownership rule git itself applies before accepting a
/// repository (a directory owned by the caller is accepted; anything else
/// needs an explicit `safe.directory`). A directory owned by the
/// `BUILTIN\Administrators` group also counts for an administrator caller:
/// elevated sessions create files owned by that group, and git treats them
/// as the caller's own (compat/mingw.c), so the same answer is given here.
/// When ownership cannot be read, or the descriptor carries no valid
/// owner, the answer is `Ok(false)`: git reports "failed to get owner",
/// confines its comparison to a valid owner SID, and leaves the verdict at
/// "not owned" - the same git invocation would refuse the directory, so
/// accepting here would only diverge from the operator's own git. Outside
/// Windows the comparison is made by the caller from the file's uid, and a
/// metadata failure fails the comparison there.
///
/// # Errors
///
/// Returns the OS error when the process token cannot be read.
#[cfg(windows)]
pub fn path_owner_is_current_user(path: &Path) -> io::Result<bool> {
    imp::path_owner_is_current_user(path)
}

/// Non-Windows owner probe; see the Windows documentation above.
#[cfg(not(windows))]
pub fn path_owner_is_current_user(_path: &Path) -> io::Result<bool> {
    Ok(true)
}

/// Compact security-state summaries of `paths`, for denial forensics.
///
/// The report never changes a decision; it only explains a filesystem
/// operation that already failed, so a log line carries the state a support
/// engineer would otherwise have to reproduce to read: on Windows the owner,
/// DACL protection and up to eight ACEs of each path; on unix the mode and
/// ownership. Entries are one string per input path, in input order.
#[cfg(windows)]
pub fn dacl_report(paths: &[&Path]) -> Vec<String> {
    imp::dacl_report(paths)
}

/// Non-Windows descriptor summaries; see the Windows documentation above.
#[cfg(not(windows))]
pub fn dacl_report(paths: &[&Path]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                match std::fs::symlink_metadata(path) {
                    Ok(meta) => format!(
                        "{}: mode=0o{:o} uid={} gid={}",
                        path.display(),
                        meta.mode(),
                        meta.uid(),
                        meta.gid()
                    ),
                    Err(error) => format!("{}: metadata failed: {error}", path.display()),
                }
            }
            #[cfg(not(unix))]
            {
                format!("{}: no descriptor probe", path.display())
            }
        })
        .collect()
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
        CloseHandle, GetLastError, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
        OBJ_CASE_INSENSITIVE, UNICODE_STRING, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetExplicitEntriesFromAclW,
        GetNamedSecurityInfoW, GetSecurityInfo, SE_FILE_OBJECT, SE_KERNEL_OBJECT, SetEntriesInAclW,
        SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    };
    use windows_sys::Win32::Security::Isolation::{
        CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
    };
    use windows_sys::Win32::Security::{
        ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, CheckTokenMembership,
        DACL_SECURITY_INFORMATION, EqualSid, FreeSid, GetAce, GetAclInformation, GetLengthSid,
        GetSecurityDescriptorControl, GetTokenInformation, IsValidSid, IsWellKnownSid,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID, SE_DACL_AUTO_INHERITED, SE_DACL_PROTECTED, SECURITY_CAPABILITIES,
        SECURITY_DESCRIPTOR_CONTROL, SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        TOKEN_ELEVATION_TYPE, TOKEN_LINKED_TOKEN, TOKEN_QUERY, TOKEN_USER, TokenElevationType,
        TokenElevationTypeLimited, TokenLinkedToken, TokenUser,
        UNPROTECTED_DACL_SECURITY_INFORMATION, WinBuiltinAdministratorsSid,
    };
    use windows_sys::Win32::Security::{
        InitializeSecurityDescriptor, MakeSelfRelativeSD, SECURITY_DESCRIPTOR, SetFileSecurityW,
        SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_TRAVERSE, OPEN_ALWAYS, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateMutexW,
        CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
        GetCurrentProcess, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
        OpenProcessToken, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
        ReleaseMutex, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, Sleep,
        UpdateProcThreadAttribute, WaitForSingleObject,
    };

    const SE_GROUP_ENABLED_ATTRIBUTE: u32 = 0x0000_0004;
    const INTERNET_CLIENT_CAPABILITY: &str = "S-1-15-3-1";
    const DACL_MUTEX_NAME: &str = r"Local\fcode-appcontainer-dacl";
    /// `DELETE` access mask used for exclusive lock probes.
    const DELETE_ACCESS: u32 = 0x0001_0000;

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

    /// Owns a Win32 handle and closes it on drop.
    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: handle was created by this process and is not used after drop.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    /// Path of the usage lock file protecting one extra writable root's grant.
    ///
    /// The file lives in the user's temp directory (shared by every sandbox
    /// helper process of this user) and is named by a hash of the profile and
    /// the canonical root, so concurrent launches of the same root agree on
    /// one lock regardless of which process started first.
    fn extra_root_lock_path(profile: &str, root: &Path) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(profile.as_bytes());
        hasher.update(root.as_os_str().to_string_lossy().as_bytes());
        std::env::temp_dir().join(format!("fcode-acl-{:x}.lock", hasher.finalize()))
    }

    /// Opens the lock file as an active user (shared) or as the exclusive
    /// revoker. An active user shares read/write but not delete, so an
    /// exclusive probe requesting `DELETE` fails while any launch is still
    /// running, and launches fail (and retry) while the revoker holds the
    /// file. The error carries the Win32 failure code: 32 and 33 (sharing and
    /// lock violation) mean another launch is actively using the root; every
    /// other code means the usage signal itself is unavailable (a replaced or
    /// corrupted lock file, denied access) and must not be mistaken for a
    /// benign "someone else is running".
    fn open_root_lock(path: &Path, exclusive: bool) -> Result<OwnedHandle, u32> {
        let path_w = wide(&clean_path(path));
        let (access, share) = if exclusive {
            (DELETE_ACCESS, 0u32)
        } else {
            (FILE_GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE)
        };
        // SAFETY: NUL-terminated path; no security attributes; plain open.
        let handle = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                access,
                share,
                std::ptr::null(),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            Ok(OwnedHandle(handle))
        } else {
            // SAFETY: GetLastError reports this thread's CreateFileW failure.
            Err(unsafe { GetLastError() })
        }
    }

    /// The one-line signal that acting on `root`'s grant is deferred because
    /// the usage lock cannot be held exclusively. The lock cannot tell a
    /// sibling launch (which revokes on its own exit) apart from an
    /// unrelated same-user handle on the lock file (which can hold the
    /// deferral open indefinitely); this line is the only signal that lets
    /// a later reader tell the harmless case from the persistent one.
    fn usage_lock_deferral(action: &str, root: &Path, code: u32) -> String {
        format!(
            "fcode-winjob: deferring {action} for {} (usage lock busy with code {code})",
            root.display()
        )
    }

    /// Strips a leftover explicit grant for `sid` on `root` when no launch is
    /// using the root, and reports whether the strip ran.
    ///
    /// A sandbox helper that is killed after granting and before revoking
    /// leaks its explicit ACE: the profile SID is reused by later launches of
    /// the same workspace, so without reconciliation that write grant would
    /// outlive every command that asked for it. The exclusive lock probe is
    /// the usage signal: when it succeeds no other launch holds the root, so
    /// any grant present is stale. The probe handle is held across the strip
    /// so no launch can start using the root while its entry is removed.
    fn reconcile_stale_extra_grant(
        lock_path: &Path,
        root: &Path,
        sid: PSID,
    ) -> Result<bool, io::Error> {
        let probe = match open_root_lock(lock_path, true) {
            Ok(probe) => probe,
            Err(code) => {
                // The probe is the only usage signal, so a failed probe
                // must not consume the anomaly silently: whatever holds
                // the lock (a live launch or an unrelated handle) also
                // keeps any stale grant from being reconciled.
                eprintln!(
                    "{}",
                    usage_lock_deferral("reconciliation of a possibly stale grant", root, code)
                );
                return Ok(false);
            }
        };
        revoke_grants(root, sid)?;
        drop(probe);
        Ok(true)
    }

    /// Remove every explicit ACE in `path`'s DACL that grants to `sid`.
    ///
    /// Used when the last concurrent user of an extra writable root exits:
    /// the profile SID is reused by later launches of the same workspace, so
    /// a leftover write grant would silently give those launches access to a
    /// root they did not request.
    fn revoke_grants(path: &Path, sid: PSID) -> io::Result<()> {
        let _guard = DaclUpdateGuard::acquire()?;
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
            return Err(io::Error::other(format!(
                "GetNamedSecurityInfoW {} failed: {error}",
                path.display()
            )));
        }
        if old_dacl.is_null() {
            // A NULL DACL grants full access to everyone; it was not created
            // by this crate and removing grants from it is meaningless.
            // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
            unsafe {
                LocalFree(security_descriptor.cast::<std::ffi::c_void>());
            }
            return Ok(());
        }
        let control = match DaclControl::read(security_descriptor) {
            Some(control) => control,
            None => {
                // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
                unsafe {
                    LocalFree(security_descriptor.cast::<std::ffi::c_void>());
                }
                return Err(io::Error::other(format!(
                    "GetSecurityDescriptorControl {} failed",
                    path.display()
                )));
            }
        };
        // SAFETY: the descriptor keeps `old_dacl` alive for the copy.
        let rebuilt = unsafe { rebuild_acl(old_dacl, sid, None) };
        // SAFETY: descriptor allocated by GetNamedSecurityInfoW; the rebuild
        // above already copied every byte it needed out of its DACL.
        unsafe {
            LocalFree(security_descriptor.cast::<std::ffi::c_void>());
        }
        let (new_acl, removed) = rebuilt.map_err(|error| {
            io::Error::other(format!(
                "rebuild DACL of {} failed: {error}",
                path.display()
            ))
        })?;
        if removed == 0 {
            return Ok(());
        }
        // SAFETY: valid path; the buffer is a complete ACL kept alive by this
        // frame; owner/group/SACL omitted; the observed protection bits are
        // written back unchanged, so revocation never starts or stops
        // inheritance on its own.
        let set_error = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                control.security_information(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                new_acl.as_ptr().cast_mut().cast(),
                std::ptr::null(),
            )
        };
        if set_error != 0 {
            return Err(io::Error::other(format!(
                "SetNamedSecurityInfoW {} failed: {set_error}",
                path.display()
            )));
        }
        Ok(())
    }

    /// Revokes the write grant for one extra writable root when the last
    /// concurrent sandbox user of that root finishes.
    struct ExtraRootGrant {
        root: PathBuf,
        lock_path: PathBuf,
        sid: PSID,
    }

    impl Drop for ExtraRootGrant {
        fn drop(&mut self) {
            // The caller's active-user handles were closed first (they are
            // declared later and therefore dropped earlier). An exclusive
            // open only succeeds when no other launch is using this root.
            let exclusive = match open_root_lock(&self.lock_path, true) {
                Ok(handle) => handle,
                // 32/33 are the sharing and lock violation codes. If
                // another launch holds the root, its own exit revokes and
                // this line is noise on an otherwise busy day; if an
                // unrelated same-user handle holds it, the grant stays
                // revoked-late until that handle closes, and this line is
                // the only surviving evidence. The two cases cannot be
                // told apart from the error code, so log both.
                Err(code @ (32 | 33)) => {
                    eprintln!(
                        "{}",
                        usage_lock_deferral("revocation of its grant", &self.root, code)
                    );
                    return;
                }
                Err(code) => {
                    // The usage signal itself is unusable (a replaced or
                    // corrupted lock file, a denied open). Revoking blindly
                    // could pull the grant out from under a running launch,
                    // so the grant stays and the failure is surfaced; the
                    // next launch requesting this root reconciles it.
                    eprintln!(
                        "fcode-winjob: cannot check sandbox root usage for {} (usage lock failed with code {code}); keeping its grant for the next launch to reconcile",
                        self.root.display()
                    );
                    return;
                }
            };
            if let Err(error) = revoke_grants(&self.root, self.sid) {
                // The next launch re-grants the access; the window stays open
                // but the command that should have failed loudly still ran.
                eprintln!(
                    "fcode-winjob: failed to revoke sandbox grant for {}: {error}",
                    self.root.display()
                );
            }
            drop(exclusive);
        }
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

    /// `ACCESS_ALLOWED_ACE_TYPE` (the Win32 constant, not re-exported by
    /// `windows_sys` at this version).
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    /// `ACCESS_DENIED_ACE_TYPE`, likewise not re-exported at this version.
    const ACCESS_DENIED_ACE_TYPE: u8 = 1;
    /// `INHERIT_ONLY_ACE` (`AceFlags` bit), likewise not re-exported at
    /// this version; an entry with this bit never applies to the object
    /// the DACL is attached to.
    const INHERIT_ONLY_ACE: u8 = 0x08;

    /// Whether `ace` is an allow ACE granting to `sid`: the only entries
    /// revocation strips and a re-grant replaces.
    ///
    /// # Safety
    ///
    /// `ace` points at a complete ACE (at least its own recorded `AceSize`
    /// bytes inside a live ACL); `sid` is a valid SID.
    unsafe fn ace_grants_to(ace: *const std::ffi::c_void, sid: PSID) -> bool {
        // SAFETY: the caller guarantees a complete ACE header.
        let header = unsafe { &*(ace.cast::<ACE_HEADER>()) };
        header.AceType == ACCESS_ALLOWED_ACE_TYPE
            // SAFETY: both pointers reference valid SID values when the
            // trustee lookup accepts the entry.
            && (unsafe { plain_ace_trustee(ace) }).is_some_and(|embedded| unsafe {
                EqualSid(embedded.cast::<std::ffi::c_void>(), sid) != 0
            })
    }

    /// The trustee SID of a plain allow or deny ACE, bounded by the ACE's
    /// own recorded `AceSize`, or `None` when the entry cannot be read as
    /// one. `EqualSid` reads as many bytes as the embedded SID's header
    /// claims, so an entry whose declared SID exceeds its `AceSize` - or
    /// an object ACE, whose bytes after the mask are flags and GUIDs and
    /// only then possibly a SID - would send the comparison past the
    /// entry and let garbage decide a trust question. Callers treat
    /// `None` as "not interpretable" and fail closed.
    ///
    /// # Safety
    ///
    /// `ace` points at a complete ACE (at least its own recorded `AceSize`
    /// bytes inside a live ACL).
    unsafe fn plain_ace_trustee(ace: *const std::ffi::c_void) -> Option<PSID> {
        // SAFETY: the caller guarantees a complete ACE header.
        let header = unsafe { &*(ace.cast::<ACE_HEADER>()) };
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE && header.AceType != ACCESS_DENIED_ACE_TYPE {
            return None;
        }
        // header (4) + mask (4) + the two readable bytes of a SID header.
        let size = usize::from(header.AceSize);
        if size < 16 {
            return None;
        }
        // SAFETY: the size check bounds the SID header to this ACE.
        let embedded: PSID = unsafe { (ace as *mut u8).add(8).cast() };
        // SAFETY: GetLengthSid reads only that SID header; a structurally
        // invalid one yields 0 rather than a length.
        let declared = usize::try_from(unsafe { GetLengthSid(embedded) }).ok()?;
        if declared < 8 || declared > size.checked_sub(8)? {
            return None;
        }
        Some(embedded)
    }

    /// Whether the stored DACL already lets `sid`, or one of the two group
    /// SIDs that every AppContainer token carries (`ALL APPLICATION PACKAGES`
    /// and `ALL RESTRICTED APPLICATION PACKAGES`), exercise all of
    /// `permissions` on the object itself.
    ///
    /// This is what makes re-granting idempotent without trusting the
    /// stored bytes to look like the bytes we wrote: Windows may reorder
    /// ACEs, refresh inheritance metadata, or propagate inherited entries
    /// through a subtree, and a rebuild then never compares byte-identical
    /// to the stored ACL. Re-writing such a DACL anyway is not a no-op:
    /// Windows re-propagates the inherited ACEs through the entire subtree,
    /// which cost 2.5 seconds per sandbox launch on CI runners, whose
    /// read-only toolchain roots cover huge trees. Coverage is per scope:
    /// each requested bit must be granted to the object itself (entries
    /// marked inherit-only grant only children and do not count) and, when
    /// the caller's grant will inherit to children, also through entries
    /// carrying every requested inheritance flag (a less-inheriting entry
    /// would lose coverage for some children). Within a scope the bits may
    /// come from several entries together. ACEs are otherwise evaluated
    /// the way access checks are: a matching deny ACE anywhere withholds
    /// the predicate (performing an unnecessary write is safe, skipping a
    /// needed one is not). Anything unparseable answers "not granted", so
    /// the caller writes and the stored DACL, not this predicate, remains
    /// the authority.
    unsafe fn dacl_already_grants(
        dacl: *mut ACL,
        sid: PSID,
        permissions: u32,
        inheritance: u32,
    ) -> bool {
        let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: `dacl` is a live ACL; the info struct is a valid out
        // parameter for the size-information class.
        if unsafe {
            GetAclInformation(
                dacl,
                std::ptr::addr_of_mut!(info).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        } == 0
        {
            return false;
        }
        // Group SIDs present in every AppContainer token; a grant to one of
        // them covers this container just as a grant to our SID would.
        let mut groups: Vec<PSID> = Vec::new();
        for text in ["S-1-15-2-1", "S-1-15-2-2"] {
            let text_w = wide(text);
            let mut psid: PSID = std::ptr::null_mut();
            // SAFETY: valid in/out pointers; on success the SID is
            // LocalAlloc'd and freed below.
            if unsafe {
                windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
                    text_w.as_ptr(),
                    std::ptr::addr_of_mut!(psid),
                )
            } != 0
            {
                groups.push(psid);
            }
        }
        let result = (|| {
            let mut allowed_self = 0u32;
            let mut allowed_children = 0u32;
            for index in 0..info.AceCount {
                let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
                // SAFETY: `dacl` is valid; GetAce writes an in-bounds
                // pointer or fails.
                if unsafe { GetAce(dacl, index, std::ptr::addr_of_mut!(ace).cast()) } == 0
                    || ace.is_null()
                {
                    return false;
                }
                // SAFETY: GetAce returned a pointer to a complete ACE.
                let header = unsafe { &*(ace.cast::<ACE_HEADER>()) };
                let Some(embedded) = (unsafe { plain_ace_trustee(ace) }) else {
                    // Not a readable plain allow/deny entry (object ACE,
                    // truncated SID, inconsistent size): treat the DACL as
                    // unknown rather than guess what it does not grant.
                    return false;
                };
                let matches = [sid]
                    .into_iter()
                    .chain(groups.iter().copied())
                    // SAFETY: both pointers reference valid SIDs.
                    .any(|candidate| unsafe {
                        EqualSid(embedded.cast::<std::ffi::c_void>(), candidate) != 0
                    });
                if !matches {
                    continue;
                }
                // SAFETY: the ACE size check bounds the mask read.
                let mask =
                    u32::from_le_bytes(unsafe { *((ace as *mut u8).add(4) as *const [u8; 4]) });
                if header.AceType == ACCESS_DENIED_ACE_TYPE {
                    if mask & permissions != 0 {
                        return false;
                    }
                    continue;
                }
                if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                    let flags = header.AceFlags;
                    // An inherit-only entry grants nothing to the object
                    // itself, and an entry missing any requested
                    // inheritance flag cannot substitute, for the children
                    // it would not cover, for the ACE about to be written.
                    if flags & INHERIT_ONLY_ACE != 0 {
                        continue;
                    }
                    allowed_self |= mask;
                    if u32::from(flags) & inheritance == inheritance {
                        allowed_children |= mask;
                    }
                    continue;
                }
                // Some other ACE type names the trustee: not interpretable
                // as a plain allow, so leave the write to the caller.
                return false;
            }
            let object_granted = (allowed_self & permissions) == permissions;
            // With no requested inheritance there is no children scope.
            let children_granted =
                inheritance == 0 || (allowed_children & permissions) == permissions;
            object_granted && children_granted
        })();
        for psid in groups {
            // SAFETY: allocated by ConvertStringSidToSidW (LocalAlloc).
            unsafe { LocalFree(psid as HLOCAL) };
        }
        result
    }

    /// Rebuild `old` as a fresh, self-contained ACL buffer that keeps every
    /// ACE except grants to `drop_sid` and, when given, ends with exactly one
    /// new `(permissions, inheritance, sid)` grant. Reports how many entries
    /// it dropped.
    ///
    /// `SetEntriesInAclW`, the previous rebuild base, is destructive in two
    /// ways this copy is not. It rewrites the DACL from
    /// `GetExplicitEntriesFromAclW` entries, which drops the inherited flag
    /// from every entry the inheritance engine placed there, and with zero
    /// entries to merge it succeeds while returning a NULL pointer, which
    /// `SetNamedSecurityInfoW` then writes as a NULL (allow-all) DACL. A
    /// Windows CI runner showed the combined damage: a managed extra root
    /// came back from one launch cycle allow-all, and the next managed lane
    /// created under it inherited nothing and was born deny-all, so the
    /// daemon could not even canonicalize its own lane. This rebuild copies
    /// every ACE's raw bytes, flags included, and always yields an allocated
    /// ACL: zero entries produce an empty (deny) ACL and never a NULL one,
    /// because writing a NULL DACL would silently open the root to everyone.
    ///
    /// # Safety
    ///
    /// `old` is a valid ACL; `drop_sid` and the grant SID are valid for the
    /// call (the returned buffer embeds the grant SID by copy).
    unsafe fn rebuild_acl(
        old: *const ACL,
        drop_sid: PSID,
        grant: Option<(u32, u32, PSID)>,
    ) -> io::Result<(Vec<u8>, usize)> {
        // SAFETY: the caller guarantees a valid ACL header.
        let revision = unsafe { &*old }.AclRevision;
        let mut kept: Vec<Vec<u8>> = Vec::new();
        let mut dropped = 0usize;
        let mut index = 0u32;
        loop {
            let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
            // SAFETY: `old` is valid; GetAce writes an in-bounds pointer or fails.
            if unsafe { GetAce(old.cast_mut().cast(), index, &mut ace) } == 0 || ace.is_null() {
                break;
            }
            // SAFETY: GetAce returned a pointer to a complete ACE.
            let size = usize::from(unsafe { &*(ace.cast::<ACE_HEADER>()) }.AceSize);
            if size < 4 {
                return Err(io::Error::other("ACE with truncated size"));
            }
            // SAFETY: size is this ACE's own recorded length inside `old`.
            let bytes = unsafe { std::slice::from_raw_parts(ace.cast::<u8>(), size) }.to_vec();
            // SAFETY: both pointers reference a complete ACE and a valid SID.
            if unsafe { ace_grants_to(ace, drop_sid) } {
                dropped += 1;
            } else {
                kept.push(bytes);
            }
            index += 1;
        }
        if let Some((permissions, inheritance, sid)) = grant {
            // Exactly one grant ACE per SID: earlier grants for the SID were
            // dropped above, mirroring `SetEntriesInAclW` replacement.
            // SAFETY: sid is a valid SID.
            let sid_len = unsafe { GetLengthSid(sid) };
            if sid_len == 0 {
                return Err(io::Error::last_os_error());
            }
            // GetLengthSid reports the SID's own byte length, far below any
            // usize limit; the u16 check below bounds the ACE size.
            let sid_len = sid_len as usize;
            let Ok(size16) = u16::try_from(8usize + sid_len) else {
                return Err(io::Error::other("grant ACE too large"));
            };
            let mut ace = Vec::with_capacity(usize::from(size16));
            ace.push(ACCESS_ALLOWED_ACE_TYPE);
            ace.push(inheritance as u8);
            ace.extend_from_slice(&size16.to_le_bytes());
            ace.extend_from_slice(&permissions.to_le_bytes());
            // SAFETY: the SID is valid for the length GetLengthSid reported.
            let sid_bytes = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), sid_len) };
            ace.extend_from_slice(sid_bytes);
            kept.push(ace);
        }
        let total = 8usize + kept.iter().map(|entry| entry.len()).sum::<usize>();
        let Ok(total16) = u16::try_from(total) else {
            return Err(io::Error::other("rebuilt ACL too large"));
        };
        let Ok(count16) = u16::try_from(kept.len()) else {
            return Err(io::Error::other("rebuilt ACL has too many entries"));
        };
        let mut buffer = vec![0u8; total];
        buffer[0] = revision;
        buffer[2..4].copy_from_slice(&total16.to_le_bytes());
        buffer[4..6].copy_from_slice(&count16.to_le_bytes());
        let mut offset = 8usize;
        for entry in &kept {
            buffer[offset..offset + entry.len()].copy_from_slice(entry);
            offset += entry.len();
        }
        Ok((buffer, dropped))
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
        } else if unsafe { dacl_already_grants(old_dacl, sid, permissions, inheritance) } {
            // The stored DACL already lets this container the requested
            // access; writing the same effective grant again would only
            // re-propagate inherited ACEs through the subtree. See
            // `dacl_already_grants` for why byte equality is the wrong test.
            Ok(())
        } else if let Some(control) = DaclControl::read(security_descriptor) {
            // SAFETY: the descriptor keeps `old_dacl` alive for the copy;
            // the grant replaces this SID's earlier entries with exactly one.
            let rebuilt =
                unsafe { rebuild_acl(old_dacl, sid, Some((permissions, inheritance, sid))) };
            match rebuilt {
                Err(error) if required => Err(io::Error::other(format!(
                    "rebuild DACL of {} failed: {error}",
                    path.display()
                ))),
                Err(_) => Ok(()),
                Ok((new_acl, _)) => {
                    // Re-writing a byte-identical DACL is not a no-op in
                    // Windows: it re-propagates the inherited ACEs through
                    // the whole subtree. Repeated launches against the same
                    // workspace (every sandboxed git call) paid that full
                    // propagation every time, so an unchanged rebuild now
                    // skips the write.
                    // SAFETY: `old_dacl` is a valid ACL; AclSize is its own
                    // recorded byte length.
                    let unchanged = unsafe {
                        let header = &*old_dacl;
                        usize::from(header.AclSize) == new_acl.len()
                            && std::slice::from_raw_parts(
                                old_dacl.cast::<u8>(),
                                usize::from(header.AclSize),
                            ) == new_acl.as_slice()
                    };
                    if unchanged {
                        Ok(())
                    } else {
                        // SAFETY: valid path; the buffer is a complete ACL kept
                        // alive by this frame; owner/group/SACL omitted.
                        let set_error = unsafe {
                            SetNamedSecurityInfoW(
                                path_w.as_ptr(),
                                SE_FILE_OBJECT,
                                control.security_information(),
                                std::ptr::null_mut(),
                                std::ptr::null_mut(),
                                new_acl.as_ptr().cast_mut().cast(),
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
                    }
                }
            }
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
            // SAFETY: the descriptor keeps `old_dacl` alive for the copy;
            // the grant appends exactly one entry with no inheritance.
            let (new_acl, _) = unsafe { rebuild_acl(old_dacl, sid, Some((permissions, 0, sid))) }
                .map_err(|error| {
                io::Error::other(format!(
                    "rebuild DACL of {} failed: {error}",
                    path.display()
                ))
            })?;
            let Some(mut relative) =
                self_relative_dacl_descriptor(new_acl.as_ptr().cast_mut().cast::<ACL>(), control)
            else {
                return Err(io::Error::other(format!(
                    "security descriptor init failed for {}",
                    path.display()
                )));
            };
            // SAFETY: relative descriptor was built from the new DACL and the
            // observed control bits.
            let applied = unsafe {
                SetFileSecurityW(
                    path_w.as_ptr(),
                    control.security_information(),
                    relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                )
            } != 0;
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

    /// Compare the owner SID of `path` against the current process token's
    /// user SID, and against the administrator rule git applies; see the
    /// `path_owner_is_current_user` documentation above.
    pub fn path_owner_is_current_user(path: &Path) -> io::Result<bool> {
        let path_w = wide(&clean_path(path));
        let mut owner: PSID = std::ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid path and out pointers; descriptor freed below.
        let error = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if error != 0 {
            // Ownership cannot be read (missing descriptor access, a
            // filesystem without owner semantics, a vanished path): git
            // reports the failure and keeps its verdict at "not owned",
            // and so does this probe - failing closed is also the answer
            // that agrees with the same git invocation on the same path.
            return Ok(false);
        }
        let result = (|| -> io::Result<bool> {
            if owner.is_null() || unsafe { IsValidSid(owner) } == 0 {
                // git compares only inside `sid && IsValidSid(sid)`; an
                // absent or malformed owner is outside that comparison,
                // which leaves it not owned.
                return Ok(false);
            }
            let mut token: HANDLE = std::ptr::null_mut();
            // SAFETY: pseudo-handle; valid out pointer.
            if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut size = 0u32;
            // SAFETY: first call only asks for the buffer size.
            unsafe {
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
            }
            let mut buffer: Vec<u8> = vec![0; size.max(1) as usize];
            // SAFETY: buffer is sized from the reported requirement.
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    size,
                    &mut size,
                )
            };
            // SAFETY: closes the token handle opened above.
            unsafe { CloseHandle(token) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a successful TokenUser query wrote a TOKEN_USER whose
            // Sid pointer references the same buffer.
            let token_user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
            // SAFETY: both pointers reference valid SID values.
            let same = unsafe {
                EqualSid(
                    owner.cast::<std::ffi::c_void>(),
                    token_user.User.Sid.cast::<std::ffi::c_void>(),
                )
            } != 0;
            if same {
                return Ok(true);
            }
            // git's second rule: an elevated session creates files owned by
            // `BUILTIN\\Administrators` rather than by its user, and git
            // accepts such a directory for any administrator. Without this
            // second half, managed git would distrust lanes that the
            // operator's own git accepts on exactly the elevated sessions
            // (CI runners among them) that create them.
            // SAFETY: `owner` points into the live descriptor.
            if unsafe { IsWellKnownSid(owner, WinBuiltinAdministratorsSid) } == 0 {
                return Ok(false);
            }
            Ok(current_token_is_administrative(owner))
        })();
        // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
        unsafe {
            LocalFree(descriptor.cast::<std::ffi::c_void>());
        }
        result
    }

    /// Whether the caller is an administrator in the sense git's ownership
    /// rule uses: the Administrators group (whose SID the caller passes as
    /// `administrators`, taken from the object's owner) is enabled in the
    /// current token, or - when the session runs under UAC filtering, whose
    /// own token keeps the group deny-only - it is enabled in the linked
    /// elevated token. git checks the linked token for exactly that reason,
    /// so a directory created by an elevated session stays trusted for the
    /// same user's filtered session, as it is for the operator's own git.
    fn current_token_is_administrative(administrators: PSID) -> bool {
        let mut member = 0i32;
        // SAFETY: a NULL handle means the current process token;
        // `administrators` is a valid SID; `member` is a writable BOOL.
        if unsafe { CheckTokenMembership(std::ptr::null_mut(), administrators, &mut member) } != 0
            && member != 0
        {
            return true;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: pseudo-handle; valid out pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        let granted = (|| {
            let mut elevation: TOKEN_ELEVATION_TYPE = 0;
            let mut size = 0u32;
            // SAFETY: valid handle and sized out parameter.
            if unsafe {
                GetTokenInformation(
                    token,
                    TokenElevationType,
                    std::ptr::addr_of_mut!(elevation).cast(),
                    std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
                    &mut size,
                )
            } == 0
                || elevation != TokenElevationTypeLimited
            {
                return false;
            }
            let mut linked: TOKEN_LINKED_TOKEN = unsafe { std::mem::zeroed() };
            // SAFETY: valid handle; `linked` is a writable out parameter.
            if unsafe {
                GetTokenInformation(
                    token,
                    TokenLinkedToken,
                    std::ptr::addr_of_mut!(linked).cast(),
                    std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32,
                    &mut size,
                )
            } == 0
            {
                return false;
            }
            if linked.LinkedToken.is_null() {
                // A limited token without a linked elevated token (or with
                // the link hidden by policy) has no administrator half.
                return false;
            }
            // SAFETY: a successful query hands back a token handle owned by
            // this frame; `member` is a writable BOOL.
            let ok =
                unsafe { CheckTokenMembership(linked.LinkedToken, administrators, &mut member) };
            // SAFETY: closes the linked token handle obtained above.
            unsafe { CloseHandle(linked.LinkedToken) };
            ok != 0 && member != 0
        })();
        // SAFETY: closes the token handle opened above.
        unsafe { CloseHandle(token) };
        granted
    }

    /// Sid as its canonical `S-…` text; `?` when the conversion fails.
    fn sid_text(sid: PSID) -> String {
        if sid.is_null() {
            return "none".to_string();
        }
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: sid is a valid SID from a security descriptor; the
        // returned string is owned by the system and freed below.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 || text.is_null() {
            return "?".to_string();
        }
        // SAFETY: text is a NUL-terminated system-allocated wide string.
        let mut wide_len = 0usize;
        unsafe {
            while *text.add(wide_len) != 0 {
                wide_len += 1;
            }
            let units = std::slice::from_raw_parts(text, wide_len);
            let owned = String::from_utf16_lossy(units);
            LocalFree(text.cast::<std::ffi::c_void>());
            owned
        }
    }

    pub fn dacl_report(paths: &[&Path]) -> Vec<String> {
        paths.iter().map(|path| describe_security(path)).collect()
    }

    fn describe_security(path: &Path) -> String {
        let path_w = match std::ffi::OsStr::to_str(path.as_os_str()) {
            Some(_) => wide(&clean_path(path)),
            None => return format!("{}: unreadable path", path.display()),
        };
        let mut owner: PSID = std::ptr::null_mut();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: valid path and out pointers; descriptor freed below.
        let error = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if error != 0 || descriptor.is_null() {
            if !descriptor.is_null() {
                // SAFETY: descriptor allocated by the failed query call.
                unsafe {
                    LocalFree(descriptor.cast::<std::ffi::c_void>());
                }
            }
            return format!("{}: security query failed ({error})", path.display());
        }
        let protection = match DaclControl::read(descriptor) {
            Some(control) if control.protected => "protected",
            Some(control) if control.auto_inherited => "auto-inherited",
            Some(_) => "unprotected",
            None => "unknown",
        };
        let mut out = format!(
            "{}: owner={} dacl={protection}",
            path.display(),
            sid_text(owner)
        );
        if dacl.is_null() {
            out.push_str(" NULL-DACL(allow-all)");
        } else {
            let mut index = 0u32;
            let mut total = 0u32;
            loop {
                let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
                // SAFETY: the descriptor (and its DACL) is alive; GetAce only
                // writes the out pointer for a bounded index.
                if unsafe { GetAce(dacl.cast(), index, &mut ace) } == 0 || ace.is_null() {
                    break;
                }
                total += 1;
                if total <= 8 {
                    // SAFETY: GetAce returned a pointer to a complete ACE.
                    let header = unsafe { &*(ace.cast::<ACE_HEADER>()) };
                    // ACCESS_ALLOWED_ACE_TYPE (0) places the SID at +8,
                    // ACCESS_DENIED_ACE_TYPE (1) carries one extra u32 and
                    // places it at +12; both keep the mask at +4.
                    if matches!(header.AceType, 0 | 1) {
                        let denied = header.AceType == 1;
                        // SAFETY: the ACE body holds the mask and, at the
                        // type-dependent offset, the SID.
                        let (mask, sid) = unsafe {
                            (
                                std::ptr::read_unaligned(ace.cast::<u8>().add(4).cast::<u32>()),
                                ace.cast::<u8>()
                                    .add(if denied { 12 } else { 8 })
                                    .cast::<std::ffi::c_void>(),
                            )
                        };
                        out.push_str(&format!(
                            " ace[{}:0x{mask:08x}:fl=0x{:02x}:sid={}]",
                            if denied { "deny" } else { "allow" },
                            header.AceFlags,
                            sid_text(sid.cast())
                        ));
                    } else {
                        out.push_str(&format!(
                            " ace[type={}:fl=0x{:02x}:size={}]",
                            header.AceType, header.AceFlags, header.AceSize
                        ));
                    }
                }
                index += 1;
            }
            if total > 8 {
                out.push_str(&format!(" +{} more", total - 8));
            }
            if total == 0 {
                out.push_str(" EMPTY-DACL(deny-all)");
            }
        }
        // SAFETY: descriptor allocated by GetNamedSecurityInfoW above; the
        // owner and DACL pointers referenced from it are no longer used.
        unsafe {
            LocalFree(descriptor.cast::<std::ffi::c_void>());
        }
        out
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
        let __started = std::time::Instant::now();
        let super::SandboxRequest {
            program,
            args,
            workspace,
            extra_writable,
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
        let __t_profile = __started.elapsed();
        ensure_null_device_access(sid.0);
        grant_mount_manager_access(sid.0, &workspace);
        grant_ancestor_traverse(&workspace, sid.0);
        let __t_traverse = __started.elapsed();
        grant_access(
            &workspace,
            sid.0,
            FILE_ALL_ACCESS,
            SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            true,
        )?;
        let __t_workspace = __started.elapsed();
        grant_access(
            &temp_dir,
            sid.0,
            FILE_ALL_ACCESS,
            SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            true,
        )?;
        let __t_temp = __started.elapsed();
        // Declared before `extra_active_locks`: locals drop in reverse order,
        // so every user lock closes before the first grant guard attempts the
        // exclusive probe that decides whether to revoke.
        let mut extra_grants: Vec<ExtraRootGrant> = Vec::new();
        let mut extra_active_locks: Vec<OwnedHandle> = Vec::new();
        for extra in extra_writable {
            if !extra.exists() {
                continue;
            }
            let extra = std::fs::canonicalize(extra)?;
            if extra.starts_with(&workspace) {
                // Inside the workspace the child already has full access
                // through the inherited workspace grant; an explicit ACE (and
                // its later revocation) would be pure overhead.
                continue;
            }
            let lock_path = extra_root_lock_path(&profile_name, &extra);
            // Reconcile a crashed predecessor before registering (see
            // `reconcile_stale_extra_grant`): a grant left behind by a killed
            // helper is stripped while the root is provably unused, so it
            // cannot leak into this launch's lifetime accounting.
            if let Err(error) = reconcile_stale_extra_grant(&lock_path, &extra, sid.0) {
                eprintln!(
                    "fcode-winjob: failed to reconcile a stale sandbox grant for {}: {error}",
                    extra.display()
                );
            }
            // Register as an active user of this root before granting, so a
            // finishing launch's revocation cannot slip between this grant
            // and this launch's first file open. A failed open means another
            // process is mid-revocation; retry briefly, then fail closed.
            let mut active = None;
            for _ in 0..40 {
                if let Ok(handle) = open_root_lock(&lock_path, false) {
                    active = Some(handle);
                    break;
                }
                // SAFETY: Sleep(25) just yields; no invariants involved.
                unsafe { Sleep(25) };
            }
            let Some(active) = active else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "another sandbox launch is still finishing its grant cleanup for {}; retry the command",
                        extra.display()
                    ),
                ));
            };
            let grant = {
                grant_ancestor_traverse(&extra, sid.0);
                grant_access(
                    &extra,
                    sid.0,
                    FILE_ALL_ACCESS,
                    SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                    true,
                )
            };
            extra_active_locks.push(active);
            grant?;
            extra_grants.push(ExtraRootGrant {
                root: extra,
                lock_path,
                sid: sid.0,
            });
        }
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

        let __t_roots = __started.elapsed();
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
        let __t_spawn = __started.elapsed();
        // A launch whose pre-execution overhead grew past a second carries
        // no end-to-end clue about which phase owned it: the child's own
        // runtime is not ours to attribute. Name the phase, because slow
        // pre-launch overhead belongs to the machine or its ACLs, not to
        // the command, and CI runners have shown it once already.
        if __t_spawn > std::time::Duration::from_secs(1) {
            eprintln!(
                "fcode-winjob: slow sandbox launch for {program_text}: total {:.1}s \
                 (profile+sid {:.1}s, traverse+devices {:.1}s, workspace grant {:.1}s, \
                 temp grant {:.1}s, extra+program+read-only grants {:.1}s, process spawn {:.1}s)",
                __t_spawn.as_secs_f64(),
                __t_profile.as_secs_f64(),
                (__t_traverse - __t_profile).as_secs_f64(),
                (__t_workspace - __t_traverse).as_secs_f64(),
                (__t_temp - __t_workspace).as_secs_f64(),
                (__t_roots - __t_temp).as_secs_f64(),
                (__t_spawn - __t_roots).as_secs_f64(),
            );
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
        let __t_exit = __started.elapsed();
        if __t_exit - __t_spawn > std::time::Duration::from_secs(3) {
            eprintln!(
                "fcode-winjob: slow sandboxed child {program_text} ran {:.1}s \
                 (launch overhead {:.1}s before it started)",
                (__t_exit - __t_spawn).as_secs_f64(),
                __t_spawn.as_secs_f64(),
            );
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

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::appcontainer::SandboxRequest;
        // Only the test helpers name the well-known-SID type; the library
        // code uses the constants through `IsWellKnownSid` calls.
        use windows_sys::Win32::Security::WELL_KNOWN_SID_TYPE;

        #[test]
        fn a_busy_usage_lock_defers_reconciliation_and_a_free_one_completes_it() {
            // The leftover-grant strip is the documented recovery for a
            // helper killed before it could revoke. It runs only when the
            // exclusive probe proves the root unused; a handle holding the
            // usage lock (a sibling launch, or anything else the same user
            // can open) must defer the strip rather than yank a grant a
            // live command may be using.
            let dir = tempfile::tempdir().expect("tempdir");
            let sid = create_or_derive_profile("fcode-defer-test").expect("sid");
            let read_execute = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            grant_access(
                dir.path(),
                sid.0,
                read_execute,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("grant");
            let granted = read_dacl_bytes(dir.path());
            let lock_path = extra_root_lock_path("fcode-defer-test", dir.path());
            // Hold the lock the way an active launch does: a shared user
            // handle. The exclusive probe's DELETE request then fails with
            // a sharing violation, exactly as between two live commands.
            let holder = open_root_lock(&lock_path, false).expect("shared handle");
            assert!(
                !reconcile_stale_extra_grant(&lock_path, dir.path(), sid.0).expect("reconcile"),
                "a busy usage lock must defer the strip"
            );
            assert_eq!(
                read_dacl_bytes(dir.path()),
                granted,
                "a deferred strip must leave the DACL untouched"
            );
            drop(holder);
            assert!(
                reconcile_stale_extra_grant(&lock_path, dir.path(), sid.0).expect("reconcile"),
                "with the lock free the strip must run"
            );
            assert_ne!(
                read_dacl_bytes(dir.path()),
                granted,
                "the completed strip must remove the explicit grant"
            );
        }

        #[test]
        fn usage_lock_deferrals_name_the_action_the_root_and_the_code() {
            // The deferral lines are the only surviving evidence when a
            // grant outlives the commands that asked for it, so each must
            // say what was deferred, of which root, and why.
            let line = usage_lock_deferral("revocation of its grant", Path::new("C:\\x\\root"), 32);
            assert!(line.starts_with("fcode-winjob: "), "{line}");
            assert!(
                line.contains("deferring revocation of its grant for C:\\x\\root"),
                "{line}"
            );
            assert!(line.contains("code 32"), "{line}");
            let line = usage_lock_deferral(
                "reconciliation of a possibly stale grant",
                Path::new("/y"),
                5,
            );
            assert!(line.contains("code 5"), "{line}");
        }

        #[test]
        fn dacl_report_names_the_owner_and_the_grants() {
            let dir = tempfile::tempdir().expect("tempdir");
            let report = dacl_report(&[dir.path()]).join("; ");
            assert!(report.contains("owner=S-"), "{report}");
            assert!(report.contains("dacl="), "{report}");
            assert!(report.contains("ace[allow:0x"), "{report}");
            assert!(report.contains(":sid=S-"), "{report}");
        }

        #[test]
        fn extra_writable_grant_is_revoked_after_the_child_exits() {
            let dir = tempfile::tempdir().expect("tempdir");
            let workspace = dir.path().join("workspace");
            let temp = dir.path().join("temp");
            let outside = dir.path().join("outside");
            std::fs::create_dir_all(&workspace).expect("workspace");
            std::fs::create_dir_all(&outside).expect("outside");
            let during = outside.join("during.txt");
            let after = outside.join("after.txt");
            let again = outside.join("again.txt");
            // PowerShell with a single-quoted literal path: cmd.exe cannot
            // carry quoted paths through the CreateProcessW argument escaping
            // (it does not understand backslash-escaped quotes).
            let write =
                |path: &Path| format!("Set-Content -LiteralPath '{}' -Value fcode", path.display());
            let run_write = |extra: &[PathBuf], path: &Path| -> io::Result<i32> {
                run(SandboxRequest {
                    program: "powershell.exe",
                    args: &[
                        "-NoProfile".to_string(),
                        "-NonInteractive".to_string(),
                        "-Command".to_string(),
                        write(path),
                    ],
                    workspace: &workspace,
                    extra_writable: extra,
                    cwd: &workspace,
                    temp_dir: &temp,
                    read_only: &[],
                    allow_network: false,
                    extra_env: &[],
                })
            };

            // While the root is an explicit extra root of the launch, writes
            // in it succeed.
            let code = run_write(std::slice::from_ref(&outside), &during).expect("granted run");
            assert_eq!(code, 0, "a granted extra root must be writable");
            assert!(during.exists());

            // A later launch of the same workspace (same profile SID) that
            // omits the root cannot write there: the grant was revoked when
            // the previous launch exited.
            let code = run_write(&[], &after).expect("denied run");
            assert_ne!(code, 0, "an unrequested extra root must not stay open");
            assert!(!after.exists());

            // Requesting the root again re-grants it for that launch.
            let code = run_write(std::slice::from_ref(&outside), &again).expect("re-granted run");
            assert_eq!(code, 0, "an extra root must be grantable again");
            assert!(again.exists());
        }

        /// Number of explicit access-allowed ACEs for `sid` in `path`'s DACL.
        fn explicit_grant_count(path: &Path, sid: PSID) -> usize {
            let path_w = wide(&clean_path(path));
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: valid path and out pointers; descriptor freed below.
            let error = unsafe {
                GetNamedSecurityInfoW(
                    path_w.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut dacl,
                    std::ptr::null_mut(),
                    &mut descriptor,
                )
            };
            assert_eq!(error, 0, "read DACL of {}", path.display());
            let mut count = 0u32;
            let mut entries: *mut EXPLICIT_ACCESS_W = std::ptr::null_mut();
            // SAFETY: dacl points into the descriptor, which is freed after
            // this read; the returned buffer is freed below.
            let read = unsafe { GetExplicitEntriesFromAclW(dacl, &mut count, &mut entries) };
            let mut grants = 0usize;
            if read == 0 && !entries.is_null() {
                for index in 0..count {
                    // SAFETY: index is bounded by the count returned above.
                    let entry = unsafe { &*entries.add(index as usize) };
                    if entry.grfAccessMode == GRANT_ACCESS
                        && entry.Trustee.TrusteeForm == TRUSTEE_IS_SID
                        && !entry.Trustee.ptstrName.is_null()
                        // SAFETY: both pointers reference valid SID values.
                        && unsafe {
                            EqualSid(entry.Trustee.ptstrName.cast::<std::ffi::c_void>(), sid)
                        } != 0
                    {
                        grants += 1;
                    }
                }
                // SAFETY: entries allocated by GetExplicitEntriesFromAclW.
                unsafe { LocalFree(entries.cast::<std::ffi::c_void>()) };
            }
            // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
            unsafe { LocalFree(descriptor.cast::<std::ffi::c_void>()) };
            grants
        }

        /// The current process token's user SID, leaked to the test frame.
        fn current_token_user_sid() -> PSID {
            let mut token: HANDLE = std::ptr::null_mut();
            // SAFETY: current-process pseudo handle and a valid out token.
            let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
            assert_ne!(opened, 0, "open process token");
            let mut size = 0u32;
            // SAFETY: sizing query with a zero-length buffer is the documented pattern.
            unsafe {
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
            }
            let mut buffer = vec![0u8; size.max(1) as usize];
            // SAFETY: buffer sized from the reported requirement.
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    size,
                    &mut size,
                )
            };
            // SAFETY: closes the token handle opened above.
            unsafe { CloseHandle(token) };
            assert_ne!(ok, 0, "read token user");
            let leaked: &'static mut [u8] = buffer.leak();
            // SAFETY: a successful TokenUser query wrote a TOKEN_USER whose
            // Sid pointer references the same (leaked) buffer.
            unsafe { &*(leaked.as_ptr().cast::<TOKEN_USER>()) }.User.Sid
        }

        /// Write a self-relative DACL of raw `(ace_flags, mask, sid)` allow
        /// entries to `path`, optionally marked protected. This produces the
        /// shapes the merge helpers refuse to create, such as an entry that
        /// carries the inherited flag or a DACL whose only entry is a sandbox
        /// grant, so the rebuild invariants can be tested directly.
        fn set_raw_allow_dacl(path: &Path, entries: &[(u8, u32, PSID)], protected: bool) {
            let mut aces: Vec<u8> = Vec::new();
            for (flags, mask, sid) in entries {
                // SAFETY: the sids come from the caller and are valid.
                let sid_len = unsafe { GetLengthSid(*sid) } as usize;
                assert_ne!(sid_len, 0, "sid length");
                let ace_len = (8 + sid_len) as u16;
                aces.push(0); // ACCESS_ALLOWED_ACE_TYPE
                aces.push(*flags);
                aces.extend_from_slice(&ace_len.to_le_bytes());
                aces.extend_from_slice(&mask.to_le_bytes());
                // SAFETY: the sid is valid for the GetLengthSid reported length.
                aces.extend_from_slice(unsafe {
                    std::slice::from_raw_parts((*sid).cast::<u8>(), sid_len)
                });
            }
            let total = 8 + aces.len();
            let mut acl = vec![0u8; total];
            acl[0] = 2; // ACL_REVISION_DS
            acl[2..4].copy_from_slice(&(total as u16).to_le_bytes());
            acl[4..6].copy_from_slice(&(entries.len() as u16).to_le_bytes());
            acl[8..].copy_from_slice(&aces);
            let mut absolute: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
            // SAFETY: plain storage initialized as an absolute descriptor.
            let init = unsafe {
                InitializeSecurityDescriptor(
                    std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                    1,
                )
            };
            assert_ne!(init, 0, "init descriptor");
            // SAFETY: descriptor initialized; the acl buffer outlives the set.
            let dacl_set = unsafe {
                SetSecurityDescriptorDacl(
                    std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                    1,
                    acl.as_mut_ptr().cast(),
                    0,
                )
            };
            assert_ne!(dacl_set, 0, "set descriptor DACL");
            if protected {
                // SAFETY: descriptor valid; sets the protection bit only.
                let ok = unsafe {
                    SetSecurityDescriptorControl(
                        std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                        SE_DACL_PROTECTED,
                        SE_DACL_PROTECTED,
                    )
                };
                assert_ne!(ok, 0, "protect descriptor");
            }
            let path_w = wide(&clean_path(path));
            let mut len = 0u32;
            // SAFETY: sizing call with a null buffer is the documented pattern.
            unsafe {
                MakeSelfRelativeSD(
                    std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                    std::ptr::null_mut(),
                    &mut len,
                );
            }
            assert_ne!(len, 0, "size self-relative descriptor");
            let mut relative = vec![0u8; len as usize];
            // SAFETY: buffer sized by the sizing call above.
            let converted = unsafe {
                MakeSelfRelativeSD(
                    std::ptr::from_mut(&mut absolute).cast::<std::ffi::c_void>(),
                    relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                    &mut len,
                )
            };
            assert_ne!(converted, 0, "self-relative descriptor");
            // SAFETY: valid path and self-relative descriptor built above.
            let applied = unsafe {
                SetFileSecurityW(
                    path_w.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    relative.as_mut_ptr().cast::<std::ffi::c_void>(),
                )
            };
            assert_ne!(applied, 0, "write raw DACL for {}", path.display());
        }

        #[test]
        fn a_repeated_identical_grant_keeps_one_entry_and_still_revokes() {
            // The unchanged-ACL write skip in `grant_access` must not alter
            // the visible DACL: granting the same access twice still leaves
            // exactly one entry for the SID, and revocation still removes it.
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path();
            let sid = create_or_derive_profile("fcode-acl-twice-test").expect("sid");
            let mut sid_text = std::ptr::null_mut();
            // SAFETY: valid SID from the profile above; pointer freed below.
            let converted = unsafe { ConvertSidToStringSidW(sid.0, &mut sid_text) };
            assert_ne!(converted, 0, "sid text");
            let sid_string = {
                // SAFETY: the conversion produced a NUL-terminated string.
                let text = unsafe { std::ffi::CStr::from_ptr(sid_text.cast()) }
                    .to_string_lossy()
                    .into_owned();
                // SAFETY: pointer owned by ConvertSidToStringSidW.
                unsafe { LocalFree(sid_text as HLOCAL) };
                text
            };
            let entries = |sid_string: &str| {
                let report = dacl_report(&[root]).join("; ");
                report.matches(&format!("sid={sid_string}]")).count()
            };
            grant_access(root, sid.0, FILE_ALL_ACCESS, 0, true).expect("first grant");
            let first = entries(&sid_string);
            grant_access(root, sid.0, FILE_ALL_ACCESS, 0, true).expect("identical re-grant");
            assert_eq!(
                entries(&sid_string),
                first,
                "an identical re-grant must not add entries"
            );
            revoke_grants(root, sid.0).expect("revoke");
            assert_eq!(entries(&sid_string), 0, "revocation must clear the entry");
        }

        #[test]
        fn revoking_the_only_grant_never_opens_the_root_to_everyone() {
            // A managed extra root whose DACL holds nothing but the sandbox
            // grant: revoking must remove the grant without ever writing a
            // NULL (allow-all) DACL. The old rebuild asked `SetEntriesInAclW`
            // to build an ACL from zero entries, which succeeds while
            // returning a NULL pointer, and the write turned that into a NULL
            // DACL allowing every account and every container. On a Windows
            // CI runner the next managed lane created under such a root
            // inherited nothing and was born deny-all.
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path();
            let sid = create_or_derive_profile("fcode-acl-revoke-test").expect("sid");
            set_raw_allow_dacl(root, &[(0, FILE_ALL_ACCESS, sid.0)], false);
            revoke_grants(root, sid.0).expect("revoke");
            let report = dacl_report(&[root]).join("; ");
            assert!(
                !report.contains("NULL-DACL"),
                "revocation must not widen access: {report}"
            );
            // Restore owner access so the temp directory can be cleaned up.
            let user = current_token_user_sid();
            set_raw_allow_dacl(root, &[(0, FILE_ALL_ACCESS, user)], false);
        }

        #[test]
        fn a_grant_and_revoke_cycle_keeps_the_full_control_entry_on_the_root() {
            // The managed lane damage on a Windows CI runner started as an
            // extra root whose DACL entries lost their owner during one
            // grant/revoke rebuild and ended as a deny-all lane. The rebuild
            // must keep every pre-existing entry with its full access mask
            // and must never widen or narrow the root around the cycle. (The
            // OS strips the inherited-flag marker on any DACL write, so the
            // marker itself is not an invariant; the entry and its mask are.)
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path().join("root");
            std::fs::create_dir(&root).expect("root dir");
            let user = current_token_user_sid();
            // 0x10 = INHERITED_ACE, 0x03 = CONTAINER|OBJECT inherit.
            set_raw_allow_dacl(&root, &[(0x13, FILE_ALL_ACCESS, user)], true);
            let sid = create_or_derive_profile("fcode-acl-inherit-test").expect("sid");
            grant_access(
                &root,
                sid.0,
                FILE_ALL_ACCESS,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("grant");
            let user_text = sid_text(user);
            let after_grant = dacl_report(&[root.as_path()]).join("; ");
            assert!(
                after_grant.contains(&format!("0x{FILE_ALL_ACCESS:08x}:fl=0x03:sid={user_text}")),
                "grant must keep the pre-existing full-control entry: {after_grant}"
            );
            revoke_grants(&root, sid.0).expect("revoke");
            let after_revoke = dacl_report(&[root.as_path()]).join("; ");
            assert!(
                after_revoke.contains(&format!("0x{FILE_ALL_ACCESS:08x}:fl=0x03:sid={user_text}")),
                "revocation must keep the pre-existing full-control entry: {after_revoke}"
            );
            assert!(
                !after_revoke.contains("NULL-DACL"),
                "revocation must not widen access: {after_revoke}"
            );
            assert!(
                !after_revoke.contains("EMPTY-DACL"),
                "revocation must not deny the root to everyone: {after_revoke}"
            );
            std::fs::read_dir(&root).expect("listing the root must keep working through the cycle");
            std::fs::write(root.join("after.txt"), b"y")
                .expect("owner access survives the grant/revoke cycle");
        }

        #[test]
        fn stale_grant_from_a_dead_helper_is_stripped_when_no_launch_uses_the_root() {
            let dir = tempfile::tempdir().expect("tempdir");
            let workspace = dir.path().join("workspace");
            let outside = dir.path().join("outside");
            std::fs::create_dir_all(&workspace).expect("workspace");
            std::fs::create_dir_all(&outside).expect("outside");
            let workspace = std::fs::canonicalize(&workspace).expect("canonical workspace");
            let outside = std::fs::canonicalize(&outside).expect("canonical outside");
            let profile_name = profile_name_for_workspace(&workspace);
            let sid = create_or_derive_profile(&profile_name).expect("profile");
            let lock_path = extra_root_lock_path(&profile_name, &outside);
            let _ = std::fs::remove_file(&lock_path);

            // What a helper killed between grant and revoke leaves behind:
            // an explicit grant for the reused profile SID and no handle on
            // the usage lock.
            grant_access(
                &outside,
                sid.0,
                FILE_ALL_ACCESS,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("planted grant");
            assert_eq!(explicit_grant_count(&outside, sid.0), 1);

            // With no active user, the next launch's reconciliation strips
            // the leftover entry before re-granting.
            assert!(
                reconcile_stale_extra_grant(&lock_path, &outside, sid.0).expect("reconcile"),
                "an unused root must be reconciled"
            );
            assert_eq!(
                explicit_grant_count(&outside, sid.0),
                0,
                "reconciliation must remove the stale grant"
            );

            // While a launch is using the root, reconciliation must refuse:
            // the grant belongs to that launch and stripping it would break
            // a running command.
            let active = open_root_lock(&lock_path, false).expect("active user");
            grant_access(
                &outside,
                sid.0,
                FILE_ALL_ACCESS,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("planted grant again");
            assert!(
                !reconcile_stale_extra_grant(&lock_path, &outside, sid.0).expect("busy reconcile"),
                "an active user must block reconciliation"
            );
            assert_eq!(explicit_grant_count(&outside, sid.0), 1);
            revoke_grants(&outside, sid.0).expect("cleanup");
            drop(active);
            let _ = std::fs::remove_file(&lock_path);
        }

        fn aligned_acl(bytes: &[u8]) -> Vec<u64> {
            // An ACL starts with u16/u32 fields; the OS hands out aligned
            // buffers, so the test must back its ACL bytes with the same
            // alignment instead of a byte-aligned Vec<u8>.
            let mut backing = vec![0u64; bytes.len().div_ceil(8)];
            let wide = unsafe {
                std::slice::from_raw_parts_mut(backing.as_mut_ptr().cast::<u8>(), bytes.len())
            };
            wide.copy_from_slice(bytes);
            backing
        }

        fn predicate(acl_bytes: &[u8], trustee: PSID, permissions: u32) -> bool {
            predicate_inherit(acl_bytes, trustee, permissions, 0)
        }

        fn predicate_inherit(
            acl_bytes: &[u8],
            trustee: PSID,
            permissions: u32,
            inheritance: u32,
        ) -> bool {
            let backing = aligned_acl(acl_bytes);
            let dacl = backing.as_ptr().cast_mut().cast::<ACL>();
            // SAFETY: `backing` keeps a complete, aligned ACL alive for the
            // call, and `trustee` is a valid SID.
            unsafe { dacl_already_grants(dacl, trustee, permissions, inheritance) }
        }

        fn make_ace(kind: u8, mask: u32, sid: PSID) -> Vec<u8> {
            make_ace_flags(kind, mask, sid, 0)
        }

        fn make_ace_flags(kind: u8, mask: u32, sid: PSID, flags: u8) -> Vec<u8> {
            // SAFETY: `sid` is a valid SID.
            let sid_len = usize::try_from(unsafe { GetLengthSid(sid) }).expect("sid length");
            let size = 8u16 + sid_len as u16;
            let mut ace = vec![kind, flags];
            ace.extend_from_slice(&size.to_le_bytes());
            ace.extend_from_slice(&mask.to_le_bytes());
            // SAFETY: the SID is valid for the length GetLengthSid reported.
            ace.extend_from_slice(unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), sid_len) });
            ace
        }

        fn build_acl(aces: &[Vec<u8>]) -> Vec<u8> {
            let total = 8usize + aces.iter().map(|ace| ace.len()).sum::<usize>();
            let mut bytes = vec![4u8, 0];
            bytes.extend_from_slice(&(total as u16).to_le_bytes());
            bytes.extend_from_slice(&(aces.len() as u16).to_le_bytes());
            bytes.extend_from_slice(&[0, 0]);
            for ace in aces {
                bytes.extend_from_slice(ace);
            }
            bytes
        }

        fn read_dacl_bytes(path: &Path) -> Vec<u8> {
            let path_w = wide(&clean_path(path));
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: valid path and out pointers; the descriptor is freed below.
            let error = unsafe {
                GetNamedSecurityInfoW(
                    path_w.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut dacl,
                    std::ptr::null_mut(),
                    &mut descriptor,
                )
            };
            assert_eq!(error, 0, "read DACL of {}", path.display());
            let bytes = if dacl.is_null() {
                Vec::new()
            } else {
                // SAFETY: the OS-returned DACL is a complete ACL structure.
                unsafe {
                    let header = &*dacl;
                    std::slice::from_raw_parts(dacl.cast::<u8>(), usize::from(header.AclSize))
                        .to_vec()
                }
            };
            // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
            unsafe { LocalFree(descriptor.cast::<std::ffi::c_void>()) };
            bytes
        }

        fn write_dacl_bytes(path: &Path, acl: &[u8]) {
            let mut backing = aligned_acl(acl);
            let path_w = wide(&clean_path(path));
            // SAFETY: valid path; the backing buffer holds a complete ACL.
            let error = unsafe {
                SetNamedSecurityInfoW(
                    path_w.as_ptr().cast_mut(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    backing.as_mut_ptr().cast::<ACL>(),
                    std::ptr::null(),
                )
            };
            assert_eq!(error, 0, "write DACL of {}", path.display());
        }

        fn add_no_propagate_to_grant(acl: &[u8], grantee: PSID) -> Vec<u8> {
            const OBJECT_INHERIT_ACE: u8 = 0x01;
            const CONTAINER_INHERIT_ACE: u8 = 0x02;
            const NO_PROPAGATE_INHERIT_ACE: u8 = 0x04;
            assert!(acl.len() >= 8, "need an ACL header");
            // SAFETY: `grantee` is a valid SID.
            let sid_len = usize::try_from(unsafe { GetLengthSid(grantee) }).expect("sid length");
            let mut found = false;
            let mut bytes = acl.to_vec();
            let mut offset = 8usize;
            while offset + 4 <= bytes.len() {
                let size = usize::from(u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]));
                assert!(size >= 4 && offset + size <= bytes.len(), "well-formed ACE");
                let is_grant = bytes[offset] == ACCESS_ALLOWED_ACE_TYPE
                    && offset + 8 + sid_len <= bytes.len()
                    && &bytes[offset + 8..offset + 8 + sid_len]
                        == unsafe { std::slice::from_raw_parts(grantee.cast::<u8>(), sid_len) };
                if is_grant {
                    // The ACE must already be inheritable for the added
                    // NO_PROPAGATE flag to be valid and harmless.
                    assert_eq!(
                        bytes[offset + 1] & (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE),
                        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
                    );
                    bytes[offset + 1] |= NO_PROPAGATE_INHERIT_ACE;
                    found = true;
                }
                offset += size;
            }
            assert!(found, "the grant written by `grant_access` must be present");
            bytes
        }

        #[test]
        fn dacl_already_grants_reads_grants_and_denials() {
            let sid = create_or_derive_profile("fcode-dacl-predicate-test").expect("sid");
            let other = create_or_derive_profile("fcode-dacl-predicate-other").expect("other sid");
            let read_execute = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            let empty = build_acl(&[]);
            assert!(!predicate(&empty, sid.0, read_execute));

            let granted = build_acl(&[make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0)]);
            assert!(predicate(&granted, sid.0, read_execute));
            assert!(
                !predicate(&granted, sid.0, read_execute | FILE_GENERIC_WRITE),
                "a narrower grant must not cover a wider request"
            );
            assert!(
                !predicate(&granted, other.0, read_execute),
                "a grant to another SID must not count"
            );

            // Separate allows for trustees present in every container token
            // add up, mirroring how token access is the union of its SIDs.
            let split = build_acl(&[
                make_ace(ACCESS_ALLOWED_ACE_TYPE, FILE_GENERIC_READ, sid.0),
                make_ace(ACCESS_ALLOWED_ACE_TYPE, FILE_GENERIC_EXECUTE, sid.0),
            ]);
            assert!(predicate(&split, sid.0, read_execute));

            // A deny of any requested bit anywhere withholds the predicate,
            // regardless of order relative to the allow.
            let denied_after = build_acl(&[
                make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0),
                make_ace(ACCESS_DENIED_ACE_TYPE, FILE_GENERIC_READ, sid.0),
            ]);
            assert!(!predicate(&denied_after, sid.0, read_execute));
            let denied_before = build_acl(&[
                make_ace(ACCESS_DENIED_ACE_TYPE, FILE_GENERIC_READ, sid.0),
                make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0),
            ]);
            assert!(!predicate(&denied_before, sid.0, read_execute));
            // A deny of a bit that was not requested does not withhold.
            // FILE_WRITE_DATA: a raw data bit, disjoint from the generic
            // read/execute masks, which share synchronization rights.
            const FILE_WRITE_DATA: u32 = 0x0000_0002;
            let denied_other = build_acl(&[
                make_ace(ACCESS_DENIED_ACE_TYPE, FILE_WRITE_DATA, sid.0),
                make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0),
            ]);
            assert!(predicate(&denied_other, sid.0, read_execute));

            // The group SID carried by every AppContainer token counts too.
            let group_text = wide("S-1-15-2-2");
            let mut group: PSID = std::ptr::null_mut();
            // SAFETY: valid in/out pointers; success yields a LocalAlloc'd SID.
            assert_ne!(
                unsafe {
                    windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
                        group_text.as_ptr(),
                        std::ptr::addr_of_mut!(group),
                    )
                },
                0
            );
            let group_granted =
                build_acl(&[make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, group)]);
            assert!(
                predicate(&group_granted, sid.0, read_execute),
                "a grant to ALL RESTRICTED APPLICATION PACKAGES covers the container"
            );
            // SAFETY: allocated by ConvertStringSidToSidW (LocalAlloc).
            unsafe { LocalFree(group as HLOCAL) };
        }

        #[test]
        fn dacl_already_grants_only_counts_what_applies_to_the_right_scope() {
            // The skip decision is about the access the write would add:
            // to the object itself now, and to future children through the
            // requested inheritance. An entry must cover each requested
            // bit in each of those scopes before the write is a no-op.
            let sid = create_or_derive_profile("fcode-dacl-scope-test").expect("sid");
            let read_execute = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            const OBJECT_INHERIT_ACE: u8 = 0x01;
            const CONTAINER_INHERIT_ACE: u8 = 0x02;
            const INHERIT_ONLY_ACE: u8 = 0x08;
            let inherit_children = u32::from(OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE);

            // An INHERIT_ONLY allow applies to children only; the object
            // itself stays ungranted, so a caller asking for the object
            // itself must not skip the write.
            let inherit_only = build_acl(&[make_ace_flags(
                ACCESS_ALLOWED_ACE_TYPE,
                read_execute,
                sid.0,
                INHERIT_ONLY_ACE | OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
            )]);
            assert!(
                !predicate(&inherit_only, sid.0, read_execute),
                "an inherit-only entry does not grant the object itself"
            );

            // The caller's grant will inherit to children; a stored entry
            // that does not inherit cannot substitute for it.
            let no_inherit = build_acl(&[make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0)]);
            assert!(
                !predicate_inherit(&no_inherit, sid.0, read_execute, inherit_children),
                "an entry without the requested inheritance must not skip the write"
            );
            // Partial inheritance covers only part of the children scope.
            let partial = build_acl(&[make_ace_flags(
                ACCESS_ALLOWED_ACE_TYPE,
                read_execute,
                sid.0,
                OBJECT_INHERIT_ACE,
            )]);
            assert!(
                !predicate_inherit(&partial, sid.0, read_execute, inherit_children),
                "an entry inheriting only some of the requested scopes must not skip"
            );
            // Full inheritance coverage does.
            let full = build_acl(&[make_ace_flags(
                ACCESS_ALLOWED_ACE_TYPE,
                read_execute,
                sid.0,
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
            )]);
            assert!(
                predicate_inherit(&full, sid.0, read_execute, inherit_children),
                "an entry with the requested inheritance covers both scopes"
            );
            // The scopes are evaluated per requested bit: READ granted only
            // to the object plus EXEC granted to children still leaves
            // children without READ.
            let split_scopes = build_acl(&[
                make_ace(ACCESS_ALLOWED_ACE_TYPE, FILE_GENERIC_READ, sid.0),
                make_ace_flags(
                    ACCESS_ALLOWED_ACE_TYPE,
                    FILE_GENERIC_EXECUTE,
                    sid.0,
                    OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                ),
            ]);
            assert!(
                !predicate_inherit(&split_scopes, sid.0, read_execute, inherit_children),
                "a bit that is granted in only one scope must not satisfy both"
            );
        }

        fn lie_about_ace_size(ace: &mut [u8]) {
            // Shrink the recorded AceSize below the embedded SID's real
            // length: the bytes stay in the buffer (the ACL header still
            // covers them), but any read driven by the ACE's own claim
            // runs past what the entry is allowed to describe.
            assert!(ace.len() > 16, "need a SID longer than the lie");
            ace[2..4].copy_from_slice(&16u16.to_le_bytes());
        }

        #[test]
        fn trustee_lookups_never_trust_a_sid_claimed_past_the_ace_size() {
            // EqualSid reads as many bytes as the SID's own header claims.
            // Without bounding that claim by the ACE's recorded AceSize,
            // an inconsistent or object-shaped entry sends the comparison
            // past the ACL buffer, and the entry can even match a trustee
            // its bytes never actually grant.
            let sid = create_or_derive_profile("fcode-dacl-bounds-test").expect("sid");
            let read_execute = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;

            let mut lying = make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0);
            lie_about_ace_size(&mut lying);
            let acl = build_acl(&[lying]);
            assert!(
                !predicate(&acl, sid.0, read_execute),
                "an entry whose declared SID exceeds its AceSize must not count"
            );
            // SAFETY: `sid.0` is valid and `acl` holds a complete ACL.
            let backing = aligned_acl(&acl);
            // SAFETY: the first ACE starts after the ACL header.
            let first_ace = unsafe { backing.as_ptr().cast::<u8>().add(8) };
            assert!(
                !unsafe { ace_grants_to(first_ace.cast(), sid.0) },
                "revocation must not act on an entry whose SID exceeds its AceSize"
            );

            // Object ACEs carry GUIDs before any SID, so neither question
            // may read a trustee out of them at all.
            let mut object = make_ace(5, read_execute, sid.0); // ACCESS_ALLOWED_OBJECT_ACE_TYPE
            object.splice(8..8, std::iter::repeat_n(0xAB, 32)); // flags + GUID area
            let object_acl = build_acl(&[
                object,
                make_ace(ACCESS_ALLOWED_ACE_TYPE, read_execute, sid.0),
            ]);
            assert!(
                !predicate(&object_acl, sid.0, read_execute),
                "an entry that cannot be interpreted must withhold the skip everywhere"
            );
            // SAFETY: `object_acl`'s backing lives below and the first ACE
            // follows the header.
            let object_backing = aligned_acl(&object_acl);
            let object_ace = unsafe { object_backing.as_ptr().cast::<u8>().add(8) };
            assert!(
                !unsafe { ace_grants_to(object_ace.cast(), sid.0) },
                "an object entry must not be read as a plain grant for revocation either"
            );
        }

        #[test]
        fn grant_access_does_not_rewrite_a_dacl_that_already_grants_the_access() {
            let dir = tempfile::tempdir().expect("tempdir");
            let sid = create_or_derive_profile("fcode-grant-skip-test").expect("sid");
            let read_execute = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            grant_access(
                dir.path(),
                sid.0,
                read_execute,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("first grant");
            let stored = read_dacl_bytes(dir.path());
            // Drift the stored bytes without changing what the DACL lets
            // this SID do on the object itself: add NO_PROPAGATE_INHERIT to
            // the grant ACE's flags. Reordering instead would not survive
            // the OS canonicalising the order on write.
            let drifted = add_no_propagate_to_grant(&stored, sid.0);
            write_dacl_bytes(dir.path(), &drifted);
            assert_eq!(
                read_dacl_bytes(dir.path()),
                drifted,
                "the OS must store the reordered DACL as given for this test to mean anything"
            );
            // The reordered DACL grants the same access under different
            // bytes. The predicate must recognise it and leave the stored
            // DACL alone; before it existed, the rebuild wrote its own
            // canonical order back here, and on Windows that write
            // re-propagates every inherited ACE through the subtree.
            grant_access(
                dir.path(),
                sid.0,
                read_execute,
                SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                true,
            )
            .expect("second grant");
            assert_eq!(
                read_dacl_bytes(dir.path()),
                drifted,
                "an already-granted DACL must not be rewritten"
            );
        }

        fn try_set_owner(path: &Path, owner: PSID) -> bool {
            let path_w = wide(&clean_path(path));
            // SAFETY: valid path; `owner` is a valid SID; the remaining
            // security identifiers are explicitly not being set.
            let error = unsafe {
                SetNamedSecurityInfoW(
                    path_w.as_ptr(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            };
            error == 0
        }

        fn owner_is_well_known(path: &Path, kind: WELL_KNOWN_SID_TYPE) -> bool {
            let path_w = wide(&clean_path(path));
            let mut owner: PSID = std::ptr::null_mut();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: valid path and out pointers; descriptor freed below.
            let error = unsafe {
                GetNamedSecurityInfoW(
                    path_w.as_ptr(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION,
                    &mut owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut descriptor,
                )
            };
            assert_eq!(error, 0, "read owner of {}", path.display());
            // SAFETY: `owner` points into the live descriptor.
            let matched = !owner.is_null() && unsafe { IsWellKnownSid(owner, kind) } != 0;
            // SAFETY: descriptor allocated by GetNamedSecurityInfoW.
            unsafe { LocalFree(descriptor.cast::<std::ffi::c_void>()) };
            matched
        }

        #[test]
        fn a_path_owned_by_the_administrators_group_is_accepted_for_its_members() {
            // Elevated Windows sessions create files owned by
            // BUILTIN\Administrators, and git accepts such a directory for
            // an administrator caller. That is the normal state on CI
            // runners; the probe must agree or managed git distrusts lanes
            // the operator's own git accepts.
            let dir = tempfile::tempdir().expect("tempdir");
            let admins_text = wide("S-1-5-32-544");
            let mut admins: PSID = std::ptr::null_mut();
            // SAFETY: valid in/out pointers; success yields a LocalAlloc'd SID.
            assert_ne!(
                unsafe {
                    windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
                        admins_text.as_ptr(),
                        std::ptr::addr_of_mut!(admins),
                    )
                },
                0
            );
            // Re-owning to a group requires membership (or the take-
            // ownership privilege, which standard users lack too). Sessions
            // the OS refuses cannot observe the rule, so they stop here.
            if !try_set_owner(dir.path(), admins) {
                // SAFETY: allocated by ConvertStringSidToSidW (LocalAlloc).
                unsafe { LocalFree(admins as HLOCAL) };
                return;
            }
            // SAFETY: allocated by ConvertStringSidToSidW (LocalAlloc).
            unsafe { LocalFree(admins as HLOCAL) };
            assert!(
                owner_is_well_known(dir.path(), WinBuiltinAdministratorsSid),
                "the ownership change must have landed for this test to mean anything"
            );
            assert!(
                path_owner_is_current_user(dir.path()).expect("probe"),
                "a directory owned by the Administrators group must be accepted for an administrator"
            );
        }

        #[test]
        fn a_path_whose_owner_cannot_be_read_is_not_accepted() {
            // git reports "failed to get owner" and leaves the verdict at
            // "not owned" (compat/mingw.c, is_path_owned_by_current_sid),
            // and a descriptor without a valid owner falls outside the
            // `sid && IsValidSid(sid)` branch it trusts. A path whose
            // ownership cannot be read is therefore not trusted here
            // either: the same git invocation would refuse it, so
            // accepting would only diverge from the operator's own git.
            // A missing path fails GetNamedSecurityInfoW for the same
            // reason any unreadable descriptor does.
            let missing =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("definitely-not-here-fcode-owner-probe");
            assert!(
                !path_owner_is_current_user(&missing).expect("the probe must answer, not fail"),
                "ownership that cannot be read must not be accepted"
            );
        }

        #[test]
        fn a_path_owned_by_a_foreign_principal_is_rejected() {
            // The counterpart of the administrator rule: an owner that is
            // neither the caller nor the administrators group stays
            // distrusted (git's "dubious ownership").
            let dir = tempfile::tempdir().expect("tempdir");
            let foreign = create_or_derive_profile("fcode-foreign-owner-test").expect("sid");
            if !try_set_owner(dir.path(), foreign.0) {
                return;
            }
            assert!(
                !path_owner_is_current_user(dir.path()).expect("probe"),
                "a directory owned by an unrelated principal must not be trusted"
            );
        }
    }
}
