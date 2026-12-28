use super::*;

// LBS_NODATA stores only a virtual row count. Keep three neighboring
// batches so a direction change doesn't immediately repeat a disk query.
#[derive(Default)]
pub struct Results {
    batches: Vec<(usize, Vec<Hit>)>,
    pub count: usize,
}
impl Results {
    pub fn invalidate_tail(&mut self) {
        self.batches.retain(|(base, _)| *base == 0);
        self.count = self.count.min(PAGE + 1);
    }
    pub fn get(&self, index: usize) -> Option<&Hit> {
        self.batches
            .iter()
            .find(|(base, _)| *base == index / PAGE * PAGE)?
            .1
            .get(index % PAGE)
    }
    pub fn needed(&self, top: usize, visible: usize) -> Option<usize> {
        if top >= self.count {
            return None;
        }
        let end = (top + visible + 16).min(self.count);
        (top / PAGE..end.div_ceil(PAGE))
            .map(|i| i * PAGE)
            .find(|&i| self.get(i).is_none())
    }
    pub fn insert(&mut self, base: usize, mut rows: Vec<Hit>, top: usize) {
        let end = base + rows.len();
        if rows.len() <= PAGE {
            self.count = end;
            self.batches.retain(|(i, _)| *i < end);
        } else {
            self.count = self.count.max(end);
        }
        rows.truncate(PAGE);
        self.batches.retain(|(i, _)| *i != base);
        if !rows.is_empty() {
            self.batches.push((base, rows));
        }
        while self.batches.len() > 3 {
            let far = self
                .batches
                .iter()
                .enumerate()
                .max_by_key(|(_, (start, _))| start.abs_diff(top))
                .unwrap()
                .0;
            self.batches.swap_remove(far);
        }
    }
}
#[test]
fn scroll_and_reload() {
    let mut r = Results::default();
    let batch = |n| {
        (0..n)
            .map(|i| Hit {
                path: i.to_string(),
                bytes: 0,
                modified: 0,
                folder: false,
            })
            .collect()
    };
    assert_eq!(r.needed(0, 20), None);
    for i in 0..10 {
        let start = i * PAGE;
        r.insert(start, batch(PAGE + 1), start);
        assert!(r.batches.len() <= 3);
        assert_eq!(r.needed(start, 20), None);
        assert_eq!(r.needed(start + PAGE - 25, 20), Some(start + PAGE));
    }
    assert!(r.get(0).is_none());
    assert_eq!(r.needed(0, 20), Some(0));
    r.insert(0, batch(PAGE + 1), 0);
    assert_eq!(r.count, 10 * PAGE + 1);
    assert_eq!(r.get(4).unwrap().path, "4");
    r.insert(10 * PAGE, batch(3), 10 * PAGE);
    assert_eq!(r.needed(10 * PAGE, 20), None);
}
