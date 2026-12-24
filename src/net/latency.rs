//! Is a slow connection the fault of the WiFi or of the provider? Pings the
//! router and a server on the internet side by side, over the WiFi adapter.

use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    ICMP_ECHO_REPLY, IP_ADAPTER_ADDRESSES_LH, IP_SUCCESS,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};
use windows_sys::core::GUID;

use crate::dll::iphlpapi::*;

/// Between two pings to the same place
const EVERY: Duration = Duration::from_millis(250);
const TIMEOUT_MS: u32 = 1000;
/// One minute
pub const KEEP: usize = 240;
/// Cloudflare's name server. It answers from the nearest of many places.
const SERVER: [u8; 4] = [1, 1, 1, 1];

/// IPv4 addresses, in the byte order of the network.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Route {
    /// The adapter's own address. Pings leave through this adapter even when a
    /// cable is plugged in.
    from: u32,
    router: u32,
}

impl Route {
    /// The route of a connected adapter.
    pub fn of(adapter: &GUID) -> Option<Route> {
        with_adapter(adapter, |a| unsafe {
            let from = address(&a.FirstUnicastAddress.as_ref()?.Address)?;
            let router = address(&a.FirstGatewayAddress.as_ref()?.Address)?;
            Some(Route { from, router })
        })
    }

    pub fn own(&self) -> u32 {
        self.from
    }

    /// The router and a server on the internet
    pub fn places(&self) -> [u32; 2] {
        [self.router, u32::from_ne_bytes(SERVER)]
    }
}

/// Reads something from what Windows knows about a network adapter.
pub fn with_adapter<T>(adapter: &GUID, read: impl Fn(&IP_ADAPTER_ADDRESSES_LH) -> Option<T>) -> Option<T> {
    let name = format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}}}",
        adapter.data1,
        adapter.data2,
        adapter.data3,
        adapter.data4[0],
        adapter.data4[1],
        adapter.data4[2..].iter().map(|b| format!("{b:02X}")).collect::<String>()
    );
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buffer = vec![0u64; 2048];
    for _ in 0..4 {
        let mut size = size_of_val(&buffer[..]) as u32;
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        match unsafe { GetAdaptersAddresses(AF_INET.into(), flags, null(), first, &mut size) } {
            0 => return unsafe { find(first, &name) }.and_then(read),
            // ERROR_BUFFER_OVERFLOW: `size` says how much is needed.
            111 => buffer.resize(size as usize / 8 + 256, 0),
            _ => return None,
        }
    }
    None
}

/// # Safety
/// `at` is a list that Windows filled in and that stays in memory during `'a`.
unsafe fn find<'a>(mut at: *const IP_ADAPTER_ADDRESSES_LH, name: &str) -> Option<&'a IP_ADAPTER_ADDRESSES_LH> {
    unsafe {
        while let Some(a) = at.as_ref() {
            let text = (0..64).map(|i| *a.AdapterName.add(i)).take_while(|&c| c != 0);
            if text.eq(name.bytes()) {
                return Some(a);
            }
            at = a.Next;
        }
        None
    }
}

/// # Safety
/// The pointer in it is empty or shows an address.
pub unsafe fn address(a: &SOCKET_ADDRESS) -> Option<u32> {
    let a = unsafe { a.lpSockaddr.cast::<SOCKADDR_IN>().as_ref()? };
    (a.sin_family == AF_INET).then_some(unsafe { a.sin_addr.S_un.S_addr })
}

pub struct Icmp(HANDLE);

impl Icmp {
    pub fn open() -> Option<Icmp> {
        let h = unsafe { IcmpCreateFile() };
        (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(Icmp(h))
    }

    /// Milliseconds until the answer came; `None` if it was lost.
    pub fn ping(&self, from: u32, to: u32) -> Option<f32> {
        self.ping_within(from, to, TIMEOUT_MS)
    }

    pub fn ping_within(&self, from: u32, to: u32, timeout: u32) -> Option<f32> {
        const TEXT: [u8; 32] = [b'.'; 32];
        // Room for the reply, the text and one ICMP error.
        let mut reply = [0u64; 24];
        let start = Instant::now();
        let n = unsafe {
            IcmpSendEcho2Ex(
                self.0,
                null_mut(),
                None,
                null(),
                from,
                to,
                TEXT.as_ptr().cast(),
                TEXT.len() as u16,
                null(),
                reply.as_mut_ptr().cast(),
                size_of_val(&reply) as u32,
                timeout,
            )
        };
        // Windows counts whole milliseconds, which is too coarse for a router.
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        let r = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
        (n > 0 && r.Status == IP_SUCCESS && r.Address == to).then_some(ms)
    }
}

impl Drop for Icmp {
    fn drop(&mut self) {
        unsafe { IcmpCloseHandle(self.0) };
    }
}

/// Answers of one place, oldest first.
#[derive(Clone, Default, Debug)]
pub struct Series {
    pub times: VecDeque<Option<f32>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub count: usize,
    /// Half of the answers were faster
    pub typical: f32,
    pub worst: f32,
    /// Percent
    pub lost: f32,
    /// Percent of the answers that took much longer than usual
    pub late: f32,
}

impl Series {
    pub fn push(&mut self, ms: Option<f32>) {
        if self.times.len() >= KEEP {
            self.times.pop_front();
        }
        self.times.push_back(ms);
    }

