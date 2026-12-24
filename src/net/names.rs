//! What the devices in the home network call themselves.
//!
//! Printers, speakers, televisions, smart plugs and many others tell their name
//! when they are asked over mDNS or UPnP. Whatever they send is read like a text
//! from a stranger, and only the device itself can say something about itself.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, IN_ADDR_0, INVALID_SOCKET, IP_MULTICAST_IF, IP_MULTICAST_TTL, IPPROTO_IP, IPPROTO_UDP,
    SO_RCVTIMEO, SOCK_DGRAM, SOCKADDR_IN, SOCKET, SOL_SOCKET, WSADATA,
};

use super::devices::Mac;
use super::http::Client;
use crate::dll::ws2_32::{WSACleanup, WSAStartup, bind, closesocket, recvfrom, sendto, setsockopt, socket};

/// Name and model of a device. The name with the lowest rank is the best one.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Label {
    name: Option<(u8, String)>,
    pub model: Option<String>,
}

impl Label {
    pub fn name(&self) -> Option<&str> {
        self.name.as_ref().map(|n| n.1.as_str())
    }

    pub fn offer(&mut self, rank: u8, name: &str, mac: &Mac) {
        if self.name.as_ref().is_none_or(|n| rank < n.0)
            && let Some(name) = clean(name, mac)
        {
            self.name = Some((rank, name));
        }
    }

    fn describe(&mut self, model: &str) {
        let model = readable(model);
        // Apple sends `Mac16,8`, which tells nobody anything.
        let model = if model.contains(',') && !model.contains(' ') { "Apple".into() } else { model };
        if self.model.is_none() && !model.is_empty() {
            self.model = Some(model);
        }
    }

    pub fn merge(&mut self, other: &Label) {
        if let Some((rank, name)) = &other.name
            && self.name.as_ref().is_none_or(|n| *rank < n.0)
        {
            self.name = Some((*rank, name.clone()));
        }
        if other.model.is_some() {
            self.model.clone_from(&other.model);
        }
    }
}

fn readable(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(60).collect();
    s.trim().to_owned()
}

/// Leaves out names that are only a number, and the hardware address at the end.
fn clean(name: &str, mac: &Mac) -> Option<String> {
    let mut name = readable(name);
    let own = mac.map(|b| format!("{b:02X}")).concat();
    for n in [12, 6, 4] {
        let Some(at) = name.len().checked_sub(n).filter(|&at| at > 1 && name.is_char_boundary(at)) else { continue };
        if name[at..].eq_ignore_ascii_case(&own[12 - n..]) && name[..at].ends_with(['-', '_', ' ']) {
            name.truncate(at - 1);
            break;
        }
    }
    let number = name.len() >= 12 && name.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == ':');
    (!name.is_empty() && !number).then_some(name)
}

// ---------------------------------------------------------------- mDNS

const GROUP: u32 = u32::from_ne_bytes([224, 0, 0, 251]);

/// Services that carry a name, and how good that name is
const SERVICES: [(&str, u8); 18] = [
    ("_airplay._tcp", 1),
    ("_ipp._tcp", 1),
    ("_printer._tcp", 1),
    ("_sonos._tcp", 1),
    ("_androidtvremote2._tcp", 1),
    ("_googlecast._tcp", 9),
    ("_companion-link._tcp", 2),
    ("_raop._tcp", 2),
    ("_hap._tcp", 2),
    ("_smb._tcp", 3),
    ("_afpovertcp._tcp", 3),
    ("_workstation._tcp", 3),
    ("_esphomelib._tcp", 3),
    ("_home-assistant._tcp", 3),
    ("_shelly._tcp", 5),
    ("_http._tcp", 5),
    ("_ssh._tcp", 5),
    ("_device-info._tcp", 5),
];
const FRIENDLY: u8 = 1;
const PAGE: u8 = 2;
/// The name in the list of the router
pub const LISTED: u8 = 4;
const HOST: u8 = 6;

fn question(names: &[String]) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, names.len() as u8, 0, 0, 0, 0, 0, 0];
    // Byte 5 is the low half of the number of questions.
    for name in names {
        for part in name.split('.') {
            q.push(part.len() as u8);
            q.extend(part.as_bytes());
        }
        // End of the name; a pointer (12) of the internet (1)
        q.extend([0, 0, 12, 0, 1]);
    }
    q
}

