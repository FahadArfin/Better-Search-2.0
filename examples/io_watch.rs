//! Local process counters only. Pin the process handle so PID reuse cannot mix sessions.
use anyhow::{Result, ensure};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{ProcessStatus::*, Threading::*},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let pid: u32 = args.next().expect("Provide desktop PID").parse()?;
    let duration: u64 = args.next().unwrap_or_else(|| "86400".into()).parse()?;
    let start = SystemTime::now();
    unsafe {
        let process = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        ensure!(!process.is_null(), "Cannot open process");
        println!(
            "unix_s,elapsed_s,read_bytes,write_bytes,reads,writes,working_set,private_bytes,state"
        );
        let mut exited = false;
        loop {
            let now = SystemTime::now();
            let elapsed = now.duration_since(start)?.as_secs();
            let mut io = IO_COUNTERS::default();
            let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
            ensure!(
                GetProcessIoCounters(process, &mut io) != 0,
                "I/O unavailable"
            );
            let ok = K32GetProcessMemoryInfo(
                process,
                (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                size_of_val(&mem) as u32,
            );
            ensure!(ok != 0 || exited, "Memory unavailable");
            let state = if exited {
                "closed"
            } else if elapsed >= duration {
                "complete"
            } else {
                "sampling"
            };
            println!(
                "{},{elapsed},{},{},{},{},{},{},{state}",
                now.duration_since(UNIX_EPOCH)?.as_secs(),
                io.ReadTransferCount,
                io.WriteTransferCount,
                io.ReadOperationCount,
                io.WriteOperationCount,
                mem.WorkingSetSize,
                mem.PrivateUsage
            );
            if exited || elapsed >= duration {
                break;
            }
            match WaitForSingleObject(process, (duration - elapsed).min(60) as u32 * 1000) {
                WAIT_OBJECT_0 => exited = true,
                WAIT_TIMEOUT => (),
                _ => anyhow::bail!("Cannot wait on process"),
            }
        }
        CloseHandle(process);
    }
    Ok(())
}
