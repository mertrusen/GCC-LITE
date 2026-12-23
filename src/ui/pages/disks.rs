//! Drives: health, temperature and SMART records.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::theme::Palette;
use super::super::{Action, App, Page};
use super::header;
use super::home::percent;
use crate::disk::{Amount, Bus, Disk, Health, Kind, Problem, Record, Verdict};
use crate::lang::{number, pick, size};
use crate::t;

#[derive(Default)]
pub struct View {
    /// `None` until the drives were read for the first time
    pub list: Option<Vec<Disk>>,
    pub busy: bool,
    /// Number of the selected drive
    pub selected: Option<u32>,
}

impl View {
    /// The drive in the worst state, unless all are fine.
    pub fn worst(&self) -> Option<(&Disk, Verdict)> {
        let state = |d: &Disk| d.health.as_ref().map_or(Verdict::Good, Health::verdict);
        self.list.iter().flatten().map(|d| (d, state(d))).filter(|x| x.1 != Verdict::Good).max_by_key(|x| x.1)
    }

    /// Text that changes when a new problem appears.
    pub fn signature(&self) -> String {
        self.worst().map_or(String::new(), |(d, _)| {
            let kinds = d.health.iter().flat_map(|h| &h.problems).map(|p| match p {
                // Being warm is not worth a message, and the numbers keep growing.
                Problem::Hot => String::new(),
                Problem::BadSectors(_) => "BadSectors".into(),
                Problem::LostData(_) => "LostData".into(),
                p => format!("{p:?}"),
            });
            let kinds: Vec<String> = kinds.filter(|k| !k.is_empty()).collect();
            if kinds.is_empty() { String::new() } else { format!("{}: {}", d.model, kinds.join(" ")) }
        })
    }
}

fn ink(v: Verdict, p: &Palette) -> u32 {
    match v {
        Verdict::Good => p.good,
        Verdict::Caution => p.warn,
        Verdict::Bad => p.bad,
    }
}

pub fn problem_text(problem: Problem) -> String {
    match problem {
        Problem::Failing => t!(
            "Disk yakında arızalanacağını bildiriyor. Verilerini hemen yedekle.",
            "The drive reports that it will fail soon. Back up your data now."
        ),
        Problem::SpareLow => t!(
            "Yedek hücreler tükeniyor. Verilerini yedekle ve diski değiştir.",
            "The spare cells are running out. Back up your data and replace the drive."
        ),
        Problem::ReadOnly => {
            t!(
                "Disk yazmayı kapattı, yalnızca okunabiliyor.",
                "The drive no longer accepts writes; it can only be read."
            )
        }
        Problem::Degraded => t!(
            "Disk güvenilirliğini yitirdiğini bildiriyor. Verilerini hemen yedekle.",
            "The drive reports that it is no longer reliable. Back up your data now."
        ),
        Problem::WornOut => {
            t!("Öngörülen ömrünün sonuna yaklaşıyor.", "It is close to the end of its rated life.")
        }
        Problem::Hot => t!("Disk çok ısınmış.", "The drive is too hot."),
        Problem::BadSectors(n) => {
            return format!(
                "{} {}",
                number(n),
                t!("bozuk sektör var. Verilerini yedekle.", "bad sectors. Back up your data.")
            );
        }
        Problem::LostData(n) => {
            return format!(
                "{} {}",
                number(n),
                t!(
                    "kez okunan veri düzeltilemedi. Verilerini yedekle.",
                    "times data could not be read back. Back up your data."
                )
            );
        }
    }
    .into()
}

