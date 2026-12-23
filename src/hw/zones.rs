//! Which light zones a board has.

use std::collections::BTreeMap;

use super::rgb::{Chip, Zone, ZoneKind};
use crate::lang::Name;

/// One line per layout: `X870 1 0 4 2 4s 5a 6a 7a`
///
/// - the chipset, as the names of its boards begin;
/// - the light controller: `1` IT5711, `2` IT5702, `7` IT8297, `0` IT82950,
///   `x` none;
/// - two numbers from the id the BIOS gives for the lights: the kind of
///   controller, and the layout. Layouts that are the same share a line;
/// - the zones: the number in the controller, then `s` for a 12 V strip, `a` for
///   an addressable strip, `x` for lights the fan chip drives, nothing for
///   lights on the board. `+` marks the second controller.
const TABLE: &str = include_str!("lights.txt");

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub zones: &'static [Zone],
    /// The zones of exactly this board, not of similar ones
    pub exact: bool,
    /// The board also has lights that only its fan chip can drive
    pub missing: bool,
}

struct Row<'a> {
    chipset: &'a str,
    chip: Option<Chip>,
    kind: u32,
    layouts: &'a str,
    zones: &'a str,
}

fn rows() -> impl Iterator<Item = Row<'static>> {
    TABLE.lines().filter_map(|line| {
        let mut col = line.splitn(5, ' ');
        Some(Row {
            chipset: col.next()?,
            chip: match col.next()? {
                "1" => Some(Chip::It5711),
                "2" => Some(Chip::It5702),
                "7" => Some(Chip::It8297),
                "0" => Some(Chip::It82950),
                _ => None,
            },
            kind: col.next()?.parse().ok()?,
            layouts: col.next()?,
            zones: col.next()?,
        })
    })
}

/// Controller, number in the controller, and kind.
type Spot = (u8, u8, ZoneKind);

impl Row<'_> {
    fn spots(&self) -> impl Iterator<Item = Spot> {
        self.zones.split(' ').filter_map(|z| {
            let (second, z) = z.strip_prefix('+').map_or((0, z), |z| (1, z));
            let (number, kind) = match z.as_bytes().last()? {
                b's' => (&z[..z.len() - 1], ZoneKind::Strip12V),
                b'a' => (&z[..z.len() - 1], ZoneKind::Argb),
                b'x' => return None,
                _ => (z, ZoneKind::Onboard),
            };
            Some((second, number.parse().ok()?, kind))
        })
    }

    fn beyond_reach(&self) -> bool {
        self.zones.contains('x')
    }
}

/// The chipset in a model name such as `B650M GAMING X AX`.
fn chipset(model: &str) -> Option<&'static str> {
    let model = model.trim().to_ascii_uppercase();
    // X570S boards are not wired like X570 ones: the longer name counts.
    rows().map(|r| r.chipset).filter(|c| model.starts_with(c)).max_by_key(|c| c.len())
}

/// Kind of controller and layout in the id of the lights.
fn decode(chipset: &str, id: u32) -> (u32, u32) {
    if matches!(chipset, "Z990" | "W980" | "Z970" | "B960") {
        (id >> 16 & 0x7F, id >> 11 & 0x1F)
    } else {
        (id >> 27, id >> 20 & 0xF)
    }
}

/// The zones of a board. `id` is what the BIOS says about the lights and `chip`
/// the controller found in the computer.
pub fn layout(model: &str, id: Option<u32>, chip: Option<Chip>) -> Layout {
    let set = chipset(model);
    let mine = || rows().filter(|r| Some(r.chipset) == set);
    if let (Some(set), Some(id)) = (set, id) {
        let (kind, number) = decode(set, id);
        let number = char::from_digit(number, 16).map(|c| c.to_ascii_uppercase());
        let row = mine().find(|r| r.kind == kind && number.is_some_and(|n| r.layouts.contains(n)));
        if let Some(row) = row
            && (row.chip == chip || row.chip.is_none())
        {
            return Layout { zones: named(row.spots()), exact: true, missing: row.beyond_reach() };
        }
    }
    let Some(chip) = chip else { return Layout { zones: &[], exact: false, missing: false } };
    // Everything that some board of this kind has. The controller ignores zones
    // with nothing connected.
    let mut all = BTreeMap::new();
    for (second, number, kind) in mine().filter(|r| r.chip == Some(chip)).flat_map(|r| r.spots().collect::<Vec<_>>()) {
        if second == 0 {
            let k = all.entry(number).or_insert(kind);
            *k = kind.max(*k);
        }
    }
    if all.is_empty() {
        use ZoneKind::{Argb, Onboard, Strip12V};
        let usual: &[(u8, ZoneKind)] = match chip {
            Chip::It82950 => &[(2, Argb), (3, Argb)],
            Chip::It5711 => &[
                (0, Onboard),
                (1, Onboard),
                (2, Onboard),
                (3, Onboard),
                (4, Strip12V),
                (5, Argb),
                (6, Argb),
                (7, Argb),
                (8, Argb),
                (9, Onboard),
                (10, Onboard),
            ],
            _ => &[(0, Onboard), (1, Strip12V), (2, Onboard), (3, Onboard), (4, Strip12V), (5, Argb), (6, Argb)],
        };
        all.extend(usual.iter().copied());
    }
    Layout { zones: named(all.into_iter().map(|(n, kind)| (0, n, kind))), exact: false, missing: false }
}

