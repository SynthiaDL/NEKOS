use super::*;
use windows_sys::Win32::Security::Authorization::SetNamedSecurityInfoW;
use windows_sys::Win32::Security::PROTECTED_DACL_SECURITY_INFORMATION;

/// Applies a protected DACL to `path` granting full access only to the current user,
/// `LocalSystem`, and `BuiltinAdministrators`.
///
/// # Errors
/// Returns an OS error if querying SIDs, building the ACL, or applying the DACL fails.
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
