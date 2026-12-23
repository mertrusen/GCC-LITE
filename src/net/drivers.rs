//! Driver updates.
//!
//! Reads the tables GCC uses from GIGABYTE's server and matches them with the
//! PCI devices in this computer. Nothing is downloaded or installed here; the
//! result only carries the official address.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CR_SUCCESS,
};
use windows_sys::core::w;

use super::http::{Client, NetError};
use super::{GIGABYTE, decode};
use crate::dll::cfgmgr32::*;
use crate::hw::board::Board;
use crate::win::{Root, reg_subkeys, reg_text};

const DRIVERS: &str = "/FileList/Swhttp/DriverUpd/";
const LIST_LIMIT: usize = 4 << 20;

/// Advertising and trial entries that are not worth offering.
const SKIP: [&str; 3] = ["378", "5733", "5736"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Newer,
    /// The installed version is the listed one or later.
    Current,
    /// GIGABYTE offers the package for hardware in this computer, but it is not
    /// installed.
    NotInstalled,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub name: String,
    pub installed: Option<String>,
    /// The device already runs with a driver from elsewhere, for example
    /// Windows Update.
    pub running: Option<String>,
    pub latest: String,
    /// Download address; `None` when the server does not have the file.
    pub url: Option<String>,
    pub status: Status,
}

/// A PCI device in this computer.
#[derive(Clone, Debug, PartialEq)]
struct Device {
    /// 0xDEVICEVENDOR
    id: u32,
    subsystem: u32,
    version: Option<String>,
}

struct Tables {
    pci: Table,
    links: Table,
    drivers: Table,
    names: Table,
    extended: Table,
    packages: Vec<Table>,
}