#[derive(PartialEq, Debug)]
enum Data {
    Name(Vec<String>),
    Text(Vec<String>),
    Address(u32),
    Other,
}

/// The parts of a name, and where it ends
fn labels(b: &[u8], mut at: usize) -> Option<(Vec<String>, usize)> {
    let (mut parts, mut end) = (Vec::new(), None);
    for _ in 0..40 {
        let n = usize::from(*b.get(at)?);
        match n {
            0 => return Some((parts, end.unwrap_or(at + 1))),
            1..=63 => {
                parts.push(String::from_utf8_lossy(b.get(at + 1..at + 1 + n)?).into_owned());
                at += 1 + n;
            }
            192..=255 => {
                end.get_or_insert(at + 2);
                at = (n & 63) << 8 | usize::from(*b.get(at + 1)?);
            }
            _ => return None,
        }
    }
    None
}

fn records(b: &[u8]) -> Vec<(Vec<String>, Data)> {
    let mut out = Vec::new();
    let word = |at: usize| Some(usize::from(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?])));
    let mut read = || {
        let count = word(6)? + word(8)? + word(10)?;
        let mut at = 12;
        for _ in 0..word(4)? {
            at = labels(b, at)?.1 + 4;
        }
        for _ in 0..count.min(200) {
            let (name, next) = labels(b, at)?;
            let (kind, len) = (word(next)?, word(next + 8)?);
            let from = next + 10;
            let data = b.get(from..from + len)?;
            at = from + len;
            let data = match kind {
                1 => Data::Address(u32::from_ne_bytes(data.try_into().ok()?)),
                12 => Data::Name(labels(b, from)?.0),
                16 => {
                    let (mut texts, mut rest) = (Vec::new(), data);
                    while let Some((&n, more)) = rest.split_first() {
                        let Some((text, more)) = more.split_at_checked(n.into()) else { break };
                        texts.push(String::from_utf8_lossy(text).into_owned());
                        rest = more;
                    }
                    Data::Text(texts)
                }
                _ => Data::Other,
            };
            out.push((name, data));
        }
        Some(())
    };
    // What came before a broken part still counts.
    let _ = read();
    out
}

/// `["Salon", "_airplay", "_tcp", "local"]` → the name and its rank
fn instance(name: &[String]) -> Option<(&str, &str, u8)> {
    let [first, service, kind, _] = name else { return None };
    let (full, rank) = SERVICES.iter().find(|(s, _)| {
        s.split_once('.').is_some_and(|(a, b)| a.eq_ignore_ascii_case(service) && b.eq_ignore_ascii_case(kind))
    })?;
    // `04AB10203040@Salon` and `server [04:ab:10:20:30:40]`
    let first = first.split_once('@').map_or(first.as_str(), |(_, name)| name);
    let first = first.split_once(" [").map_or(first, |(name, _)| name);
    Some((full, first, *rank))
}

#[derive(Default)]
struct Heard {
    label: Label,
    /// Address of its description: port and path
    page: Option<(u16, String)>,
    shelly: bool,
}

