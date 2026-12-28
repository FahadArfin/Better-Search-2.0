use super::*;
#[path = "ring.rs"]
mod ring;
#[path = "tree.rs"]
pub mod tree;
use std::cell::{Cell, RefCell};
use storage::{Folder, Node};
use ui::{colors, fill, rect, size, text};
thread_local! {
 pub static TAB:Cell<usize>=const{Cell::new(50)};
 pub static STATE:RefCell<Board>=RefCell::new(Board::default());
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Jump {
    Tree(usize),
    TreeSort(storage::Order),
    Root(i64),
    Child(usize),
    Nested(usize),
    Level(usize),
    Up,
    More(bool),
    Sort(usize),
    Inspect(u32, u64),
    Group(u32, u64),
    Refresh,
    Chart(View),
    Layout(Panes),
}
#[derive(Default, Copy, Clone, PartialEq, Debug)]
enum View {
    #[default]
    Rings,
    Bars,
    Map,
}
#[derive(Default, Copy, Clone, PartialEq, Debug)]
enum Panes {
    Chart,
    #[default]
    Split,
    List,
}
#[derive(Clone, Copy)]
enum ProcessRow {
    Group(usize),
    Single(usize),
    Member(usize),
}
impl ProcessRow {
    fn process(self, s: &monitor::Sample) -> &monitor::Process {
        match self {
            Self::Group(i) => &s.groups[i].total,
            Self::Single(i) | Self::Member(i) => &s.processes[i],
        }
    }
}
fn rank(a: &monitor::Process, b: &monitor::Process, metric: usize) -> std::cmp::Ordering {
    match metric {
        1 => b.cpu.unwrap_or(-1.).total_cmp(&a.cpu.unwrap_or(-1.)),
        3 => b.gpu.unwrap_or(-1.).total_cmp(&a.gpu.unwrap_or(-1.)),
        4 => b.vram.cmp(&a.vram),
        _ => b.bytes.cmp(&a.bytes),
    }
    .then_with(|| a.pid.cmp(&b.pid))
}

const UNROLL: f32 = 0.78;
#[derive(Default)]
pub struct Board {
    pub icons: icons::Icons,
    pub pauses: tasks::Pauses,
    pub folder: Folder,
    capacities: Vec<(String, f64, Option<i64>)>,
    pub error: String,
    pub system: monitor::Sample,
    samples: Vec<(Instant, [Option<f64>; 4])>,
    filter: String,
    matches: usize,
    rows: Vec<ProcessRow>,
    expanded: std::collections::HashSet<(u32, u64)>,
    process_count: usize,
    first: usize,
    wheel: i32,
    pub epoch: usize,
    pub motion: Option<Instant>,
    pub loading: bool,
    last_system: Option<Instant>,
    last_storage: Option<Instant>,
    depth: usize,
    cap: usize,
    pub logical: bool,
    view: View,
    panes: Panes,
    transition: Option<(Instant, f32)>,
    ring: ring::Ring,
    targets: Vec<(RECT, Jump)>,
    trail: Vec<(Option<i64>, usize)>,
    metric: usize,
    focus: Option<(u32, u64)>,
    hover: Option<Jump>,
    page: usize,
    tree: tree::Tree,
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
            self.matches = 0;
            self.rows.clear();
            self.process_count = 0;
            self.expanded.clear();
            self.first = 0;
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
    fn fraction(&self) -> f32 {
        let to = if self.view == View::Bars { 1. } else { 0. };
        let Some((start, from)) = self.transition else {
            return to;
        };
        let t = (start.elapsed().as_secs_f32() / UNROLL).min(1.);
        from + (to - from) * t
    }
    pub fn transitioning(&self) -> bool {
        self.transition.is_some()
    }
    pub fn stop_transition(&mut self) {
        self.transition = None;
    }
    pub fn tick_transition(&mut self) -> bool {
        if self
            .transition
            .is_some_and(|(start, _)| start.elapsed().as_secs_f32() >= UNROLL)
        {
            self.stop_transition();
        }
        self.transitioning()
    }
    pub fn reset(&mut self) {
        self.stop_transition();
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
        self.tree = tree::Tree::default();
        self.page = 0;
    }
    pub fn set_size_mode(
        &mut self,
        logical: bool,
        db: &std::path::Path,
        tx: &mpsc::Sender<Event>,
    ) -> anyhow::Result<()> {
        if self.logical != logical {
            let value = if logical { "logical" } else { "disk" };
            save_lines(db, "storageSize", &[value.into()])?;
            self.logical = logical;
            self.page = 0;
            if let Some(v) = self.trail.last_mut() {
                v.1 = 0;
            }
            if TAB.get() == 51 {
                self.load(db.to_owned(), tx.clone());
            }
        }
        Ok(())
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
        // Capture once per navigation or refresh, never once per animation frame.
        let mut volumes = unsafe { fixed_drives() };
        for root in &folder.roots {
            if let Some(letter) = root.name.get(..2).filter(|v| v.ends_with(':')) {
                let volume = PathBuf::from(format!("{}\\", letter.to_ascii_uppercase()));
                if !volumes.contains(&volume) {
                    volumes.push(volume);
                }
            }
        }
        volumes.sort();
        self.capacities = volumes
            .into_iter()
            .filter_map(|volume| {
                let (mut total, mut free) = (0, 0);
                let path = volume.to_string_lossy();
                unsafe {
                    GetDiskFreeSpaceExW(wide(&path).as_ptr(), nil(), &mut total, &mut free);
                }
                if total == 0 {
                    return None;
                }
                let label = path[..2].to_owned();
                let mut roots = folder.roots.iter().filter(|n| {
                    n.name
                        .get(..2)
                        .is_some_and(|v| v.eq_ignore_ascii_case(&label))
                });
                let target = roots
                    .next()
                    .map(|n| n.id)
                    .filter(|_| roots.next().is_none());
                Some((
                    label,
                    total.saturating_sub(free) as f64 / total as f64,
                    target,
                ))
            })
            .collect();
        self.tree.reset(
            self.trail.last().and_then(|v| v.0),
            folder.count,
            folder.total,
        );
        self.folder = folder;
        self.last_storage = Some(Instant::now());
        self.hover = None;
        self.targets.clear();
        self.ring.clear();
        self.error.clear();
    }
    pub fn update(&mut self, s: monitor::Sample) {
        let ram = 100. * s.memory.saturating_sub(s.available) as f64 / s.memory.max(1) as f64;
        let now = Instant::now();
        self.samples
            .retain(|(t, _)| now.duration_since(*t).as_secs_f64() <= 60.);
        self.samples.push((
            now,
            [s.cpu, Some(ram), s.gpu, share(s.dedicated, s.capacity)],
        ));
        self.pauses.cleanup();
        self.system = s;
        self.last_system = Some(Instant::now());
        self.sort();
    }
    fn sort(&mut self) {
        let s = &mut self.system;
        let mut grouped = vec![false; s.processes.len()];
        let mut top = Vec::new();
        let mut count = 0;
        let pid_search = !self.filter.is_empty() && self.filter.bytes().all(|c| c.is_ascii_digit());
        let matches = |p: &monitor::Process| {
            if pid_search {
                p.pid.to_string().contains(&self.filter)
            } else {
                self.filter.is_empty() || p.name.to_lowercase().contains(&self.filter)
            }
        };
        self.expanded.retain(|key| {
            s.groups
                .iter()
                .any(|g| (g.total.pid, g.total.created) == *key)
        });
        if !pid_search {
            for (i, g) in s.groups.iter_mut().enumerate() {
                for &j in &g.members {
                    grouped[j] = true;
                }
                if !matches(&g.total) && !g.members.iter().any(|&j| matches(&s.processes[j])) {
                    continue;
                }
                count += g.members.len();
                top.push(ProcessRow::Group(i));
                if self.expanded.contains(&(g.total.pid, g.total.created)) {
                    g.members
                        .sort_by(|&a, &b| rank(&s.processes[a], &s.processes[b], self.metric));
                }
            }
        }
        for (i, p) in s.processes.iter().enumerate() {
            if !grouped[i] && matches(p) {
                count += 1;
                top.push(ProcessRow::Single(i));
            }
        }
        top.sort_by(|a, b| rank(a.process(s), b.process(s), self.metric));
        self.rows.clear();
        for row in top {
            self.rows.push(row);
            if let ProcessRow::Group(i) = row {
                let group = &s.groups[i];
                if self
                    .expanded
                    .contains(&(group.total.pid, group.total.created))
                {
                    self.rows
                        .extend(group.members.iter().copied().map(ProcessRow::Member));
                }
            }
        }
        self.matches = self.rows.len();
        self.process_count = count;
    }
    pub fn filter(&mut self, value: String) {
        self.filter = value.trim().to_lowercase();
        self.first = 0;
        self.sort();
    }
    pub fn scroll(&mut self, cmd: i32, track: usize, cap: usize) {
        let end = self.matches.saturating_sub(cap);
        self.first = match cmd {
            SB_LINEUP => self.first.saturating_sub(1),
            SB_LINEDOWN => self.first + 1,
            SB_PAGEUP => self.first.saturating_sub(cap),
            SB_PAGEDOWN => self.first + cap,
            SB_THUMBTRACK | SB_THUMBPOSITION => track,
            SB_TOP => 0,
            SB_BOTTOM => end,
            _ => self.first,
        }
        .min(end);
    }
    pub fn wheel(&mut self, delta: i32, cap: usize) {
        self.wheel += delta;
        self.first = self
            .first
            .saturating_add_signed(-(self.wheel / 120 * 3) as isize)
            .min(self.matches.saturating_sub(cap));
        self.wheel %= 120;
    }
    pub fn scroll_info(&mut self, cap: usize) -> SCROLLINFO {
        self.first = self.first.min(self.matches.saturating_sub(cap));
        SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMax: self.matches.saturating_sub(1) as i32,
            nPage: cap as u32,
            nPos: self.first as i32,
            ..Default::default()
        }
    }
    pub fn task(&self, point: POINT) -> Option<tasks::Target> {
        let rows = &self.system.processes;
        match self.target(point)? {
            Jump::Group(pid, start) => {
                let group = self
                    .system
                    .groups
                    .iter()
                    .find(|g| (g.total.pid, g.total.created) == (pid, start))?;
                Some(tasks::Target {
                    name: group.total.name.clone(),
                    primary: (pid, start),
                    members: group
                        .members
                        .iter()
                        .map(|&i| (rows[i].pid, rows[i].created))
                        .collect(),
                })
            }
            Jump::Inspect(pid, start) => {
                let p = rows.iter().find(|p| (p.pid, p.created) == (pid, start))?;
                Some(tasks::Target {
                    name: p.name.clone(),
                    primary: (pid, start),
                    members: vec![(pid, start)],
                })
            }
            _ => None,
        }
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
                Jump::Child(_) | Jump::Nested(_) | Jump::More(_) | Jump::Refresh
            )
        {
            return None;
        }
        self.hover = None;
        match j {
            Jump::Tree(pos) => {
                if !self.loading {
                    return self.tree.toggle(pos);
                }
                return None;
            }
            Jump::TreeSort(order) => {
                if !self.loading {
                    self.epoch += 1;
                    self.tree
                        .sort(order, self.epoch, !self.logical, db.to_owned(), tx.clone());
                }
                return None;
            }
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
            Jump::Group(pid, created) => {
                let key = (pid, created);
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key);
                }
                self.sort();
                self.targets.clear();
                return None;
            }
            Jump::Inspect(pid, start) => {
                let key = Some((pid, start));
                self.focus = if self.focus == key { None } else { key };
                return None;
            }
            Jump::Sort(metric) => {
                self.metric = metric;
                self.first = 0;
                self.sort();
                return None;
            }
            Jump::More(forward) => {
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
            Jump::Layout(panes) => {
                self.panes = panes;
                self.stop_transition();
                self.ring.clear();
                self.targets.clear();
                return None;
            }
            Jump::Chart(next) => {
                if self.panes == Panes::List {
                    self.panes = Panes::Split;
                }
                if next != self.view {
                    self.transition = if next != View::Map && self.view != View::Map {
                        Some((Instant::now(), self.fraction()))
                    } else {
                        None
                    };
                    self.view = next;
                    self.ring.clear();
                }
                return None;
            }
            Jump::Refresh => (),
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
unsafe fn segments(
    dc: HDC,
    right: i32,
    top: i32,
    selected: Jump,
    hover: Option<Jump>,
    hits: &mut Vec<(RECT, Jump)>,
) -> i32 {
    let [_, card, ink, muted, accent, _, line, _] = colors();
    let options = match selected {
        Jump::Chart(_) => [
            (Jump::Chart(View::Rings), "Rings", 96),
            (Jump::Chart(View::Bars), "Bars", 91),
            (Jump::Chart(View::Map), "Treemap", 114),
        ],
        Jump::Layout(_) => [
            (Jump::Layout(Panes::Chart), "Chart", 96),
            (Jump::Layout(Panes::Split), "Split", 88),
            (Jump::Layout(Panes::List), "List", 80),
        ],
        _ => unreachable!(),
    };
    let total = 6 + options.iter().map(|v| v.2).sum::<i32>();
    let start = right - total;
    fill(dc, rect(start, top, total, 38), line, 12);
    fill(dc, rect(start + 1, top + 1, total - 2, 36), card, 11);
    let mut left = start + 3;
    for (action, label, width) in options {
        let r = rect(left, top + 3, width, 32);
        let active = action == selected;
        let hot = hover == Some(action);
        let bg = if active {
            colors()[5]
        } else if hot {
            line
        } else {
            card
        };
        let fg = if active {
            accent
        } else if hot {
            ink
        } else {
            muted
        };
        if active || hot {
            fill(dc, r, bg, 9);
        }
        let a = r.left + 14;
        let y = top + 11;
        match action {
            Jump::Chart(View::Rings) => {
                // Subpixel edge coverage keeps the two thin arcs smooth at 16 px.
                for y in 0..16 {
                    for x in 0..16 {
                        let dx = x as f32 - 7.5;
                        let dy = y as f32 - 7.5;
                        if (dy < 0. && dx.abs() < 1.) || (dx > 0. && dy.abs() < 1.) {
                            continue;
                        }
                        let coverage = (1.9 - (dx.hypot(dy) - 6.5).abs()).clamp(0., 1.);
                        if coverage > 0. {
                            SetPixelV(dc, a + x, top + 11 + y, ui::rgb(ui::mix(bg, fg, coverage)));
                        }
                    }
                }
            }
            Jump::Chart(View::Bars) => {
                for (i, w) in [16, 11, 7].into_iter().enumerate() {
                    fill(dc, rect(a, y + 1 + 5 * i as i32, w, 3), fg, 0);
                }
            }
            Jump::Chart(View::Map) => {
                fill(dc, rect(a, y + 1, 7, 14), fg, 0);
                fill(dc, rect(a + 9, y + 1, 7, 8), fg, 0);
                fill(dc, rect(a + 9, y + 11, 7, 4), fg, 0);
            }
            Jump::Layout(Panes::Chart) => {
                for (i, h) in [7, 14, 10].into_iter().enumerate() {
                    fill(dc, rect(a + i as i32 * 6, y + 15 - h, 4, h), fg, 0);
                }
            }
            Jump::Layout(Panes::Split) => {
                fill(dc, rect(a, y + 1, 16, 14), fg, 4);
                fill(dc, rect(a + 2, y + 3, 7, 10), bg, 1);
            }
            Jump::Layout(Panes::List) => {
                for dy in [1, 6, 11] {
                    fill(dc, rect(a, y + dy, 3, 3), fg, 0);
                    fill(dc, rect(a + 5, y + dy, 11, 3), fg, 0);
                }
            }
            _ => unreachable!(),
        }
        text(
            dc,
            rect(a + 24, top + 3, width - 41, 32),
            label,
            fg,
            14,
            true,
        );
        hits.push((r, action));
        left += width;
    }
    start
}
unsafe fn disks(dc: HDC, x: i32, y: i32, b: &mut Board) {
    let [_, card, ink, muted, accent, _, line, _] = colors();
    b.ring.clear();
    b.ring.unroll = b.fraction();
    let f = &b.folder;
    let hits = &mut b.targets;
    text(dc, rect(28, 62, 230, 44), "Disk usage", ink, 25, true);
    segments(dc, x - 75, 65, Jump::Chart(b.view), b.hover, hits);
    let refresh = rect(x - 65, 68, 37, 32);
    fill(
        dc,
        refresh,
        if b.hover == Some(Jump::Refresh) {
            line
        } else {
            colors()[5]
        },
        5,
    );
    ui::icon(dc, rect(x - 55, 68, 23, 32), "\u{e72c}", accent);
    hits.push((refresh, Jump::Refresh));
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
    let width = (x - 44) / b.capacities.len().max(1) as i32;
    for (i, (label, used, target)) in b.capacities.iter().enumerate() {
        let a = 28 + i as i32 * width;
        let r = rect(a, 113, width - 12, 42);
        let action = target.map(Jump::Root);
        let active = f.path.starts_with(label) || action.is_some() && action == b.hover;
        fill(dc, r, if active { colors()[5] } else { card }, 6);
        text(
            dc,
            rect(a + 12, 113, 28, 42),
            label,
            if active { accent } else { ink },
            16,
            true,
        );
        let track = rect(a + 43, 130, (width - 70).max(1), 8);
        fill(dc, track, line, 8);
        let frac = *used;
        let tint = usage_color(frac);
        let len = ((track.right - track.left) as f64 * frac).round() as i32;
        if len > 0 {
            let saved = SaveDC(dc);
            BeginPath(dc);
            RoundRect(
                dc,
                track.left,
                track.top,
                track.left + len + 1,
                track.bottom + 1,
                8,
                8,
            );
            EndPath(dc);
            SelectClipPath(dc, RGN_AND);
            gradient(
                dc,
                rect(track.left, track.top, len, 8),
                ui::mix(tint, card, 0.30),
                ui::mix(tint, 0xffffff, 0.12),
                false,
            );
            RestoreDC(dc, saved);
        }
        if let Some(action) = action {
            hits.push((r, action));
        }
    }
    let layout_left = segments(dc, x - 28, 164, Jump::Layout(b.panes), b.hover, hits);
    let summary_left = layout_left - 194;
    if b.depth > 0 {
        let mut left = 28;
        let limit = summary_left - 12;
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
            rect(left, 168, 95, 31),
            "All drives",
            Jump::Level(0),
            hits,
        );
        left += 105;
        if skip > 0 {
            link(dc, rect(left, 168, 54, 31), "…", Jump::Level(skip), hits);
            left += 62;
        }
        for i in skip + 1..=depth {
            let name = names.get(depth - i).copied().unwrap_or("…");
            let width = ((limit - left) / (depth - i + 1) as i32)
                .min(name.chars().count() as i32 * 9 + 40)
                .max(32);
            if i == depth {
                text(dc, rect(left, 168, limit - left, 31), name, ink, 17, true);
            } else {
                link(
                    dc,
                    rect(left, 168, width - 7, 31),
                    name,
                    Jump::Level(i),
                    hits,
                );
                left += width;
            }
        }
    } else {
        text(
            dc,
            rect(28, 166, summary_left - 40, 34),
            "All drives",
            ink,
            18,
            true,
        );
    }
    text(
        dc,
        rect(summary_left, 166, 185, 34),
        &if b.loading {
            "Updating folder…".into()
        } else {
            format!(
                "{}  ·  {} item{}",
                size(f.total),
                f.count,
                if f.count == 1 { "" } else { "s" }
            )
        },
        muted,
        14,
        true,
    );
    let split = match b.panes {
        Panes::Chart => x - 16,
        Panes::List => 28,
        Panes::Split => x - (x * 34 / 100).clamp(292, 410),
    };
    let capacity = ((y - 328) / 36).clamp(1, 24) as usize;
    b.cap = capacity;
    let maxpage = f.children.len().saturating_sub(1) / capacity;
    b.page = b.page.min(maxpage);
    let page = b.page;
    let first = page * capacity;
    let paging = page > 0 || f.offset > 0 || page < maxpage || f.offset + 24 < f.count;
    if b.panes != Panes::List {
        fill(dc, rect(28, 213, split - 40, y - 232), card, 6);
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
        let area = rect(
            35,
            220,
            split - 54,
            y - 246
                - if paging && b.panes == Panes::Chart {
                    42
                } else {
                    0
                },
        );
        b.ring.first = first;
        b.ring.cap = capacity;

        b.ring.progress = b.motion.map_or(1., |start| {
            1. - (1. - (start.elapsed().as_secs_f32() / 0.19).min(1.)).powi(3)
        });
        if !blocks.is_empty() && b.view != View::Map {
            let hover = match b.hover {
                Some(Jump::Tree(pos)) => b.tree.chart_index(pos, f).map(Jump::Child),
                v => v,
            };
            b.ring.draw(dc, area, f, &blocks, hover, b.depth > 0);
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
                rect(55, 249, split - 90, 38),
                "No indexed bytes in this folder",
                muted,
                17,
                false,
            );
        }
    }
    if b.panes != Panes::Chart {
        tree::draw(dc, x, y, split, b);
    } else if paging {
        let split = 28;
        text(
            dc,
            rect(split + 15, y - 62, x - split - 156, 32),
            &format!(
                "{}–{} / {}",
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
                rect(x - 136, y - 62, 40, 32),
                "←",
                Jump::More(false),
                hits,
            );
        }
        if page < maxpage || f.offset + 24 < f.count {
            link(
                dc,
                rect(x - 86, y - 62, 40, 32),
                "→",
                Jump::More(true),
                hits,
            );
        }
    }
}
fn usage_color(frac: f64) -> u32 {
    match frac {
        n if n >= 0.90 => 0xf45360,
        n if n >= 0.75 => 0xff9e43,
        n if n >= 0.50 => 0x509dff,
        _ => 0x36ce88,
    }
}
#[test]
fn drive_colors_follow_capacity() {
    assert_eq!(
        [0.49, 0.50, 0.75, 0.90].map(usage_color),
        [0x36ce88, 0x509dff, 0xff9e43, 0xf45360]
    );
}
fn percent(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}%")).unwrap_or_else(|| "—".into())
}
fn share(value: Option<u64>, total: Option<u64>) -> Option<f64> {
    Some(100. * value? as f64 / total.filter(|v| *v != 0)? as f64)
}
fn heat(v: f64) -> u32 {
    let t = (v / 50.).clamp(0., 1.).sqrt() as f32;
    if t < 0.5 {
        ui::mix(0x39bba6, 0xefb34a, t * 2.)
    } else {
        ui::mix(0xefb34a, 0xf35454, t * 2. - 1.)
    }
}
unsafe fn gradient(dc: HDC, r: RECT, a: u32, b: u32, vertical: bool) {
    let vertex = |x, y, c: u32| TRIVERTEX {
        x,
        y,
        Red: ((c >> 16) as u16) << 8,
        Green: ((c >> 8) as u16) << 8,
        Blue: (c as u16) << 8,
        Alpha: 0,
    };
    let vertices = [vertex(r.left, r.top, a), vertex(r.right, r.bottom, b)];
    let mesh = [0u32, 1];
    GdiGradientFill(
        dc,
        vertices.as_ptr(),
        2,
        mesh.as_ptr().cast(),
        1,
        if vertical {
            GRADIENT_FILL_RECT_V
        } else {
            GRADIENT_FILL_RECT_H
        },
    );
}
unsafe fn trace(dc: HDC, r: RECT, idx: usize, b: &Board, color: u32, bg: u32) {
    let Some((last, _)) = b.samples.last() else {
        return;
    };
    let duration = last.duration_since(b.samples[0].0).as_secs_f64().max(2.);
    let mut pts = Vec::<POINT>::with_capacity(34);
    for (t, values) in &b.samples {
        if let Some(v) = values[idx] {
            pts.push(POINT {
                x: r.right
                    - (last.duration_since(*t).as_secs_f64() / duration * (r.right - r.left) as f64)
                        .round() as i32,
                y: r.bottom - (v.clamp(0., 100.) / 100. * (r.bottom - r.top) as f64).round() as i32,
            });
        } else {
            pts.clear();
        }
    }
    let Some(end) = pts.last().copied() else {
        return;
    };
    let n = pts.len();
    if n > 1 {
        let saved = SaveDC(dc);
        BeginPath(dc);
        MoveToEx(dc, pts[0].x, r.bottom, nil());
        PolylineTo(dc, pts.as_ptr(), n as u32);
        LineTo(dc, end.x, r.bottom);
        CloseFigure(dc);
        EndPath(dc);
        SelectClipPath(dc, RGN_AND);
        gradient(
            dc,
            r,
            ui::mix(bg, color, 0.54),
            ui::mix(bg, color, 0.06),
            true,
        );
        RestoreDC(dc, saved);
        let pen = CreatePen(PS_SOLID, 2, ui::rgb(color));
        let old = SelectObject(dc, pen);
        Polyline(dc, pts.as_ptr(), n as i32);
        SelectObject(dc, old);
        DeleteObject(pen);
    }
    fill(dc, rect(end.x - 3, end.y - 3, 6, 6), color, 6);
}
pub fn capacity(height: i32) -> usize {
    ((height - 356) / 32).max(1) as usize
}
unsafe fn system(dc: HDC, x: i32, y: i32, b: &mut Board) {
    let [_, card, ink, muted, accent, selected, line, _] = colors();
    let s = &b.system;
    let metric = if b.metric == 0 { 2 } else { b.metric };
    let seconds = b
        .samples
        .first()
        .zip(b.samples.last())
        .map_or(0, |(a, z)| z.0.duration_since(a.0).as_secs());
    text(dc, rect(28, 62, 300, 44), "System activity", ink, 25, true);
    text(
        dc,
        rect(x - 254, 66, 226, 36),
        &format!("Live    ·    {seconds}s history    ·    2s samples"),
        muted,
        14,
        false,
    );
    let width = (x - 44) / 4;
    let ram = s.memory.saturating_sub(s.available);
    let amount = |v: Option<u64>| v.map(bytes).unwrap_or_else(|| "—".into());
    let labels = ["CPU", "RAM", "GPU", "VRAM"];
    let values = [
        percent(s.cpu),
        percent(share(Some(ram), Some(s.memory))),
        percent(s.gpu),
        amount(s.dedicated),
    ];
    let details = [
        format!(
            "{} logical processors",
            thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        ),
        format!("{} / {}", bytes(ram), bytes(s.memory)),
        "Busiest engine".into(),
        s.capacity.map_or_else(
            || "Dedicated memory".into(),
            |v| format!("{} dedicated", bytes(v)),
        ),
    ];
    for i in 0..4 {
        let a = 28 + i as i32 * width;
        let tile = rect(a, 114, width - 12, 164);
        let action = Jump::Sort(i + 1);
        b.targets.push((tile, action));
        let bg = if b.hover == Some(action) {
            selected
        } else {
            card
        };
        let color = [accent, 0x28bba6, 0xb18af0, 0xe59b50][i];
        fill(dc, tile, bg, 6);
        if metric == i + 1 {
            fill(dc, rect(a + 2, 114, width - 16, 3), color, 0);
        }
        text(
            dc,
            rect(a + 14, 122, width - 36, 24),
            labels[i],
            muted,
            16,
            true,
        );
        text(
            dc,
            rect(a + 14, 146, width - 36, 36),
            &values[i],
            ink,
            27,
            true,
        );
        text(
            dc,
            rect(a + 14, 182, width - 36, 22),
            &details[i],
            muted,
            14,
            false,
        );
        for dy in [211, 237, 263] {
            fill(dc, rect(a + 14, dy, width - 40, 1), line, 0);
        }
        trace(dc, rect(a + 14, 211, width - 41, 52), i, b, color, bg);
    }
    fill(dc, rect(28, 294, x - 56, y - 312), card, 6);
    text(
        dc,
        rect(46, 303, 250, 32),
        &format!("Processes   {}", b.process_count),
        ink,
        18,
        true,
    );
    let w = ((x - 342) / 4).clamp(102, 134);
    let left = x - 61 - w * 4;
    text(dc, rect(left - 77, 342, 72, 30), "PID", muted, 14, true);
    for (i, label) in labels.iter().enumerate() {
        let head = rect(left + w * i as i32, 342, w - 6, 30);
        let action = Jump::Sort(i + 1);
        b.targets.push((head, action));
        if metric == i + 1 || b.hover == Some(action) {
            fill(dc, head, selected, 4);
        }
        text(
            dc,
            rect(head.left + 10, 342, w - 18, 30),
            &format!("{label} {}", if metric == i + 1 { "↓" } else { "" }),
            if metric == i + 1 { accent } else { muted },
            15,
            true,
        );
    }
    let cap = capacity(y - 48);
    let start = b.first.min(b.matches.saturating_sub(cap));
    let rows = &b.rows[start..(start + cap).min(b.matches)];
    b.icons.retain(rows.iter().map(|r| r.process(s)));
    if rows.is_empty() {
        text(
            dc,
            rect(46, 382, x - 100, 32),
            if s.memory == 0 {
                "Reading system counters…"
            } else {
                "No matching processes"
            },
            muted,
            16,
            false,
        );
    }
    for (i, &entry) in rows.iter().enumerate() {
        let p = entry.process(s);
        let top = 378 + i as i32 * 32;
        let row = rect(37, top, x - 92, 31);
        let group = matches!(entry, ProcessRow::Group(_));
        let cmd = if group {
            Jump::Group(p.pid, p.created)
        } else {
            Jump::Inspect(p.pid, p.created)
        };
        b.targets.push((row, cmd));
        let bg = if b.hover == Some(cmd) || (!group && b.focus == Some((p.pid, p.created))) {
            fill(dc, row, selected, 3);
            selected
        } else {
            card
        };
        let paused = match entry {
            ProcessRow::Group(i) => s.groups[i].members.iter().any(|&j| {
                let p = &s.processes[j];
                b.pauses.contains((p.pid, p.created))
            }),
            _ => b.pauses.contains((p.pid, p.created)),
        };
        let child = matches!(entry, ProcessRow::Member(_));
        let icon_x = if child { 89 } else { 65 };
        let mut name_x = icon_x + 25;
        if paused {
            let color = if ui::THEME.get() == 2 {
                0x995500
            } else {
                0xfac269
            };
            for dx in [0, 6] {
                fill(dc, rect(name_x + dx, top + 10, 4, 12), color, 2);
            }
            name_x += 17;
        }
        if let ProcessRow::Group(index) = entry {
            let open = b.expanded.contains(&(p.pid, p.created));
            ui::icon(
                dc,
                rect(42, top, 21, 31),
                if open { "\u{e70d}" } else { "\u{e76c}" },
                accent,
            );
            let count = format!("({})", s.groups[index].members.len());
            let edge = left - 84;
            let width = (edge - name_x - 44).max(28);
            text(dc, rect(name_x, top, width, 31), &p.name, ink, 15, true);
            text(dc, rect(edge - 42, top, 44, 31), &count, accent, 14, true);
        } else {
            if child {
                fill(dc, rect(73, top, 1, 32), line, 0);
                fill(dc, rect(73, top + 15, 10, 1), line, 0);
            }
            text(
                dc,
                rect(name_x, top, left - name_x - 84, 31),
                &p.name,
                if child { muted } else { ink },
                15,
                false,
            );
            text(
                dc,
                rect(left - 77, top, 74, 31),
                &p.pid.to_string(),
                muted,
                14,
                false,
            );
        }
        b.icons.draw(dc, icon_x, top + 7, p);
        let readings = [
            p.cpu,
            share(p.bytes, Some(s.memory)),
            p.gpu,
            share(p.vram, s.capacity),
        ];
        for (j, value) in [
            percent(p.cpu),
            amount(p.bytes),
            percent(p.gpu),
            amount(p.vram),
        ]
        .iter()
        .enumerate()
        {
            let a = left + w * j as i32;
            if let Some(v) = readings[j].filter(|v| *v > 0.) {
                let load = if j % 2 == 1 { v * 4. } else { v };
                let color = heat(load);
                let opacity = (load / 50.).min(1.).sqrt() as f32;
                gradient(
                    dc,
                    rect(a, top + 1, w - 6, 29),
                    ui::mix(bg, color, 0.09 + opacity * 0.44),
                    ui::mix(bg, color, opacity * 0.10),
                    false,
                );
                fill(
                    dc,
                    rect(a, top + 1, 2, 29),
                    ui::mix(bg, color, 0.22 + opacity * 0.78),
                    0,
                );
            }
            text(
                dc,
                rect(a + 10, top, w - 18, 31),
                value,
                if value == "—" { muted } else { ink },
                15,
                false,
            );
        }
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
    fn app_totals_rank_and_expand_without_counting_members_twice() {
        let sample = |created| {
            let process = |pid, name: &str, bytes| monitor::Process {
                pid,
                created,
                bytes: Some(bytes),
                name: name.into(),
                cpu: None,
                gpu: None,
                vram: None,
            };
            monitor::Sample {
                processes: vec![
                    process(10, "browser.exe", 40),
                    process(25, "helper.exe", 70),
                    process(31, "other.exe", 90),
                ],
                groups: vec![monitor::Group {
                    total: process(10, "Browser", 110),
                    members: vec![0, 1],
                }],
                ..Default::default()
            }
        };
        let mut b = Board::default();
        b.update(sample(1));
        assert_eq!((b.matches, b.process_count), (2, 3));
        assert!(matches!(b.rows[0], ProcessRow::Group(0)));
        b.targets.push((rect(0, 0, 10, 10), Jump::Group(10, 1)));
        b.hit(
            std::path::Path::new("."),
            &mpsc::channel().0,
            POINT { x: 2, y: 2 },
        );
        b.update(sample(1));
        assert_eq!((b.matches, b.process_count), (4, 3));
        assert!(matches!(b.rows[1], ProcessRow::Member(1)));
        b.filter("helper".into());
        assert_eq!((b.matches, b.process_count), (3, 2));
        b.filter("25".into());
        assert_eq!(b.matches, 1);
        assert_eq!(b.rows[0].process(&b.system).pid, 25);
        b.filter(String::new());
        b.update(sample(2));
        assert_eq!(b.matches, 2);
    }
    #[test]
    fn process_ranking_tracks_identity() {
        let mut b = Board::default();
        for (pid, bytes, cpu, gpu) in [(1, 20, 3., 1.), (2, 10, 10., 0.), (3, 2, 1., 70.)] {
            b.system.processes.push(monitor::Process {
                pid,
                created: 1,
                name: String::new(),
                bytes: Some(bytes),
                vram: Some(pid as u64),
                cpu: Some(cpu),
                gpu: Some(gpu),
            });
        }
        for (metric, pid) in [(1, 2), (2, 1), (3, 3), (4, 3)] {
            b.metric = metric;
            b.sort();
            assert_eq!(b.rows[0].process(&b.system).pid, pid);
        }
        b.filter("2".into());
        assert_eq!(b.matches, 1);
        assert_eq!(b.rows[0].process(&b.system).pid, 2);
        b.filter(String::new());
        b.wheel(-120, 1);
        assert_eq!(b.first, 2);
        b.scroll(SB_PAGEUP, 0, 1);
        assert_eq!(b.first, 1);
        let (tx, _) = mpsc::channel();
        b.targets.push((rect(0, 0, 30, 30), Jump::Inspect(3, 1)));
        for expected in [Some((3, 1)), None] {
            b.hit(std::path::Path::new("."), &tx, POINT { x: 1, y: 2 });
            assert_eq!(b.focus, expected);
        }
    }
}

#[test]
fn gradients_and_counters() {
    assert_eq!(share(None, Some(10)), None);
    assert_eq!(share(Some(1), Some(0)), None);
    assert_eq!(share(Some(5), Some(10)), Some(50.));
    assert_ne!(heat(10.), heat(11.));
    assert_eq!(heat(100.), heat(150.));
}

#[test]
fn panels_keep_the_selected_page() {
    let (tx, _) = mpsc::channel();
    let mut b = Board {
        page: 1,
        ..Default::default()
    };
    for pane in [Panes::List, Panes::Chart, Panes::Split] {
        b.targets.push((rect(0, 0, 10, 10), Jump::Layout(pane)));
        b.hit(std::path::Path::new("."), &tx, POINT { x: 1, y: 2 });
        assert_eq!(b.panes, pane);
        assert_eq!(b.page, 1);
    }
}