/// Numbers zones of the same kind. The list lives as long as the program does.
fn named(spots: impl Iterator<Item = Spot>) -> &'static [Zone] {
    let spots: Vec<Spot> = spots.collect();
    let count = |kind| spots.iter().filter(|s| s.2 == kind).count();
    let mut seen = [0; 3];
    let zones = spots.iter().map(|&(mcu, div, kind)| {
        let n = &mut seen[kind as usize];
        *n += 1;
        let text = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let name: Name = match (kind, count(kind)) {
            (ZoneKind::Onboard, 1) => ("Kart ışığı", "Onboard light"),
            (ZoneKind::Onboard, _) => (text(format!("Kart ışığı {n}")), text(format!("Onboard light {n}"))),
            (ZoneKind::Strip12V, 1) => ("LED_C (12 V)", "LED_C (12 V)"),
            (ZoneKind::Strip12V, _) => (text(format!("RGB {n} (12 V)")), text(format!("RGB {n} (12 V)"))),
            (ZoneKind::Argb, _) => (text(format!("ARGB {n}")), text(format!("ARGB {n}"))),
        };
        Zone { mcu, div, kind, name }
    });
    Box::leak(zones.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(l: &Layout) -> String {
        let z: Vec<String> = l.zones.iter().map(|z| format!("{}:{}", z.key(), z.name.1)).collect();
        z.join(", ")
    }

    #[test]
    fn a_known_layout_is_exact() {
        let l = layout("X870 AORUS ELITE WIFI7 ICE", Some(0x0140_01DF), Some(Chip::It5711));
        assert!(l.exact && !l.missing);
        assert_eq!(short(&l), "2:Onboard light, 4:LED_C (12 V), 5:ARGB 1, 6:ARGB 2, 7:ARGB 3");
    }

    #[test]
    fn the_newest_chipsets_store_the_layout_elsewhere() {
        let l = layout("Z990 AORUS MASTER", Some(6 << 16 | 4 << 11 | 3), Some(Chip::It5711));
        assert!(l.exact);
        assert_eq!(short(&l), "5:ARGB 1, 6:ARGB 2, 7:ARGB 3, 8:ARGB 4, 9:Onboard light");
        // Layout 10 is written A.
        let l = layout("Z990 AORUS XTREME", Some(6 << 16 | 10 << 11), Some(Chip::It5711));
        assert_eq!(l.zones.iter().filter(|z| z.mcu == 1).map(Zone::key).collect::<Vec<_>>(), [21, 22, 24, 25, 26]);
    }

    #[test]
    fn similar_names_are_told_apart() {
        for (model, set) in [
            ("X570S AORUS MASTER", Some("X570S")),
            ("X570 AORUS PRO", Some("X570")),
            ("B650M GAMING X AX", Some("B650")),
            ("X670E AORUS XTREME", Some("X670")),
            (" b550i aorus pro ax", Some("B550")),
            ("TRX50 AERO D", Some("TRX50")),
            ("H270-HD3", None),
            ("", None),
        ] {
            assert_eq!(chipset(model), set, "{model}");
        }
    }

    #[test]
    fn without_the_id_all_possible_zones_are_offered() {
        let l = layout("B650M GAMING X AX", None, Some(Chip::It5702));
        assert!(!l.exact);
        assert_eq!(l.zones.iter().map(|z| z.div).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(l.zones[1].kind, ZoneKind::Strip12V, "a header on some of these boards");
        // The id does not fit the controller that is really there.
        assert!(!layout("X870 AORUS ELITE WIFI7", Some(0x0140_01DF), Some(Chip::It5702)).exact);
        // A chipset that is not in the table.
        for (chip, zones) in [(Chip::It5711, 11), (Chip::It5702, 7), (Chip::It8297, 7), (Chip::It82950, 2)] {
            assert_eq!(layout("X999 GAMING", Some(1), Some(chip)).zones.len(), zones);
        }
    }

    #[test]
    fn lights_of_the_fan_chip_are_reported() {
        let id = |kind: u32, number: u32| Some(kind << 27 | number << 20);
        let l = layout("H610M S2H DDR4", id(2, 1), None);
        assert!(l.exact && l.missing && l.zones.is_empty());
        // Here the strips have a controller of their own.
        let l = layout("B860M DS3H", id(1, 15), Some(Chip::It82950));
        assert!(l.exact && l.missing);
        assert_eq!(short(&l), "2:ARGB 1, 3:ARGB 2");
        let l = layout("B450M DS3H", None, None);
        assert!(!l.missing && l.zones.is_empty());
    }

    #[test]
    fn every_line_of_the_table_is_valid() {
        assert_eq!(rows().count(), TABLE.lines().count());
        let mut seen = std::collections::HashSet::new();
        for r in rows() {
            let words = r.zones.split(' ').count();
            let beyond = r.zones.matches('x').count();
            let spots: Vec<Spot> = r.spots().collect();
            assert_eq!(spots.len() + beyond, words, "{} {}", r.chipset, r.zones);
            assert_eq!(r.chip.is_none(), spots.is_empty(), "{} {}", r.chipset, r.zones);
            let most = if r.chip == Some(Chip::It5711) { 11 } else { 8 };
            assert!(spots.iter().all(|s| s.1 < most), "{} {}", r.chipset, r.zones);
            for n in r.layouts.chars() {
                assert!(n.is_ascii_hexdigit() && !n.is_ascii_lowercase());
                assert!(seen.insert((r.chipset, r.kind, n)), "{} {} {n} twice", r.chipset, r.kind);
            }
        }
        assert_eq!(seen.len(), 231);
    }
}
