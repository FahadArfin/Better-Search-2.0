use super::*;
use std::collections::{BTreeMap, HashMap};
use storage::{BLOCK, Block, Detail, Order, Rows};

const HEIGHT: i32 = 26;
const TOP: i32 = 247;
pub const BAR_TOP: i32 = TOP - 48;
pub fn capacity(height: i32) -> usize {
    ((height - BAR_TOP - 21) / HEIGHT).max(1) as usize
}

// Keep just the expanded branches. A closed million-item folder costs one
// count, and the scrollbar can jump straight to the last visible block.
#[derive(Default)]
struct Branch {
    parent: Option<i64>,
    total: i64,
    count: usize,
    open: BTreeMap<usize, Branch>,
}
#[derive(Clone, Copy)]
struct Slot {
    key: Block,
    index: usize,
    depth: usize,
    expanded: bool,
    total: i64,
}
impl Branch {
    fn groups(&self, out: &mut Vec<(Option<i64>, Vec<i64>)>) {
        if !self.open.is_empty() {
            out.push((
                self.parent,
                self.open.values().filter_map(|v| v.parent).collect(),
            ));
            for child in self.open.values() {
                child.groups(out);
            }
        }
    }
    fn reorder(&mut self, positions: &HashMap<i64, usize>) {
        for mut child in std::mem::take(&mut self.open).into_values() {
            if let Some(index) = child.parent.and_then(|id| positions.get(&id)) {
                child.reorder(positions);
                self.open.insert(*index, child);
            }
        }
    }
    fn len(&self) -> usize {
        self.count + self.open.values().map(Self::len).sum::<usize>()
    }
    fn locate(&self, mut pos: usize, depth: usize) -> Option<Slot> {
        for (&index, branch) in &self.open {
            if index >= pos {
                break;
            }
            let len = branch.len();
            if pos <= index + len {
                return branch.locate(pos - index - 1, depth + 1);
            }
            pos -= len;
        }
        (pos < self.count).then(|| Slot {
            key: Block {
                parent: self.parent,
                start: pos / BLOCK * BLOCK,
            },
            index: pos,
            depth,
            expanded: self.open.contains_key(&pos),
            total: self.total,
        })
    }
    fn find(&mut self, parent: Option<i64>) -> Option<&mut Self> {
        if self.parent == parent {
            Some(self)
        } else {
            self.open.values_mut().find_map(|b| b.find(parent))
        }
    }
}
#[derive(Default)]
pub(super) struct Tree {
    root: Branch,
    first: usize,
    wheel: i32,
    cache: Vec<Rows>,
    pending: bool,
    error: String,
    order: Order,
    ascending: bool,
}
impl Tree {
    pub fn reset(&mut self, parent: Option<i64>, count: usize, total: i64) {
        self.root = Branch {
            parent,
            count,
            total,
            ..Default::default()
        };
        self.first = 0;
        self.wheel = 0;
        self.cache.clear();
        self.pending = false;
        self.error.clear();
    }
    fn detail(&self, slot: Slot) -> Option<(&Rows, &Detail)> {
        let block = self.cache.iter().find(|p| p.key == slot.key)?;
        Some((block, block.details.get(slot.index % BLOCK)?))
    }
    pub(super) fn chart_index(&self, pos: usize, f: &Folder) -> Option<usize> {
        let (_, row) = self.detail(self.root.locate(pos, 0)?)?;
        f.children.iter().position(|v| v.id == row.node.id)
    }
    pub(super) fn toggle(&mut self, pos: usize) -> Option<String> {
        let slot = self.root.locate(pos, 0)?;
        let (block, row) = self.detail(slot)?;
        if !row.node.folder {
            return Some(format!("{}{}", block.path, row.node.name));
        }
        if row.entries == 0 || slot.depth >= 128 {
            return None;
        }
        let next = Branch {
            parent: Some(row.node.id),
            total: row.node.bytes,
            count: row.entries as usize,
            ..Default::default()
        };
        let parent = self.root.find(slot.key.parent)?;
        if slot.expanded {
            parent.open.remove(&slot.index);
        } else {
            parent.open.insert(slot.index, next);
        }
        None
    }
    pub(super) fn sort(
        &mut self,
        order: Order,
        epoch: usize,
        disk: bool,
        db: PathBuf,
        tx: mpsc::Sender<Event>,
    ) {
        self.ascending = if order == self.order {
            !self.ascending
        } else {
            order == Order::Name
        };
        self.order = order;
        self.cache.clear();
        self.error.clear();
        self.first = 0;
        let mut groups = Vec::new();
        self.root.groups(&mut groups);
        self.pending = !groups.is_empty();
        if self.pending {
            let desc = !self.ascending;
            let hwnd = unsafe { GetParent(ui::LIST.get()) } as usize;
            thread::spawn(move || {
                let result = storage::tree_positions(&db, groups, disk, order, desc)
                    .map_err(|e| e.to_string());
                if tx.send(Event::Reorder(epoch, result)).is_ok() {
                    unsafe {
                        PostMessageW(hwnd as HWND, WM_TIMER, 1, 0);
                    }
                }
            });
        }
    }
    fn scroll(&mut self, cmd: i32, track: usize, cap: usize) {
        let end = self.root.len().saturating_sub(cap);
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
    fn needed(&self, cap: usize) -> Vec<Block> {
        let mut keys = Vec::new();
        for i in self.first..self.first + cap {
            let Some(slot) = self.root.locate(i, 0) else {
                break;
            };
            if !keys.contains(&slot.key) {
                keys.push(slot.key);
            }
        }
        keys
    }
}

impl Board {
    pub fn browsing_tree(&self) -> bool {
        self.panes != Panes::Chart && (self.tree.first > 0 || !self.tree.root.open.is_empty())
    }
    pub fn tree_scroll(&mut self, cmd: i32, track: usize, cap: usize) {
        self.tree.scroll(cmd, track, cap);
        self.hover = None;
    }
    pub fn tree_wheel(&mut self, delta: i32, cap: usize) {
        self.tree.wheel += delta;
        let pos = self
            .tree
            .first
            .saturating_add_signed(-(self.tree.wheel / 120 * 3) as isize);
        self.tree.wheel %= 120;
        self.tree_scroll(SB_THUMBPOSITION, pos, cap);
    }
    pub fn tree_update(
        &mut self,
        h: HWND,
        cap: usize,
        db: &std::path::Path,
        tx: &mpsc::Sender<Event>,
    ) -> Option<SCROLLINFO> {
        if self.panes == Panes::Chart || self.folder.roots.is_empty() || !self.error.is_empty() {
            return None;
        }
        let tree = &mut self.tree;
        let len = tree.root.len();
        tree.first = tree.first.min(len.saturating_sub(cap));
        if !self.loading && !tree.pending && tree.error.is_empty() {
            let keys = tree.needed(cap);
            if tree.cache.len() > 12 {
                tree.cache.retain(|p| keys.contains(&p.key));
            }
            let missing: Vec<_> = keys
                .into_iter()
                .filter(|key| !tree.cache.iter().any(|p| p.key == *key))
                .collect();
            if !missing.is_empty() {
                tree.pending = true;
                let (path, send, hwnd, epoch, disk, order, desc) = (
                    db.to_owned(),
                    tx.clone(),
                    h as usize,
                    self.epoch,
                    !self.logical,
                    tree.order,
                    !tree.ascending,
                );
                thread::spawn(move || {
                    let rows = storage::tree_rows(&path, &missing, disk, order, desc)
                        .map_err(|e| e.to_string());
                    if send.send(Event::Tree(epoch, rows)).is_ok() {
                        unsafe {
                            PostMessageW(hwnd as HWND, WM_TIMER, 1, 0);
                        }
                    }
                });
            }
        }
        (len > cap).then_some(SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMax: len.saturating_sub(1) as i32,
            nPage: cap as u32,
            nPos: tree.first as i32,
            ..Default::default()
        })
    }
    pub fn reorder(&mut self, epoch: usize, result: Result<HashMap<i64, usize>, String>) {
        if self.epoch == epoch {
            self.tree.pending = false;
            match result {
                Ok(positions) => self.tree.root.reorder(&positions),
                Err(e) => self.tree.error = e,
            }
        }
    }
    pub fn tree_finish(&mut self, epoch: usize, result: Result<Vec<Rows>, String>) {
        if epoch != self.epoch {
            return;
        }
        self.tree.pending = false;
        match result {
            Ok(rows) => self.tree.cache.extend(rows),
            Err(e) => self.tree.error = e,
        }
    }
}

