use anyhow::{Result, bail};
use better_search::*;
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("mft") {
        let start = std::time::Instant::now();
        let res = run();
        let message = match &res {
            Ok(()) => format!("complete {:?}", start.elapsed()),
            Err(e) => format!("{e:?}"),
        };
        let _ = std::fs::write(database()?.with_file_name("last-build.log"), message);
        res
    } else {
        run()
    }
}
fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let db = database()?;
    let start = std::time::Instant::now();
    match args.next().as_deref() {
        Some("mft") => {
            println!(
                "{} MFT records",
                build_mft(&db, &args.map(std::path::PathBuf::from).collect::<Vec<_>>())?
            );
        }
        Some("index") => {
            let roots = args
                .map(std::path::absolute)
                .collect::<std::io::Result<Vec<_>>>()?;
            println!(
                "{:?}",
                build(&db, &roots, |s| {
                    if s.entries % 65536 == 0 {
                        eprintln!("{}", s.entries)
                    }
                    true
                })?
            );
        }
        Some("duplicates") => {
            let path = args
                .next()
                .ok_or_else(|| anyhow::anyhow!("Provide a file"))?;
            for h in duplicates(&db, &std::path::absolute(path)?, 0, None)?
                .iter()
                .take(PAGE)
            {
                println!("{}", h.path);
            }
        }
        Some("cache") => {
            let n = args.next().unwrap_or_default().parse::<i64>()?;
            anyhow::ensure!((1..=32).contains(&n), "Use 1–32 MiB");
            save_lines(&db, "cache", &[n.to_string()])?;
        }
        Some("compress") => {
            let v = args.next().unwrap_or_default();
            anyhow::ensure!(matches!(v.as_str(), "on" | "off"), "Use on or off");
            compress(&db, v == "on")?;
            save_lines(&db, "compression", &[v])?;
        }
        Some("exclude") => {
            let path = std::path::absolute(
                args.next()
                    .ok_or_else(|| anyhow::anyhow!("Provide a directory"))?,
            )?;
            println!(
                "Excluded: {}. Rebuild the index.",
                toggle(&db, "exclude", &path.to_string_lossy())?
            );
        }
        Some("find") => {
            for p in search(&db, &args.collect::<Vec<_>>().join(" "), 0)?
                .iter()
                .take(PAGE)
            {
                println!("{p}")
            }
        }
        Some("optimize") => optimize(&db)?,
        Some("bench") => bench(&db)?,
        Some("sync") => println!("{} directories refreshed", sync(&db)?),
        Some("status") => println!("{:?}", stats(&db)?),
        _ => bail!(
            "Use bs index C:\\ E:\\ | bs find TEXT | bs status | bs sync | bs bench | bs optimize"
        ),
    }
    eprintln!("{:?}", start.elapsed());
    Ok(())
}
fn bench(db: &std::path::Path) -> Result<()> {
    println!("{:?} / {} bytes", stats(db)?, db.metadata()?.len());
    println!("query  page  first_ms  median_ms  p95_ms");
    for q in [
        "kernel32",
        "cargo.toml",
        "readme",
        "main.rs",
        "invoice",
        "better-search",
        "report ext:pdf",
        "type:image",
        "type:code",
        "sort:new",
        "sort:size",
        "sort:name",
        "drive:E",
        "ext:exe",
        "zzxxyy-no-such-49721",
        "rs",
    ] {
        let mut samples = Vec::new();
        let mut n = 0;
        for _ in 0..21 {
            let start = std::time::Instant::now();
            n = query(db, q, 0, None)?.len().min(PAGE);
            samples.push(start.elapsed().as_secs_f64() * 1000.);
        }
        let first = samples.remove(0);
        samples.sort_by(f64::total_cmp);
        println!(
            "{q:25} {n:3} {first:8.2} {:8.2} {:8.2}",
            (samples[9] + samples[10]) / 2.,
            samples[18]
        );
    }
    Ok(())
}
