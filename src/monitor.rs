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
    pub adapter: String,
    pub processes: Vec<Process>,
    pub all: usize,
}
pub struct Process {
    pub pid: u32,
    pub created: u64,
    pub gpu: Option<f64>,
    pub name: String,
    pub bytes: u64,
    pub cpu: Option<f64>,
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
    adapter: String,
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
            }
            for i in 0..16 {
                let mut device = DISPLAY_DEVICEW {
                    cb: size_of::<DISPLAY_DEVICEW>() as u32,
                    ..Default::default()
                };
                if EnumDisplayDevicesW(std::ptr::null(), i, &mut device, 0) == 0 {
                    break;
                }
                let name = utf(&device.DeviceString);
                if !name.to_lowercase().contains("virtual") && device.StateFlags & 1 != 0 {
                    m.adapter = name;
                    break;
                }
            }
            m
        }
    }
    pub fn sample(&mut self) -> Sample {
        unsafe {
            let mut s = Sample {
                adapter: self.adapter.clone(),
                ..Default::default()
            };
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
            let mut process_gpu = HashMap::<u32, f64>::new();
            if !self.query.is_null() && PdhCollectQueryData(self.query) == 0 {
                let mut engines = HashMap::<String, f64>::new();
                counters(self.gpu, |name, v| {
                    if let Some((prefix, engine)) = name.split_once("_luid_") {
                        if let Some(pid) = prefix
                            .strip_prefix("pid_")
                            .and_then(|v| v.parse::<u32>().ok())
                        {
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
                counters(self.vram, |_, v| *s.dedicated.get_or_insert(0) += v as u64);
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
            while ok != 0 {
                let pid = entry.th32ProcessID;
                s.all += 1;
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
                        let mut cpu = None;
                        if GetProcessTimes(
                            process,
                            &mut creation,
                            &mut exit,
                            &mut kernel,
                            &mut user,
                        ) != 0
                        {
                            let id = (pid, ticks(creation));
                            let t = ticks(kernel) + ticks(user);
                            if let Some(prev) = self.times.get(&id)
                                && duration > 0
                            {
                                cpu = Some(
                                    (100. * t.saturating_sub(*prev) as f64 / duration as f64)
                                        .min(100.),
                                );
                            }
                            next.insert(id, t);
                        }
                        s.processes.push(Process {
                            pid,
                            created: ticks(creation),
                            gpu: process_gpu.get(&pid).copied(),
                            name: utf(&entry.szExeFile),
                            bytes: pm.WorkingSetSize as u64,
                            cpu,
                        });
                    }
                    CloseHandle(process);
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
            self.times = next;
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        println!(
            "{} readable of {} | cpu {:?} | gpu {:?} | dedicated {:?}",
            s.processes.len(),
            s.all,
            s.cpu,
            s.gpu,
            s.dedicated
        );
    }
}
