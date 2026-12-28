use anyhow::{Result, bail};
use better_search::*;
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let db = database()?;
    let start = std::time::Instant::now();
    match args.next().as_deref() {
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
        Some("sync") => println!("{} directories refreshed", sync(&db)?),
        Some("status") => println!("{:?}", stats(&db)?),
        _ => bail!("Use bs index C:\\ E:\\ | bs find TEXT | bs status"),
    }
    eprintln!("{:?}", start.elapsed());
    Ok(())
}
