use super::win32_error;
use std::{io, net::Ipv4Addr, ptr, slice};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND, ERROR_SUCCESS},
    NetworkManagement::{
        IpHelper::{
            FreeMibTable, GetIfEntry2, GetUnicastIpAddressTable, IF_TYPE_IEEE80211, MIB_IF_ROW2,
            MIB_UNICASTIPADDRESS_ROW, MIB_UNICASTIPADDRESS_TABLE,
        },
        Ndis::{IF_OPER_STATUS, IfOperStatusUp},
    },
    Networking::WinSock::{ADDRESS_FAMILY, AF_INET, IpDadStatePreferred, NL_DAD_STATE},
};

/// Bit 0 (`HardwareInterface`) in `MIB_IF_ROW2::InterfaceAndOperStatusFlags`.
const HARDWARE_INTERFACE_FLAG: u8 = 0x01;

struct Addresses(*mut MIB_UNICASTIPADDRESS_TABLE);

impl Drop for Addresses {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an exclusively owned non-null allocation from `GetUnicastIpAddressTable`.
            unsafe {
                FreeMibTable(self.0.cast());
            }
        }
    }
}

pub(super) fn is_preferred_ipv4_source(
    skip_as_source: bool,
    dad_state: NL_DAD_STATE,
    family: ADDRESS_FAMILY,
) -> bool {
    !skip_as_source && dad_state == IpDadStatePreferred && family == AF_INET
}

pub(super) fn is_operational_hardware_wlan(
    if_type: u32,
    oper_status: IF_OPER_STATUS,
    flags_bitfield: u8,
) -> bool {
    if_type == IF_TYPE_IEEE80211
        && oper_status == IfOperStatusUp
        && (flags_bitfield & HARDWARE_INTERFACE_FLAG) != 0
}

/// Preferred IPv4 source addresses on operational hardware WLAN interfaces.
///
/// # Errors
/// Returns an OS error if the address or interface snapshot cannot be read, or
/// an error if Windows returns a null address table or an out-of-range entry count.
pub fn wifi_ipv4_addresses() -> io::Result<Vec<Ipv4Addr>> {
    let mut table = ptr::null_mut();
    // SAFETY: `table` is a writable out pointer; on success IP Helper allocates the table.
    let status = unsafe { GetUnicastIpAddressTable(AF_INET, &raw mut table) };
    if status != ERROR_SUCCESS {
        return Err(win32_error(status));
    }
    if table.is_null() {
        return Err(io::Error::other("GetUnicastIpAddressTable returned null"));
    }
    let table = Addresses(table);
    // SAFETY: `table.0` is a valid non-null `MIB_UNICASTIPADDRESS_TABLE` owned by `table`.
    let entry_count = usize::try_from(unsafe { (*table.0).NumEntries })
        .map_err(|_| io::Error::other("unicast address table entry count overflow"))?;
    if entry_count == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: `Table` is a variable-length array of `entry_count` initialized rows.
    // Using its field address preserves struct padding, and `table` keeps the allocation alive.
    let rows: &[MIB_UNICASTIPADDRESS_ROW] =
        unsafe { slice::from_raw_parts((&raw const (*table.0).Table).cast(), entry_count) };
    let mut addresses = Vec::new();
    for row in rows {
        // SAFETY: `si_family` is the common initial tag of the initialized `SOCKADDR_INET` union.
        let family = unsafe { row.Address.si_family };
        if !is_preferred_ipv4_source(row.SkipAsSource, row.DadState, family) {
            continue;
        }
        let mut interface = MIB_IF_ROW2 {
            InterfaceLuid: row.InterfaceLuid,
            ..MIB_IF_ROW2::default()
        };
        // SAFETY: `interface` is writable and initialized with `InterfaceLuid`.
        let status = unsafe { GetIfEntry2(&raw mut interface) };
        if status == ERROR_FILE_NOT_FOUND || status == ERROR_NOT_FOUND {
            continue;
        }
        if status != ERROR_SUCCESS {
            return Err(win32_error(status));
        }
        if is_operational_hardware_wlan(
            interface.Type,
            interface.OperStatus,
            interface.InterfaceAndOperStatusFlags._bitfield,
        ) {
            // SAFETY: `is_preferred_ipv4_source` verified `row.Address.si_family == AF_INET`,
            // so the `Ipv4` union arm is active; `S_addr` stores the four octets in network byte order.
            let bytes = unsafe { row.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes() };
            addresses.push(Ipv4Addr::from(bytes));
        }
    }
    Ok(addresses)
}
