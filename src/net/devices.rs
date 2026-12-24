//! What else is in the home network.
//!
//! Every address of the network gets one ping. Whether the device answers or not,
//! Windows learns its hardware address on the way, and that list is read. Then they
//! are asked for their names.

use std::collections::BTreeMap;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::NetworkManagement::IpHelper::{IP_ADAPTER_ADDRESSES_LH, MIB_IPNET_ROW2, MIB_IPNET_TABLE2};
use windows_sys::Win32::Networking::WinSock::{AF_INET, IN_ADDR, IN_ADDR_0, NI_NAMEREQD, SOCKADDR_IN, WSADATA};
use windows_sys::core::GUID;

use super::cable;
use super::latency::{Icmp, address, with_adapter};
use super::names::{self, Label};
use super::wlan::Wlan;
use crate::dll::iphlpapi::{FreeMibTable, GetIpNetTable2};
use crate::dll::ws2_32::{GetNameInfoW, WSACleanup, WSAStartup};
use crate::win::from_wide;

pub type Mac = [u8; 6];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Router,
    This,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub ip: [u8; 4],
    pub mac: Mac,
    pub name: Option<String>,
    /// What the device says it is
    pub model: Option<String>,
    pub kind: Kind,
}

impl Device {
    /// Phones make up an address for each network, so nobody can follow them.
    pub fn is_private(&self) -> bool {
        self.mac[0] & 2 != 0
    }

    /// Model or maker, as far as anything is known
    pub fn about(&self) -> Option<&str> {
        self.model.as_deref().or_else(|| self.maker())
    }

    pub fn maker(&self) -> Option<&'static str> {
        names::maker(&self.mac)
    }

    pub fn address(&self) -> String {
        mac_text(&self.mac)
    }
}

pub fn mac_text(mac: &Mac) -> String {
    mac.map(|b| format!("{b:02X}")).join(":")
}

pub fn mac_from(s: &str) -> Option<Mac> {
    let mut parts = s.trim().split(':').map(|p| u8::from_str_radix(p, 16).ok());
    let mut mac = [0; 6];
    for b in &mut mac {
        *b = parts.next()??;
    }
    parts.next().is_none().then_some(mac)
}

/// The network behind one adapter
#[derive(Clone, Copy, PartialEq, Debug)]
struct Home {
    own: u32,
    router: u32,
    index: u32,
    mac: Mac,
    prefix: u8,
}

impl Home {
    /// Windows prefers the cable.
    fn here() -> Option<Home> {
        let cable = cable::ports().into_iter().find(|p| p.connected).and_then(|p| Home::of(&p.guid));
        cable.or_else(|| Home::of(Wlan::open()?.guid()))
    }

    fn of(adapter: &GUID) -> Option<Home> {
        with_adapter(adapter, |a: &IP_ADAPTER_ADDRESSES_LH| unsafe {
            let first = a.FirstUnicastAddress.as_ref()?;
            Some(Home {
                own: address(&first.Address)?,
                router: address(&a.FirstGatewayAddress.as_ref()?.Address)?,
                index: a.Anonymous1.Anonymous.IfIndex,
                mac: a.PhysicalAddress[..6].try_into().ok()?,
                prefix: first.OnLinkPrefixLength,
            })
        })
    }

    /// All others in the network. In a very large one, only those with a similar
    /// address.
    fn others(&self) -> Vec<u32> {
        let own = u32::from_be(self.own);
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.clamp(24, 32))).unwrap_or(0);
        let mask = if self.prefix >= 32 { u32::MAX } else { mask };
        let first = own & mask;
        let last = own | !mask;
        (first.saturating_add(1)..last).filter(|&a| a != own).map(u32::to_be).collect()
    }
}

#[derive(Clone, Default, Debug)]
pub struct Found {
    /// `None` until the first list is there
    pub list: Option<Vec<Device>>,
    /// 0 to 1
    pub progress: f32,
    pub done: bool,
}

/// A search on threads of its own. It ends when this is dropped.
pub struct Search {
    found: Arc<Mutex<Found>>,
    stop: Arc<AtomicBool>,
}

impl Search {
    /// `tell` is called at the end.
    pub fn start(tell: impl FnOnce() + Send + 'static) -> Search {
        let s = Search { found: Default::default(), stop: Default::default() };
        let (found, stop) = (s.found.clone(), s.stop.clone());
        let spawned = std::thread::Builder::new().name("devices".into()).stack_size(256 * 1024).spawn(move || {
            look(&found, &stop);
            found.lock().unwrap_or_else(|e| e.into_inner()).done = true;
            if !stop.load(Ordering::Relaxed) {
                tell();
            }
        });
        if spawned.is_err() {
            s.found.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        }
        s
    }

