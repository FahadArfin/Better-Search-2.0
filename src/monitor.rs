use super::*;
use std::collections::HashMap;
use windows_sys::Win32::System::{
    Diagnostics::ToolHelp::*, Performance::*, ProcessStatus::*, SystemInformation::*, Threading::*,
};

#[derive(Default)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub memory: u64,
    pub available: u64,
    pub gpu: Option<f64>,
    pub dedicated: Option<u64>,
    pub capacity: Option<u64>,
    pub processes: Vec<Process>,
    pub groups: Vec<Group>,
    pub all: usize,
}
pub struct Process {
    pub pid: u32,
    pub created: u64,
    pub gpu: Option<f64>,
    pub name: String,
    pub bytes: Option<u64>,
    pub vram: Option<u64>,
    pub cpu: Option<f64>,
}

// Resolve ownership within one snapshot. Never follow an inaccessible parent,
// a reused PID, or an arbitrary launcher such as Explorer into another app.
#[derive(Default)]
struct Image {
    parent: u32,
    path: String,
}
impl Image {
    fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or_default()
    }
    fn host(&self) -> bool {
        self.path.is_empty()
            || self.path.contains("\\windows\\")
            || matches!(
                self.name(),
                "node.exe"
                    | "python.exe"
                    | "pythonw.exe"
                    | "java.exe"
                    | "javaw.exe"
                    | "dotnet.exe"
                    | "pwsh.exe"
                    | "msedgewebview2.exe"
                    | "electron.exe"
            )
    }
    fn owns(&self, child: &Self) -> bool {
        if self.path.is_empty() || child.path.is_empty() {
            return false;
        }
        if self.name() == "msedgewebview2.exe" && child.name() == self.name() {
            return self.path == child.path;
        }
        if self.host() {
            return false;
        }
        if self.path == child.path || child.name() == "msedgewebview2.exe" {
            return true;
        }
        let Some((dir, _)) = self.path.rsplit_once('\\') else {
            return false;
        };
        let Some(relative) = child
            .path
            .strip_prefix(dir)
            .and_then(|v| v.strip_prefix('\\'))
        else {
            return false;
        };
        relative.starts_with("resources\\")
            || dir.contains("\\program files\\windowsapps\\")
            || (dir.split('\\').count() >= 3
                && (dir.contains("\\program files\\")
                    || dir.contains("\\program files (x86)\\")
                    || dir.contains("\\appdata\\local\\programs\\")))
    }
}

pub struct Group {
    pub total: Process,
    pub members: Vec<usize>,
}
fn sum<T: std::iter::Sum>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let mut known = values.flatten().peekable();
    known.peek()?;
    Some(known.sum())
}

impl Sample {
    fn group(&mut self, images: &[Image], engines: &HashMap<u32, Vec<(String, f64)>>) {
        let rows = &self.processes;
        let by_pid: HashMap<_, _> = rows.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let mut roots = HashMap::<&str, usize>::new();
        let mut buckets = HashMap::<usize, Vec<usize>>::new();
        for i in 0..rows.len() {
            let mut root = i;
            for _ in 0..rows.len() {
                let Some(&parent) = by_pid.get(&images[root].parent) else {
                    break;
                };
                let p = &rows[parent];
                if parent == root
                    || p.created == 0
                    || p.created > rows[root].created
                    || !images[parent].owns(&images[root])
                {
                    break;
                }
                root = parent;
            }
            let image = &images[root];
            let bucket = if image.host() {
                root
            } else {
                let leader = roots.entry(&image.path).or_insert(root);
                if rows[root].created < rows[*leader].created {
                    let prior = buckets.remove(leader).unwrap_or_default();
                    *leader = root;
                    buckets.insert(root, prior);
                }
                *leader
            };
            buckets.entry(bucket).or_default().push(i);
        }
        for (root, members) in buckets {
            if members.len() < 2 {
                continue;
            }
            let p = &rows[root];
            let image = &images[root];
            let name = if image.path.contains("\\windowsapps\\openai.codex_") {
                "Codex"
            } else if image.name() == "msedge.exe" {
                "Microsoft Edge"
            } else {
                p.name.strip_suffix(".exe").unwrap_or(&p.name)
            };
            let mut loads = HashMap::<&str, f64>::new();
            for &i in &members {
                if let Some(active) = engines.get(&rows[i].pid) {
                    for (engine, load) in active {
                        *loads.entry(engine).or_default() += load;
                    }
                }
            }
            // Combine matching engines before choosing the busiest one.
            let gpu = members
                .iter()
                .any(|&i| rows[i].gpu.is_some())
                .then(|| loads.into_values().fold(0., f64::max).min(100.));
            let total = Process {
                pid: p.pid,
                created: p.created,
                name: name.to_owned(),
                gpu,
                cpu: sum(members.iter().map(|&i| rows[i].cpu)).map(|v| v.min(100.)),
                bytes: sum(members.iter().map(|&i| rows[i].bytes)),
                vram: sum(members.iter().map(|&i| rows[i].vram)),
            };
            self.groups.push(Group { total, members });
        }
    }
}

