use super::*;
use std::cell::{Cell, RefCell};
use storage::{Folder, Node};
use ui::{colors, fill, rect, size, text};
thread_local! {
 pub static TAB:Cell<usize>=const{Cell::new(50)};
 pub static STATE:RefCell<Board>=RefCell::new(Board::default());
}
#[derive(Clone, Copy)]
enum Jump {
    Root(i64),
    Child(usize),
    Up,
    More(bool),
    Sort(bool),
    Refresh,
    Mode,
}
#[derive(Default)]
pub struct Board {
    pub folder: Folder,
    pub error: String,
    pub system: monitor::Sample,
    pub samples: Vec<[f64; 3]>,
    pub epoch: usize,
    cap: usize,
    logical: bool,
    targets: Vec<(RECT, Jump)>,
    trail: Vec<(Option<i64>, usize)>,
    cpu: bool,
    page: usize,
}
impl Board {
    pub fn reset(&mut self) {
        self.trail.clear();
        self.page = 0;
    }
    pub fn load(&mut self, db: PathBuf, tx: mpsc::Sender<Event>) {
        let (id, offset) = self.trail.last().copied().unwrap_or_default();
        self.epoch += 1;
        let epoch = self.epoch;
        let disk = !self.logical;
        thread::spawn(move || {
            let result = storage::browse_mode(&db, id, offset, disk).map_err(|e| e.to_string());
            let _ = tx.send(Event::Storage(epoch, result));
        });
    }
    pub fn update(&mut self, s: monitor::Sample) {
        let ram = 100. * s.memory.saturating_sub(s.available) as f64 / s.memory.max(1) as f64;
        self.samples
            .push([s.cpu.unwrap_or_default(), ram, s.gpu.unwrap_or_default()]);
        if self.samples.len() > 60 {
            self.samples.remove(0);
        }
        self.system = s;
        self.sort();
    }
    fn sort(&mut self) {
        self.system.processes.sort_by(|a, b| {
            if self.cpu {
                b.cpu.unwrap_or(0.).total_cmp(&a.cpu.unwrap_or(0.))
            } else {
                b.bytes.cmp(&a.bytes)
            }
        });
    }
    pub fn hit(
        &mut self,
        db: &std::path::Path,
        tx: &mpsc::Sender<Event>,
        pt: POINT,
    ) -> Option<String> {
        let j = self
            .targets
            .iter()
            .rev()
            .find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)?
            .1;
        match j {
            Jump::Root(id) => {
                self.trail = vec![(Some(id), 0)];
            }
            Jump::Up => {
                if self.trail.len() > 1 {
                    self.trail.pop();
                }
            }
            Jump::Child(i) => {
                let n = self.folder.children.get(i)?;
                if !n.folder {
                    return Some(format!("{}{}", self.folder.path, n.name));
                }
                if self.trail.is_empty() {
                    self.trail.push((None, 0));
                }
                self.trail.push((Some(n.id), 0));
            }
            Jump::Sort(cpu) => {
                self.cpu = cpu;
                self.page = 0;
                self.sort();
                return None;
            }
            Jump::More(forward) => {
                if TAB.get() == 52 {
                    self.page = if forward {
                        self.page + 1
                    } else {
                        self.page.saturating_sub(1)
                    };
                    return None;
                }
                let cap = self.cap.max(1);
                if forward && (self.page + 1) * cap < self.folder.children.len() {
                    self.page += 1;
                    return None;
                }
                if !forward && self.page > 0 {
                    self.page -= 1;
                    return None;
                }
                self.page = if forward { 0 } else { 23 / cap };
                if self.trail.is_empty() {
                    self.trail.push((None, 0));
                }
                let top = self.trail.last_mut()?;
                top.1 = if forward {
                    top.1 + 24
                } else {
                    top.1.saturating_sub(24)
                };
            }
            Jump::Refresh => (),
            Jump::Mode => {
                self.logical = !self.logical;
                if let Some(v) = self.trail.last_mut() {
                    v.1 = 0;
                }
            }
        }
        if !matches!(j, Jump::More(_)) {
            self.page = 0;
        }
        self.load(db.to_owned(), tx.clone());
        None
    }
}
const PALETTE: [u32; 10] = [
    0x2959a8, 0x127d82, 0x6751ab, 0x9a465d, 0x95601e, 0x347259, 0x426e9d, 0x88539b, 0x376789,
    0x586580,
];
fn bytes(n: u64) -> String {
    size(n as i64)
}
unsafe fn link(dc: HDC, r: RECT, t: &str, cmd: Jump, hits: &mut Vec<(RECT, Jump)>) {
    let c = colors();
    fill(dc, r, c[5], 12);
    text(
        dc,
        rect(r.left + 12, r.top, r.right - r.left - 17, r.bottom - r.top),
        t,
        c[4],
        15,
        true,
    );
    hits.push((r, cmd));
}
fn tiles(nodes: &[Node], r: RECT, first: usize, out: &mut Vec<(RECT, usize)>) {
    if nodes.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    if nodes.len() == 1 {
        out.push((r, first));
        return;
    }
    let total = nodes.iter().map(|n| n.bytes as f64).sum::<f64>();
    if total <= 0. {
        return;
    }
    let mut left = nodes[0].bytes as f64;
    let mut k = 1;
    while k < nodes.len() - 1 && left + (nodes[k].bytes as f64) * 0.5 < total * 0.5 {
        left += nodes[k].bytes as f64;
        k += 1;
    }
    let (mut a, mut b) = (r, r);
    if r.right - r.left > r.bottom - r.top {
        a.right = r.left + ((r.right - r.left) as f64 * left / total).round() as i32;
        b.left = a.right;
    } else {
        a.bottom = r.top + ((r.bottom - r.top) as f64 * left / total).round() as i32;
        b.top = a.bottom;
    }
    tiles(&nodes[..k], a, first, out);
    tiles(&nodes[k..], b, first + k, out);
}
unsafe fn disks(dc: HDC, x: i32, y: i32, b: &mut Board) {
    let [_, card, ink, muted, accent, _, line, _] = colors();
    let f = &b.folder;
    let hits = &mut b.targets;
    text(dc, rect(28, 62, 300, 44), "Storage explorer", ink, 25, true);
    link(
        dc,
        rect(x - 122, 68, 94, 32),
        "Refresh",
        Jump::Refresh,
        hits,
    );
    link(
        dc,
        rect(x - 315, 68, 182, 32),
        if b.logical {
            "Size: Logical  ⇄"
        } else {
            "Size: On disk  ⇄"
        },
        Jump::Mode,
        hits,
    );
    if !b.error.is_empty() {
        text(dc, rect(28, 110, x - 56, 40), &b.error, muted, 17, false);
        return;
    }
    if f.roots.is_empty() {
        text(
            dc,
            rect(28, 110, x - 56, 40),
            "Reading folder sizes…",
            muted,
            17,
            false,
        );
        return;
    }
    let width = (x - 44) / f.roots.len() as i32;
    for (i, n) in f.roots.iter().enumerate() {
        let a = 28 + i as i32 * width;
        let r = rect(a, 113, width - 12, 94);
        let mut total = 0;
        let mut free = 0;
        GetDiskFreeSpaceExW(wide(&n.name).as_ptr(), nil(), &mut total, &mut free);
        let used = total.saturating_sub(free);
        let frac = used as f64 / total.max(1) as f64;
        let active = f.path.starts_with(&n.name);
        fill(dc, r, if active { accent } else { line }, 22);
        fill(dc, rect(a + 2, 115, width - 16, 90), card, 19);
        text(
            dc,
            rect(a + 17, 120, width - 45, 31),
            &format!("{}     {:.0}% used", n.name, frac * 100.),
            ink,
            18,
            true,
        );
        text(
            dc,
            rect(a + 17, 149, width - 45, 24),
            &format!(
                "{} of {}    ·    {} free",
                bytes(used),
                bytes(total),
                bytes(free)
            ),
            muted,
            15,
            false,
        );
        fill(dc, rect(a + 17, 182, width - 46, 8), line, 8);
        fill(
            dc,
            rect(a + 17, 182, ((width - 46) as f64 * frac) as i32, 8),
            accent,
            8,
        );
        hits.push((r, Jump::Root(n.id)));
    }
    if b.trail.len() > 1 {
        link(dc, rect(28, 220, 68, 31), "← Up", Jump::Up, hits);
    }
    let start = if b.trail.len() > 1 { 106 } else { 28 };
    text(
        dc,
        rect(start, 218, x - start - 370, 34),
        &f.path,
        ink,
        18,
        true,
    );
    text(
        dc,
        rect(x - 350, 218, 330, 34),
        &format!("{} indexed   ·   {} items", size(f.total), f.count),
        muted,
        16,
        true,
    );
    let split = x * 58 / 100;
    fill(dc, rect(28, 265, split - 40, y - 310), card, 20);
    fill(dc, rect(split, 265, x - split - 28, y - 310), card, 20);
    let mut v = Vec::new();
    let mut blocks = f.children.clone();
    let remainder = f.total - blocks.iter().map(|n| n.bytes).sum::<i64>();
    if remainder > 0 {
        blocks.push(Node {
            id: 0,
            bytes: remainder,
            name: "Other items".into(),
            folder: false,
        });
    }
    blocks.retain(|n| n.bytes > 0);
    tiles(&blocks, rect(37, 274, split - 58, y - 328), 0, &mut v);
    for (r, i) in v {
        let w = r.right - r.left - 3;
        let h = r.bottom - r.top - 3;
        if w < 2 || h < 2 {
            continue;
        }
        let n = &blocks[i];
        let j = f.children.iter().position(|a| a.id == n.id);
        fill(
            dc,
            rect(r.left, r.top, w, h),
            j.map(|v| PALETTE[v % 10]).unwrap_or(0x576479),
            12,
        );
        if w > 48 && h > 26 {
            text(
                dc,
                rect(r.left + 9, r.top + 3, w - 15, 24),
                &n.name,
                0xffffff,
                if w > 165 { 17 } else { 14 },
                true,
            );
            if h > 54 {
                text(
                    dc,
                    rect(r.left + 9, r.top + 27, w - 15, 22),
                    &size(n.bytes),
                    0xffffff,
                    14,
                    false,
                );
            }
        }
        if let Some(j) = j {
            hits.push((r, Jump::Child(j)));
        }
    }
    if blocks.is_empty() {
        text(
            dc,
            rect(55, 301, split - 90, 38),
            "No indexed bytes in this folder",
            muted,
            17,
            false,
        );
    }
    let capacity = ((y - 407) / 32).clamp(1, 24) as usize;
    b.cap = capacity;
    let maxpage = f.children.len().saturating_sub(1) / capacity;
    let page = b.page.min(maxpage);
    let first = page * capacity;
    text(
        dc,
        rect(split + 17, 271, 250, 32),
        "Folders and files",
        ink,
        17,
        true,
    );
    text(dc, rect(x - 138, 271, 95, 32), "Size", muted, 14, true);
    for (j, n) in f.children.iter().enumerate().skip(first).take(capacity) {
        let top = 307 + (j - first) as i32 * 32;
        fill(dc, rect(split + 18, top + 10, 10, 10), PALETTE[j % 10], 5);
        text(
            dc,
            rect(split + 37, top, x - split - 185, 30),
            &format!("{}{}", n.name, if n.folder { "  ›" } else { "" }),
            ink,
            15,
            n.folder,
        );
        text(
            dc,
            rect(x - 138, top, 108, 30),
            &size(n.bytes),
            muted,
            14,
            false,
        );
        hits.push((rect(split + 8, top, x - split - 45, 31), Jump::Child(j)));
    }
    text(
        dc,
        rect(split + 17, y - 90, x - split - 233, 35),
        &format!(
            "{}–{} of {}",
            (f.offset + first + 1).min(f.count),
            (f.offset + first + capacity).min(f.offset + f.children.len()),
            f.count
        ),
        muted,
        14,
        false,
    );
    if page > 0 || f.offset > 0 {
        link(
            dc,
            rect(x - 215, y - 88, 87, 32),
            "Previous",
            Jump::More(false),
            hits,
        );
    }
    if page < maxpage || f.offset + 24 < f.count {
        link(
            dc,
            rect(x - 119, y - 88, 74, 32),
            "Next",
            Jump::More(true),
            hits,
        );
    }
    text(
        dc,
        rect(30, y - 41, x - 60, 36),
        if b.logical {
            "Logical file lengths, counted per path. Select a folder to explore or a file to reveal in Explorer."
        } else {
            "Estimated file allocation. Drive usage also includes filesystem overhead. Select a folder to explore or a file to reveal."
        },
        muted,
        14,
        false,
    );
}
fn percent(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}%")).unwrap_or_else(|| "—".into())
}
unsafe fn system(dc: HDC, x: i32, y: i32, b: &mut Board) {
    let [_, card, ink, muted, accent, _, line, _] = colors();
    let s = &b.system;
    let hits = &mut b.targets;
    text(dc, rect(28, 62, 300, 44), "System activity", ink, 25, true);
    text(
        dc,
        rect(x - 280, 66, 250, 36),
        "Live   /   2 second samples",
        muted,
        15,
        false,
    );
    if s.memory == 0 {
        text(
            dc,
            rect(28, 110, x - 56, 40),
            "Reading system counters…",
            muted,
            17,
            false,
        );
        return;
    }
    let width = (x - 44) / 3;
    let ram = s.memory.saturating_sub(s.available);
    for (i, (title, value, detail)) in [
        (
            "CPU",
            percent(s.cpu),
            format!(
                "{} logical processors",
                thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1)
            ),
        ),
        (
            "Memory",
            percent(Some(100. * ram as f64 / s.memory as f64)),
            format!("{} in use of {}", bytes(ram), bytes(s.memory)),
        ),
        (
            "GPU",
            percent(s.gpu),
            s.dedicated
                .map(|v| format!("{} dedicated memory in use", bytes(v)))
                .unwrap_or_else(|| "Counters unavailable".into()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let a = 28 + i as i32 * width;
        fill(dc, rect(a, 114, width - 12, 164), card, 22);
        text(
            dc,
            rect(a + 17, 123, width - 44, 26),
            title,
            muted,
            16,
            true,
        );
        text(dc, rect(a + 17, 149, width - 44, 40), &value, ink, 30, true);
        text(
            dc,
            rect(a + 17, 188, width - 44, 24),
            &detail,
            muted,
            15,
            false,
        );
        let w = width - 48;
        for j in 0..60 {
            let left = a + 17 + j * w / 60;
            fill(dc, rect(left, 263, 3, 2), line, 0);
            if let Some(point) = b.samples.iter().rev().nth((59 - j) as usize) {
                let h = (point[i] * 0.42) as i32;
                fill(
                    dc,
                    rect(left, 264 - h, (w / 60 - 1).max(2), h + 1),
                    [accent, 0x168687, 0x9060d4][i],
                    3,
                );
            }
        }
    }
    text(
        dc,
        rect(29, 285, x - 60, 27),
        &format!(
            "{}   ·   Busiest GPU engine across adapters   ·   {} of {} processes readable",
            s.adapter,
            s.processes.len(),
            s.all
        ),
        muted,
        14,
        false,
    );
    fill(dc, rect(28, 322, x - 56, y - 345), card, 20);
    let cap = ((y - 433) / 31).max(1) as usize;
    b.page = b.page.min(s.processes.len().saturating_sub(1) / cap);
    text(dc, rect(49, 330, 230, 32), "Processes", ink, 19, true);
    text(dc, rect(x - 518, 331, 80, 32), "PID", muted, 15, true);
    for (a, t, cpu) in [(x - 394, "CPU", true), (x - 248, "Working set", false)] {
        link(
            dc,
            rect(a, 331, if cpu { 126 } else { 195 }, 30),
            &format!("{} {}", t, if cpu == b.cpu { "↓" } else { "" }),
            Jump::Sort(cpu),
            hits,
        );
    }
    let start = b.page * cap;
    for (i, p) in s.processes.iter().skip(start).take(cap).enumerate() {
        let y = 368 + i as i32 * 31;
        text(dc, rect(49, y, x - 590, 30), &p.name, ink, 15, false);
        text(
            dc,
            rect(x - 518, y, 100, 30),
            &p.pid.to_string(),
            muted,
            15,
            false,
        );
        text(
            dc,
            rect(x - 382, y, 110, 30),
            &percent(p.cpu),
            ink,
            15,
            false,
        );
        text(
            dc,
            rect(x - 236, y, 104, 30),
            &bytes(p.bytes),
            ink,
            15,
            true,
        );
        let w = (p.bytes as f64
            / s.processes
                .iter()
                .map(|p| p.bytes)
                .max()
                .unwrap_or(1)
                .max(1) as f64
            * 80.) as i32;
        fill(dc, rect(x - 131, y + 11, 80, 7), line, 6);
        if w > 0 {
            fill(dc, rect(x - 131, y + 11, w, 7), accent, 6);
        }
    }
    text(
        dc,
        rect(49, y - 62, 260, 32),
        &format!(
            "{}–{} of {}",
            (start + 1).min(s.processes.len()),
            (start + cap).min(s.processes.len()),
            s.processes.len()
        ),
        muted,
        14,
        false,
    );
    if b.page > 0 {
        link(
            dc,
            rect(x - 234, y - 62, 94, 31),
            "Previous",
            Jump::More(false),
            hits,
        );
    }
    if start + cap < s.processes.len() {
        link(
            dc,
            rect(x - 131, y - 62, 78, 31),
            "Next",
            Jump::More(true),
            hits,
        );
    }
}
pub unsafe fn paint(dc: HDC, x: i32, y: i32) {
    STATE.with_borrow_mut(|b| {
        b.targets.clear();
        if TAB.get() == 51 {
            disks(dc, x, y, b)
        } else {
            system(dc, x, y, b)
        }
    });
}
