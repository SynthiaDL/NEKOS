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
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError,
        HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    };
    #[cfg(test)]
    use windows_sys::Win32::Security::Authorization::SetNamedSecurityInfoW;
    use windows_sys::Win32::Security::Authorization::{
        DENY_ACCESS, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetExplicitEntriesFromAclW, GetSecurityInfo,
        NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, TRUSTEE_IS_SID,
        TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
    };
    #[cfg(test)]
    use windows_sys::Win32::Security::PROTECTED_DACL_SECURITY_INFORMATION;
    use windows_sys::Win32::Security::{
        ACL, CreateWellKnownSid, DACL_SECURITY_INFORMATION, EqualSid, GetLengthSid,
        GetSecurityDescriptorControl, GetTokenInformation, InitializeSecurityDescriptor,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
        SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
        SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetSecurityDescriptorControl,
        SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE,
        WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
        RegOpenKeyExW, RegQueryValueExW,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, OpenThread,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, ResumeThread,
        THREAD_SUSPEND_RESUME,
    };

    pub use windows_sys::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, DEBUG_ONLY_THIS_PROCESS,
    };

    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is an owned valid Win32 handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct OwnedRegKey(HKEY);

    impl Drop for OwnedRegKey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned HKEY opened by `RegOpenKeyExW`.
                unsafe {
                    RegCloseKey(self.0);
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

        /// Queries the number of active processes currently associated with this Job Object.
        ///
        /// # Errors
        /// Returns an OS error if `QueryInformationJobObject` fails.
        pub fn active_process_count(&self) -> io::Result<u32> {
            // SAFETY: `JOBOBJECT_BASIC_ACCOUNTING_INFORMATION` is a plain C struct where zero is valid.
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { mem::zeroed() };
            let info_len = u32::try_from(mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>())
                .map_err(|_| io::Error::other("job object accounting struct size overflow"))?;
            let mut returned: u32 = 0;
            // SAFETY: `self.0` is a valid job handle and `info` points to `info_len` valid bytes.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    info_len,
                    &raw mut returned,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(info.ActiveProcesses)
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

    /// Transfers crash cleanup from the spawning thread's debug connection to the job.
    pub fn detach_debugger(pid: u32) -> io::Result<()> {
        // SAFETY: Windows validates the PID and the calling thread's debug connection.
        if unsafe { windows_sys::Win32::System::Diagnostics::Debug::DebugActiveProcessStop(pid) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Checks the actual UTF-16 command line prepared by Rust for cmd.exe.
    pub fn check_batch_pid(pid: u32) -> io::Result<()> {
        // SAFETY: Win32 validates the PID; the caller retains the original child handle.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle(handle);
        use windows_sys::Wdk::System::Threading::{
            NtQueryInformationProcess, ProcessCommandLineInformation,
        };
        use windows_sys::Win32::Foundation::{RtlNtStatusToDosError, UNICODE_STRING};
        // A Win32 command line holds at most 32,767 UTF-16 units. Include room for
        // the returned UNICODE_STRING header and the trailing NUL.
        let mut buffer = vec![0u64; (65536 + size_of::<UNICODE_STRING>()).div_ceil(8)];
        let bytes = u32::try_from(buffer.len() * 8).map_err(io::Error::other)?;
        let mut returned = 0;
        // SAFETY: The handle is borrowed for this call. The buffer is aligned for
        // UNICODE_STRING on supported Windows targets and owns all 'bytes' bytes.
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                bytes,
                &raw mut returned,
            )
        };
        if status < 0 {
            // SAFETY: This function maps any NTSTATUS value to a Win32 error.
            return Err(win32_error(unsafe { RtlNtStatusToDosError(status) }));
        }
        if (returned as usize) < size_of::<UNICODE_STRING>() {
            return Err(io::Error::other("missing process command line"));
        }
        // SAFETY: The successful query initialized the header. Only its length is read.
        let header = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
        if usize::from(header.Length) / 2 > 8191 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Windows batch command line exceeds cmd.exe's 8191-character limit; use a native .exe or a smaller schema",
            ));
        }
        Ok(())
    }

    /// Resumes all threads belonging to `pid` (used after spawning with `CREATE_SUSPENDED`
    /// and assigning the process to a [`JobObject`]).
    ///
    /// # Errors
    /// Returns an OS error if enumerating, opening, or resuming threads fails, or if no
    /// thread belonging to `pid` was found.
    pub fn resume_process_threads(pid: u32) -> io::Result<()> {
        // SAFETY: `TH32CS_SNAPTHREAD` snapshots all threads in the system.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle(snapshot);

        // SAFETY: `THREADENTRY32` is a plain C struct; `dwSize` is initialized before use.
        let mut entry: THREADENTRY32 = unsafe { mem::zeroed() };
        entry.dwSize = u32::try_from(mem::size_of::<THREADENTRY32>())
            .map_err(|_| io::Error::other("THREADENTRY32 size overflow"))?;

        // SAFETY: `snapshot.0` is a valid snapshot handle and `entry.dwSize` is set.
        if unsafe { Thread32First(snapshot.0, &raw mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }

        let mut resumed = 0usize;
        loop {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: Opening the thread with `THREAD_SUSPEND_RESUME` to resume it.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if thread.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let thread = OwnedHandle(thread);
                // SAFETY: `thread.0` is a valid thread handle with `THREAD_SUSPEND_RESUME`.
                let prev_count = unsafe { ResumeThread(thread.0) };
                if prev_count == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                resumed += 1;
            }
            // SAFETY: `snapshot.0` is a valid snapshot handle and `entry` is valid storage.
            if unsafe { Thread32Next(snapshot.0, &raw mut entry) } == 0 {
                break;
            }
        }

        if resumed == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no threads found for suspended process {pid}"),
            ));
        }
        Ok(())
    }

    /// Returns `true` if a process with `pid` is still active.
    pub fn is_process_alive(pid: u32) -> io::Result<bool> {
        use windows_sys::Win32::Foundation::{
            ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT,
        };
        use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, WaitForSingleObject};
        // SAFETY: OpenProcess validates the PID and returns an owned handle.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER.cast_signed()) {
                Ok(false)
            } else {
                Err(error)
            };
        }
        let handle = OwnedHandle(handle);
        // SAFETY: The handle is valid for synchronization.
        match unsafe { WaitForSingleObject(handle.0, 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(io::Error::last_os_error()),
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

    fn str_to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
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
            ptr::copy_nonoverlapping(
                src_sid.cast::<u8>(),
                sid_buf.0.as_mut_ptr().cast::<u8>(),
                sid_len,
            );
        }
        Ok(sid_buf)
    }

    fn well_known_sid(sid_type: WELL_KNOWN_SID_TYPE) -> io::Result<SidBuffer> {
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut buf = SidBuffer::zeroed(size as usize);
        // SAFETY: `buf` has `SECURITY_MAX_SID_SIZE` bytes of capacity for the created SID.
        let ok =
            unsafe { CreateWellKnownSid(sid_type, ptr::null_mut(), buf.as_psid(), &raw mut size) };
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

    fn build_private_dacl() -> io::Result<(*mut ACL, LocalAllocGuard)> {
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
        Ok((new_dacl, LocalAllocGuard(new_dacl.cast())))
    }

    /// Atomically creates `path` with a protected private DACL granting full access only to
    /// the current user, `LocalSystem`, and `BuiltinAdministrators`.
    ///
    /// Returns `Ok(true)` if the directory was newly created, or `Ok(false)` if it already
    /// existed (in which case callers should verify its type, reparse-point status, and ACL).
    ///
    /// # Errors
    /// Returns an OS error if building the security descriptor or creating the directory fails.
    pub fn create_private_directory(path: &Path) -> io::Result<bool> {
        let wide_path = path_to_wide_null(path)?;
        let (new_dacl, _dacl_guard) = build_private_dacl()?;

        // SAFETY: `SECURITY_DESCRIPTOR` is initialized via `InitializeSecurityDescriptor`.
        let mut sd: SECURITY_DESCRIPTOR = unsafe { mem::zeroed() };
        let sd_ptr: PSECURITY_DESCRIPTOR = (&raw mut sd).cast();
        // SAFETY: `sd_ptr` points to valid `SECURITY_DESCRIPTOR` storage.
        if unsafe { InitializeSecurityDescriptor(sd_ptr, SECURITY_DESCRIPTOR_REVISION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `sd_ptr` is initialized and `new_dacl` remains alive until `CreateDirectoryW` returns.
        if unsafe { SetSecurityDescriptorDacl(sd_ptr, 1, new_dacl, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Setting `SE_DACL_PROTECTED` prevents inheriting parent ACEs at creation time.
        if unsafe { SetSecurityDescriptorControl(sd_ptr, SE_DACL_PROTECTED, SE_DACL_PROTECTED) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }

        let sa = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(mem::size_of::<SECURITY_ATTRIBUTES>())
                .map_err(|_| io::Error::other("SECURITY_ATTRIBUTES size overflow"))?,
            lpSecurityDescriptor: sd_ptr,
            bInheritHandle: 0,
        };

        // SAFETY: `wide_path` is NUL-terminated UTF-16 and `sa` references valid descriptor storage.
        if unsafe { CreateDirectoryW(wide_path.as_ptr(), &raw const sa) } != 0 {
            return Ok(true);
        }
        // SAFETY: `GetLastError` reads the calling thread's last Win32 error code.
        let err = unsafe { GetLastError() };
        if err == ERROR_ALREADY_EXISTS {
            return Ok(false);
        }
        Err(win32_error(err))
    }

    /// Applies a protected DACL to `path` granting full access only to the current user,
    /// `LocalSystem`, and `BuiltinAdministrators`.
    ///
    /// # Errors
    /// Returns an OS error if querying SIDs, building the ACL, or applying the DACL fails.
    #[cfg(test)]
    fn ensure_private_directory_acl(path: &Path) -> io::Result<()> {
        let mut wide_path = path_to_wide_null(path)?;
        let (new_dacl, _dacl_guard) = build_private_dacl()?;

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

    fn open_non_reparse_directory(path: &Path) -> io::Result<OwnedHandle> {
        let wide_path = path_to_wide_null(path)?;
        // Open the directory itself without following reparse points so metadata and security
        // checks inspect the exact same kernel object.
        // SAFETY: `wide_path` is NUL-terminated UTF-16.
        let raw_handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                READ_CONTROL | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if raw_handle == INVALID_HANDLE_VALUE || raw_handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle(raw_handle);

        // SAFETY: `BY_HANDLE_FILE_INFORMATION` is a plain C struct where zero is valid.
        let mut file_info: BY_HANDLE_FILE_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: `handle.0` is a valid file handle and `file_info` is valid out storage.
        if unsafe { GetFileInformationByHandle(handle.0, &raw mut file_info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if (file_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory is a reparse point",
            ));
        }
        if (file_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "path is not a directory",
            ));
        }
        Ok(handle)
    }

    fn verify_dacl_entries(
        dacl: *mut ACL,
        user_sid: &mut SidBuffer,
        system_sid: &mut SidBuffer,
        admins_sid: &mut SidBuffer,
    ) -> io::Result<()> {
        let mut count: u32 = 0;
        let mut entries_ptr: *mut EXPLICIT_ACCESS_W = ptr::null_mut();
        // SAFETY: `dacl` is a valid ACL owned by the caller's live security descriptor.
        let err = unsafe { GetExplicitEntriesFromAclW(dacl, &raw mut count, &raw mut entries_ptr) };
        if err != ERROR_SUCCESS {
            return Err(win32_error(err));
        }
        let _entries_guard = LocalAllocGuard(entries_ptr.cast());

        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory DACL has no explicit entries",
            ));
        }
        if entries_ptr.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory DACL returned null explicit entries",
            ));
        }

        // SAFETY: `count > 0` and `entries_ptr` is non-null, pointing to `count` valid elements.
        let entries = unsafe { slice::from_raw_parts(entries_ptr, count as usize) };
        let mut user_has_full_inherited_access = false;
        for entry in entries {
            if entry.grfAccessMode == DENY_ACCESS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL contains a DENY entry",
                ));
            }
            if entry.grfAccessMode != GRANT_ACCESS && entry.grfAccessMode != SET_ACCESS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL contains an unsupported access entry",
                ));
            }
            if entry.Trustee.TrusteeForm != TRUSTEE_IS_SID || entry.Trustee.ptstrName.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL contains a non-SID granting entry",
                ));
            }
            let trustee_sid: PSID = entry.Trustee.ptstrName.cast();
            // SAFETY: `trustee_sid` and each expected SID are valid SID pointers.
            let is_user = unsafe { EqualSid(trustee_sid, user_sid.as_psid()) != 0 };
            // SAFETY: `trustee_sid` and each expected SID are valid SID pointers.
            let allowed = is_user
                || unsafe {
                    EqualSid(trustee_sid, system_sid.as_psid()) != 0
                        || EqualSid(trustee_sid, admins_sid.as_psid()) != 0
                };
            if !allowed {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory DACL grants access to an unauthorized SID",
                ));
            }
            if is_user
                && entry.grfInheritance
                    & (windows_sys::Win32::Security::INHERIT_ONLY_ACE
                        | windows_sys::Win32::Security::NO_PROPAGATE_INHERIT_ACE)
                    == 0
                && (entry.grfAccessPermissions & FILE_ALL_ACCESS) == FILE_ALL_ACCESS
                && (entry.grfInheritance & SUB_CONTAINERS_AND_OBJECTS_INHERIT)
                    == SUB_CONTAINERS_AND_OBJECTS_INHERIT
            {
                user_has_full_inherited_access = true;
            }
        }

        if !user_has_full_inherited_access {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory DACL does not grant the current user full inherited access",
            ));
        }

        Ok(())
    }

    /// Keeps the verified directory from being renamed, deleted or converted into a reparse point.
    pub struct PrivateDirectory {
        _handle: OwnedHandle,
    }

    /// Verifies that `path` is a non-reparse-point directory owned by an allowed principal,
    /// with a protected DACL granting access only to the current user, `LocalSystem`, or
    /// `BuiltinAdministrators`, and granting the current user full inherited access.
    ///
    /// # Errors
    /// Returns [`io::ErrorKind::PermissionDenied`] if the path is a reparse point, not a
    /// directory, has an unauthorized owner, has an unprotected or empty/null DACL, denies
    /// access to the current user, grants access to any unauthorized principal, or does not
    /// grant the current user full inherited access.
    pub fn open_private_directory(path: &Path) -> io::Result<PrivateDirectory> {
        let handle = open_non_reparse_directory(path)?;
        let mut user_sid = current_user_sid()?;
        let mut system_sid = well_known_sid(WinLocalSystemSid)?;
        let mut admins_sid = well_known_sid(WinBuiltinAdministratorsSid)?;

        let mut owner: PSID = ptr::null_mut();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `handle.0` is a valid handle opened with `READ_CONTROL` and output pointers are valid.
        let err = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &raw mut owner,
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

        if owner.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory has no owner SID",
            ));
        }
        // SAFETY: `owner` and each expected SID are valid SID pointers.
        let owner_allowed = unsafe {
            EqualSid(owner, user_sid.as_psid()) != 0
                || EqualSid(owner, system_sid.as_psid()) != 0
                || EqualSid(owner, admins_sid.as_psid()) != 0
        };
        if !owner_allowed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory is owned by an unauthorized SID",
            ));
        }

        let mut control: u16 = 0;
        let mut revision: u32 = 0;
        // SAFETY: `sd` is a valid security descriptor owned by `_sd_guard`.
        if unsafe { GetSecurityDescriptorControl(sd, &raw mut control, &raw mut revision) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if (control & SE_DACL_PROTECTED) == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory DACL is not protected from inheritance",
            ));
        }

        if dacl.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory has a null DACL",
            ));
        }

        verify_dacl_entries(dacl, &mut user_sid, &mut system_sid, &mut admins_sid)?;
        Ok(PrivateDirectory { _handle: handle })
    }

    /// Returns `true` if Claude Code registry-based managed settings exist under
    /// `HKLM\SOFTWARE\Policies\ClaudeCode` or `HKCU\SOFTWARE\Policies\ClaudeCode`
    /// with a non-empty `Settings` string value.
    #[must_use]
    pub fn has_claude_registry_managed_settings() -> io::Result<bool> {
        let subkey = str_to_wide_null(r"SOFTWARE\Policies\ClaudeCode");
        let value_name = str_to_wide_null("Settings");
        for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            if registry_has_nonempty_string(hive, &subkey, &value_name)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn registry_has_nonempty_string(
        hive: HKEY,
        subkey: &[u16],
        value_name: &[u16],
    ) -> io::Result<bool> {
        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: `subkey` is NUL-terminated UTF-16 and `hkey` is valid out storage.
        let status = unsafe { RegOpenKeyExW(hive, subkey.as_ptr(), 0, KEY_READ, &raw mut hkey) };
        if status == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(win32_error(status));
        }
        let key = OwnedRegKey(hkey);

        let mut value_type: u32 = 0;
        let mut byte_len: u32 = 0;
        // SAFETY: Querying type and size of `value_name` with null data buffer.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value_name.as_ptr(),
                ptr::null(),
                &raw mut value_type,
                ptr::null_mut(),
                &raw mut byte_len,
            )
        };
        if status == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(win32_error(status));
        }
        if value_type != REG_SZ && value_type != REG_EXPAND_SZ {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Claude Settings registry value type",
            ));
        }

        let mut units = vec![0u16; (byte_len as usize).div_ceil(2)];
        let mut read_len = byte_len;
        // SAFETY: `units` has at least `read_len` bytes of writable capacity.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value_name.as_ptr(),
                ptr::null(),
                &raw mut value_type,
                units.as_mut_ptr().cast::<u8>(),
                &raw mut read_len,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(win32_error(status));
        }
        let actual_units = (read_len as usize) / 2;
        let text = String::from_utf16_lossy(&units[..actual_units]);
        Ok(!text.trim_end_matches('\0').trim().is_empty())
    }

    /// Returns `true` if `metadata` describes a Windows reparse point (e.g. symlink or junction).
    #[must_use]
    pub fn is_reparse_point(metadata: &Metadata) -> bool {
        (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn create_private_directory_produces_protected_acl_and_rejects_inherited_dir() {
            let root =
                std::env::temp_dir().join(format!("nekos-win-iso-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();

            // A normal directory created with std::fs::create_dir inherits parent permissions
            // and must be rejected by verify_private_directory_acl.
            let inherited = root.join("inherited");
            std::fs::create_dir(&inherited).unwrap();
            assert!(open_private_directory(&inherited).is_err());

            // An atomically created private directory must pass immediately.
            let private = root.join("private");
            assert!(create_private_directory(&private).unwrap());
            assert!(!create_private_directory(&private).unwrap());
            open_private_directory(&private).unwrap();

            let _ = std::fs::remove_dir_all(&root);
        }

        #[test]
        fn empty_dacl_is_rejected_safely() {
            let root = std::env::temp_dir()
                .join(format!("nekos-win-iso-empty-dacl-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();

            let target = root.join("empty-dacl");
            assert!(create_private_directory(&target).unwrap());

            // Apply an empty protected DACL (0 ACEs) to verify zero-entry handling without UB.
            let mut empty_dacl = ACL::default();
            // SAFETY: The ACL header provides exactly the space required for zero ACEs.
            assert_ne!(
                unsafe {
                    windows_sys::Win32::Security::InitializeAcl(
                        &raw mut empty_dacl,
                        u32::try_from(size_of::<ACL>()).unwrap(),
                        windows_sys::Win32::Security::ACL_REVISION,
                    )
                },
                0
            );

            let mut wide = path_to_wide_null(&target).unwrap();
            // SAFETY: Applying the empty DACL to the test directory.
            let err = unsafe {
                SetNamedSecurityInfoW(
                    wide.as_mut_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &raw mut empty_dacl,
                    ptr::null_mut(),
                )
            };
            assert_eq!(err, ERROR_SUCCESS);

            let verify_err = open_private_directory(&target)
                .err()
                .expect("empty DACL accepted");
            assert_eq!(verify_err.kind(), io::ErrorKind::PermissionDenied);

            // Restore permissions so cleanup succeeds.
            ensure_private_directory_acl(&target).unwrap();
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

#[cfg(windows)]
pub use windows::*;