    pub fn found(&self) -> Found {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn look(found: &Mutex<Found>, stop: &AtomicBool) {
    let Some(home) = Home::here() else { return };
    let all = home.others();
    let next = AtomicUsize::new(0);
    let show = |names: &BTreeMap<u32, Label>, progress: f32| {
        let mut f = found.lock().unwrap_or_else(|e| e.into_inner());
        (f.list, f.progress) = (Some(devices(&home, &neighbours(home.index), names)), progress);
    };
    let mut names = BTreeMap::new();
    std::thread::scope(|scope| {
        for _ in 0..12 {
            let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn_scoped(scope, || {
                let Some(icmp) = Icmp::open() else { return };
                while let Some(&to) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    icmp.ping_within(home.own, to, 220);
                }
            });
        }
        while next.load(Ordering::Relaxed) < all.len() && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(300));
            show(&names, 0.8 * next.load(Ordering::Relaxed) as f32 / all.len().max(1) as f32);
        }
    });
    // Phones that sleep take a moment.
    std::thread::sleep(Duration::from_millis(1200));
    show(&names, 0.85);
    let there = neighbours(home.index);
    let (next, some) = (AtomicUsize::new(0), Mutex::new(&mut names));
    let tell = |ip: u32, label: &Label| {
        let mut some = some.lock().unwrap_or_else(|e| e.into_inner());
        some.entry(ip).or_default().merge(label);
        show(&some, 0.9);
    };
    std::thread::scope(|scope| {
        let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn_scoped(scope, || {
            names::ask(home.own, &there, &|| !stop.load(Ordering::Relaxed), &tell);
        });
        for _ in 0..6 {
            let _ = std::thread::Builder::new().stack_size(128 * 1024).spawn_scoped(scope, || {
                while let Some((ip, mac)) = there.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(name) = name_of(*ip) {
                        let mut label = Label::default();
                        label.offer(names::LISTED, &name, mac);
                        tell(*ip, &label);
                    }
                }
            });
        }
    });
    show(&names, 1.0);
}

/// Addresses in the byte order of the network, and hardware addresses
fn neighbours(index: u32) -> Vec<(u32, Mac)> {
    let mut all = Vec::new();
    unsafe {
        let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
        if GetIpNetTable2(AF_INET, &mut table) != 0 || table.is_null() {
            return all;
        }
        let first: *const MIB_IPNET_ROW2 = (&raw const (*table).Table).cast();
        for r in std::slice::from_raw_parts(first, (*table).NumEntries as usize) {
            // States from 2 (probe) up have an address: also stale, reachable and permanent.
            let known = r.State >= 2 && r.PhysicalAddressLength == 6 && r.InterfaceIndex == index;
            let mac: Mac = r.PhysicalAddress[..6].try_into().unwrap_or_default();
            // The lowest bit marks addresses of groups.
            if known && mac[0] & 1 == 0 && mac != [0; 6] {
                all.push((r.Address.Ipv4.sin_addr.S_un.S_addr, mac));
            }
        }
        FreeMibTable(table.cast());
    }
    all
}

fn devices(home: &Home, there: &[(u32, Mac)], names: &BTreeMap<u32, Label>) -> Vec<Device> {
    let one = |ip: u32, mac, kind| {
        let label = names.get(&ip).cloned().unwrap_or_default();
        Device { ip: ip.to_ne_bytes(), mac, name: label.name().map(str::to_owned), model: label.model, kind }
    };
    let mut all: Vec<Device> = there
        .iter()
        .filter(|n| n.0 != home.own)
        .map(|&(ip, mac)| one(ip, mac, if ip == home.router { Kind::Router } else { Kind::Other }))
        .collect();
    all.push(one(home.own, home.mac, Kind::This));
    let rank = |k: Kind| match k {
        Kind::Router => 0,
        Kind::This => 1,
        Kind::Other => 2,
    };
    all.sort_by_key(|d| (rank(d.kind), d.ip));
    all
}

/// Asks Windows and the router for the name.
fn name_of(ip: u32) -> Option<String> {
    unsafe {
        let mut data: WSADATA = std::mem::zeroed();
        if WSAStartup(0x0202, &mut data) != 0 {
            return None;
        }
        let to = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: ip } },
            sin_zero: [0; 8],
        };
        let mut name = [0u16; 256];
        let size = size_of::<SOCKADDR_IN>() as i32;
        let e = GetNameInfoW(
            (&raw const to).cast(),
            size,
            name.as_mut_ptr(),
            name.len() as u32,
            null::<u16>().cast_mut(),
            0,
            NI_NAMEREQD as i32,
        );
        WSACleanup();
        (e == 0).then(|| short(&from_wide(&name)))?
    }
}

/// `Telefon.home` → `Telefon`
fn short(name: &str) -> Option<String> {
    let name = name.split('.').next().unwrap_or("").trim();
    (!name.is_empty()).then(|| name.chars().take(60).collect())
}

