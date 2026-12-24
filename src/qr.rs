//! Makes QR codes, for texts of up to 213 bytes. Error correction level M: a
//! seventh of the code may be unreadable.

/// Of versions 1 to 10: error correction bytes for each block, and the blocks as
/// number and data bytes
const BLOCKS: [(usize, &[(usize, usize)]); 10] = [
    (10, &[(1, 16)]),
    (16, &[(1, 28)]),
    (26, &[(1, 44)]),
    (18, &[(2, 32)]),
    (24, &[(2, 43)]),
    (16, &[(4, 27)]),
    (18, &[(4, 31)]),
    (22, &[(2, 38), (2, 39)]),
    (22, &[(3, 36), (2, 37)]),
    (26, &[(4, 43), (1, 44)]),
];
/// Centers of the small squares
const MARKS: [&[usize]; 10] =
    [&[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34], &[6, 22, 38], &[6, 24, 42], &[6, 26, 46], &[6, 28, 50]];

#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    pub size: usize,
    dark: Vec<bool>,
}

impl Code {
    /// `None` if the text is too long.
    pub fn new(text: &str) -> Option<Code> {
        let text = text.as_bytes();
        let version = (1..=BLOCKS.len()).find(|&v| text.len() + head(v) <= room(v))?;
        let words = blocks(version, &data(version, text));
        let mut grid = Grid::new(version);
        grid.place(&words);
        let all = (0..8).map(|mask| grid.masked(version, mask));
        all.min_by_key(Code::penalty)
    }

    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.size + x]
    }

    /// Readers have trouble with large areas of one colour and with what looks like
    /// one of the three corners.
    fn penalty(&self) -> usize {
        let n = self.size;
        let mut sum = 0;
        for turned in [false, true] {
            let at = |i: usize, j: usize| if turned { self.dark(i, j) } else { self.dark(j, i) };
            for i in 0..n {
                let (mut run, mut bits) = (0, 0u16);
                for j in 0..n {
                    run = if j > 0 && at(i, j) == at(i, j - 1) { run + 1 } else { 1 };
                    sum += match run {
                        5 => 3,
                        6.. => 1,
                        _ => 0,
                    };
                    bits = (bits << 1 | u16::from(at(i, j))) & 0x7FF;
                    if j >= 10 && matches!(bits, 0b101_1101_0000 | 0b000_0101_1101) {
                        sum += 40;
                    }
                }
            }
        }
        for y in 1..n {
            for x in 1..n {
                let c = self.dark(x, y);
                if c == self.dark(x - 1, y) && c == self.dark(x, y - 1) && c == self.dark(x - 1, y - 1) {
                    sum += 3;
                }
            }
        }
        let dark = self.dark.iter().filter(|&&d| d).count();
        sum + (dark * 20).abs_diff(n * n * 10) / (n * n) * 10
    }
}

/// Bytes for the kind of data and its length, with the end mark
fn head(version: usize) -> usize {
    if version < 10 { 2 } else { 3 }
}

fn room(version: usize) -> usize {
    BLOCKS[version - 1].1.iter().map(|b| b.0 * b.1).sum()
}

/// The text with its length, filled up to the end.
fn data(version: usize, text: &[u8]) -> Vec<u8> {
    let mut bits = vec![false, true, false, false];
    let mut push = |v: usize, n: usize| bits.extend((0..n).rev().map(|i| v >> i & 1 != 0));
    push(text.len(), if version < 10 { 8 } else { 16 });
    text.iter().for_each(|&b| push(b.into(), 8));
    push(0, 4);
    let byte = |b: &[bool; 8]| b.iter().fold(0u8, |v, &b| v << 1 | u8::from(b));
    let mut out: Vec<u8> = bits.as_chunks::<8>().0.iter().map(byte).collect();
    let fill = [0xEC, 0x11].into_iter().cycle();
    out.extend(fill.take(room(version) - out.len()));
    out
}

fn times(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0, |r: u8, i| (r << 1) ^ ((r >> 7) * 0x1D) ^ (((b >> i) & 1) * a))
}

/// Error correction bytes of one block (Reed and Solomon)
fn correction(data: &[u8], count: usize) -> Vec<u8> {
    let mut divisor = vec![0u8; count];
    divisor[count - 1] = 1;
    let mut root = 1;
    for _ in 0..count {
        for j in 0..count {
            divisor[j] = times(divisor[j], root) ^ divisor.get(j + 1).copied().unwrap_or(0);
        }
        root = times(root, 2);
    }
    let mut rest = vec![0u8; count];
    for &b in data {
        let k = b ^ rest[0];
        rest.rotate_left(1);
        rest[count - 1] = 0;
        rest.iter_mut().zip(&divisor).for_each(|(r, &d)| *r ^= times(d, k));
    }
    rest
}