pub(super) unsafe fn draw(dc: HDC, x: i32, y: i32, left: i32, b: &mut Board) {
    let [_, panel, fg, muted, accent, selected, line, _] = colors();
    let tree = &b.tree;
    let cap = capacity(y - 48);
    let right = x - 28;
    let w = right - left;
    let end = right - if tree.root.len() > cap { 20 } else { 5 };
    fill(dc, rect(left, TOP - 34, w, y - TOP + 15), panel, 6);
    let detailed = w >= 570;
    let modified = w >= 710;
    let items = w >= 825;
    let mut edge = end;
    let mut col = |width, show| {
        if show {
            edge -= width;
        }
        edge
    };
    let date_x = col(105, modified);
    let dirs_x = col(77, detailed);
    let files_x = col(77, detailed);
    let items_x = col(88, items);
    let size_x = col(if detailed { 100 } else { 83 }, true);
    let share_x = col(
        if w >= 850 {
            152
        } else if w >= 690 {
            108
        } else {
            63
        },
        w >= 360,
    );
    let recursive = tree.cache.first().is_none_or(|r| r.recursive);
    let mut header = |a: i32, z: i32, title: &str, order: Option<Order>| {
        if z <= a {
            return;
        }
        let current = order == Some(tree.order);
        let title = if current {
            format!(
                "{} {}",
                title,
                if tree.ascending {
                    "\u{2191}"
                } else {
                    "\u{2193}"
                }
            )
        } else {
            title.to_string()
        };
        let r = rect(a, TOP - 34, z - a, 32);
        if let Some(order) = order {
            let action = Jump::TreeSort(order);
            b.targets.push((r, action));
            if b.hover == Some(action) {
                fill(dc, r, selected, 4);
            }
        }
        text(
            dc,
            rect(a + 4, TOP - 34, z - a - 5, 32),
            &title,
            if current { accent } else { muted },
            13,
            true,
        );
    };
    header(left + 6, share_x, "Name", Some(Order::Name));
    header(share_x, size_x, "Share", None);
    header(size_x, items_x, "Size", Some(Order::Size));
    header(
        items_x,
        files_x,
        if recursive { "Items" } else { "Items here" },
        None,
    );
    header(
        files_x,
        dirs_x,
        if recursive { "Files" } else { "Files here" },
        None,
    );
    header(
        dirs_x,
        date_x,
        if recursive { "Folders" } else { "Dirs here" },
        None,
    );
    header(date_x, end, "Modified", Some(Order::Modified));
    fill(dc, rect(left + 5, TOP - 3, w - 10, 1), line, 0);
    if !tree.error.is_empty() || tree.root.count == 0 {
        text(
            dc,
            rect(left + 12, TOP, w - 24, HEIGHT),
            if tree.error.is_empty() {
                "Empty folder"
            } else {
                &tree.error
            },
            muted,
            14,
            false,
        );
        return;
    }
    for n in 0..cap {
        let pos = tree.first + n;
        let Some(slot) = tree.root.locate(pos, 0) else {
            break;
        };
        let top = TOP + n as i32 * HEIGHT;
        let r = rect(left + 4, top, end - left - 4, HEIGHT);
        let Some((_, row)) = tree.detail(slot) else {
            if tree.pending {
                fill(dc, rect(left + 15, top + 10, (w / 4).min(130), 6), line, 5);
            }
            continue;
        };
        let node = &row.node;
        let action = Jump::Tree(pos);
        let chart = b.folder.children.iter().position(|v| v.id == node.id);
        let active =
            b.hover == Some(action) || chart.is_some_and(|i| b.hover == Some(Jump::Child(i)));
        let bg = if active {
            selected
        } else if n % 2 == 1 {
            ui::mix(panel, fg, 0.025)
        } else {
            panel
        };
        fill(dc, r, bg, 0);
        let indent = (slot.depth as i32 * 16).min((share_x - left - 126).max(0));
        let a = left + 9 + indent;
        for step in (0..indent).step_by(16) {
            fill(dc, rect(left + 16 + step, top, 1, HEIGHT), line, 0);
        }
        if indent > 0 {
            fill(dc, rect(a - 9, top + 13, 8, 1), line, 0);
        }
        if node.folder && row.entries > 0 {
            let symbol = if slot.expanded {
                "\u{e70d}"
            } else {
                "\u{e76c}"
            };
            ui::icon(
                dc,
                rect(a, top, 20, HEIGHT),
                symbol,
                if active { fg } else { accent },
            );
        }
        if node.id < 0 {
            ui::icon(dc, rect(a + 21, top, 21, HEIGHT), "\u{eda2}", accent);
        } else if node.folder {
            fill(dc, rect(a + 22, top + 6, 8, 6), 0xda9834, 3);
            fill(dc, rect(a + 22, top + 8, 17, 12), 0xe7a13c, 3);
            fill(
                dc,
                rect(a + 22, top + 10, 17, 10),
                if slot.expanded { 0xffda82 } else { 0xf2bb59 },
                3,
            );
        } else {
            icons::file(dc, a + 20, top + 3, &node.name, false);
        }
        text(
            dc,
            rect(a + 45, top, share_x - a - 50, HEIGHT),
            &node.name,
            fg,
            14,
            slot.expanded,
        );
        let frac = (node.bytes as f64 / slot.total.max(1) as f64).clamp(0., 1.);
        let tint = ring::color(chart.unwrap_or(slot.index) % 10);
        let bar = size_x - share_x - 63;
        if bar > 12 {
            fill(dc, rect(share_x + 4, top + 9, bar, 8), line, 6);
            let filled = (bar as f64 * frac).round() as i32;
            if filled > 0 {
                gradient(
                    dc,
                    rect(share_x + 4, top + 9, filled, 7),
                    ui::mix(tint, bg, 0.35),
                    tint,
                    false,
                );
            }
        }
        if share_x == size_x && frac > 0. {
            let width = ((end - size_x - 7) as f64 * frac).round() as i32;
            fill(
                dc,
                rect(size_x + 4, top + HEIGHT - 3, width.max(1), 2),
                tint,
                0,
            );
        }
        if share_x < size_x {
            let label = if frac > 0. && frac < 0.001 {
                "<0.1%".into()
            } else {
                format!("{:.1}%", frac * 100.)
            };
            text(
                dc,
                rect(size_x - 53, top, 52, HEIGHT),
                &label,
                muted,
                13,
                false,
            );
        }
        text(
            dc,
            rect(size_x + 4, top, items_x - size_x - 5, HEIGHT),
            &size(node.bytes),
            fg,
            13,
            true,
        );
        if node.folder && detailed {
            for (a, z, value) in [
                (items_x, files_x, row.files + row.folders),
                (files_x, dirs_x, row.files),
                (dirs_x, date_x, row.folders),
            ] {
                if z > a {
                    text(
                        dc,
                        rect(a + 4, top, z - a - 5, HEIGHT),
                        &value.to_string(),
                        muted,
                        13,
                        false,
                    );
                }
            }
        }
        if modified && row.modified > 0 {
            text(
                dc,
                rect(date_x + 4, top, 100, HEIGHT),
                &ui::date(row.modified),
                muted,
                13,
                false,
            );
        }
        if !node.folder || row.entries > 0 {
            b.targets.push((r, action));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn branch(id: i64, count: usize) -> Branch {
        Branch {
            parent: Some(id),
            count,
            ..Default::default()
        }
    }
    #[test]
    fn nested_positions_survive_reordering_and_collapse() {
        let mut root = branch(-1, 5);
        let mut a = branch(1, 2);
        a.open.insert(0, branch(2, 4));
        root.open.insert(1, a);
        root.open.insert(3, branch(3, 1));
        assert_eq!(root.len(), 12);
        assert_eq!(root.locate(6, 0).unwrap().key.parent, Some(2));
        assert_eq!(root.locate(10, 0).unwrap().key.parent, Some(3));
        assert!(root.locate(12, 0).is_none());
        root.reorder(&HashMap::from([(1, 4), (2, 1), (3, 0)]));
        assert_eq!(root.locate(1, 0).unwrap().key.parent, Some(3));
        assert_eq!(root.locate(11, 0).unwrap().key.parent, Some(2));
        root.open.remove(&4);
        assert_eq!(root.len(), 6);
        assert_eq!(root.locate(5, 0).unwrap().index, 4);
    }
    #[test]
    fn deep_scroll_only_requests_visible_blocks() {
        let mut tree = Tree::default();
        tree.reset(Some(42), 1_000_000, 0);
        tree.scroll(SB_BOTTOM, 0, 22);
        assert_eq!(tree.first, 999_978);
        assert_eq!(
            tree.needed(22),
            vec![Block {
                parent: Some(42),
                start: 999_936
            }]
        );
        tree.scroll(SB_THUMBTRACK, 63, 22);
        assert_eq!(tree.needed(22).len(), 2);
        tree.scroll(SB_TOP, 0, 22);
        assert_eq!(tree.first, 0);
    }
}
