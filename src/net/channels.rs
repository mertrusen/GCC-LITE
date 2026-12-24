//! WiFi networks around here, the channels they use, and which of them is the quietest.

/// An access point that can be received here.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    /// Empty if it hides its name
    pub name: String,
    pub address: [u8; 6],
    /// The channel in the settings of the router
    pub channel: u32,
    /// The part of the air it uses, MHz
    pub from: u32,
    pub to: u32,
    /// dBm
    pub signal: i32,
    /// This computer is connected to it
    pub own: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Band {
    Two,
    #[default]
    Five,
    Six,
}

impl Band {
    pub const ALL: [Band; 3] = [Band::Two, Band::Five, Band::Six];

    pub fn name(self) -> &'static str {
        match self {
            Band::Two => "2.4 GHz",
            Band::Five => "5 GHz",
            Band::Six => "6 GHz",
        }
    }

    /// Edges of what is shown, MHz
    pub fn edges(self) -> (u32, u32) {
        match self {
            Band::Two => (2400, 2484),
            Band::Five => (5160, 5845),
            Band::Six => (5945, 6425),
        }
    }

    pub fn channel(self, mhz: u32) -> u32 {
        let base = match self {
            Band::Two => 2407,
            Band::Five => 5000,
            Band::Six => 5950,
        };
        mhz.saturating_sub(base) / 5
    }

    pub fn center(self, channel: u32) -> u32 {
        match self {
            Band::Two => 2407 + 5 * channel,
            Band::Five => 5000 + 5 * channel,
            Band::Six => 5950 + 5 * channel,
        }
    }

    /// Channels to write below the picture
    pub fn marks(self) -> &'static [u32] {
        match self {
            Band::Two => &[1, 6, 11],
            Band::Five => &[36, 52, 64, 100, 116, 132, 149, 165],
            Band::Six => &[1, 17, 33, 49, 65, 81, 93],
        }
    }

    /// Channels worth choosing, for routers that use `width` MHz: they do not overlap.
    fn choices(self, width: u32) -> Vec<u32> {
        match self {
            Band::Two => vec![1, 6, 11],
            // Blocks of 80 MHz; above 144 not every country allows the full power.
            Band::Five if width >= 80 => vec![36, 52, 100, 116, 132],
            Band::Five => vec![36, 44, 52, 60, 100, 108, 116, 124, 132, 140],
            Band::Six => (0..6).map(|i| 5 + 16 * i).collect(),
        }
    }
}

impl Network {
    pub fn band(&self) -> Band {
        match self.from {
            ..3000 => Band::Two,
            3000..5900 => Band::Five,
            _ => Band::Six,
        }
    }

    /// Another network of the same router: they share the air without a fight.
    fn relative(&self, other: &Network) -> bool {
        self.address[1..5] == other.address[1..5] || (!self.name.is_empty() && self.name == other.name)
    }
}

/// The air a network uses, from its main channel and what it says about itself: the
/// records of a beacon, each a number, a length and that many bytes.
pub fn span(mhz: u32, records: &[u8]) -> (u32, u32) {
    let around = |center: u32, width: u32| (center - width / 2, center + width / 2);
    let mut found = around(mhz, 20);
    let mut rest = records;
    while let [id, len, tail @ ..] = rest {
        let Some((data, next)) = tail.split_at_checked(usize::from(*len)) else { break };
        rest = next;
        let new = match (*id, data) {
            // HT operation: a second channel above or below
            (61, [_, set, ..]) => match set & 3 {
                1 => (mhz - 10, mhz + 30),
                3 => (mhz - 30, mhz + 10),
                _ => continue,
            },
            // VHT operation; with two centers 8 apart it is 160 MHz around the second.
            (192, [wide, first, second, ..]) if *wide > 0 && mhz > 3000 => match u32::from(first.abs_diff(*second)) {
                8 if *second > 0 => around(5000 + 5 * u32::from(*second), 160),
                _ => around(5000 + 5 * u32::from(*first), 80),
            },
            // HE operation, in the 6 GHz band with a part of its own
            (255, [36, a, b, c, more @ ..]) if mhz > 5900 => {
                let set = u32::from_le_bytes([*a, *b, *c, 0]);
                // Color and rates, and two parts that may be there before
                let at = 3 + if set & 1 << 14 != 0 { 3 } else { 0 } + usize::from(set & 1 << 15 != 0);
                let Some([_, control, first, second, ..]) = more.get(at..).filter(|_| set & 1 << 17 != 0) else {
                    continue;
                };
                let center = |c: u8| 5950 + 5 * u32::from(c);
                match control & 3 {
                    0 => continue,
                    1 => around(center(*first), 40),
                    2 => around(center(*first), 80),
                    _ if *second > 0 => around(center(*second), 160),
                    _ => around(center(*first), 160),
                }
            }
            _ => continue,
        };
        // Nonsense from a router must not make the picture useless.
        if new.0 <= mhz && mhz <= new.1 && new.1 - new.0 > found.1 - found.0 {
            found = new;
        }
    }
    found
}