fn kind_name(d: &Disk) -> String {
    let (kind, alone) = match d.kind {
        Kind::Ssd => ("SSD", "SSD"),
        Kind::Hdd => (t!("sabit disk", "hard disk"), t!("Sabit disk", "Hard disk")),
        Kind::Unknown => (t!("disk", "drive"), t!("Disk", "Drive")),
    };
    match d.bus {
        Bus::Nvme => format!("NVMe {kind}"),
        Bus::Sata => format!("SATA {kind}"),
        Bus::Usb => format!("USB {kind}"),
        Bus::Other => alone.into(),
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let label = t!("Windows ile iyileştir", "Optimize with Windows");
    let w = ui.button_width("", label);
    if ui.button(rect(r.right() - w, r.y + 6.0, w, 34.0), id("improve", 0), "", label, Look::Normal) {
        app.act(Action::Open(crate::win::system_dir().join("dfrgui.exe").to_string_lossy().into_owned()));
    }
    let sub = t!(
        "Sağlık, sıcaklık ve SMART kayıtları. Program diske hiçbir şey yazmaz.",
        "Health, temperature and SMART records. Nothing is written to the drives."
    );
    let mut r = header(ui, r, t!("SSD ve diskler", "SSDs and drives"), sub);
    let list = app.disks.list.as_deref().unwrap_or_default();
    if list.is_empty() {
        let b = r.top(76.0);
        ui.card(b);
        let text = if app.disks.list.is_some() {
            t!("Disk bulunamadı.", "No drive was found.")
        } else {
            t!("Diskler okunuyor…", "Reading the drives…")
        };
        ui.center(b, text, Font::Body, p.dim);
        return;
    }
    let at = list.iter().position(|d| Some(d.number) == app.disks.selected).unwrap_or(0);
    let side = r.left(266.0);
    r.left(14.0);
    let mut pick_one = None;
    ui.scroll(id("drives", 0), side, list.len() as f32 * 106.0 - 10.0, |ui, mut b| {
        for (i, d) in list.iter().enumerate() {
            if tile(ui, b.top(96.0), d, i == at) {
                pick_one = Some(d.number);
            }
            b.gap(10.0);
        }
    });
    let d = &list[at];
    let top = r.top(176.0);
    summary(ui, top, d);
    r.gap(14.0);
    records(ui, r, d);
    if pick_one.is_some() {
        app.disks.selected = pick_one;
    }
}

/// The drives side by side, for the home page.
pub fn strip(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let list = app.disks.list.as_deref().unwrap_or_default();
    let mut chosen = None;
    for row in list.chunks(3) {
        if r.h < 96.0 {
            break;
        }
        let mut line = r.top(96.0);
        r.gap(12.0);
        let w = (line.w - 24.0) / 3.0;
        for d in row {
            if tile(ui, line.left(w), d, false) {
                chosen = Some(d.number);
            }
            line.left(12.0);
        }
    }
    if chosen.is_some() {
        app.disks.selected = chosen;
        app.go(Page::Disks);
    }
}

/// One drive in the list on the left.
fn tile(ui: &mut Ui, r: Rect, d: &Disk, on: bool) -> bool {
    let p = ui.p;
    let s = ui.sense(id("disk", d.number as usize), r);
    let (fill, border) = if on { (p.soft, p.accent) } else { (if s.over { p.raised } else { p.card }, p.border) };
    ui.c.card(r, 10.0, fill, border);
    ui.ring(r, 10.0, s);
    let mut b = r.pad(16.0, 11.0);
    let mut head = b.top(22.0);
    if let Some(t) = d.temp {
        let text = format!("{t} °C");
        let w = ui.c.measure(&text, Font::Strong) + 4.0;
        let hot = d.limit.is_some_and(|limit| t >= limit);
        ui.right(head.take_right(w), &text, Font::Strong, if hot { p.warn } else { p.text });
        head.take_right(8.0);
    }
    let state = d.health.as_ref().map(Health::verdict);
    ui.c.disc(head.x + 4.0, head.y + 11.0, 4.0, state.map_or(p.faint, |v| ink(v, p)));
    head.left(16.0);
    ui.text(head, &d.model, Font::Strong, p.text);
    let about = format!("{}  ·  {}", kind_name(d), size(d.size, 1000));
    ui.text(b.top(20.0), &about, Font::Small, p.dim);

    let mut known = d.volumes.iter().filter_map(|v| v.space).peekable();
    let letters: Vec<String> = d.volumes.iter().map(|v| format!("{}:", v.letter)).collect();
    if known.peek().is_none() {
        ui.text(b.top(20.0), &letters.join(" "), Font::Small, p.dim);
        return s.clicked;
    }
    let (total, free) = known.fold((0, 0), |a, v| (a.0 + v.0, a.1 + v.1));
    let text = format!("{}  {} {}", letters.join(" "), size(free, 1024), t!("boş", "free"));
    ui.text(b.top(20.0), &text, Font::Small, p.dim);
    let track = rect(b.x, b.y + 5.0, b.w, 5.0);
    let used = 1.0 - free as f32 / total.max(1) as f32;
    ui.c.round(track, 2.5, p.hover);
    let color = if used > 0.92 { p.warn } else { p.fill };
    ui.c.round(rect(track.x, track.y, (track.w * used).max(5.0), 5.0), 2.5, color);
    s.clicked
}

/// Health at a glance.
fn summary(ui: &mut Ui, r: Rect, d: &Disk) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 16.0);
    let Some(h) = &d.health else {
        ui.text(b.top(28.0), &d.model, Font::Title, p.text);
        let why = if d.asleep {
            t!(
                "Disk uykuda. Uyandırmamak için sağlık kaydı okunmadı.",
                "The drive is asleep. Its health was not read, to let it sleep on."
            )
        } else if d.bus == Bus::Usb {
            t!(
                "USB kutuları diskin sağlık kaydını Windows'a iletmiyor. Diski doğrudan anakarta bağlarsan burada görünür.",
                "USB enclosures do not pass the health records on to Windows. Connect the drive to the board to see them."
            )
        } else {
            t!("Bu disk sağlık kaydı vermiyor.", "This drive gives no health records.")
        };
        ui.c.paragraph(b, why, Font::Body, p.dim);
        return;
    };
    let verdict = h.verdict();
    let color = ink(verdict, p);
    let ring = b.left(112.0);
    let (cx, cy) = (ring.x + 56.0, r.y + r.h / 2.0);
    ui.c.arc(cx, cy, 50.0, 9.0, 0.0, 359.9, p.hover);
    match h.life {
        Some(life) => {
            if life > 0 {
                ui.c.arc(cx, cy, 50.0, 9.0, 0.0, 3.599 * life as f32, color);
            }
            ui.center(rect(cx - 44.0, cy - 21.0, 88.0, 28.0), &percent(life), Font::Heading, p.text);
            ui.center(rect(cx - 44.0, cy + 5.0, 88.0, 18.0), t!("kalan ömür", "life left"), Font::Small, p.dim);
        }
        None => {
            let mark = if verdict == Verdict::Good { icon::CHECK } else { icon::WARN };
            ui.center(rect(cx - 30.0, cy - 20.0, 60.0, 40.0), mark, Font::IconLarge, color);
        }
    }
    b.left(24.0);
    let word = match verdict {
        Verdict::Good => t!("İyi durumda", "In good health"),
        Verdict::Caution => t!("Dikkat", "Caution"),
        Verdict::Bad => t!("Tehlikede", "At risk"),
    };
    ui.text(b.top(30.0), word, Font::Heading, color);
    let mut why: Vec<String> = h.problems.iter().map(|&x| problem_text(x)).collect();
    if why.is_empty() {
        why.push(t!("Disk bir sorun bildirmiyor.", "The drive reports no problem.").into());
    }
    let why = why.join(" ");
    ui.c.paragraph(b.top(44.0), &why, Font::Body, if verdict == Verdict::Good { p.dim } else { p.text });

    let facts = [
        (t!("Sıcaklık", "Temperature"), d.temp.map(|t| format!("{t} °C"))),
        (t!("Yazılan", "Written"), h.written.map(|n| size(n, 1000))),
        (t!("Çalışma", "Power-on"), h.hours.map(hours)),
        (t!("Açılış", "Starts"), h.starts.map(number)),
    ];
    let facts: Vec<(&str, String)> = facts.into_iter().filter_map(|(n, v)| Some((n, v?))).collect();
    let mut line = rect(b.x, r.bottom() - 62.0, b.w, 46.0);
    let widths = |font| -> Vec<f32> {
        let wide = |(name, value): &(&str, String)| ui.c.measure(value, font).max(ui.c.measure(name, Font::Small));
        facts.iter().map(wide).collect()
    };
    let (mut font, mut gap, mut least) = (Font::Title, 28.0, 88.0f32);
    let mut wide = widths(font);
    // In a small window they are smaller and closer together.
    if wide.iter().map(|w| least.max(w + gap)).sum::<f32>() - gap > line.w {
        (font, gap, least) = (Font::Strong, 14.0, 0.0);
        wide = widths(font);
    }
    for ((name, value), w) in facts.iter().zip(wide) {
        // Better none than half of one.
        if w > line.w {
            break;
        }
        let c = line.left(least.max(w + gap));
        ui.text(rect(c.x, c.y, w + 2.0, 18.0), name, Font::Small, p.dim);
        ui.text(rect(c.x, c.y + 18.0, w + 2.0, 26.0), value, font, p.text);
    }
}

