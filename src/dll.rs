//! System libraries that are loaded only when they are needed.
//!
//! Linked normally, Windows would load all of them when the program starts, and
//! would look for them in the folder of the program first. Here each is loaded at
//! its first use and only from System32: a fake DLL in the Downloads folder cannot
//! run with administrator rights, and an unused library takes no memory.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

/// Stands for a function that was not found; no function has this address.
const MISSING: usize = 1;

fn find(slot: &AtomicUsize, dll: *const u16, name: &'static str) -> usize {
    let known = slot.load(Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let at = unsafe {
        let lib = LoadLibraryExW(dll, null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let f = if lib.is_null() { None } else { GetProcAddress(lib, name.as_ptr()) };
        f.map_or(MISSING, |f| f as usize)
    };
    slot.store(at, Ordering::Relaxed);
    at
}

/// `= value` is the result when the library or the function does not exist.
macro_rules! system_dll {
    ($module:ident, $dll:literal, $($sys:ident)::+,
     $($name:ident($($a:ident: $t:ty),* $(,)?) -> $r:ty = $missing:expr;)*) => {
        #[allow(non_snake_case, unused_imports, clippy::unused_unit)]
        pub mod $module {
            use super::*;
            use std::ffi::c_void;
            use windows_sys::Win32::Foundation::*;
            use windows_sys::core::*;
            use $($sys)::+ as sys;
            use sys::*;

            $(pub unsafe fn $name($($a: $t),*) -> $r {
                static AT: AtomicUsize = AtomicUsize::new(0);
                let at = find(&AT, w!($dll), concat!(stringify!($name), "\0"));
                if at == MISSING {
                    return $missing;
                }
                unsafe { std::mem::transmute::<usize, unsafe extern "system" fn($($t),*) -> $r>(at)($($a),*) }
            })*

            /// Functions this computer does not have. Also lets the compiler check that the
            /// signatures are the same as those of Windows.
            #[cfg(test)]
            pub fn missing() -> Vec<&'static str> {
                $(let _: unsafe extern "system" fn($($t),*) -> $r = sys::$name;)*
                let all = [$(concat!(stringify!($name), "\0")),*];
                all.into_iter().filter(|n| find(&AtomicUsize::new(0), w!($dll), n) == MISSING).collect()
            }
        }
    };
}

system_dll!(winhttp, "winhttp.dll", windows_sys::Win32::Networking::WinHttp,
    WinHttpOpen(agent: PCWSTR, access: u32, proxy: PCWSTR, bypass: PCWSTR, flags: u32) -> *mut c_void = null_mut();
    WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> BOOL = 0;
    WinHttpSetOption(h: *const c_void, option: u32, data: *const c_void, len: u32) -> BOOL = 0;
    WinHttpConnect(session: *mut c_void, host: PCWSTR, port: u16, reserved: u32) -> *mut c_void = null_mut();
    WinHttpOpenRequest(connect: *mut c_void, verb: PCWSTR, path: PCWSTR, version: PCWSTR, referrer: PCWSTR,
        accept: *const PCWSTR, flags: u32) -> *mut c_void = null_mut();
    WinHttpSendRequest(h: *mut c_void, headers: PCWSTR, headers_len: u32, body: *const c_void, body_len: u32,
        total: u32, context: usize) -> BOOL = 0;
    WinHttpReceiveResponse(h: *mut c_void, reserved: *mut c_void) -> BOOL = 0;
    WinHttpQueryHeaders(h: *mut c_void, what: u32, name: PCWSTR, out: *mut c_void, len: *mut u32,
        index: *mut u32) -> BOOL = 0;
    WinHttpReadData(h: *mut c_void, out: *mut c_void, len: u32, read: *mut u32) -> BOOL = 0;
    WinHttpWriteData(h: *mut c_void, data: *const c_void, len: u32, written: *mut u32) -> BOOL = 0;
    WinHttpCloseHandle(h: *mut c_void) -> BOOL = 0;
);

system_dll!(wlanapi, "wlanapi.dll", windows_sys::Win32::NetworkManagement::WiFi,
    WlanOpenHandle(version: u32, reserved: *const c_void, got: *mut u32, client: *mut HANDLE) -> u32
        = ERROR_NOT_SUPPORTED;
    WlanCloseHandle(client: HANDLE, reserved: *const c_void) -> u32 = ERROR_NOT_SUPPORTED;
    WlanFreeMemory(memory: *const c_void) -> () = ();
    WlanEnumInterfaces(client: HANDLE, reserved: *const c_void, list: *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32
        = ERROR_NOT_SUPPORTED;
    WlanGetNetworkBssList(client: HANDLE, interface: *const GUID, ssid: *const DOT11_SSID, kind: DOT11_BSS_TYPE,
        secure: BOOL, reserved: *const c_void, list: *mut *mut WLAN_BSS_LIST) -> u32 = ERROR_NOT_SUPPORTED;
    WlanQueryInterface(client: HANDLE, interface: *const GUID, what: WLAN_INTF_OPCODE, reserved: *const c_void,
        len: *mut u32, data: *mut *mut c_void, kind: *mut WLAN_OPCODE_VALUE_TYPE) -> u32 = ERROR_NOT_SUPPORTED;
    WlanSetInterface(client: HANDLE, interface: *const GUID, what: WLAN_INTF_OPCODE, len: u32, data: *const c_void,
        reserved: *const c_void) -> u32 = ERROR_NOT_SUPPORTED;
    WlanScan(client: HANDLE, interface: *const GUID, ssid: *const DOT11_SSID, more: *const WLAN_RAW_DATA,
        reserved: *const c_void) -> u32 = ERROR_NOT_SUPPORTED;
    WlanGetProfile(client: HANDLE, interface: *const GUID, name: PCWSTR, reserved: *const c_void, xml: *mut PWSTR,
        flags: *mut u32, access: *mut u32) -> u32 = ERROR_NOT_SUPPORTED;
    WlanConnect(client: HANDLE, interface: *const GUID, how: *const WLAN_CONNECTION_PARAMETERS,
        reserved: *const c_void) -> u32 = ERROR_NOT_SUPPORTED;
    WlanDisconnect(client: HANDLE, interface: *const GUID, reserved: *const c_void) -> u32 = ERROR_NOT_SUPPORTED;
);

system_dll!(wevtapi, "wevtapi.dll", windows_sys::Win32::System::EventLog,
    EvtQuery(session: EVT_HANDLE, path: PCWSTR, query: PCWSTR, flags: u32) -> EVT_HANDLE = 0;
    EvtNext(all: EVT_HANDLE, size: u32, events: *mut isize, timeout: u32, flags: u32, returned: *mut u32) -> BOOL = 0;
    EvtRender(context: EVT_HANDLE, event: EVT_HANDLE, flags: u32, size: u32, out: *mut c_void, used: *mut u32,
        count: *mut u32) -> BOOL = 0;
    EvtClose(event: EVT_HANDLE) -> BOOL = 0;
);

system_dll!(iphlpapi, "iphlpapi.dll", windows_sys::Win32::NetworkManagement::IpHelper,
    GetAdaptersAddresses(family: u32, flags: GET_ADAPTERS_ADDRESSES_FLAGS, reserved: *const c_void,
        list: *mut IP_ADAPTER_ADDRESSES_LH, len: *mut u32) -> u32 = ERROR_NOT_SUPPORTED;
    GetIfTable2(table: *mut *mut MIB_IF_TABLE2) -> u32 = ERROR_NOT_SUPPORTED;
    FreeMibTable(memory: *const c_void) -> () = ();
    GetIpNetTable2(family: u16, table: *mut *mut MIB_IPNET_TABLE2) -> u32 = ERROR_NOT_SUPPORTED;
    IcmpCreateFile() -> HANDLE = null_mut();
    IcmpCloseHandle(icmp: HANDLE) -> BOOL = 0;
    IcmpSendEcho2Ex(icmp: HANDLE, event: HANDLE, apc: windows_sys::Win32::System::IO::PIO_APC_ROUTINE,
        context: *const c_void, from: u32, to: u32, data: *const c_void, len: u16,
        options: *const IP_OPTION_INFORMATION, reply: *mut c_void, reply_len: u32, timeout: u32) -> u32 = 0;
);

system_dll!(ws2_32, "ws2_32.dll", windows_sys::Win32::Networking::WinSock,
    WSAStartup(version: u16, data: *mut WSADATA) -> i32 = -1;
    WSACleanup() -> i32 = -1;
    GetNameInfoW(address: *const SOCKADDR, len: i32, name: PWSTR, name_len: u32, service: PWSTR, service_len: u32,
        flags: i32) -> i32 = -1;
    socket(af: i32, kind: i32, protocol: i32) -> SOCKET = INVALID_SOCKET;
    bind(s: SOCKET, address: *const SOCKADDR, len: i32) -> i32 = -1;
    setsockopt(s: SOCKET, level: i32, option: i32, value: PCSTR, len: i32) -> i32 = -1;
    sendto(s: SOCKET, data: PCSTR, len: i32, flags: i32, to: *const SOCKADDR, to_len: i32) -> i32 = -1;
    recvfrom(s: SOCKET, data: PSTR, len: i32, flags: i32, from: *mut SOCKADDR, from_len: *mut i32) -> i32 = -1;
    closesocket(s: SOCKET) -> i32 = -1;
);

system_dll!(hid, "hid.dll", windows_sys::Win32::Devices::HumanInterfaceDevice,
    HidD_GetFeature(device: HANDLE, report: *mut c_void, len: u32) -> BOOLEAN = 0;
    HidD_SetFeature(device: HANDLE, report: *const c_void, len: u32) -> BOOLEAN = 0;
    HidD_GetPreparsedData(device: HANDLE, data: *mut PHIDP_PREPARSED_DATA) -> BOOLEAN = 0;
    HidD_FreePreparsedData(data: PHIDP_PREPARSED_DATA) -> BOOLEAN = 0;
    HidP_GetCaps(data: PHIDP_PREPARSED_DATA, caps: *mut HIDP_CAPS) -> NTSTATUS = HIDP_STATUS_INVALID_PREPARSED_DATA;
);

system_dll!(cfgmgr32, "cfgmgr32.dll", windows_sys::Win32::Devices::DeviceAndDriverInstallation,
    CM_Get_Device_ID_List_SizeW(len: *mut u32, filter: PCWSTR, flags: u32) -> CONFIGRET = CR_FAILURE;
    CM_Get_Device_ID_ListW(filter: PCWSTR, out: PWSTR, len: u32, flags: u32) -> CONFIGRET = CR_FAILURE;
    CM_Get_Device_Interface_List_SizeW(len: *mut u32, class: *const GUID, device: PCWSTR, flags: u32) -> CONFIGRET
        = CR_FAILURE;
    CM_Get_Device_Interface_ListW(class: *const GUID, device: PCWSTR, out: PWSTR, len: u32, flags: u32) -> CONFIGRET
        = CR_FAILURE;
);

system_dll!(dwmapi, "dwmapi.dll", windows_sys::Win32::Graphics::Dwm,
    DwmSetWindowAttribute(window: HWND, attribute: u32, value: *const c_void, len: u32) -> HRESULT = E_NOTIMPL;
);

system_dll!(ole32, "ole32.dll", windows_sys::Win32::System::Com,
    CoInitializeEx(reserved: *const c_void, how: u32) -> HRESULT = E_NOTIMPL;
    CoCreateInstance(class: *const GUID, outer: *mut c_void, context: CLSCTX, interface: *const GUID,
        out: *mut *mut c_void) -> HRESULT = E_NOTIMPL;
    CoUninitialize() -> () = ();
);

system_dll!(bcrypt, "bcrypt.dll", windows_sys::Win32::Security::Cryptography,
    BCryptHash(how: BCRYPT_ALG_HANDLE, secret: *const u8, secret_size: u32, data: *const u8, size: u32,
        out: *mut u8, out_size: u32) -> NTSTATUS = -1;
);

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::core::w;

    #[test]
    fn every_function_is_found() {
        let missing = [
            winhttp::missing(),
            hid::missing(),
            cfgmgr32::missing(),
            dwmapi::missing(),
            iphlpapi::missing(),
            ole32::missing(),
            wevtapi::missing(),
            bcrypt::missing(),
            ws2_32::missing(),
        ]
        .concat();
        assert!(missing.is_empty(), "{missing:?}");
        // Windows Server may come without the WiFi library.
        if crate::win::system_dir().join("wlanapi.dll").exists() {
            assert!(wlanapi::missing().is_empty(), "{:?}", wlanapi::missing());
        }
    }

    #[test]
    fn a_missing_library_is_reported_not_fatal() {
        let slot = AtomicUsize::new(0);
        assert_eq!(find(&slot, w!("there-is-no-such-file.dll"), "Yok\0"), MISSING);
        assert_eq!(find(&slot, w!("winhttp.dll"), "WinHttpOpen\0"), MISSING, "it looks only once");
        assert_eq!(find(&AtomicUsize::new(0), w!("winhttp.dll"), "NoSuchFunction\0"), MISSING);
    }
}
