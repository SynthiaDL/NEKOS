use super::*;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusDown, IfOperStatusUp};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, IpDadStateDeprecated, IpDadStatePreferred,
};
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

#[test]
fn wifi_ipv4_addresses_succeeds() {
    let result = wifi_ipv4_addresses();
    assert!(result.is_ok(), "wifi_ipv4_addresses failed: {result:?}");
}

#[test]
fn preferred_ipv4_source_filters_skip_dad_and_family() {
    assert!(wifi::is_preferred_ipv4_source(
        false,
        IpDadStatePreferred,
        AF_INET,
    ));
    assert!(!wifi::is_preferred_ipv4_source(
        true,
        IpDadStatePreferred,
        AF_INET,
    ));
    assert!(!wifi::is_preferred_ipv4_source(
        false,
        IpDadStateDeprecated,
        AF_INET,
    ));
    assert!(!wifi::is_preferred_ipv4_source(
        false,
        IpDadStatePreferred,
        AF_INET6,
    ));
}

#[test]
fn operational_hardware_wlan_filters_type_status_and_hardware_flag() {
    const HARDWARE_INTERFACE_BIT: u8 = 0x01;
    const FILTER_INTERFACE_BIT: u8 = 0x02;
    const CONNECTOR_PRESENT_BIT: u8 = 0x04;

    assert!(wifi::is_operational_hardware_wlan(
        IF_TYPE_IEEE80211,
        IfOperStatusUp,
        HARDWARE_INTERFACE_BIT,
    ));
    assert!(wifi::is_operational_hardware_wlan(
        IF_TYPE_IEEE80211,
        IfOperStatusUp,
        HARDWARE_INTERFACE_BIT | CONNECTOR_PRESENT_BIT,
    ));
    assert!(!wifi::is_operational_hardware_wlan(
        IF_TYPE_ETHERNET_CSMACD,
        IfOperStatusUp,
        HARDWARE_INTERFACE_BIT,
    ));
    assert!(!wifi::is_operational_hardware_wlan(
        IF_TYPE_IEEE80211,
        IfOperStatusDown,
        HARDWARE_INTERFACE_BIT,
    ));
    assert!(!wifi::is_operational_hardware_wlan(
        IF_TYPE_IEEE80211,
        IfOperStatusUp,
        0,
    ));
    assert!(!wifi::is_operational_hardware_wlan(
        IF_TYPE_IEEE80211,
        IfOperStatusUp,
        FILTER_INTERFACE_BIT,
    ));
}