pub fn check(client: &Client, board: &Board) -> Result<Vec<Item>, NetError> {
    let info = decode(&client.get(&format!("{DRIVERS}Drvdata/ver2.ini"), 1 << 16)?);
    let folder = info
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("path"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or(NetError::BadData)?;
    let get = |name: &str| -> Result<Table, NetError> {
        let bytes = client.get(&format!("{DRIVERS}Drvdata/{folder}/{name}.csv"), LIST_LIMIT)?;
        Ok(Table::parse(&decode(&bytes)))
    };
    let devices = pci_devices();
    let platform = Platform::of(&board.model, &devices);
    let mut packages = vec![get("Package")?];
    if let Some(extra) = platform.package() {
        // The extra table is not published for every platform.
        packages.extend(get(extra).ok());
    }
    let tables = Tables {
        pci: get("PCITable")?,
        links: get("IDtoDriver")?,
        drivers: get("DriverTable")?,
        names: get("DriverDesp")?,
        extended: get("ExtendedTable")?,
        packages,
    };
    let mut items = match_drivers(&tables, &devices, platform, windows_11(), &installed_version);
    // A link that leads nowhere is not offered.
    for i in items.iter_mut().filter(|i| i.status != Status::Current) {
        let path = i.url.as_deref().and_then(|u| u.strip_prefix("https://")?.strip_prefix(GIGABYTE));
        if let Some(p) = path
            && client.head(p)?.is_none()
        {
            i.url = None;
        }
    }
    items.sort_by_key(|i| (i.status != Status::Newer, i.status == Status::NotInstalled));
    Ok(items)
}

/// Looks up the installed version of a package; replaced in tests.
type Installed<'a> = &'a dyn Fn(&[String]) -> Option<String>;

fn match_drivers(t: &Tables, devices: &[Device], platform: Platform, win11: bool, installed: Installed) -> Vec<Item> {
    // Driver number → version of the driver the device runs with
    let mut hits: BTreeMap<u32, Option<String>> = BTreeMap::new();
    let by_id: HashMap<u32, Vec<&Vec<String>>> = t.pci.rows.iter().fold(HashMap::new(), |mut m, r| {
        if let Some(id) = r.get(1).and_then(|s| hex(s)) {
            m.entry(id).or_default().push(r);
        }
        m
    });
    let os = if win11 { "Win1164" } else { "W1064" };
    let (Some(os), Some(c_ver)) = (t.links.column(os), t.drivers.column("Current_Ver")) else { return Vec::new() };
    let mut links: HashMap<&str, Vec<u32>> = HashMap::new();
    for r in &t.links.rows {
        if r.get(os).is_some_and(|v| v == "1")
            && let (Some(id), Some(n)) = (r.get(1), r.get(2).and_then(|n| n.parse().ok()))
        {
            links.entry(id).or_default().push(n);
        }
    }
    for d in devices {
        for r in by_id.get(&d.id).into_iter().flatten() {
            let exact = r.get(2).is_some_and(|v| v != "0");
            if exact && r.get(3).and_then(|s| hex(s)) != Some(d.subsystem) {
                continue;
            }
            for &n in r.get(5).and_then(|n| links.get(n.as_str())).into_iter().flatten() {
                hits.entry(n).or_insert_with(|| d.version.clone());
            }
        }
    }

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for (number, device_version) in hits {
        let n = number.to_string();
        let Some(row) = t.drivers.find(&n) else { continue };
        if SKIP.contains(&n.as_str()) {
            continue;
        }
        let cell = |i: usize| row.get(i).map_or("", |s| s.trim());
        let name = t.names.find(cell(2)).and_then(|r| r.get(1)).map_or("", |s| s.trim());
        let latest = t
            .extended
            .find(&n)
            .and_then(|r| r.get(t.extended.column(platform.column())?))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .unwrap_or(cell(c_ver))
            .to_string();
        if name.is_empty() || latest.is_empty() || !seen.insert(name.to_string()) {
            continue;
        }
        // Where the version is kept: 98/99 in the registry, otherwise with the device.
        let (have, running) = match cell(5) {
            "98" | "99" => (t.packages.iter().find_map(|p| p.find(&n)).and_then(|r| installed(r)), device_version),
            _ => (device_version, None),
        };
        let status = match &have {
            None => Status::NotInstalled,
            Some(v) if version_cmp(&latest, v) == Ordering::Greater => Status::Newer,
            Some(_) => Status::Current,
        };
        // Names on the server are upper case. Only ASCII rules will do: in Turkish
        // the letter "i" would turn into "İ" and break the address.
        let file = format!("{}{n}_{latest}_{}", cell(3), cell(4)).to_ascii_uppercase();
        items.push(Item {
            name: name.to_string(),
            running: running.filter(|_| have.is_none()),
            installed: have,
            url: Some(format!("https://{GIGABYTE}{DRIVERS}{}", file.replace(' ', "%20"))),
            latest,
            status,
        });
    }
    items
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Platform {
    Am4,
    Am5,
    Intel(u32),
    Other,
}

impl Platform {
    fn of(model: &str, devices: &[Device]) -> Platform {
        let up = model.to_ascii_uppercase();
        let has = |list: &[&str]| list.iter().any(|c| up.contains(c));
        if has(&["X870", "B850", "B840", "X670", "B650", "A620", "A820"]) {
            Platform::Am5
        } else if has(&["X570", "B550", "A520", "X470", "B450", "X370", "B350", "A320"]) {
            Platform::Am4
        } else if has(&["W790"]) {
            Platform::Intel(790)
        } else if devices.iter().any(|d| d.id & 0xFFFF == 0x8086) {
            // Z790, B760, H610 and so on: the first digit is the generation.
            let b = up.as_bytes();
            let series = b.windows(4).enumerate().find_map(|(i, w)| {
                let start = i == 0 || !b[i - 1].is_ascii_alphanumeric();
                let ok = start && matches!(w[0], b'Z' | b'B' | b'H' | b'Q') && w[1..].iter().all(u8::is_ascii_digit);
                ok.then(|| (w[1] - b'0') as u32 * 100)
            });
            series.map_or(Platform::Other, Platform::Intel)
        } else {
            Platform::Other
        }
    }

    fn column(self) -> &'static str {
        match self {
            Platform::Am4 => "AMD_AM4",
            Platform::Am5 => "AMD_AM5",
            Platform::Intel(700) => "Intel_700",
            Platform::Intel(800) => "Intel_800",
            Platform::Intel(900) => "Intel_900",
            _ => "Default_Ver",
        }
    }

    fn package(self) -> Option<&'static str> {
        match self {
            Platform::Am4 | Platform::Am5 => Some("Package-AMD"),
            Platform::Intel(600) => Some("Package-Intel-600"),
            Platform::Intel(700) => Some("Package-Intel-700"),
            Platform::Intel(790) => Some("Package-Intel-W790"),
            Platform::Intel(800) => Some("Package-Intel-800"),
            Platform::Intel(900) => Some("Package-Intel-900"),
            _ => None,
        }
    }
}

/// Installed version from the registry location given in a `Package` row.
fn installed_version(row: &[String]) -> Option<String> {
    let path = row.get(4)?.replace("\\\\", "\\");
    let path = path.trim_matches('\\');
    let view = row.get(3)?.trim().parse().unwrap_or(0);
    let name = row.get(5).map_or("", |s| s.trim());
    if !path.is_empty() && !name.is_empty() {
        return reg_text(Root::Machine, path, name, view).filter(|v| !v.trim().is_empty());
    }
    // No location given: look for the name in the list of installed programs.
    let title = row.get(1)?.trim();
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    [256, 512].into_iter().find_map(|view| {
        reg_subkeys(Root::Machine, UNINSTALL, view).into_iter().find_map(|k| {
            let key = format!(r"{UNINSTALL}\{k}");
            let shown = reg_text(Root::Machine, &key, "DisplayName", view)?;
            shown.eq_ignore_ascii_case(title).then(|| reg_text(Root::Machine, &key, "DisplayVersion", view))?
        })
    })
}

