use super::*;
#[path = "ring.rs"]
mod ring;
use std::cell::{Cell, RefCell};
use storage::{Folder, Node};
use ui::{colors, fill, rect, size, text};
thread_local! {
 pub static TAB:Cell<usize>=const{Cell::new(50)};
 pub static STATE:RefCell<Board>=RefCell::new(Board::default());
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Jump {
    Root(i64),
    Child(usize),
    Nested(usize),
    Level(usize),
    Up,
    More(bool),
    Sort(usize),
    Inspect(u32, u64),
    Refresh,
    Mode,
    Chart,
}
#[derive(Default)]
pub struct Board {
    pub icons: icons::Icons,
    pub folder: Folder,
    pub error: String,
    pub system: monitor::Sample,
    pub samples: Vec<[f64; 3]>,
    pub epoch: usize,
    pub motion: Option<Instant>,
    pub loading: bool,
    last_system: Option<Instant>,
    last_storage: Option<Instant>,
    depth: usize,
    cap: usize,
    logical: bool,
    treemap: bool,
    ring: ring::Ring,
    targets: Vec<(RECT, Jump)>,
    trail: Vec<(Option<i64>, usize)>,
    metric: usize,
    focus: Option<(u32, u64)>,
    hover: Option<Jump>,
    page: usize,
}
impl Board {
    // Reuse the last complete dashboard during quick tab changes, without
    // keeping workers, icons or graphics resources alive off screen.
    pub fn expire_hidden(&mut self) {
        if TAB.get() != 52
            && self
                .last_system
                .is_some_and(|v| v.elapsed() >= Duration::from_secs(3))
        {
            self.system = monitor::Sample::default();
            self.last_system = None;
        }
        if TAB.get() != 51
            && self
                .last_storage
                .is_some_and(|v| v.elapsed() >= Duration::from_secs(3))
        {
            self.folder = Folder::default();
            self.last_storage = None;
        }
    }
    pub fn reset(&mut self) {
        self.targets.clear();
        self.motion = None;
        self.loading = false;
        self.depth = 0;
        self.icons = icons::Icons::default();
        self.ring = ring::Ring::default();
        self.hover = None;
        self.focus = None;
        self.samples.clear();
        if self.folder.path != "All drives" || self.folder.offset != 0 {
            self.folder = Folder::default();
            self.last_storage = None;
        }
        self.expire_hidden();
        self.error.clear();
        self.trail.clear();
        self.page = 0;
    }
    pub fn load(&mut self, db: PathBuf, tx: mpsc::Sender<Event>) {
        self.loading = true;
        let window = unsafe { GetParent(ui::LIST.get()) } as usize;
        let (id, offset) = self.trail.last().copied().unwrap_or_default();
        self.epoch += 1;
        let epoch = self.epoch;
        let disk = !self.logical;
        thread::spawn(move || {
            let result = storage::browse_mode(&db, id, if id.is_none() { 0 } else { offset }, disk)
                .map(|folder| {
                    if id.is_none() {
                        overview(folder, offset)
                    } else {
                        folder
                    }
                })
                .map(|mut folder| {
                    let _ = storage::load_layer(&db, &mut folder, disk);
                    folder
                })
                .map_err(|e| e.to_string());
            if tx.send(Event::Storage(epoch, result)).is_ok() && window != 0 {
                unsafe {
                    PostMessageW(window as HWND, WM_TIMER, 1, 0);
                }
            }
        });
    }
    pub fn finish(&mut self, folder: Folder) {
        self.depth = self.trail.len().saturating_sub(1);
        self.folder = folder;
        self.last_storage = Some(Instant::now());
        self.hover = None;
        self.targets.clear();
        self.ring.clear();
        self.error.clear();
    }
    pub fn update(&mut self, s: monitor::Sample) {
        let ram = 100. * s.memory.saturating_sub(s.available) as f64 / s.memory.max(1) as f64;
        self.samples
            .push([s.cpu.unwrap_or_default(), ram, s.gpu.unwrap_or_default()]);
        if self.samples.len() > 60 {
            self.samples.remove(0);
        }
        self.system = s;
        self.last_system = Some(Instant::now());
        self.sort();
    }
    fn sort(&mut self) {
        self.system.processes.sort_by(|a, b| {
            match self.metric {
                1 => b.cpu.unwrap_or(0.).total_cmp(&a.cpu.unwrap_or(0.)),
                3 => b.gpu.unwrap_or(0.).total_cmp(&a.gpu.unwrap_or(0.)),
                _ => b.bytes.cmp(&a.bytes),
            }
            .then_with(|| a.pid.cmp(&b.pid))
        });
    }
    fn target(&self, pt: POINT) -> Option<Jump> {
        if let Some(j) = self.ring.target(pt) {
            return Some(j);
        }
        self.targets
            .iter()
            .rev()
            .find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
            .map(|v| v.1)
    }
    pub fn hover(&mut self, pt: POINT) -> (bool, bool) {
        let next = self.target(pt);
        let changed = self.hover != next;
        self.hover = next;
        (changed, next.is_some())
    }
    pub fn drive(&mut self, path: Option<&std::path::Path>, db: PathBuf, tx: mpsc::Sender<Event>) {
        let mut trail = vec![(None, 0)];
        if let Some(p) = path {
            let Some(n) = self
                .folder
                .roots
                .iter()
                .find(|r| std::path::Path::new(&r.name) == p)
            else {
                return;
            };
            trail.push((Some(n.id), 0));
        }
        self.trail = trail;
        self.page = 0;
        self.load(db, tx);
    }
    pub fn back(&mut self, db: &std::path::Path, tx: &mpsc::Sender<Event>) {
        if self.trail.len() > 1 {
            self.trail.pop();
            self.page = 0;
            self.load(db.to_owned(), tx.clone());
        }
    }
    pub fn hit(
        &mut self,
        db: &std::path::Path,
        tx: &mpsc::Sender<Event>,
        pt: POINT,
    ) -> Option<String> {
        let j = self.target(pt)?;
        if self.loading
            && matches!(
                j,
                Jump::Child(_) | Jump::Nested(_) | Jump::More(_) | Jump::Mode | Jump::Refresh
            )
        {
            return None;
        }
        self.hover = None;
        match j {
            Jump::Root(id) => {
                self.trail = vec![(None, 0), (Some(id), 0)];
            }
            Jump::Up => {
                if self.trail.len() > 1 {
                    self.trail.pop();
                }
            }
            Jump::Level(i) => self.trail.truncate(i + 1),
            Jump::Nested(i) => {
                let (parent, n) = self.folder.layer.get(i)?;
                let id = self.folder.children.get(*parent)?.id;
                if self.trail.is_empty() {
                    self.trail.push((None, 0));
                }
                self.trail.extend([(Some(id), 0), (Some(n.id), 0)]);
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
            Jump::Inspect(pid, start) => {
                let key = Some((pid, start));
                self.focus = if self.focus == key { None } else { key };
                return None;
            }
            Jump::Sort(metric) => {
                self.metric = metric;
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
            Jump::Chart => {
                self.treemap = !self.treemap;
                self.ring.clear();
                return None;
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
fn overview(mut folder: Folder, offset: usize) -> Folder {
    folder.path = "All drives".into();
    folder.total = folder.roots.iter().map(|n| n.bytes).sum();
    folder.count = folder.roots.len();
    folder.offset = offset;
    folder.children.clone_from(&folder.roots);
    folder.children.sort_by_key(|n| std::cmp::Reverse(n.bytes));
    folder.children = folder.children.into_iter().skip(offset).take(24).collect();
    folder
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
    fill(dc, r, c[5], 5);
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
    b.ring.clear();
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
    link(
        dc,
        rect(x - 449, 68, 123, 32),
        if b.treemap { "Donut chart" } else { "Treemap" },
        Jump::Chart,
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
        fill(dc, r, if active { accent } else { line }, 7);
        fill(dc, rect(a + 2, 115, width - 16, 90), card, 6);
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
    if b.depth > 0 {
        let mut left = 28;
        let limit = x - 361;
        let depth = b.depth;
        let names: Vec<_> = f
            .path
            .trim_end_matches('\\')
            .rsplit('\\')
            .take(depth)
            .collect();
        let count = if x > 940 { 3 } else { 2 };
        let skip = depth.saturating_sub(count);
        link(
            dc,
            rect(left, 220, 95, 31),
            "All drives",
            Jump::Level(0),
            hits,
        );
        left += 105;
        if skip > 0 {
            link(dc, rect(left, 220, 54, 31), "…", Jump::Level(skip), hits);
            left += 62;
        }
        for i in skip + 1..=depth {
            let name = names.get(depth - i).copied().unwrap_or("…");
            let width = ((limit - left) / (depth - i + 1) as i32)
                .min(name.chars().count() as i32 * 9 + 40)
                .max(32);
            if i == depth {
                text(dc, rect(left, 220, limit - left, 31), name, ink, 17, true);
            } else {
                link(
                    dc,
                    rect(left, 220, width - 7, 31),
                    name,
                    Jump::Level(i),
                    hits,
                );
                left += width;
            }
        }
    } else {
        text(dc, rect(28, 218, x - 380, 34), "All drives", ink, 18, true);
    }
    text(
        dc,
        rect(x - 350, 218, 330, 34),
        &if b.loading {
            "Updating folder…".into()
        } else {
            format!("{} indexed   ·   {} items", size(f.total), f.count)
        },
        muted,
        16,
        true,
    );
    let split = x * 51 / 100;
    fill(dc, rect(28, 265, split - 40, y - 310), card, 6);
    fill(dc, rect(split, 265, x - split - 28, y - 310), card, 6);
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
    let area = rect(37, 274, split - 58, y - 328);
    b.ring.progress = b.motion.map_or(1., |start| {
        1. - (1. - (start.elapsed().as_secs_f32() / 0.19).min(1.)).powi(3)
    });
    if !blocks.is_empty() && !b.treemap {
        b.ring.draw(dc, area, f, &blocks, b.hover, b.depth > 0);
    } else {
        tiles(&blocks, area, 0, &mut v);
    }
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
            4,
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
                    &format!(
                        "{}    {:.1}%",
                        size(n.bytes),
                        100. * n.bytes as f64 / f.total.max(1) as f64
                    ),
                    0xffffff,
                    14,
                    false,
                );
            }
        }
        if let Some(j) = j {
            hits.push((r, Jump::Child(j)));
            if b.hover == Some(Jump::Child(j)) {
                FrameRect(dc, &rect(r.left, r.top, w, h), GetStockObject(WHITE_BRUSH));
            }
        } else if f.offset + 24 < f.count {
            hits.push((r, Jump::More(true)));
        } else if f.offset > 0 {
            hits.push((r, Jump::More(false)));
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
    b.page = page;
    let first = page * capacity;
    text(
        dc,
        rect(split + 17, 271, x - split - 218, 32),
        "Folders and files",
        ink,
        17,
        true,
    );
    text(dc, rect(x - 191, 271, 59, 32), "Share", muted, 14, true);
    text(dc, rect(x - 138, 271, 95, 32), "Size", muted, 14, true);
    for (j, n) in f.children.iter().enumerate().skip(first).take(capacity) {
        let top = 307 + (j - first) as i32 * 32;
        let share = n.bytes as f64 / f.total.max(1) as f64;
        if b.hover == Some(Jump::Child(j)) {
            fill(dc, rect(split + 8, top, x - split - 45, 31), colors()[5], 3);
        }
        let span = x - split - 245;
        fill(
            dc,
            rect(split + 37, top + 29, (span as f64 * share) as i32, 2),
            if b.treemap {
                PALETTE[j % 10]
            } else {
                ring::color(j)
            },
            0,
        );
        text(
            dc,
            rect(x - 191, top, 58, 30),
            &format!("{:.1}%", share * 100.),
            muted,
            14,
            false,
        );
        fill(
            dc,
            rect(split + 18, top + 10, 10, 10),
            if b.treemap {
                PALETTE[j % 10]
            } else {
                ring::color(j)
            },
            5,
        );
        text(
            dc,
            rect(split + 37, top, x - split - 233, 30),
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
    let below = 307 + (f.children.len().saturating_sub(first).min(capacity) as i32) * 32 + 12;
    let slots = ((y - 100 - below - 38) / 36).clamp(0, 8) as usize;
    if slots > 0 && !f.layer.is_empty() && !b.treemap {
        fill(dc, rect(split + 17, below, x - split - 62, 1), line, 0);
        text(
            dc,
            rect(split + 17, below + 4, x - split - 72, 31),
            "Largest subfolders",
            ink,
            16,
            true,
        );
        for (i, (parent, n)) in f.layer.iter().take(slots).enumerate() {
            let top = below + 38 + i as i32 * 36;
            let row = rect(split + 8, top, x - split - 45, 35);
            if b.hover == Some(Jump::Nested(i)) {
                fill(dc, row, colors()[5], 5);
            }
            let tint = ring::branch(f, i);
            fill(dc, rect(split + 18, top + 10, 9, 5), tint, 3);
            fill(dc, rect(split + 18, top + 13, 18, 12), tint, 3);
            text(
                dc,
                rect(split + 45, top, x - split - 192, 34),
                &format!("{}  ›  {}", f.children[*parent].name, n.name),
                ink,
                15,
                false,
            );
            text(
                dc,
                rect(x - 138, top, 104, 34),
                &size(n.bytes),
                muted,
                14,
                false,
            );
            fill(
                dc,
                rect(
                    split + 45,
                    top + 33,
                    ((x - split - 205) as f64 * n.bytes as f64 / f.layer[0].1.bytes.max(1) as f64)
                        as i32,
                    2,
                ),
                tint,
                0,
            );
            hits.push((row, Jump::Nested(i)));
        }
    }
    text(
        dc,
        rect(split + 17, y - 90, x - split - 240, 35),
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
        if let Some(Jump::Child(i)) = b.hover
            && let Some(n) = f.children.get(i)
        {
            &n.name
        } else if let Some(Jump::Nested(i)) = b.hover
            && let Some((_, n)) = f.layer.get(i)
        {
            &n.name
        } else if !b.treemap && !f.layer.is_empty() {
            if b.depth == 0 {
                "Choose a drive on the inner ring or jump straight to a folder on the outer ring."
            } else {
                "Outer ring   •   Largest subfolders         Click the center or press Backspace to go up."
            }
        } else if b.logical {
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
// Fixed thresholds keep the same load color across pages and sort orders.
fn heat(value: Option<f64>, memory: bool) -> usize {
    let limits = if memory {
        [1., 3., 6., 12.]
    } else {
        [2., 10., 25., 50.]
    };
    limits.iter().filter(|&&v| value.unwrap_or(0.) >= v).count()
}
fn thermal(level: usize) -> u32 {
    if ui::THEME.get() == 2 {
        [0xffffff, 0xffefc8, 0xffd299, 0xffb292, 0xff9999][level]
    } else {
        [0x1c1f22, 0x493b22, 0x754022, 0x963e2a, 0xa32236][level]
    }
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
        let tile = rect(a, 114, width - 12, 164);
        let metric = [1, 2, 3][i];
        hits.push((tile, Jump::Sort(metric)));
        fill(
            dc,
            tile,
            if b.hover == Some(Jump::Sort(metric)) {
                colors()[5]
            } else {
                card
            },
            6,
        );
        if b.metric == metric || (b.metric == 0 && metric == 2) {
            fill(
                dc,
                rect(a + 2, 114, width - 16, 3),
                [accent, 0x31b6ad, 0xab89ec][i],
                0,
            );
        }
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
    fill(dc, rect(28, 322, x - 56, y - 345), card, 6);
    let cap = ((y - 478) / 32).max(1) as usize;
    b.page = b.page.min(s.processes.len().saturating_sub(1) / cap);
    let metric = if b.metric == 0 { 2 } else { b.metric };
    let start = b.page * cap;
    b.icons
        .retain(&s.processes[start..(start + cap).min(s.processes.len())]);
    let maximum = s.processes.first().map_or(1, |p| p.bytes).max(1);
    text(dc, rect(46, 330, x - 580, 32), "Processes", ink, 18, true);
    text(dc, rect(x - 527, 330, 78, 32), "PID", muted, 14, true);
    for (a, w, label, id) in [
        (x - 447, 100, "CPU", 1),
        (x - 337, 100, "GPU", 3),
        (x - 227, 180, "Memory", 2),
    ] {
        link(
            dc,
            rect(a, 330, w, 31),
            &format!("{} {}", label, if id == metric { "↓" } else { "" }),
            Jump::Sort(id),
            hits,
        );
    }
    for (i, p) in s.processes.iter().skip(start).take(cap).enumerate() {
        let top = 368 + i as i32 * 32;
        let row = rect(37, top, x - 74, 31);
        let cmd = Jump::Inspect(p.pid, p.created);
        hits.push((row, cmd));
        if b.hover == Some(cmd) || b.focus == Some((p.pid, p.created)) {
            fill(dc, row, colors()[5], 3);
        }
        b.icons.draw(dc, 46, top + 7, p);
        text(dc, rect(72, top, x - 607, 31), &p.name, ink, 15, false);
        let mem = Some(100. * p.bytes as f64 / s.memory as f64);
        let levels = [heat(p.cpu, false), heat(mem, true), heat(p.gpu, false)];
        for (left, width, idx) in [(x - 447, 100, 0), (x - 337, 100, 2), (x - 227, 180, 1)] {
            if levels[idx] > 0 {
                fill(dc, rect(left, top + 1, width, 29), thermal(levels[idx]), 4);
            }
        }
        text(
            dc,
            rect(x - 527, top, 78, 31),
            &p.pid.to_string(),
            muted,
            14,
            false,
        );
        text(
            dc,
            rect(x - 435, top, 85, 31),
            &percent(p.cpu),
            ink,
            15,
            false,
        );
        text(
            dc,
            rect(x - 325, top, 85, 31),
            &percent(p.gpu),
            ink,
            15,
            false,
        );
        text(
            dc,
            rect(x - 215, top, 97, 31),
            &bytes(p.bytes),
            ink,
            15,
            true,
        );
        let ratio = match metric {
            1 => p.cpu.unwrap_or_default() / 100.,
            3 => p.gpu.unwrap_or_default() / 100.,
            _ => p.bytes as f64 / maximum as f64,
        };
        fill(dc, rect(x - 122, top + 12, 72, 7), line, 2);
        if ratio > 0. {
            fill(
                dc,
                rect(x - 122, top + 12, ((ratio * 72.) as i32).max(1), 7),
                [accent, 0x31b6ad, 0xab89ec][metric - 1],
                2,
            );
        }
    }
    text(dc, rect(x - 491, y - 62, 50, 32), "Low", muted, 14, false);
    for i in 1..=4 {
        fill(
            dc,
            rect(x - 465 + i * 18, y - 52, 16, 12),
            thermal(i as usize),
            2,
        );
    }
    text(
        dc,
        rect(x - 367, y - 62, 100, 32),
        "High load",
        muted,
        14,
        false,
    );
    let detail = match b.focus {
        None => "Select a chart to sort or click a process to follow its live usage.".into(),
        Some(key) => s
            .processes
            .iter()
            .find(|p| (p.pid, p.created) == key)
            .map(|p| {
                format!(
                    "{}    ·    PID {}      CPU  {}      GPU  {}      Working set  {}",
                    p.name,
                    p.pid,
                    percent(p.cpu),
                    percent(p.gpu),
                    bytes(p.bytes)
                )
            })
            .unwrap_or_else(|| "Process ended or no longer readable.".into()),
    };
    fill(dc, rect(38, y - 107, x - 76, 36), colors()[5], 4);
    text(dc, rect(49, y - 107, x - 100, 36), &detail, ink, 15, true);
    text(
        dc,
        rect(49, y - 62, 200, 32),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_map_preserves_id_and_area() {
        let roots = [(-1, 30), (-2, 70)].map(|(id, bytes)| Node {
            id,
            bytes,
            name: id.to_string(),
            folder: true,
        });
        let f = overview(
            Folder {
                roots: roots.to_vec(),
                ..Default::default()
            },
            0,
        );
        assert_eq!(f.total, 100);
        assert_eq!(f.children[0].id, -2);
        let mut out = Vec::new();
        tiles(&f.children, rect(0, 0, 200, 100), 0, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].0.right, 140);
        assert_eq!(out[1].0.left, 140);
    }
    #[test]
    fn process_ranking_tracks_identity() {
        let mut b = Board::default();
        for (pid, bytes, cpu, gpu) in [(1, 20, 3., 1.), (2, 10, 10., 0.), (3, 2, 1., 70.)] {
            b.system.processes.push(monitor::Process {
                pid,
                created: 1,
                name: String::new(),
                bytes,
                cpu: Some(cpu),
                gpu: Some(gpu),
            });
        }
        for (metric, pid) in [(1, 2), (2, 1), (3, 3)] {
            b.metric = metric;
            b.sort();
            assert_eq!(b.system.processes[0].pid, pid);
        }
        let (tx, _) = mpsc::channel();
        b.targets.push((rect(0, 0, 30, 30), Jump::Inspect(3, 1)));
        for expected in [Some((3, 1)), None] {
            b.hit(std::path::Path::new("."), &tx, POINT { x: 1, y: 2 });
            assert_eq!(b.focus, expected);
        }
    }
}

#[test]
fn heat_scales_are_absolute() {
    assert_eq!(heat(None, false), 0);
    assert_eq!(heat(Some(1.9), false), 0);
    assert_eq!(heat(Some(50.), false), 4);
    assert_eq!(heat(Some(12.), true), 4);
    assert_eq!(heat(Some(2.), true), 1);
}
