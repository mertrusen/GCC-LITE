//! Signal of the WiFi connection. Needs no administrator rights.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::slice;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::WiFi::{
    WLAN_BSS_LIST, WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST, dot11_BSS_type_any,
    wlan_interface_state_connected, wlan_intf_opcode_background_scan_enabled, wlan_intf_opcode_channel_number,
    wlan_intf_opcode_current_connection, wlan_intf_opcode_media_streaming_mode, wlan_intf_opcode_rssi,
};
use windows_sys::core::GUID;

use crate::dll::wlanapi::*;
use crate::win::from_wide;

pub struct Wlan {
    client: HANDLE,
    guid: GUID,
    pub adapter: String,
}

/// The network it is connected to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub ssid: String,
    /// Speed of the link, Mbit/s
    pub mbps: u32,
    pub channel: u32,
    /// GHz: 2.4, 5 or 6
    pub band: f32,
    /// WiFi generation, 0 if unknown
    pub generation: u8,
}

struct WlanMem(*mut c_void);

impl Drop for WlanMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WlanFreeMemory(self.0) };
        }
    }
}

impl Wlan {
    /// Opens the first WiFi card with a connection, or the first one there is.
    pub fn open() -> Option<Wlan> {
        unsafe {
            let (mut version, mut client) = (0u32, null_mut());
            if WlanOpenHandle(2, null(), &mut version, &mut client) != 0 {
                return None;
            }
            let mut wlan = Wlan { client, guid: GUID::from_u128(0), adapter: String::new() };
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
            if WlanEnumInterfaces(client, null(), &mut list) != 0 || list.is_null() {
                return None;
            }
            let _mem = WlanMem(list.cast());
            let all = slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            let best = all.iter().find(|i| i.isState == wlan_interface_state_connected).or(all.first())?;
            wlan.guid = best.InterfaceGuid;
            wlan.adapter = from_wide(&best.strInterfaceDescription);
            Some(wlan)
        }
    }

    fn query(&self, op: i32) -> Option<(WlanMem, u32)> {
        let (mut size, mut data) = (0u32, null_mut());
        let e = unsafe { WlanQueryInterface(self.client, &self.guid, op, null(), &mut size, &mut data, null_mut()) };
        (e == 0 && !data.is_null()).then_some((WlanMem(data), size))
    }

    pub fn guid(&self) -> &GUID {
        &self.guid
    }

    /// Keeps the adapter from looking for other networks while it is connected,
    /// and from delaying packets to save power. Windows takes both back when
    /// this `Wlan` is dropped.
    pub fn low_latency(&self) -> bool {
        let set = |op, on: i32| unsafe {
            WlanSetInterface(self.client, &self.guid, op, 4, (&raw const on).cast(), null()) == 0
        };
        // Not every adapter knows both.
        let scan = set(wlan_intf_opcode_background_scan_enabled, 0);
        set(wlan_intf_opcode_media_streaming_mode, 1) || scan
    }

    /// Is it still in effect? Reconnecting can end it.
    pub fn has_low_latency(&self) -> bool {
        let is = |op, want: i32| {
            self.query(op).is_some_and(|(m, size)| size >= 4 && unsafe { m.0.cast::<i32>().read_unaligned() } == want)
        };
        is(wlan_intf_opcode_background_scan_enabled, 0) || is(wlan_intf_opcode_media_streaming_mode, 1)
    }

    /// Strength of the signal, dBm. `None` without a connection.
    pub fn rssi(&self) -> Option<i32> {
        let (mem, size) = self.query(wlan_intf_opcode_rssi)?;
        if size < 4 {
            return None;
        }
        let v = unsafe { mem.0.cast::<i32>().read_unaligned() };
        (-120..0).contains(&v).then_some(v)
    }

    /// Name, channel and speed of the network. Windows keeps them back when location access is off.
    pub fn link(&self) -> Option<Link> {
        let (mem, size) = self.query(wlan_intf_opcode_current_connection)?;
        if (size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return None;
        }
        let a = unsafe { &(*mem.0.cast::<WLAN_CONNECTION_ATTRIBUTES>()).wlanAssociationAttributes };
        let n = (a.dot11Ssid.uSSIDLength as usize).min(32);
        let channel = self
            .query(wlan_intf_opcode_channel_number)
            .filter(|(_, size)| *size >= 4)
            .map_or(0, |(m, _)| unsafe { m.0.cast::<u32>().read_unaligned() });
        let mhz = self.frequency(&a.dot11Bssid).unwrap_or(0);
        Some(Link {
            ssid: String::from_utf8_lossy(&a.dot11Ssid.ucSSID[..n]).into_owned(),
            mbps: a.ulRxRate.max(a.ulTxRate) / 1000,
            channel,
            band: band(mhz, channel),
            generation: match a.dot11PhyType {
                7 => 4,
                8 => 5,
                10 => 6,
                11 => 7,
                _ => 0,
            },
        })
    }

    /// Frequency of the access point, MHz.
    fn frequency(&self, bssid: &[u8; 6]) -> Option<u32> {
        unsafe {
            let mut list: *mut WLAN_BSS_LIST = null_mut();
            let e = WlanGetNetworkBssList(self.client, &self.guid, null(), dot11_BSS_type_any, 0, null(), &mut list);
            if e != 0 || list.is_null() {
                return None;
            }
            let _mem = WlanMem(list.cast());
            let all = slice::from_raw_parts((*list).wlanBssEntries.as_ptr(), (*list).dwNumberOfItems as usize);
            all.iter().find(|b| b.dot11Bssid == *bssid).map(|b| b.ulChCenterFrequency / 1000)
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.client, null()) };
    }
}

fn band(mhz: u32, channel: u32) -> f32 {
    match (mhz, channel) {
        (2400..2500, _) => 2.4,
        (4900..5925, _) => 5.0,
        (5925..7200, _) => 6.0,
        (_, 1..=14) => 2.4,
        (_, 32..=177) => 5.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -- --ignored --nocapture low_latency_here`: Windows takes the
    /// setting back at the end.
    #[test]
    #[ignore = "needs a WiFi adapter"]
    fn low_latency_here() {
        let watch = Wlan::open().expect("WiFi");
        assert!(!watch.has_low_latency(), "another program has turned it on");
        let w = Wlan::open().unwrap();
        assert!(w.low_latency() && watch.has_low_latency());
        drop(w);
        assert!(!watch.has_low_latency());
    }

    #[test]
    fn band_from_frequency_or_channel() {
        assert_eq!(band(5180, 36), 5.0);
        assert_eq!(band(6135, 37), 6.0);
        assert_eq!(band(2437, 6), 2.4);
        assert_eq!(band(0, 44), 5.0);
        assert_eq!(band(0, 0), 0.0);
    }
}