fn pci_devices() -> Vec<Device> {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0u32;
    let mut buf = Vec::new();
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, w!("PCI"), flags) == CR_SUCCESS && len > 1 {
            buf = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(w!("PCI"), buf.as_mut_ptr(), len, flags) != CR_SUCCESS {
                buf.clear();
            }
        }
    }
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let id = String::from_utf16_lossy(s);
            let (hw, subsystem) = parse_pci_id(&id)?;
            let class = reg_text(Root::Machine, &format!(r"SYSTEM\CurrentControlSet\Enum\{id}"), "Driver", 0);
            let version = class.and_then(|c| {
                reg_text(Root::Machine, &format!(r"SYSTEM\CurrentControlSet\Control\Class\{c}"), "DriverVersion", 0)
            });
            Some(Device { id: hw, subsystem, version })
        })
        .collect()
}

/// `PCI\VEN_10EC&DEV_8922&SUBSYS_…` → (0x892210EC, subsystem)
fn parse_pci_id(id: &str) -> Option<(u32, u32)> {
    let part = |key: &str, n: usize| {
        let at = id.find(key)? + key.len();
        u32::from_str_radix(id.get(at..at + n)?, 16).ok()
    };
    Some((part("DEV_", 4)? << 16 | part("VEN_", 4)?, part("SUBSYS_", 8).unwrap_or(0)))
}

fn windows_11() -> bool {
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    reg_text(Root::Machine, key, "CurrentBuildNumber", 0)
        .and_then(|b| b.trim().parse::<u32>().ok())
        .is_some_and(|b| b >= 22000)
}

// ---------------------------------------------------------------- formats

/// Compares dotted versions number by number.
fn version_cmp(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().unwrap_or(u64::MAX))
            .collect()
    };
    let (mut a, mut b) = (parts(a), parts(b));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a.cmp(&b)
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()
}

struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn parse(text: &str) -> Table {
        let mut rows: Vec<Vec<String>> = text.lines().filter(|l| !l.trim().is_empty()).map(split_csv).collect();
        let header = if rows.is_empty() { Vec::new() } else { rows.remove(0) };
        Table { header, rows }
    }

    fn column(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h.trim() == name)
    }

    fn find(&self, id: &str) -> Option<&Vec<String>> {
        self.rows.iter().find(|r| r[0] == id)
    }
}

