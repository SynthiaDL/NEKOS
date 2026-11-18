#![cfg_attr(not(windows), forbid(unsafe_code))]

//! Windows-only process and filesystem isolation primitives for NEKOS.
//!
//! This crate isolates all `unsafe` Win32 FFI calls behind a safe Rust API so
//! that all other crates in the workspace can keep `unsafe_code = "forbid"`.

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fs::Metadata;
    use std::io;
    use std::mem;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;
    use std::ptr;
    use std::slice;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError, HANDLE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        EXPLICIT_ACCESS_W, GetExplicitEntriesFromAclW, GetNamedSecurityInfoW, GRANT_ACCESS,
        NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW,
        TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        ACL, CreateWellKnownSid, DACL_SECURITY_INFORMATION, EqualSid, GetLengthSid,
        GetTokenInformation, PSECURITY_DESCRIPTOR, PROTECTED_DACL_SECURITY_INFORMATION, PSID,
        SECURITY_MAX_SID_SIZE, SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER,
        TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    pub use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned non-null Win32 handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalAllocGuard(*mut c_void);

    impl Drop for LocalAllocGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a Win32 API that documents `LocalFree` cleanup.
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    /// Alignment-safe buffer holding a Win32 SID.
    struct SidBuffer(Vec<u64>);

    impl SidBuffer {
        fn zeroed(byte_len: usize) -> Self {
            let words = byte_len.div_ceil(mem::size_of::<u64>());
            Self(vec![0u64; words])
        }

        fn as_psid(&mut self) -> PSID {
            self.0.as_mut_ptr().cast()
        }
    }

    /// An anonymous Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    pub struct JobObject(HANDLE);

    // SAFETY: Win32 job object handles are kernel-managed and safe to send across threads.
    unsafe impl Send for JobObject {}
    // SAFETY: All methods on `JobObject` take `&self` and call thread-safe Win32 handle APIs.
    unsafe impl Sync for JobObject {}

    impl JobObject {
        /// Creates a new anonymous Job Object that terminates assigned processes on handle close.
        ///
        /// # Errors
        /// Returns an OS error if creating or configuring the Job Object fails.
        pub fn new() -> io::Result<Self> {
            // SAFETY: Passing null security attributes and null name creates an anonymous job object.
            let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(handle);

            // SAFETY: `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` is a plain C struct where zero is valid.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let info_len = u32::try_from(mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .map_err(|_| io::Error::other("job object limit struct size overflow"))?;

            // SAFETY: `job.0` is a valid job handle and `info` points to `info_len` valid bytes.
            let ok = unsafe {
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    info_len,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }

            Ok(job)
        }

        /// Assigns the process with the given `pid` to this Job Object.
        ///
        /// # Errors
        /// Returns an OS error if opening the process or assigning it to the job fails.
        pub fn assign_pid(&self, pid: u32) -> io::Result<()> {
            // SAFETY: `OpenProcess` is safe to call with a valid access mask and PID.
            let raw_process = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            if raw_process.is_null() {
                return Err(io::Error::last_os_error());
            }
            let process = OwnedHandle(raw_process);

            // SAFETY: Both `self.0` and `process.0` are valid non-null Win32 handles.
            let ok = unsafe { AssignProcessToJobObject(self.0, process.0) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Terminates all processes currently associated with this Job Object.
        ///
        /// # Errors
        /// Returns an OS error if `TerminateJobObject` fails.
        pub fn terminate(&self, exit_code: u32) -> io::Result<()> {
            // SAFETY: `self.0` is a valid non-null job object handle.
            let ok = unsafe { TerminateJobObject(self.0, exit_code) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned non-null job object handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn win32_error(code: u32) -> io::Error {
        io::Error::from_raw_os_error(code.cast_signed())
    }

    fn path_to_wide_null(path: &Path) -> io::Result<Vec<u16>> {
        let mut wide = Vec::new();
        for unit in path.as_os_str().encode_wide() {
            if unit == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "path contains an interior NUL character",
                ));
            }
            wide.push(unit);
        }
        wide.push(0);
        Ok(wide)
    }

    fn current_user_sid() -> io::Result<SidBuffer> {
        let mut raw_token: HANDLE = ptr::null_mut();
        // SAFETY: `GetCurrentProcess` returns a valid pseudo-handle and `raw_token` is valid out storage.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut raw_token) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle(raw_token);

        let mut needed: u32 = 0;
        // SAFETY: Querying required buffer size with a null buffer and zero length.
        unsafe {
            GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &raw mut needed);
        }
        // SAFETY: `GetLastError` reads the calling thread's last Win32 error code.
        let err = unsafe { GetLastError() };
        if err != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
            return Err(win32_error(err));
        }

        let mut token_buf = SidBuffer::zeroed(needed as usize);
        // SAFETY: `token_buf` is 8-byte aligned and has at least `needed` bytes.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                token_buf.0.as_mut_ptr().cast(),
                needed,
                &raw mut needed,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: `GetTokenInformation(TokenUser)` initializes a `TOKEN_USER` at the start of `token_buf`.
        let token_user = unsafe { &*token_buf.0.as_ptr().cast::<TOKEN_USER>() };
        let src_sid = token_user.User.Sid;
        // SAFETY: `src_sid` is a valid SID returned by `GetTokenInformation`.
        let sid_len = unsafe { GetLengthSid(src_sid) } as usize;
        let mut sid_buf = SidBuffer::zeroed(sid_len);
        // SAFETY: `src_sid` and `sid_buf` are non-overlapping and have `sid_len` bytes.
        unsafe {
            ptr::copy_nonoverlapping(src_sid.cast::<u8>(), sid_buf.0.as_mut_ptr().cast::<u8>(), sid_len);
        }
        Ok(sid_buf)
    }

    fn well_known_sid(sid_type: WELL_KNOWN_SID_TYPE) -> io::Result<SidBuffer> {
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut buf = SidBuffer::zeroed(size as usize);
        // SAFETY: `buf` has `SECURITY_MAX_SID_SIZE` bytes of capacity for the created SID.
        let ok = unsafe { CreateWellKnownSid(sid_type, ptr::null_mut(), buf.as_psid(), &raw mut size) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(buf)
    }

    fn explicit_access_for_sid(sid: PSID) -> EXPLICIT_ACCESS_W {
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_ALL_ACCESS,
            grfAccessMode: SET_ACCESS,
            grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: sid.cast(),
            },
        }
    }

    /// Applies a protected DACL to `path` granting full access only to the current user,
    /// `LocalSystem`, and `BuiltinAdministrators`.
    ///
    /// # Errors
    /// Returns an OS error if querying SIDs, building the ACL, or applying the DACL fails.
    pub fn ensure_private_directory_acl(path: &Path) -> io::Result<()> {
        let mut wide_path = path_to_wide_null(path)?;
        let mut user_sid = current_user_sid()?;
        let mut system_sid = well_known_sid(WinLocalSystemSid)?;
        let mut admins_sid = well_known_sid(WinBuiltinAdministratorsSid)?;

        let entries = [
            explicit_access_for_sid(user_sid.as_psid()),
            explicit_access_for_sid(system_sid.as_psid()),
            explicit_access_for_sid(admins_sid.as_psid()),
        ];

        let mut new_dacl: *mut ACL = ptr::null_mut();
        // SAFETY: `entries` contains 3 valid `EXPLICIT_ACCESS_W` structs referencing live SID buffers.
        let err = unsafe {
            SetEntriesInAclW(
                u32::try_from(entries.len()).unwrap_or(3),
                entries.as_ptr(),
                ptr::null(),
                &raw mut new_dacl,
            )
        };
        if err != ERROR_SUCCESS {
            return Err(win32_error(err));
        }
        let _dacl_guard = LocalAllocGuard(new_dacl.cast());

        // SAFETY: `wide_path` is NUL-terminated UTF-16 and `new_dacl` is a valid ACL.
        let err = unsafe {
            SetNamedSecurityInfoW(
                wide_path.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                new_dacl,
                ptr::null_mut(),
            )
        };
        if err != ERROR_SUCCESS {
            return Err(win32_error(err));
        }

        Ok(())
    }

    /// Verifies that `path`'s DACL only grants access to the current user, `LocalSystem`,
    /// or `BuiltinAdministrators`.
    ///
    /// # Errors
    /// Returns [`io::ErrorKind::PermissionDenied`] if the DACL is null or grants access to
    /// any other principal, or another OS error if querying security info fails.
    pub fn verify_private_directory_acl(path: &Path) -> io::Result<()> {
        let wide_path = path_to_wide_null(path)?;
        let mut user_sid = current_user_sid()?;
        let mut system_sid = well_known_sid(WinLocalSystemSid)?;
        let mut admins_sid = well_known_sid(WinBuiltinAdministratorsSid)?;

        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `wide_path` is NUL-terminated UTF-16 and output pointers are valid.
        let err = unsafe {
            GetNamedSecurityInfoW(
                wide_path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut dacl,
                ptr::null_mut(),
                &raw mut sd,
            )
        };
        if err != ERROR_SUCCESS {
            return Err(win32_error(err));
        }
        let _sd_guard = LocalAllocGuard(sd);

        if dacl.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory has a null DACL",
            ));
        }

        let mut count: u32 = 0;
        let mut entries_ptr: *mut EXPLICIT_ACCESS_W = ptr::null_mut();
        // SAFETY: `dacl` is a valid ACL owned by `sd` which remains alive for this scope.
        let err = unsafe { GetExplicitEntriesFromAclW(dacl, &raw mut count, &raw mut entries_ptr) };
        if err != ERROR_SUCCESS {
            return Err(win32_error(err));
        }
        let _entries_guard = LocalAllocGuard(entries_ptr.cast());

        if count > 0 && entries_ptr.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory DACL returned null explicit entries",
            ));
        }

        // SAFETY: `GetExplicitEntriesFromAclW` allocated `count` valid `EXPLICIT_ACCESS_W` elements.
        let entries = unsafe { slice::from_raw_parts(entries_ptr, count as usize) };
        for entry in entries {
            if entry.grfAccessMode != GRANT_ACCESS && entry.grfAccessMode != SET_ACCESS {
                continue;
            }
            if entry.Trustee.TrusteeForm != TRUSTEE_IS_SID || entry.Trustee.ptstrName.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL contains a non-SID granting entry",
                ));
            }
            let trustee_sid: PSID = entry.Trustee.ptstrName.cast();
            // SAFETY: `trustee_sid` and each expected SID are valid SID pointers.
            let allowed = unsafe {
                EqualSid(trustee_sid, user_sid.as_psid()) != 0
                    || EqualSid(trustee_sid, system_sid.as_psid()) != 0
                    || EqualSid(trustee_sid, admins_sid.as_psid()) != 0
            };
            if !allowed {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL grants access to an unauthorized SID",
                ));
            }
        }

        Ok(())
    }

    /// Returns `true` if `metadata` describes a Windows reparse point (e.g. symlink or junction).
    #[must_use]
    pub fn is_reparse_point(metadata: &Metadata) -> bool {
        (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
}

#[cfg(windows)]
pub use windows::*;