/// Data and correction, the blocks mixed byte by byte.
fn blocks(version: usize, data: &[u8]) -> Vec<u8> {
    let (extra, kinds) = BLOCKS[version - 1];
    let mut rest = data;
    let mut all = Vec::new();
    for &(count, size) in kinds {
        for _ in 0..count {
            let (block, more) = rest.split_at(size);
            all.push((block, correction(block, extra)));
            rest = more;
        }
    }
    let longest = kinds.iter().map(|k| k.1).max().unwrap_or(0);
    let data = (0..longest).flat_map(|i| all.iter().filter_map(move |b| b.0.get(i).copied()));
    let more = (0..extra).flat_map(|i| all.iter().map(move |b| b.1[i]));
    data.chain(more).collect()
}

struct Grid {
    size: usize,
    dark: Vec<bool>,
    /// Belongs to the pattern, not to the data
    fixed: Vec<bool>,
}

impl Grid {
    fn new(version: usize) -> Grid {
        let size = 17 + 4 * version;
        let mut g = Grid { size, dark: vec![false; size * size], fixed: vec![false; size * size] };
        for i in 0..size {
            g.fix(6, i, i % 2 == 0);
            g.fix(i, 6, i % 2 == 0);
        }
        for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            for y in (cy as i32 - 4).max(0)..=(cy as i32 + 4).min(size as i32 - 1) {
                for x in (cx as i32 - 4).max(0)..=(cx as i32 + 4).min(size as i32 - 1) {
                    let d = x.abs_diff(cx as i32).max(y.abs_diff(cy as i32));
                    g.fix(x as usize, y as usize, d != 2 && d != 4);
                }
            }
        }
        let marks = MARKS[version - 1];
        let last = marks.len().saturating_sub(1);
        for (i, &cx) in marks.iter().enumerate() {
            for (j, &cy) in marks.iter().enumerate() {
                // Three of them would lie on the corners.
                if matches!((i, j), (0, 0)) || (i, j) == (0, last) || (i, j) == (last, 0) {
                    continue;
                }
                for (y, x) in (cy - 2..=cy + 2).flat_map(|y| (cx - 2..=cx + 2).map(move |x| (y, x))) {
                    g.fix(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1);
                }
            }
        }
        g.format(0);
        if version >= 7 {
            let rest = (0..12).fold(version, |r, _| (r << 1) ^ ((r >> 11) * 0x1F25));
            let bits = version << 12 | rest;
            for i in 0..18 {
                let (a, b, on) = (size - 11 + i % 3, i / 3, bits >> i & 1 != 0);
                g.fix(a, b, on);
                g.fix(b, a, on);
            }
        }
        g
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    /// The mask that is used, twice. The number for level M is 0.
    fn format(&mut self, mask: usize) {
        let n = self.size;
        let rest = (0..10).fold(mask, |r, _| (r << 1) ^ ((r >> 9) * 0x537));
        let bits = (mask << 10 | rest) ^ 0x5412;
        let bit = |i: usize| bits >> i & 1 != 0;
        for i in 0..15 {
            let (x, y) = match i {
                0..=5 => (8, i),
                6 => (8, 7),
                7 => (8, 8),
                8 => (7, 8),
                _ => (14 - i, 8),
            };
            self.fix(x, y, bit(i));
            let (x, y) = if i < 8 { (n - 1 - i, 8) } else { (8, n - 15 + i) };
            self.fix(x, y, bit(i));
        }
        self.fix(8, n - 8, true);
    }

    /// Two columns at a time from the right, up and down in turn.
    fn place(&mut self, words: &[u8]) {
        let n = self.size;
        let mut bits = words.iter().flat_map(|w| (0..8).rev().map(move |i| w >> i & 1 != 0));
        let columns = (1..n).rev().step_by(2).map(|right| if right <= 6 { right - 1 } else { right });
        for (turn, right) in columns.enumerate() {
            for i in 0..n {
                let y = if turn % 2 == 0 { n - 1 - i } else { i };
                for x in [right, right - 1] {
                    if !self.fixed[y * n + x] {
                        self.dark[y * n + x] = bits.next().unwrap_or(false);
                    }
                }
            }
        }
    }

    fn masked(&self, version: usize, mask: usize) -> Code {
        let n = self.size;
        let mut g = Grid { size: n, dark: self.dark.clone(), fixed: self.fixed.clone() };
        debug_assert_eq!(n, 17 + 4 * version);
        for (i, d) in g.dark.iter_mut().enumerate().filter(|(i, _)| !self.fixed[*i]) {
            *d ^= flips(mask, i % n, i / n);
        }
        g.format(mask);
        Code { size: n, dark: g.dark }
    }
}

