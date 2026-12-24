//! Ethernet: speed of the link, errors and traffic.

use std::ptr::null_mut;
use std::time::Instant;

use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_IF_ROW2, MIB_IF_TABLE2};
use windows_sys::core::GUID;

use crate::dll::iphlpapi;
use crate::win::from_wide;

/// `NdisPhysicalMedium802_3`
const ETHERNET: i32 = 14;

#[derive(Clone)]
pub struct Port {
    pub guid: GUID,
    pub name: String,
    pub connected: bool,
    /// Mbit/s
    pub speed: u32,
    /// Packets that arrived damaged since Windows was started
    pub damaged: u64,
    received: u64,
    sent: u64,
    at: Instant,
}

/// Real Ethernet adapters, one with a cable first.
pub fn ports() -> Vec<Port> {
    let mut all = Vec::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        if iphlpapi::GetIfTable2(&mut table) != 0 || table.is_null() {
            return all;
        }
        let first: *const MIB_IF_ROW2 = (&raw const (*table).Table).cast();
        for r in std::slice::from_raw_parts(first, (*table).NumEntries as usize) {
            // Bit 0: real hardware; bit 1: a filter that lists the same adapter again
            if r.InterfaceAndOperStatusFlags._bitfield & 0b11 != 1 || r.PhysicalMediumType != ETHERNET {
                continue;
            }
            // MediaConnectStateConnected
            let connected = r.MediaConnectState == 1;
            all.push(Port {
                guid: r.InterfaceGuid,
                name: from_wide(&r.Description),
                connected,
                speed: if connected { (r.ReceiveLinkSpeed.min(r.TransmitLinkSpeed) / 1_000_000) as u32 } else { 0 },
                damaged: r.InErrors,
                received: r.InOctets,
                sent: r.OutOctets,
                at: Instant::now(),
            });
        }
        iphlpapi::FreeMibTable(table.cast());
    }
    all.sort_by_key(|p| !p.connected);
    all
}

/// Bytes an adapter received since Windows was started
pub fn received(adapter: &GUID) -> Option<u64> {
    let same =
        |g: &GUID| (g.data1, g.data2, g.data3, g.data4) == (adapter.data1, adapter.data2, adapter.data3, adapter.data4);
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        if iphlpapi::GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let first: *const MIB_IF_ROW2 = (&raw const (*table).Table).cast();
        let all = std::slice::from_raw_parts(first, (*table).NumEntries as usize);
        let bytes = all.iter().find(|r| same(&r.InterfaceGuid)).map(|r| r.InOctets);
        iphlpapi::FreeMibTable(table.cast());
        bytes
    }
}

impl Port {
    /// Bytes per second since an earlier look: received and sent
    pub fn since(&self, before: &Port) -> Option<(f32, f32)> {
        let s = (self.at - before.at).as_secs_f32();
        let same = self.name == before.name && s > 0.05;
        let rate = |b: u64, a: u64| b.saturating_sub(a) as f32 / s;
        same.then(|| (rate(self.received, before.received), rate(self.sent, before.sent)))
    }

    /// The link runs at a speed that a damaged or old cable falls back to.
    pub fn is_slow(&self) -> bool {
        self.connected && (1..1000).contains(&self.speed)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::time::Duration;

    pub fn port(speed: u32) -> Port {
        Port {
            guid: GUID::from_u128(0),
            name: "Realtek PCIe 2.5GbE Family Controller".into(),
            connected: speed > 0,
            speed,
            damaged: 0,
            received: 0,
            sent: 0,
            at: Instant::now(),
        }
    }

    #[test]
    fn traffic_between_two_looks() {
        let a = port(2500);
        let b = Port { received: 3_000_000, sent: 500, at: a.at + Duration::from_secs(2), ..a.clone() };
        assert_eq!(b.since(&a), Some((1_500_000.0, 250.0)));
        assert_eq!(a.since(&a), None);
        assert_eq!(Port { name: "Other".into(), ..b.clone() }.since(&a), None);
        assert_eq!([0, 10, 100, 1000, 2500].map(|s| port(s).is_slow()), [false, true, true, false, false]);
    }

    #[test]
    fn ports_can_be_listed_here() {
        assert!(ports().iter().all(|p| !p.name.is_empty() && p.connected == (p.speed > 0)));
    }
}