    /// `None` while nothing was answered.
    pub fn stats(&self) -> Option<Stats> {
        let mut t: Vec<f32> = self.times.iter().copied().flatten().collect();
        t.sort_by(f32::total_cmp);
        let typical = *t.get(t.len() / 2)?;
        let share = |n: usize, of: usize| n as f32 * 100.0 / of as f32;
        let late = t.iter().filter(|&&ms| ms > typical + 25.0).count();
        Some(Stats {
            count: self.times.len(),
            typical,
            worst: *t.last()?,
            lost: share(self.times.len() - t.len(), self.times.len()),
            late: share(late, t.len()),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// Not enough answers yet
    Wait,
    Good,
    /// The way to the router is already slow or loses packets
    Wifi,
    /// The way to the router is fine, the rest is not
    Provider,
    NoInternet,
    /// The router does not answer pings, so the two cannot be told apart
    RouterSilent,
}

/// Five seconds of answers are enough for a first opinion.
const ENOUGH: usize = 20;

pub fn verdict(router: &Series, internet: &Series) -> Verdict {
    if router.times.len() < ENOUGH || internet.times.len() < ENOUGH {
        return Verdict::Wait;
    }
    let (Some(near), far) = (router.stats(), internet.stats()) else {
        return if internet.stats().is_some() { Verdict::RouterSilent } else { Verdict::NoInternet };
    };
    let bad = |s: &Stats| s.lost >= 2.0 || s.late >= 5.0;
    if bad(&near) || near.typical > 15.0 {
        return Verdict::Wifi;
    }
    match far {
        None => Verdict::NoInternet,
        Some(far) if bad(&far) || far.typical > 80.0 => Verdict::Provider,
        Some(_) => Verdict::Good,
    }
}

type Queue = Arc<Mutex<Vec<Option<f32>>>>;

/// Two threads that ping until this is dropped.
pub struct Monitor {
    stop: Arc<AtomicBool>,
    router: Queue,
    internet: Queue,
}

impl Monitor {
    pub fn start(route: Route) -> Monitor {
        let m = Monitor { stop: Default::default(), router: Default::default(), internet: Default::default() };
        for (to, queue) in [(route.router, &m.router), (u32::from_ne_bytes(SERVER), &m.internet)] {
            let (stop, queue) = (m.stop.clone(), queue.clone());
            let _ = std::thread::Builder::new().name("ping".into()).stack_size(128 * 1024).spawn(move || {
                let Some(icmp) = Icmp::open() else { return };
                while !stop.load(Ordering::Relaxed) {
                    let next = Instant::now() + EVERY;
                    let ms = icmp.ping(route.from, to);
                    queue.lock().unwrap_or_else(|e| e.into_inner()).push(ms);
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            });
        }
        m
    }

    /// Moves the new answers into the two series.
    pub fn take(&self, router: &mut Series, internet: &mut Series) {
        for (queue, series) in [(&self.router, router), (&self.internet, internet)] {
            for ms in queue.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
                series.push(ms);
            }
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Six seconds over the WiFi of this computer:
    /// `cargo test -- --ignored --nocapture latency_here`
    #[test]
    #[ignore = "needs a WiFi connection"]
    fn latency_here() {
        let wlan = crate::net::wlan::Wlan::open().expect("WiFi");
        let route = Route::of(wlan.guid()).expect("route");
        let m = Monitor::start(route);
        std::thread::sleep(Duration::from_secs(6));
        let (mut router, mut internet) = (Series::default(), Series::default());
        m.take(&mut router, &mut internet);
        println!("router   {:?}\ninternet {:?}", router.stats(), internet.stats());
        println!("{:?}", verdict(&router, &internet));
    }

    fn series(times: &[(usize, Option<f32>)]) -> Series {
        let mut s = Series::default();
        for &(n, ms) in times {
            (0..n).for_each(|_| s.push(ms));
        }
        s
    }

    #[test]
    fn statistics() {
        assert_eq!(series(&[]).stats(), None);
        assert_eq!(series(&[(9, None)]).stats(), None);
        let s = series(&[(6, Some(3.0)), (2, Some(90.0)), (2, None)]).stats().unwrap();
        assert_eq!(s, Stats { count: 10, typical: 3.0, worst: 90.0, lost: 20.0, late: 25.0 });
        assert_eq!(series(&[(500, Some(1.0))]).times.len(), KEEP);
    }

    #[test]
    fn the_guilty_part_is_found() {
        let good = series(&[(100, Some(3.0))]);
        let far = series(&[(100, Some(14.0))]);
        assert_eq!(verdict(&series(&[(5, Some(3.0))]), &far), Verdict::Wait);
        assert_eq!(verdict(&good, &far), Verdict::Good);
        // One lost ping or one slow answer in a hundred is normal.
        assert_eq!(verdict(&series(&[(98, Some(3.0)), (1, None), (1, Some(80.0))]), &far), Verdict::Good);
        assert_eq!(verdict(&series(&[(95, Some(3.0)), (5, None)]), &far), Verdict::Wifi);
        assert_eq!(verdict(&series(&[(90, Some(3.0)), (10, Some(70.0))]), &far), Verdict::Wifi);
        assert_eq!(verdict(&series(&[(100, Some(22.0))]), &far), Verdict::Wifi);
        assert_eq!(verdict(&good, &series(&[(90, Some(14.0)), (10, None)])), Verdict::Provider);
        assert_eq!(verdict(&good, &series(&[(100, Some(130.0))])), Verdict::Provider);
        assert_eq!(verdict(&good, &series(&[(100, None)])), Verdict::NoInternet);
        assert_eq!(verdict(&series(&[(100, None)]), &far), Verdict::RouterSilent);
        assert_eq!(verdict(&series(&[(100, None)]), &series(&[(100, None)])), Verdict::NoInternet);
    }
}