fn ticks(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) + f.dwLowDateTime as u64
}
fn utf(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|v| *v == 0).unwrap_or(s.len())])
}

#[derive(Default)]
pub struct Monitor {
    query: PDH_HQUERY,
    gpu: PDH_HCOUNTER,
    vram: PDH_HCOUNTER,
    previous: Option<(u64, u64)>,
    times: HashMap<(u32, u64), u64>,
    adapters: HashMap<String, u64>,
    process_memory: PDH_HCOUNTER,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}
unsafe fn counters(counter: PDH_HCOUNTER, mut report: impl FnMut(String, f64)) {
    if counter.is_null() {
        return;
    }
    let mut bytes = 0;
    let mut count = 0;
    PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, nil());
    if bytes == 0 || bytes > 8 * 1024 * 1024 {
        return;
    }
    let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
    let ptr = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, ptr) != 0 {
        return;
    }
    if count as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() > buf.len() * 8 {
        return;
    }
    for row in std::slice::from_raw_parts(ptr, count as usize) {
        if row.FmtValue.CStatus > 1 || row.szName.is_null() {
            continue;
        }
        let start = row.szName as usize;
        let end = buf.as_ptr() as usize + buf.len() * 8;
        if start < buf.as_ptr() as usize || start >= end || !start.is_multiple_of(2) {
            continue;
        }
        let name = utf(std::slice::from_raw_parts(
            row.szName,
            ((end - start) / 2).min(512),
        ));
        let v = row.FmtValue.Anonymous.doubleValue;
        if v.is_finite() {
            report(name, v)
        }
    }
}
fn adapters() -> HashMap<String, u64> {
    use windows::Win32::Graphics::Dxgi::*;
    let mut map = HashMap::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return map;
        };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            if let Ok(desc) = adapter.GetDesc1()
                && desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
            {
                let id = format!(
                    "luid_0x{:08x}_0x{:08x}",
                    desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart
                );
                map.insert(id, desc.DedicatedVideoMemory as u64);
            }
        }
    }
    map
}
// A display driver can expose extra DXGI adapters for a single card.
// Match only adapters that supplied a dedicated-memory counter this sample.
fn reported_capacity(adapters: &HashMap<String, u64>, names: &[String]) -> Option<u64> {
    let total = adapters
        .iter()
        .filter(|(key, _)| {
            names.iter().any(|name| {
                name.split_once("_phys_")
                    .is_some_and(|(id, _)| id.eq_ignore_ascii_case(key))
            })
        })
        .map(|(_, v)| *v)
        .sum::<u64>();
    (total != 0).then_some(total)
}
impl Monitor {
    pub fn new() -> Self {
        unsafe {
            let mut m = Self::default();
            if PdhOpenQueryW(std::ptr::null(), 0, &mut m.query) == 0 {
                PdhAddEnglishCounterW(
                    m.query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut m.gpu,
                );
                PdhAddEnglishCounterW(
                    m.query,
                    w!("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                    0,
                    &mut m.vram,
                );
                PdhAddEnglishCounterW(
                    m.query,
                    w!("\\GPU Process Memory(*)\\Dedicated Usage"),
                    0,
                    &mut m.process_memory,
                );
            }
            m.adapters = adapters();
            m
        }
    }
    pub fn sample(&mut self) -> Sample {
        unsafe {
            let mut s = Sample::default();
            let mut mem = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut mem) != 0 {
                s.memory = mem.ullTotalPhys;
                s.available = mem.ullAvailPhys;
            }
            let (mut idle, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            let mut duration = 0;
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                let total = ticks(kernel) + ticks(user);
                if let Some((prev, rest)) = self.previous.replace((total, ticks(idle))) {
                    duration = total.saturating_sub(prev);
                    if duration > 0 {
                        s.cpu = Some(
                            (100.
                                - 100. * ticks(idle).saturating_sub(rest) as f64 / duration as f64)
                                .clamp(0., 100.),
                        );
                    }
                }
            }
            let mut process_memory = HashMap::<u32, u64>::new();
            let mut activity = HashMap::<u32, Vec<(String, f64)>>::new();
            let mut process_gpu = HashMap::<u32, f64>::new();
            if !self.query.is_null() && PdhCollectQueryData(self.query) == 0 {
                let mut engines = HashMap::<String, f64>::new();
                counters(self.gpu, |name, v| {
                    if let Some((prefix, engine)) = name.split_once("_luid_") {
                        if let Some(pid) = prefix
                            .strip_prefix("pid_")
                            .and_then(|v| v.parse::<u32>().ok())
                        {
                            if v > 0. {
                                activity
                                    .entry(pid)
                                    .or_default()
                                    .push((engine.to_owned(), v));
                            }
                            let peak = process_gpu.entry(pid).or_default();
                            *peak = peak.max(v.clamp(0., 100.));
                        }
                        *engines.entry(engine.into()).or_default() += v;
                    }
                });
                s.gpu = engines
                    .into_values()
                    .reduce(f64::max)
                    .map(|x| x.clamp(0., 100.));
                counters(self.process_memory, |name, v| {
                    if let Some(pid) = name
                        .strip_prefix("pid_")
                        .and_then(|s| s.split_once("_luid_"))
                        .and_then(|(pid, _)| pid.parse::<u32>().ok())
                    {
                        *process_memory.entry(pid).or_default() += v as u64;
                    }
                });
                let mut names = Vec::new();
                counters(self.vram, |name, v| {
                    names.push(name);
                    *s.dedicated.get_or_insert(0) += v as u64;
                });
                s.capacity = reported_capacity(&self.adapters, &names);
            }
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return s;
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut entry);
            let mut next = HashMap::new();
            let mut images = Vec::new();
            let mut path = [0u16; 1024];
            while ok != 0 {
                let pid = entry.th32ProcessID;
                s.all += 1;
                let mut row = Process {
                    pid,
                    created: 0,
                    name: utf(&entry.szExeFile),
                    bytes: None,
                    cpu: None,
                    gpu: process_gpu.get(&pid).copied(),
                    vram: process_memory.get(&pid).copied(),
                };
                let mut image = Image {
                    parent: entry.th32ParentProcessID,
                    ..Default::default()
                };
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !process.is_null() {
                    let mut pm = PROCESS_MEMORY_COUNTERS::default();
                    let (mut creation, mut exit, mut kernel, mut user) = (
                        FILETIME::default(),
                        FILETIME::default(),
                        FILETIME::default(),
                        FILETIME::default(),
                    );
                    if K32GetProcessMemoryInfo(
                        process,
                        &mut pm,
                        size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ) != 0
                    {
                        row.bytes = Some(pm.WorkingSetSize as u64);
                    }
                    if GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user)
                        != 0
                    {
                        let mut len = path.len() as u32;
                        if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0
                        {
                            image.path =
                                String::from_utf16_lossy(&path[..len as usize]).to_lowercase();
                        }
                        let id = (pid, ticks(creation));
                        let t = ticks(kernel) + ticks(user);
                        if let Some(prev) = self.times.get(&id)
                            && duration > 0
                        {
                            row.cpu = Some(
                                (100. * t.saturating_sub(*prev) as f64 / duration as f64).min(100.),
                            );
                        }
                        next.insert(id, t);
                    }
                    row.created = ticks(creation);
                    CloseHandle(process);
                }
                images.push(image);
                s.processes.push(row);
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
            self.times = next;
            s.group(&images, &activity);
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn match_capacity_once_per_reporting_adapter() {
        let adapters = HashMap::from([("luid_a".into(), 16), ("luid_b".into(), 16)]);
        let mut counters = vec!["luid_A_phys_0".into(), "luid_a_phys_1".into()];
        assert_eq!(reported_capacity(&adapters, &counters), Some(16));
        counters.push("luid_b_phys_0".into());
        assert_eq!(reported_capacity(&adapters, &counters), Some(32));
        assert_eq!(reported_capacity(&adapters, &[]), None);
    }

    fn fixture(rows: &[(u32, u32, u64, &str)]) -> (Sample, Vec<Image>) {
        let mut sample = Sample::default();
        let mut images = Vec::new();
        for &(pid, parent, created, path) in rows {
            let image = Image {
                parent,
                path: path.to_lowercase(),
            };
            sample.processes.push(Process {
                pid,
                created,
                name: image.name().into(),
                cpu: Some(pid as f64),
                bytes: Some(100),
                vram: None,
                gpu: None,
            });
            images.push(image);
        }
        (sample, images)
    }
    #[test]
    fn sum_only_related_helpers_and_combine_gpu_by_engine() {
        let (mut s, images) = fixture(&[
            (2, 1, 2, r"c:\apps\app.exe"),
            (1, 0, 1, r"c:\apps\app.exe"),
            (3, 2, 3, r"c:\apps\resources\worker.exe"),
            (4, 1, 4, r"d:\apps\app.exe"),
            (5, 1, 5, r"c:\apps\other.exe"),
        ]);
        s.processes[0].gpu = Some(50.);
        s.processes[1].gpu = Some(40.);
        s.processes[2].cpu = None;
        s.processes[2].vram = Some(5);
        s.group(
            &images,
            &HashMap::from([
                (2, vec![("3d".into(), 50.)]),
                (1, vec![("3d".into(), 15.), ("copy".into(), 40.)]),
            ]),
        );
        assert_eq!(s.groups.len(), 1);
        let g = &s.groups[0];
        assert_eq!(g.members, vec![0, 1, 2]);
        assert_eq!(g.total.pid, 1);
        assert_eq!(g.total.cpu, Some(3.));
        assert_eq!(g.total.bytes, Some(300));
        assert_eq!(g.total.gpu, Some(65.));
        assert_eq!(g.total.vram, Some(5));
    }
    #[test]
    fn separate_hosts_reused_pids_and_inaccessible_processes() {
        let (mut s, images) = fixture(&[
            (1, 0, 300, r"c:\apps\first.exe"),
            (2, 1, 100, r"c:\apps\resources\old.exe"),
            (3, 1, 310, r"c:\edge\msedgewebview2.exe"),
            (4, 3, 311, r"c:\edge\msedgewebview2.exe"),
            (5, 0, 1, r"c:\apps\second.exe"),
            (6, 5, 30, r"c:\edge\msedgewebview2.exe"),
            (7, 0, 0, ""),
            (8, 0, 0, ""),
            (9, 0, 1, r"c:\windows\system32\svchost.exe"),
            (10, 0, 1, r"c:\windows\system32\svchost.exe"),
        ]);
        s.group(&images, &HashMap::new());
        s.groups.sort_by_key(|g| g.total.pid);
        assert_eq!(s.groups.len(), 2);
        assert_eq!(s.groups[0].members, vec![0, 2, 3]);
        assert_eq!(s.groups[1].members, vec![4, 5]);
        assert_eq!(s.groups[0].total.gpu, None);
        assert_eq!(s.groups[1].total.vram, None);
    }

    #[test]
    fn native_sample() {
        let mut m = Monitor::new();
        let _ = m.sample();
        thread::sleep(Duration::from_millis(1100));
        let s = m.sample();
        assert!(
            s.memory >= s.available
                && s.memory > 0
                && s.cpu.is_some()
                && s.processes.iter().any(|p| p.pid == std::process::id())
        );
        assert_eq!(s.processes.len(), s.all);
        let mut seen = std::collections::HashSet::new();
        for g in &s.groups {
            let mut bytes = 0;
            let mut vram = 0;
            for &i in &g.members {
                assert!(seen.insert(i));
                bytes += s.processes[i].bytes.unwrap_or(0);
                vram += s.processes[i].vram.unwrap_or(0);
            }
            assert_eq!(g.total.bytes.unwrap_or(0), bytes);
            assert_eq!(g.total.vram.unwrap_or(0), vram);
        }
        println!(
            "{} groups containing {} distinct processes",
            s.groups.len(),
            seen.len()
        );
        println!(
            "capacity {:?}, processes reporting VRAM {}",
            s.capacity,
            s.processes.iter().filter(|p| p.vram.is_some()).count()
        );
        println!(
            "{} listed of {} | cpu {:?} | gpu {:?} | dedicated {:?}",
            s.processes.len(),
            s.all,
            s.cpu,
            s.gpu,
            s.dedicated
        );
    }
}