fn hours(n: u64) -> String {
    format!("{} {}", number(n), t!("saat", "h"))
}

fn amount(a: Amount) -> String {
    match a {
        Amount::Count(n) => number(n),
        Amount::Percent(n) => percent(n.min(255) as u8),
        Amount::Celsius(t) => format!("{t} °C"),
        Amount::Bytes(n) => size(n, 1000),
        Amount::Hours(n) => hours(n),
        Amount::Minutes(n) => format!("{} {}", number(n), t!("dk", "min")),
        Amount::Packed(n) => format!("0x{n:012X}"),
    }
}

/// The records themselves, as the drive keeps them.
fn records(ui: &mut Ui, r: Rect, d: &Disk) {
    let p = ui.p;
    let Some(h) = d.health.as_ref().filter(|h| !h.records.is_empty()) else { return };
    ui.card(r);
    let mut b = r.pad(20.0, 14.0);
    let mut head = b.top(26.0);
    let version = format!("{} {}", t!("Yazılım", "Firmware"), d.firmware);
    if !d.firmware.is_empty() {
        let w = ui.c.measure(&version, Font::Small) + 4.0;
        ui.right(head.take_right(w), &version, Font::Small, p.dim);
    }
    ui.text(head, t!("SMART kayıtları", "SMART records"), Font::Title, p.text);
    b.gap(6.0);
    let table = h.records[0].level.is_some();
    if table {
        let line = b.top(20.0);
        let c = Columns::new(line);
        ui.text(c.name, t!("Kayıt", "Record"), Font::Small, p.dim);
        ui.right(c.now, t!("Değer", "Value"), Font::Small, p.dim);
        ui.right(c.worst, t!("En kötü", "Worst"), Font::Small, p.dim);
        ui.right(c.amount, t!("Sayaç", "Raw"), Font::Small, p.dim);
    }
    const ROW: f32 = 27.0;
    let list: &[Record] = &h.records;
    ui.scroll(id("records", d.number as usize), b, list.len() as f32 * ROW, |ui, mut b| {
        for (i, x) in list.iter().enumerate() {
            let line = b.top(ROW);
            if i % 2 == 0 {
                ui.c.round(line.pad(-8.0, 0.0), 5.0, lerp(p.card, p.raised, 0.6));
            }
            let c = Columns::new(rect(line.x, line.y, line.w - 4.0, line.h));
            let ink = if x.alert { p.warn } else { p.text };
            let mut name = if table { c.name } else { rect(line.x, line.y, line.w - 160.0, ROW) };
            if let Some(n) = x.id {
                ui.right(name.left(26.0), &n.to_string(), Font::Body, p.dim);
                name.left(12.0);
            }
            ui.text(name, pick(x.name), Font::Body, ink);
            if let Some((now, worst)) = x.level {
                ui.right(c.now, &now.to_string(), Font::Body, p.dim);
                ui.right(c.worst, &worst.to_string(), Font::Body, p.dim);
            }
            ui.right(c.amount, &amount(x.amount), Font::Strong, ink);
        }
    });
}

struct Columns {
    name: Rect,
    now: Rect,
    worst: Rect,
    amount: Rect,
}

impl Columns {
    fn new(r: Rect) -> Columns {
        let right = r.right();
        Columns {
            name: rect(r.x, r.y, (r.w - 270.0).max(0.0), r.h),
            now: rect(right - 262.0, r.y, 56.0, r.h),
            worst: rect(right - 200.0, r.y, 60.0, r.h),
            amount: rect(right - 136.0, r.y, 136.0, r.h),
        }
    }
}