fn split_csv(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                out.last_mut().unwrap().push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::{Equal, Greater, Less};

    #[test]
    fn dotted_versions() {
        assert_eq!(version_cmp("8.09.10.2141", "8.11.26.148"), Less);
        assert_eq!(version_cmp("6102.24.143.0", "6102.24.143"), Equal);
        assert_eq!(version_cmp("18.4038.2510.0902", "18.4032.2510.0901"), Greater);
        assert_eq!(version_cmp("10.0", "9.9.9"), Greater);
    }

    #[test]
    fn pci_ids() {
        let id = r"PCI\VEN_10EC&DEV_8922&SUBSYS_892210EC&REV_01\00E04CFFFE892201";
        assert_eq!(parse_pci_id(id), Some((0x8922_10EC, 0x8922_10EC)));
        assert_eq!(parse_pci_id("PCI\\broken"), None);
    }

    #[test]
    fn csv_quotes() {
        assert_eq!(split_csv(r#"1,"a, b","c ""d""",,e"#), ["1", "a, b", "c \"d\"", "", "e"]);
    }

    #[test]
    fn platforms() {
        let intel = [Device { id: 0x1234_8086, subsystem: 0, version: None }];
        assert_eq!(Platform::of("X870 AORUS ELITE WIFI7 ICE", &[]), Platform::Am5);
        assert_eq!(Platform::of("B550 GAMING X V2", &[]), Platform::Am4);
        assert_eq!(Platform::of("Z790 AORUS PRO X", &intel), Platform::Intel(700));
        assert_eq!(Platform::of("B760M DS3H DDR4", &intel), Platform::Intel(700));
        assert_eq!(Platform::of("B860 DS3H", &intel), Platform::Intel(800));
        assert_eq!(Platform::of("H610M H", &intel), Platform::Intel(600));
        assert_eq!(Platform::of("Unknown", &[]), Platform::Other);
    }

    fn tables() -> Tables {
        Tables {
            pci: Table::parse(
                "szPCIInfo,VendorDeviceID,ispeccase,SubSystemID,Item,Num\n\
                 AMD SMBUS,0x790b1022,0,0,1,50\nRealtek 8922,0x892210ec,0,0,1,60\n\
                 Special card,0x11112222,1,0xAAAABBBB,1,70",
            ),
            links: Table::parse(
                "Num,ID_num,Driver_Num,Win1164,W1064\n1,50,597,1,1\n2,60,3701,1,0\n3,60,3702,1,0\n\
                 4,70,900,1,1\n5,60,378,1,1\n6,50,901,0,1",
            ),
            drivers: Table::parse(
                "Num,Item,Driver_Desp_Num,Driver_Path,Driver_Exe_File,Driver_Ver,o,r,Win1164,Current_Ver\n\
                 597,0,1,Chipset/Ryzen/Chipset/,csetup.exe,99,0,0,1,8.09.10.2141\n\
                 3701,0,2,Network/Realtek8922WIFI/,setup.exe,1,0,0,1,6102.24.143.0\n\
                 3702,0,3,Network/BT/Realtek8922/,dchsetup.exe,99,0,0,1,1.0\n\
                 900,0,4,Special/,setup.exe,0,0,0,1,5.0\n378,0,5,Norton/,setup.exe,0,0,0,1,9.0\n\
                 901,0,6,Old/,setup.exe,0,0,0,0,9.0",
            ),
            names: Table::parse(
                "Num,Driver_Desp,Driver_Tip\n1,AMD Chipset Driver,x\n2,Realtek 8922 WIFI Driver,x\n\
                 3,Realtek 8922 Bluetooth driver,x\n4,Special,x\n5,Norton,x\n6,Old,x",
            ),
            extended: Table::parse(
                "Num,Description,Driver_Path,Default_Ver,AMD_AM4,AMD_AM5\n3702,BT,Network/,2.0,2.0,18.4038.2510.0902",
            ),
            packages: vec![Table::parse(
                "DriverID,DisplayName,PackageType,RegistryKeyView,RegistryKeyPath,RegistryKeyName\n\
                 597,AMD Chipset Driver,2,512,SOFTWARE\\\\AMD\\\\X\\\\,ProductVersion\n\
                 3702,Realtek BT,2,512,SOFTWARE\\\\DownloadCenter\\\\Sub,Realtek BT",
            )],
        }
    }

    fn devices() -> Vec<Device> {
        let d = |id, subsystem, v: &str| Device { id, subsystem, version: Some(v.into()) };
        vec![
            d(0x790B_1022, 0x5001_1458, "5.12.0.44"),
            d(0x8922_10EC, 0x8922_10EC, "6102.20.1.0"),
            d(0x1111_2222, 0x1234_5678, "1.0"),
        ]
    }

    #[test]
    fn drivers_are_matched_to_hardware() {
        let installed = |row: &[String]| match row[0].as_str() {
            "597" => Some("8.11.26.148".to_string()),
            _ => None,
        };
        let items = match_drivers(&tables(), &devices(), Platform::Am5, true, &installed);
        let by_name = |n: &str| items.iter().find(|i| i.name.contains(n));

        let chipset = by_name("Chipset").unwrap();
        assert_eq!(chipset.status, Status::Current, "never offer a downgrade");
        let wifi = by_name("WIFI").unwrap();
        assert_eq!((wifi.status, wifi.installed.as_deref()), (Status::Newer, Some("6102.20.1.0")));
        assert_eq!(
            wifi.url.as_deref().unwrap(),
            "https://mb.download.gigabyte.com/FileList/Swhttp/DriverUpd/NETWORK/REALTEK8922WIFI/3701_6102.24.143.0_SETUP.EXE"
        );
        let bt = by_name("Bluetooth").unwrap();
        assert_eq!((bt.status, bt.latest.as_str()), (Status::NotInstalled, "18.4038.2510.0902"));
        assert_eq!(bt.running.as_deref(), Some("6102.20.1.0"), "the device works without the package");
        assert!(by_name("Special").is_none(), "the subsystem has to match");
        assert!(by_name("Norton").is_none(), "no advertising");
        assert!(by_name("Old").is_none(), "made for another Windows version");
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn empty_or_broken_tables_give_no_items() {
        let mut t = tables();
        t.links = Table::parse("");
        assert!(match_drivers(&t, &devices(), Platform::Am5, true, &|_| None).is_empty());
        let mut t = tables();
        t.drivers = Table::parse("<html>maintenance</html>");
        assert!(match_drivers(&t, &devices(), Platform::Am5, true, &|_| None).is_empty());
    }
}
