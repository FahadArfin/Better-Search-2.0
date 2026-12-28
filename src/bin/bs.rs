use anyhow::{Result, bail};
use better_search::*;
fn main() -> Result<()> {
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