/// How much a network that is received at this strength disturbs, 0 to 1
fn weight(signal: i32) -> f32 {
    ((signal as f32 + 92.0) / 42.0).clamp(0.05, 1.0)
}

/// How crowded a part of the air is for a router: 0 is empty.
fn crowd(all: &[Network], own: &Network, (from, to): (u32, u32)) -> f32 {
    let others = all.iter().filter(|n| !n.own && !n.relative(own));
    others
        .map(|n| {
            let shared = n.to.min(to).saturating_sub(n.from.max(from));
            weight(n.signal) * (shared as f32 / (n.to - n.from).min(to - from).max(1) as f32).min(1.0)
        })
        .sum()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Advice {
    /// Not connected
    Nothing,
    /// The same network is strong enough on a faster band
    Faster(Band),
    /// Others are in the way, and another channel is quieter
    Move(u32),
    /// Others are in the way everywhere
    Crowded,
    Fine,
}

pub fn advice(all: &[Network]) -> Advice {
    let Some(own) = all.iter().find(|n| n.own) else { return Advice::Nothing };
    let band = own.band();
    let faster = |n: &&Network| n.band() == Band::Five || n.band() == Band::Six;
    let named = |n: &&Network| !n.name.is_empty() && n.name == own.name && n.signal >= -67;
    if band == Band::Two
        && let Some(n) = all.iter().filter(faster).filter(named).max_by_key(|n| n.signal)
    {
        return Advice::Faster(n.band());
    }
    let here = crowd(all, own, (own.from, own.to));
    if here < 0.45 {
        return Advice::Fine;
    }
    let width = own.to - own.from;
    let other = |c: u32| {
        let center = band.center(c);
        // The channel is the lowest 20 MHz of its block.
        if width >= 80 { (center - 10, center + 70) } else { (center - 10, center + 10) }
    };
    let best = band.choices(width).into_iter().map(|c| (c, crowd(all, own, other(c))));
    match best.min_by(|a, b| a.1.total_cmp(&b.1)) {
        Some((c, there)) if there < here * 0.6 && c != own.channel => Advice::Move(c),
        _ => Advice::Crowded,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn network(name: &str, channel: u32, band: Band, width: u32, signal: i32) -> Network {
        let from = band.center(channel) - 10;
        let address = name.bytes().fold([0u8; 6], |mut a, b| {
            a.rotate_left(1);
            a[0] ^= b;
            a
        });
        Network { name: name.into(), address, channel, from, to: from + width, signal, own: false }
    }

    fn own(channel: u32, band: Band, width: u32) -> Network {
        Network { own: true, ..network("Home", channel, band, width, -45) }
    }

    #[test]
    fn width_from_what_a_router_says() {
        assert_eq!(span(2437, &[]), (2427, 2447));
        assert_eq!(span(2437, &[0, 2, b'a', b'b', 61, 3, 6, 1, 0]), (2427, 2467));
        assert_eq!(span(2462, &[61, 3, 11, 3, 0]), (2432, 2472));
        // 80 MHz, and 160 MHz as a real router announces it
        assert_eq!(span(5180, &[61, 2, 36, 5, 192, 3, 1, 42, 0]), (5170, 5250));
        assert_eq!(span(5180, &[61, 2, 36, 5, 192, 3, 1, 42, 50]), (5170, 5330));
        // 6 GHz: channel 5, 160 MHz around 15
        assert_eq!(span(5975, &[255, 12, 36, 0, 0, 2, 0, 0, 0, 5, 3, 7, 15, 0]), (5945, 6105));
        // Cut off, or a center far away from the channel
        assert_eq!(span(5180, &[192, 9, 1, 42]), (5170, 5190));
        assert_eq!(span(5180, &[192, 3, 1, 155, 0]), (5170, 5190));
        assert_eq!(span(2412, &[61, 3, 1, 3, 0]), (2382, 2422));
    }

    #[test]
    fn a_quieter_channel_is_found() {
        let two = Band::Two;
        let mut all = vec![own(6, two, 20)];
        assert_eq!(advice(&all), Advice::Fine);
        all.push(network("Next door", 6, two, 20, -55));
        all.push(network("Upstairs", 1, two, 20, -60));
        assert_eq!(advice(&all), Advice::Move(11));
        all.push(network("Cafe", 11, two, 20, -52));
        assert_eq!(advice(&all), Advice::Crowded);
        // A second network of the own router does not count.
        let guest = Network { name: "Guests".into(), own: false, ..own(6, two, 20) };
        assert_eq!(advice(&[own(6, two, 20), guest]), Advice::Fine);
        assert_eq!(advice(&all[1..]), Advice::Nothing);
    }

    #[test]
    fn a_faster_band_comes_first() {
        let all = [own(6, Band::Two, 20), network("Home", 36, Band::Five, 80, -58)];
        assert_eq!(advice(&all), Advice::Faster(Band::Five));
        let far = [own(6, Band::Two, 20), network("Home", 36, Band::Five, 80, -80)];
        assert_eq!(advice(&far), Advice::Fine);
        let busy = [own(36, Band::Five, 80), network("Other", 36, Band::Five, 80, -50)];
        assert_eq!(advice(&busy), Advice::Move(52));
    }
}