impl Heard {
    fn mdns(&mut self, packet: &[u8], ip: u32, mac: &Mac) {
        for (name, data) in records(packet) {
            match data {
                Data::Address(a) if a == ip => self.host(&name, mac),
                Data::Name(to) if name.iter().any(|p| p.eq_ignore_ascii_case("in-addr")) => {
                    if name.first().is_some_and(|n| *n == ip.to_ne_bytes()[3].to_string()) {
                        self.host(&to, mac);
                    }
                }
                Data::Name(to) => {
                    if let Some((service, name, rank)) = instance(&to) {
                        self.shelly |= service == "_shelly._tcp";
                        self.offer(rank, name, mac);
                    }
                }
                Data::Text(texts) => {
                    let Some((service, name, rank)) = instance(&name) else { continue };
                    self.offer(rank, name, mac);
                    let value = |key: &str| {
                        texts
                            .iter()
                            .find_map(|t| t.split_once('=').filter(|t| t.0.eq_ignore_ascii_case(key)))
                            .map(|t| t.1)
                    };
                    match service {
                        "_googlecast._tcp" => {
                            self.offer(FRIENDLY, value("fn").unwrap_or(""), mac);
                            self.label.describe(value("md").unwrap_or(""));
                        }
                        "_airplay._tcp" | "_device-info._tcp" => self.label.describe(value("model").unwrap_or("")),
                        "_raop._tcp" => self.label.describe(value("am").unwrap_or("")),
                        "_hap._tcp" => self.label.describe(value("md").unwrap_or("")),
                        "_ipp._tcp" | "_printer._tcp" => self.label.describe(value("ty").unwrap_or("")),
                        "_shelly._tcp" => {
                            if let Some(app) = value("app") {
                                self.label.describe(&format!("Shelly {app}"));
                            }
                        }
                        "_esphomelib._tcp" => self.offer(FRIENDLY, value("friendly_name").unwrap_or(""), mac),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn offer(&mut self, rank: u8, name: &str, mac: &Mac) {
        // The one of a speaker for Chromecast is a long number.
        if rank < 9 {
            self.label.offer(rank, name, mac);
        }
    }

    fn host(&mut self, name: &[String], mac: &Mac) {
        self.offer(HOST, name.first().map_or("", |n| n), mac);
    }
}

// ---------------------------------------------------------------- UPnP

const UPNP: u32 = u32::from_ne_bytes([239, 255, 255, 250]);
const SEARCH: &str = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\n\
                      ST: upnp:rootdevice\r\n\r\n";

/// Port and path of `LOCATION: http://192.168.1.7:49152/description.xml`, if it is on
/// the device itself
fn location(answer: &str, ip: u32) -> Option<(u16, String)> {
    let line =
        answer.lines().find_map(|l| l.split_once(':').filter(|l| l.0.trim().eq_ignore_ascii_case("location")))?;
    let rest = line.1.trim().strip_prefix("http://")?;
    let (host, path) = rest.split_once('/')?;
    let (host, port) = host.split_once(':').unwrap_or((host, "80"));
    let own = ip.to_ne_bytes().map(|n| n.to_string()).join(".");
    let plain = path.len() < 200 && path.chars().all(|c| c.is_ascii_graphic());
    (host == own && plain).then(|| Some((port.parse().ok()?, format!("/{path}"))))?
}

fn element(xml: &str, name: &str) -> Option<String> {
    let (_, rest) = xml.split_once(&format!("<{name}>"))?;
    let (text, _) = rest.split_once("</")?;
    let text = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'");
    Some(readable(&text.replace("&amp;", "&"))).filter(|t| !t.is_empty())
}

fn describe(label: &mut Label, xml: &str, mac: &Mac) {
    if let Some(name) = element(xml, "friendlyName") {
        label.offer(PAGE, &name, mac);
    }
    let (maker, model) = (element(xml, "manufacturer"), element(xml, "modelName"));
    if let Some(model) = model {
        let known = maker.filter(|m| !model.to_lowercase().contains(&m.to_lowercase()));
        label.describe(&known.map_or(model.clone(), |m| format!("{m} {model}")));
    }
}

/// `"name":"Salon"` in the answer of a Shelly
fn json_text(json: &str, key: &str) -> Option<String> {
    let rest = json.split_once(&format!("\"{key}\""))?.1.trim_start().strip_prefix(':')?.trim_start();
    let mut chars = rest.strip_prefix('"')?.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'u' => {
                    let code: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?).unwrap_or(' '));
                }
                'n' | 't' | 'r' => out.push(' '),
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

// ---------------------------------------------------------------- asking

struct Socket(SOCKET);

impl Socket {
    fn open(own: u32) -> Option<Socket> {
        unsafe {
            let mut data: WSADATA = std::mem::zeroed();
            if WSAStartup(0x0202, &mut data) != 0 {
                return None;
            }
            let s = Socket(socket(AF_INET.into(), SOCK_DGRAM, IPPROTO_UDP));
            if s.0 == INVALID_SOCKET {
                return None;
            }
            let from = place(own, 0);
            if bind(s.0, (&raw const from).cast(), size_of::<SOCKADDR_IN>() as i32) != 0 {
                return None;
            }
            for (level, option, value) in [
                (SOL_SOCKET, SO_RCVTIMEO, 100u32),
                (IPPROTO_IP, IP_MULTICAST_TTL, 2),
                (IPPROTO_IP, IP_MULTICAST_IF, own),
            ] {
                setsockopt(s.0, level, option, (&raw const value).cast(), 4);
            }
            Some(s)
        }
    }

    fn send(&self, to: u32, port: u16, data: &[u8]) {
        let to = place(to, port);
        let size = size_of::<SOCKADDR_IN>() as i32;
        unsafe { sendto(self.0, data.as_ptr(), data.len() as i32, 0, (&raw const to).cast(), size) };
    }

    /// Waits a tenth of a second at most.
    fn receive(&self, b: &mut [u8]) -> Option<(u32, usize)> {
        let mut from = place(0, 0);
        let mut size = size_of::<SOCKADDR_IN>() as i32;
        let n = unsafe { recvfrom(self.0, b.as_mut_ptr(), b.len() as i32, 0, (&raw mut from).cast(), &mut size) };
        (n > 0).then_some((unsafe { from.sin_addr.S_un.S_addr }, n as usize))
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        unsafe {
            if self.0 != INVALID_SOCKET {
                closesocket(self.0);
            }
            WSACleanup();
        }
    }
}

fn place(ip: u32, port: u16) -> SOCKADDR_IN {
    SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: port.to_be(),
        sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: ip } },
        sin_zero: [0; 8],
    }
}

/// Asks everybody at once and listens for a few seconds. `tell` gets what became
/// known about a device; `go` says whether anybody still wants to know.
pub fn ask(own: u32, there: &[(u32, Mac)], go: &(dyn Fn() -> bool + Sync), tell: &(dyn Fn(u32, &Label) + Sync)) {
    let Some(s) = Socket::open(own) else { return };
    let mac = |ip: u32| there.iter().find(|n| n.0 == ip).map(|n| n.1);
    let services = question(&SERVICES.map(|s| format!("{}.local", s.0)));
    let mut heard: BTreeMap<u32, Heard> = BTreeMap::new();
    let mut b = vec![0u8; 9000];
    let start = Instant::now();
    let mut asked = 0;
    while go() && start.elapsed() < Duration::from_millis(3600) {
        // Nobody repeats a packet that got lost, so everything is asked twice.
        if asked < 2 && start.elapsed() >= Duration::from_millis(1300) * asked {
            asked += 1;
            s.send(GROUP, 5353, &services);
            s.send(UPNP, 1900, SEARCH.as_bytes());
            for (ip, _) in there {
                let [a, b, c, d] = ip.to_ne_bytes();
                s.send(*ip, 5353, &question(&[format!("{d}.{c}.{b}.{a}.in-addr.arpa")]));
            }
        }
        let Some((ip, n)) = s.receive(&mut b) else {
            // An error comes back at once.
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        let Some(mac) = mac(ip) else { continue };
        let h = heard.entry(ip).or_default();
        let packet = &b[..n];
        if packet.starts_with(b"HTTP/1.1 200") {
            h.page = h.page.take().or_else(|| location(&String::from_utf8_lossy(packet), ip));
        } else {
            h.mdns(packet, ip, &mac);
            tell(ip, &h.label);
        }
    }
    drop(s);
    // Some have a page that tells more.
    let rest: Vec<(u32, Heard)> = heard.into_iter().filter(|(_, h)| h.shelly || h.page.is_some()).collect();
    let (next, rest) = (AtomicUsize::new(0), rest.into_iter().map(Mutex::new).collect::<Vec<_>>());
    std::thread::scope(|scope| {
        for _ in 0..rest.len().min(6) {
            let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn_scoped(scope, || {
                while let Some(one) = rest.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if !go() {
                        return;
                    }
                    let mut one = one.lock().unwrap_or_else(|e| e.into_inner());
                    let (ip, h) = &mut *one;
                    if let Some(mac) = mac(*ip) {
                        read_page(*ip, h, &mac);
                        tell(*ip, &h.label);
                    }
                }
            });
        }
    });
}

fn read_page(ip: u32, h: &mut Heard, mac: &Mac) {
    let get = |port, path: &str| {
        let answer = Client::local(ip.to_ne_bytes(), port).ok()?.get(path, 256 * 1024).ok()?;
        Some(String::from_utf8_lossy(&answer).into_owned())
    };
    if h.shelly {
        // The name its owner gave it
        if let Some(name) = get(80, "/shelly").and_then(|json| json_text(&json, "name")) {
            h.label.offer(0, &name, mac);
        }
    }
    if let Some((port, path)) = &h.page
        && let Some(xml) = get(*port, path)
    {
        describe(&mut h.label, &xml, mac);
    }
}

// ---------------------------------------------------------------- makers

/// Made by `tools/vendors.py`
static MAKERS: &[u8] = include_bytes!("vendors.bin");

/// Who made the network adapter with this address
pub fn maker(mac: &Mac) -> Option<&'static str> {
    // An address the device made up says nothing.
    if mac[0] & 2 != 0 {
        return None;
    }
    let mut b = MAKERS;
    loop {
        let (&len, rest) = b.split_first()?;
        let (name, rest) = rest.split_at_checked(len.into())?;
        let (count, rest) = rest.split_at_checked(2)?;
        let (list, rest) = rest.split_at_checked(3 * usize::from(u16::from_le_bytes([count[0], count[1]])))?;
        if list.as_chunks::<3>().0.binary_search(&[mac[0], mac[1], mac[2]]).is_ok() {
            return std::str::from_utf8(name).ok();
        }
        b = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: Mac = [0x04, 0xAB, 0x10, 0x20, 0x30, 0x40];
    const IP: u32 = u32::from_ne_bytes([192, 168, 1, 7]);

    fn name(b: &mut Vec<u8>, name: &[&str]) {
        for p in name {
            b.push(p.len() as u8);
            b.extend(p.as_bytes());
        }
        b.push(0);
    }

    fn answer(list: &[(&[&str], u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, list.len() as u8, 0, 0, 0, 0];
        for (n, kind, data) in list {
            name(&mut b, n);
            b.extend([0, *kind, 0, 1, 0, 0, 0, 60, 0, data.len() as u8]);
            b.extend(data);
        }
        b
    }

    fn texts(list: &[&str]) -> Vec<u8> {
        list.iter().flat_map(|t| [vec![t.len() as u8], t.as_bytes().to_vec()].concat()).collect()
    }

    fn target(n: &[&str]) -> Vec<u8> {
        let mut b = Vec::new();
        name(&mut b, n);
        b
    }

    fn told(list: &[(&[&str], u8, Vec<u8>)]) -> Heard {
        let mut h = Heard::default();
        h.mdns(&answer(list), IP, &MAC);
        h
    }

    #[test]
    fn a_speaker() {
        let cast = ["Speaker-1f2e3d4c5b6a79881f2e3d4c5b6a7988", "_googlecast", "_tcp", "local"];
        let h = told(&[
            (&["speaker_1234", "local"], 1, vec![192, 168, 1, 7]),
            (&["_googlecast", "_tcp", "local"], 12, target(&cast)),
            (&cast, 16, texts(&["id=1", "md=Sound 300", "fn=Salon"])),
        ]);
        assert_eq!((h.label.name(), h.label.model.as_deref()), (Some("Salon"), Some("Sound 300")));
        let h = told(&[(&["04AB10203040@Salon", "_raop", "_tcp", "local"], 16, texts(&["am=Mac16,8"]))]);
        assert_eq!((h.label.name(), h.label.model.as_deref()), (Some("Salon"), Some("Apple")));
    }

    #[test]
    fn a_plug_and_a_computer() {
        let shelly = ["shellyplug-04ab10203040", "_shelly", "_tcp", "local"];
        let h = told(&[(&shelly, 16, texts(&["gen=3", "app=PlugS"]))]);
        assert_eq!((h.label.name(), h.label.model.as_deref()), (Some("shellyplug"), Some("Shelly PlugS")));
        assert!(!h.shelly);
        assert!(told(&[(&["_shelly", "_tcp", "local"], 12, target(&shelly))]).shelly);
        let pi = ["server [04:ab:10:20:30:40]", "_workstation", "_tcp", "local"];
        assert_eq!(told(&[(&pi, 16, texts(&[""]))]).label.name(), Some("server"));
        let back = ["7", "1", "168", "192", "in-addr", "arpa"];
        assert_eq!(told(&[(&back, 12, target(&["server", "local"]))]).label.name(), Some("server"));
    }

    #[test]
    fn one_device_cannot_speak_for_another() {
        assert_eq!(told(&[(&["tv", "local"], 1, vec![192, 168, 1, 8])]).label.name(), None);
        assert_eq!(location("HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.8/d.xml\r\n", IP), None);
        assert_eq!(location("HTTP/1.1 200 OK\r\nLocation: http://example.com/d.xml\r\n", IP), None);
        let own = "HTTP/1.1 200 OK\r\nlocation: http://192.168.1.7:49152/d.xml\r\n\r\n";
        assert_eq!(location(own, IP), Some((49152, "/d.xml".into())));
    }

    #[test]
    fn broken_packets() {
        let good = answer(&[(&["tv", "local"], 1, vec![192, 168, 1, 7])]);
        for n in 0..good.len() {
            records(&good[..n]);
        }
        assert_eq!(records(&good).len(), 1);
        // A name that points to itself
        let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0xC0, 12];
        b.extend([0; 20]);
        assert!(records(&b).is_empty());
        assert!(records(&[0xFF; 600]).is_empty());
    }

    #[test]
    fn names_worth_showing() {
        assert_eq!(clean("Plug-04AB10203040", &MAC).as_deref(), Some("Plug"));
        assert_eq!(clean("Plug 3040", &MAC).as_deref(), Some("Plug"));
        assert_eq!(clean("Plug 3041", &MAC).as_deref(), Some("Plug 3041"));
        assert_eq!(clean("Büro\u{7}\n", &MAC).as_deref(), Some("Büro"));
        assert_eq!(clean("01234567-89ab-cdef-0123-456789abcdef", &MAC), None);
        assert_eq!((clean("", &MAC), clean("04AB10203040", &MAC)), (None, None));
        assert_eq!(clean(&"ü".repeat(200), &MAC).unwrap().chars().count(), 60);
    }

    #[test]
    fn pages_of_devices() {
        let xml = "<device><friendlyName>TV &amp; Ses</friendlyName><manufacturer>Sample</manufacturer>\
                   <modelName>X100</modelName></device>";
        let mut l = Label::default();
        describe(&mut l, xml, &MAC);
        assert_eq!((l.name(), l.model.as_deref()), (Some("TV & Ses"), Some("Sample X100")));
        assert_eq!(json_text(r#"{"name":"B\u00fcro \"1\"","id":"x"}"#, "name").as_deref(), Some("Büro \"1\""));
        assert_eq!(json_text(r#"{"name":null,"id":"x"}"#, "name"), None);
        assert_eq!(json_text(r#"{"name":"open"#, "name"), None);
    }

    #[test]
    fn the_best_name_wins() {
        let mut l = Label::default();
        l.offer(HOST, "host", &MAC);
        l.offer(FRIENDLY, "Salon", &MAC);
        l.offer(LISTED, "listed", &MAC);
        assert_eq!(l.name(), Some("Salon"));
        let mut other = Label::default();
        other.offer(LISTED, "listed", &MAC);
        other.merge(&l);
        assert_eq!(other.name(), Some("Salon"));
    }

    #[test]
    fn makers_by_address() {
        assert_eq!(maker(&[0xB8, 0x27, 0xEB, 1, 2, 3]), Some("Raspberry Pi"));
        assert_eq!(maker(&[0x24, 0x0A, 0xC4, 1, 2, 3]), Some("Espressif"));
        assert_eq!(maker(&[0xBA, 0x27, 0xEB, 1, 2, 3]), None);
        assert_eq!(maker(&[0xFC, 0xFF, 0xFF, 1, 2, 3]), None);
    }
}
