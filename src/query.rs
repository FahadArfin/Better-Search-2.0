use super::*;
use rusqlite::{params_from_iter, types::Value};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug)]
pub struct Hit {
    pub path: String,
    pub folder: bool,
    pub bytes: i64,
    pub modified: i64,
}
pub fn search(db: &Path, q: &str, offset: usize) -> Result<Vec<String>> {
    Ok(query(db, q, offset, None)?
        .into_iter()
        .map(|h| h.path)
        .collect())
}
fn phrase(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
fn number(s: &str) -> Result<i64> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let factor = match &s[end..] {
        "" | "b" => 1,
        "k" | "kb" => 1024,
        "m" | "mb" => 1048576,
        "g" | "gb" => 1073741824,
        _ => anyhow::bail!("Use KB, MB or GB"),
    };
    s[..end]
        .parse::<i64>()?
        .checked_mul(factor)
        .ok_or_else(|| anyhow::anyhow!("Size overflow"))
}
pub fn query(
    db: &Path,
    q: &str,
    offset: usize,
    cancel: Option<(Arc<AtomicUsize>, usize)>,
) -> Result<Vec<Hit>> {
    let q = q.trim().strip_prefix("mft:").unwrap_or(q);
    let mut c = reader(db)?;
    if let Some((latest, id)) = cancel {
        c.progress_handler(2000, Some(move || latest.load(Ordering::Relaxed) != id))?;
    }
    let mut terms = Vec::new();
    let mut predicates = Vec::<String>::new();
    let mut args = Vec::<Value>::new();
    let mut fts = Vec::new();
    let mut suffix_matches = Vec::new();
    let mut order = "";
    let mut drive = false;
    for token in q.split_whitespace() {
        let lower = token.to_lowercase();
        let Some((key, v)) = lower.split_once(':') else {
            terms.push(token);
            continue;
        };
        match key {
            "type" if v == "file" => predicates.push("i.kind=0".into()),
            "type" if v == "folder" => predicates.push("i.kind!=0".into()),
            "type" | "ext" => {
                let list = match (key, v) {
                    ("ext", _) => v,
                    (_, "image") => "png,jpg,jpeg,webp,gif,bmp,heic,svg,avif,tiff",
                    (_, "document") => "pdf,doc,docx,xls,xlsx,txt,md,ppt,pptx,csv,rtf,odt",
                    (_, "video") => "mp4,mkv,avi,webm,mov,wmv,m4v",
                    (_, "audio") => "mp3,wav,flac,aac,m4a,ogg,opus",
                    (_, "archive") => "zip,rar,7z,tar,gz,bz2,xz",
                    (_, "code") => "rs,py,js,ts,tsx,jsx,c,cpp,h,cs,go,java,html,css",
                    _ => anyhow::bail!("Unknown type"),
                };
                let exts: Vec<_> = list
                    .split(',')
                    .map(|e| format!(".{}", e.trim_start_matches('.')))
                    .collect();
                ensure!(exts.len() <= 24, "Use up to 24 extensions");
                if exts.iter().all(|e| {
                    (2..=6).contains(&e.len()) && e[1..].bytes().all(|b| b.is_ascii_alphanumeric())
                }) {
                    if exts.iter().all(|e| e.len() >= 3) {
                        suffix_matches.push(format!(
                            "({})",
                            exts.iter()
                                .map(|e| phrase(e))
                                .collect::<Vec<_>>()
                                .join(" OR ")
                        ));
                    }
                    let marks = vec!["?"; exts.len()].join(",");
                    let suffix = SUFFIX.replace("substr(name", "substr(i.name");
                    predicates.push(format!("i.kind=0 AND ({suffix}) IN ({marks})"));
                    args.extend(exts.iter().map(|e| Value::Text(e[1..].into())));
                    continue;
                }
                if exts.iter().all(|e| e.chars().count() >= 3) {
                    fts.push(format!(
                        "({})",
                        exts.iter()
                            .map(|e| phrase(e))
                            .collect::<Vec<_>>()
                            .join(" OR ")
                    ));
                }
                let mut tests = Vec::new();
                for ext in exts {
                    tests.push("substr(i.name,-length(?))=? COLLATE NOCASE");
                    args.push(ext.clone().into());
                    args.push(ext.into());
                }
                predicates.push(format!("i.kind=0 AND ({})", tests.join(" OR ")));
            }
            "path" => {
                predicates.push("instr(lower(d.path),?)>0".into());
                args.push(v.to_owned().into());
            }
            "drive" => {
                drive = true;
                predicates.push("d.drive=?".into());
                args.push(format!("{}:\\", v.trim_end_matches([':', '\\']).to_uppercase()).into());
            }
            "min" | "max" => {
                predicates.push(
                    if key == "min" {
                        "i.kind=0 AND i.size>=?"
                    } else {
                        "i.kind=0 AND i.size<=?"
                    }
                    .into(),
                );
                args.push(number(v)?.into());
            }
            "days" => {
                predicates.push("i.modified >= unixepoch()-86400*?".into());
                args.push(v.parse::<u32>()?.into());
            }
            "sort" => {
                order = match v {
                    "size" => " ORDER BY i.size DESC,i.id",
                    "new" => " ORDER BY i.modified DESC,i.id",
                    "name" => " ORDER BY i.name COLLATE NOCASE,i.id",
                    _ => anyhow::bail!("Sort by name, new or size"),
                }
            }
            _ => terms.push(token),
        }
    }
    let text = terms.join(" ");
    if let Some(term) = text.strip_prefix('~') {
        let letters = term.to_lowercase().chars().collect::<Vec<_>>();
        ensure!(
            (3..=255).contains(&letters.len()),
            "Use 3–255 characters after ~"
        );
        if letters.len() == 6 {
            // A transposition across the split can change both trigrams.
            let mut swapped = letters.clone();
            swapped.swap(2, 3);
            fts.push(format!(
                "({} OR {} OR {})",
                phrase(&letters[..3].iter().collect::<String>()),
                phrase(&letters[3..].iter().collect::<String>()),
                phrase(&swapped.iter().collect::<String>())
            ));
        } else if letters.len() >= 7 {
            let side = (letters.len() - 1) / 2;
            fts.push(format!(
                "({} OR {})",
                phrase(&letters[..side].iter().collect::<String>()),
                phrase(&letters[letters.len() - side..].iter().collect::<String>())
            ));
        }
        c.create_scalar_function(
            "near_name",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            move |ctx| Ok(inspect::near(&ctx.get::<String>(0)?, &letters)),
        )?;
        predicates.push("near_name(i.name)".into());
    } else if text.chars().count() >= 3 {
        fts.push(phrase(&text));
        fts.extend(suffix_matches);
    } else if !text.is_empty() {
        predicates.push("instr(lower(i.name),lower(?))>0".into());
        args.push(text.into());
    }
    let tables = if !fts.is_empty() {
        predicates.push("names MATCH ?".into());
        args.push(fts.join(" AND ").into());
        "names CROSS JOIN items i ON names.rowid=i.id CROSS JOIN dirs d ON i.parent=d.id"
    } else if drive && (order.is_empty() || predicates.len() != 1) {
        "dirs d CROSS JOIN items i ON i.parent=d.id"
    } else {
        // For a sorted drive page, walk the sort index and stop once the page
        // is full. Starting with directories requires sorting the whole drive.
        "items i CROSS JOIN dirs d ON i.parent=d.id"
    };
    if predicates.is_empty() {
        predicates.push("1".into());
    }
    let sql = format!(
        "SELECT d.path||i.name,i.kind,i.size,i.modified FROM {tables} WHERE {}{order} LIMIT ? OFFSET ?",
        predicates.join(" AND ")
    );
    args.push(((PAGE + 1) as i64).into());
    args.push((offset as i64).into());
    let mut stmt = c.prepare(&sql)?;
    Ok(stmt
        .query_map(params_from_iter(args), |r| {
            Ok(Hit {
                path: r.get(0)?,
                folder: r.get(1)?,
                bytes: r.get(2)?,
                modified: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().join("folder");
        fs::create_dir(&root)?;
        fs::create_dir(root.join("sub"))?;
        fs::write(root.join("sub/Photo.JPG"), vec![0; 1024])?;
        fs::write(root.join("sample.jpg.txt"), "abc")?;
        let db = d.path().join("db");
        build(&db, &[root], |_| true)?;
        for q in [
            "type:image",
            "ext:jpg min:1kb path:sub photo days:1",
            "type:folder",
            "type:file max:500",
            "ext:rs,txt sort:name",
        ] {
            assert_eq!(search(&db, q, 0)?.len(), 1, "{q}");
        }
        assert!(query(&db, "min:1z", 0, None).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod regression {
    use super::*;
    #[test]
    fn sorted_drive_pages() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("files");
        fs::create_dir(&root)?;
        for i in 0..PAGE + 3 {
            fs::write(root.join(format!("a{i:04}")), vec![0; i])?;
        }
        let drive = root.ancestors().last().unwrap().display().to_string();
        let db = tmp.path().join("db");
        build(&db, &[root], |_| true)?;
        let name = format!("drive:{drive} sort:name");
        let page = query(&db, &name, PAGE, None)?;
        assert_eq!(page.len(), 3);
        assert_eq!(page[0].bytes, PAGE as i64);
        assert_eq!(
            query(&db, &format!("drive:{drive} sort:size"), 0, None)?[0].bytes,
            (PAGE + 2) as i64
        );
        assert!(query(&db, "drive:missing sort:name", 0, None)?.is_empty());
        Ok(())
    }
    #[test]
    fn code_and_sort() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("src");
        fs::create_dir(&root)?;
        for (name, size) in [
            ("module.C", 3),
            ("alpha.h", 20),
            ("module.rs", 9),
            ("module.c.txt", 19),
        ] {
            fs::write(root.join(name), vec![0; size])?;
        }
        let db = tmp.path().join("index");
        build(&db, &[root], |_| true)?;
        let hits = query(&db, "type:code sort:size", 0, None)?;
        assert_eq!(hits.iter().map(|h| h.bytes).collect::<Vec<_>>(), [20, 9, 3]);
        assert_eq!(search(&db, "~moudle", 0)?.len(), 3);
        assert_eq!(search(&db, "module ext:rs", 0)?.len(), 1);
        assert_eq!(search(&db, "module type:code", 0)?.len(), 2);
        assert_eq!(search(&db, "module ext:c", 0)?.len(), 1);
        Ok(())
    }
}