fn flips(mask: usize, x: usize, y: usize) -> bool {
    0 == match mask {
        0 => (x + y) % 2,
        1 => y % 2,
        2 => x % 3,
        3 => (x + y) % 3,
        4 => (x / 3 + y / 2) % 2,
        5 => x * y % 2 + x * y % 3,
        6 => (x * y % 2 + x * y % 3) % 2,
        _ => ((x + y) % 2 + x * y % 3) % 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a code the way a phone does, without repairing anything.
    fn read(c: &Code) -> String {
        let version = (c.size - 17) / 4;
        let bits = (0..15).fold(0usize, |b, i| {
            let (x, y) = if i < 8 { (c.size - 1 - i, 8) } else { (8, c.size - 15 + i) };
            b | usize::from(c.dark(x, y)) << i
        });
        let mask = (bits ^ 0x5412) >> 10;
        assert!(mask < 8, "level M");
        let grid = Grid::new(version);
        let (mut words, mut word, mut n) = (Vec::new(), 0u8, 0);
        let mut right = c.size as i32 - 1;
        let mut up = true;
        while right > 0 {
            right -= i32::from(right == 6);
            for i in 0..c.size {
                let y = if up { c.size - 1 - i } else { i };
                for x in [right as usize, right as usize - 1] {
                    if !grid.fixed[y * c.size + x] {
                        word = word << 1 | u8::from(c.dark(x, y) ^ flips(mask, x, y));
                        n += 1;
                        if n % 8 == 0 {
                            words.push(word);
                        }
                    }
                }
            }
            up = !up;
            right -= 2;
        }
        // Sort the bytes back into their blocks.
        let (extra, kinds) = BLOCKS[version - 1];
        let sizes: Vec<usize> = kinds.iter().flat_map(|&(n, s)| std::iter::repeat_n(s, n)).collect();
        let mut parts = vec![Vec::new(); sizes.len()];
        let mut next = words.into_iter();
        for i in 0..sizes.iter().copied().max().unwrap() {
            for (p, _) in parts.iter_mut().zip(&sizes).filter(|(_, s)| i < **s) {
                p.push(next.next().unwrap());
            }
        }
        for _ in 0..extra {
            parts.iter_mut().for_each(|p| p.push(next.next().unwrap()));
        }
        for (p, &s) in parts.iter().zip(&sizes) {
            // A block with its correction is divisible: nothing is left over.
            assert!((0..extra).all(|i| {
                let root = (0..i).fold(1, |r, _| times(r, 2));
                p.iter().fold(0, |sum, &b| times(sum, root) ^ b) == 0
            }));
            assert_eq!(p.len(), s + extra);
        }
        let all: Vec<u8> = parts.iter().zip(sizes).flat_map(|(p, s)| p[..s].to_vec()).collect();
        let nibbles: Vec<u8> = all.iter().flat_map(|b| [b >> 4, b & 15]).collect();
        assert_eq!(nibbles[0], 4);
        let digits = if version < 10 { 2 } else { 4 };
        let len = nibbles[1..=digits].iter().fold(0, |n, &d| n << 4 | usize::from(d));
        let text = nibbles[1 + digits..].chunks(2).take(len).map(|c| c[0] << 4 | c[1]).collect();
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn every_length_can_be_read_back() {
        for len in (0..=213).step_by(3) {
            let text: String =
                "WIFI:T:WPA;S:Ev Ağı;P:gizli;;".chars().cycle().take_while(|c| *c != 'x').take(len).collect();
            let text: String = text
                .chars()
                .scan(0, |n, c| {
                    *n += c.len_utf8();
                    (*n <= len).then_some(c)
                })
                .collect();
            let code = Code::new(&text).unwrap();
            assert_eq!(read(&code), text);
        }
        assert_eq!(Code::new(&"x".repeat(213)).unwrap().size, 57);
        assert_eq!(Code::new(&"x".repeat(214)), None);
    }

    #[test]
    fn known_numbers() {
        // From the standard: "01234567" of version 1 with level M
        let data = [16, 32, 12, 86, 97, 128, 236, 17, 236, 17, 236, 17, 236, 17, 236, 17];
        assert_eq!(correction(&data, 10), [165, 36, 212, 193, 237, 54, 199, 135, 44, 85]);
        // Mask 5 with level M, written down there as 100000011001110
        let c = Grid::new(1).masked(1, 5);
        let bits = (0..15).rev().fold(0, |b, i| {
            let (x, y) = if i < 8 { (c.size - 1 - i, 8) } else { (8, c.size - 15 + i) };
            b << 1 | usize::from(c.dark(x, y))
        });
        assert_eq!(bits, 0b100_0000_1100_1110);
    }
}