/// Those that were not there before. `known` starts with the router: in another
/// network everything would be new, so there it only starts over.
pub fn news(known: &mut Vec<Mac>, list: &[Device]) -> Vec<Device> {
    let Some(router) = list.iter().find(|d| d.kind == Kind::Router) else { return Vec::new() };
    let first = known.first() != Some(&router.mac);
    if first {
        *known = vec![router.mac];
    }
    let new: Vec<Device> = list.iter().filter(|d| d.kind == Kind::Other && !known.contains(&d.mac)).cloned().collect();
    known.extend(new.iter().map(|d| d.mac));
    // The oldest go first, but the router stays.
    let extra = known.len().saturating_sub(200);
    known.drain(1..=extra).for_each(drop);
    if first { Vec::new() } else { new }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn device(n: u8, name: &str, kind: Kind) -> Device {
        let mac =
            if n.is_multiple_of(2) { [0xDE, 0xAD, 0x10, 0x20, 0x30, n] } else { [0x04, 0x11, 0x22, 0x33, 0x44, n] };
        Device { ip: [192, 168, 1, n], mac, name: (!name.is_empty()).then(|| name.into()), model: None, kind }
    }

    fn home(prefix: u8) -> Home {
        let own = u32::from_ne_bytes([192, 168, 1, 30]);
        Home { own, router: u32::from_ne_bytes([192, 168, 1, 1]), index: 5, mac: [4; 6], prefix }
    }

    #[test]
    fn addresses_of_a_network() {
        let all = home(24).others();
        assert_eq!(all.len(), 253);
        assert_eq!(all[0].to_ne_bytes(), [192, 168, 1, 1]);
        assert_eq!(all[252].to_ne_bytes(), [192, 168, 1, 254]);
        assert_eq!(home(16).others().len(), 253, "a large one is not searched as a whole");
        assert_eq!(home(30).others().len(), 1);
        assert_eq!((home(32).others().len(), home(31).others().len()), (0, 0));
    }

    #[test]
    fn the_router_comes_first() {
        let h = home(24);
        let there = [(u32::from_ne_bytes([192, 168, 1, 7]), [2; 6]), (h.router, [8; 6])];
        let mut label = Label::default();
        label.offer(names::LISTED, "Telefon", &[2; 6]);
        let names = BTreeMap::from([(there[0].0, label)]);
        let all = devices(&h, &there, &names);
        assert_eq!(all.iter().map(|d| d.kind).collect::<Vec<_>>(), [Kind::Router, Kind::This, Kind::Other]);
        assert_eq!((all[2].name.as_deref(), all[2].is_private(), all[0].is_private()), (Some("Telefon"), true, false));
        assert_eq!(short("Telefon.home").as_deref(), Some("Telefon"));
        assert_eq!(short("."), None);
    }

    #[test]
    fn only_new_devices_are_reported() {
        let list = |n: &[u8]| -> Vec<Device> {
            let other = n.iter().map(|&n| device(n, "", Kind::Other));
            [device(1, "", Kind::Router), device(30, "", Kind::This)].into_iter().chain(other).collect()
        };
        let mut known = Vec::new();
        assert!(news(&mut known, &list(&[7, 8])).is_empty(), "the first look only learns");
        assert_eq!(news(&mut known, &list(&[7, 9])).iter().map(|d| d.ip[3]).collect::<Vec<_>>(), [9]);
        assert!(news(&mut known, &list(&[8, 9])).is_empty());
        let mut away = list(&[8, 50]);
        away[0].mac = [6; 6];
        assert!(news(&mut known, &away).is_empty(), "another network starts over");
        assert_eq!(known.len(), 3);
        for n in 0..=255 {
            let mut d = list(&[8]);
            d[0].mac = [6; 6];
            d[2].mac = [4, 0, 0, 0, 1, n];
            news(&mut known, &d);
        }
        assert_eq!((known.len(), known[0]), (200, [6; 6]));
        assert!(news(&mut known, &[]).is_empty());
    }

    #[test]
    fn hardware_addresses_as_text() {
        let mac = [0x04, 0xAB, 0, 1, 2, 0xFF];
        assert_eq!(mac_text(&mac), "04:AB:00:01:02:FF");
        assert_eq!(mac_from("04:ab:00:01:02:FF"), Some(mac));
        assert_eq!((mac_from("04:AB"), mac_from("04:AB:00:01:02:FF:00"), mac_from("")), (None, None, None));
    }

    /// `cargo test -- --ignored --nocapture devices_here`
    #[test]
    #[ignore = "needs a network"]
    fn devices_here() {
        let s = Search::start(|| ());
        while !s.found().done {
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("{}", s.found().list.map_or(0, |l| l.len()));
    }
}
