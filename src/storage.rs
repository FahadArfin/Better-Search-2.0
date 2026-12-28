use super::*;
use rusqlite::OptionalExtension;
pub(super) fn init(c: &Connection) -> Result<()> {
    c.execute_batch("BEGIN; CREATE TABLE totals(id INTEGER PRIMARY KEY,bytes INTEGER,disk INTEGER,entries INTEGER,files INTEGER,folders INTEGER);
 INSERT INTO totals SELECT parent, sum(CASE WHEN kind=0 THEN size ELSE 0 END),sum(CASE WHEN kind=0 THEN max(0,allocated) ELSE 0 END),count(*),count(*) filter(where kind=0),count(*) filter(where kind=1) FROM items GROUP BY parent;
 CREATE TABLE dirty(id INTEGER PRIMARY KEY);
 CREATE TRIGGER track_add AFTER INSERT ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(new.parent);END;
 CREATE TRIGGER track_drop AFTER DELETE ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(old.parent); DELETE FROM totals WHERE id=old.id;END;
 CREATE TRIGGER track_size AFTER UPDATE OF size,allocated ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(new.parent);END;
 CREATE TEMP TABLE roll AS SELECT i.id,i.parent FROM dirs d JOIN items i ON i.id=d.id ORDER BY length(d.path) DESC;")?;
    let mut put=c.prepare("UPDATE totals SET bytes=bytes+coalesce((SELECT bytes FROM totals WHERE id=?1),0),disk=disk+coalesce((SELECT disk FROM totals WHERE id=?1),0),
        files=files+coalesce((SELECT files FROM totals WHERE id=?1),0),
        folders=folders+coalesce((SELECT folders FROM totals WHERE id=?1),0) WHERE id=?2")?;
    let mut q = c.prepare("SELECT id,parent FROM roll ORDER BY rowid")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        put.execute([r.get::<_, i64>(0)?, r.get::<_, i64>(1)?])?;
    }
    drop(rows);
    drop(q);
    drop(put);
    c.execute_batch("DROP TABLE roll;COMMIT")?;
    Ok(())
}
pub(super) fn flush(c: &Connection) -> Result<()> {
    if !c.table_exists(None, "dirty")? {
        return Ok(());
    }
    let mut q=c.prepare("WITH RECURSIVE changed(id) AS (SELECT id FROM dirty UNION SELECT i.parent FROM changed x JOIN items i ON i.id=x.id) SELECT d.id FROM changed x JOIN dirs d ON x.id=d.id ORDER BY length(d.path) DESC")?;
    let ids = q
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if ids.is_empty() {
        c.execute("DELETE FROM dirty", [])?;
        return Ok(());
    }
    let counters = if c.column_exists(None, c"totals", c"entries")? {
        ",count(*),coalesce(sum(CASE WHEN kind=0 THEN 1 ELSE coalesce(t.files,0) END),0),
         coalesce(sum(CASE WHEN kind=1 THEN 1+coalesce(t.folders,0) ELSE 0 END),0)"
    } else {
        ""
    };
    let extra = if counters.is_empty() {
        ""
    } else {
        " OR entries IS NOT excluded.entries OR files IS NOT excluded.files OR folders IS NOT excluded.folders"
    };
    let mut update = c.prepare_cached(&format!(
        "INSERT INTO totals SELECT ?1,
        coalesce(sum(CASE WHEN kind=0 THEN size ELSE coalesce(t.bytes,0) END),0),
        coalesce(sum(CASE WHEN kind=0 THEN max(0,i.allocated) ELSE coalesce(t.disk,0) END),0)
        {counters} FROM items i LEFT JOIN totals t ON t.id=i.id WHERE i.parent=?1
        ON CONFLICT(id) DO UPDATE SET bytes=excluded.bytes,disk=excluded.disk
        {} WHERE bytes IS NOT excluded.bytes OR disk IS NOT excluded.disk {extra}",
        if counters.is_empty() {
            ""
        } else {
            ",entries=excluded.entries,files=excluded.files,folders=excluded.folders"
        }
    ))?;
    for id in ids {
        update.execute([id])?;
    }
    c.execute("DELETE FROM dirty", [])?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: i64,
    pub name: String,
    pub folder: bool,
    pub bytes: i64,
}
#[derive(Default)]
pub struct Folder {
    pub roots: Vec<Node>,
    pub path: String,
    pub total: i64,
    pub children: Vec<Node>,
    pub layer: Vec<(usize, Node)>,
    pub count: usize,
    pub offset: usize,
}
pub fn browse(db: &Path, id: Option<i64>, offset: usize) -> Result<Folder> {
    browse_mode(db, id, offset, false)
}
pub fn browse_mode(db: &Path, id: Option<i64>, offset: usize, disk: bool) -> Result<Folder> {
    let c = reader(db)?;
    let sql = |s: &str| {
        if disk {
            s.replace("t.bytes", "t.disk")
                .replace("i.size", "max(0,i.allocated)")
        } else {
            s.to_owned()
        }
    };
    ensure!(
        c.table_exists(None, "totals")?,
        "Rebuild the index to enable Storage."
    );
    let roots=c.prepare(&sql("SELECT d.id,d.path,coalesce(t.bytes,0) FROM dirs d LEFT JOIN totals t ON t.id=d.id WHERE d.id<0 ORDER BY d.id DESC"))?.query_map([],|r|Ok(Node{id:r.get(0)?,name:r.get(1)?,folder:true,bytes:r.get(2)?}))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let chosen = id
        .or_else(|| roots.first().map(|r| r.id))
        .ok_or_else(|| anyhow::anyhow!("No indexed roots"))?;
    let (path,total)=c.query_row(&sql("SELECT d.path,coalesce(t.bytes,0) FROM dirs d LEFT JOIN totals t ON t.id=d.id WHERE d.id=?"),[chosen],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let count = c.query_row("SELECT count(*) FROM items WHERE parent=?", [chosen], |r| {
        r.get::<_, i64>(0)
    })? as usize;
    let children=c.prepare(&sql("SELECT i.id,i.name,i.kind,CASE WHEN i.kind=0 THEN i.size ELSE coalesce(t.bytes,0) END AS n FROM items i LEFT JOIN totals t ON i.id=t.id WHERE i.parent=? ORDER BY n DESC,i.name LIMIT 24 OFFSET ?"))?.query_map(params![chosen,offset as i64],|r|Ok(Node{id:r.get(0)?,name:r.get(1)?,folder:r.get::<_,i64>(2)?==1,bytes:r.get(3)?}))?.collect::<rusqlite::Result<_>>()?;
    Ok(Folder {
        roots,
        path,
        total,
        children,
        layer: Vec::new(),
        count,
        offset,
    })
}
// A single extra level from indexed totals. Cap both lookups and retained rows.
pub fn load_layer(db: &Path, folder: &mut Folder, disk: bool) -> Result<()> {
    folder.layer.clear();
    let c = reader(db)?;
    let col = if disk { "disk" } else { "bytes" };
    let mut q=c.prepare(&format!("SELECT i.id,i.name,t.{col} FROM items i JOIN totals t ON t.id=i.id WHERE i.parent=? AND i.kind=1 AND t.{col}>0 ORDER BY t.{col} DESC,i.name LIMIT 8"))?;
    for (index, parent) in folder.children.iter().enumerate().take(8) {
        if !parent.folder || parent.bytes <= 0 || parent.bytes < folder.total / 100 {
            continue;
        }
        let mut rows = q.query([parent.id])?;
        while let Some(r) = rows.next()? {
            folder.layer.push((
                index,
                Node {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    bytes: r.get(2)?,
                    folder: true,
                },
            ));
        }
    }
    folder
        .layer
        .sort_by_key(|(_, n)| std::cmp::Reverse(n.bytes));
    Ok(())
}
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Order {
    Name,
    #[default]
    Size,
    Modified,
}
#[derive(Debug)]
pub struct Detail {
    pub node: Node,
    pub modified: i64,
    pub entries: u32,
    pub files: u32,
    pub folders: u32,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Block {
    pub parent: Option<i64>,
    pub start: usize,
}
pub const BLOCK: usize = 64;
pub struct Rows {
    pub key: Block,
    pub path: String,
    pub details: Vec<Detail>,
    pub recursive: bool,
}

fn tree_sql(parent: Option<i64>, disk: bool, order: Order, descending: bool) -> String {
    let metric = if disk { "disk" } else { "bytes" };
    let size = if disk { "max(0,i.allocated)" } else { "i.size" };
    let field = match order {
        Order::Size => "n",
        Order::Name => "name COLLATE NOCASE",
        Order::Modified => "modified",
    };
    let direction = if descending { "DESC" } else { "ASC" };

    let source = if parent.is_some() {
        format!("SELECT i.id,i.name,i.kind,i.modified,CASE WHEN i.kind=0 THEN {size} ELSE coalesce(t.{metric},0) END AS n
            FROM items i LEFT JOIN totals t ON t.id=i.id WHERE i.parent=?1")
    } else {
        format!(
            "SELECT d.id,d.path AS name,1,0 AS modified,coalesce(t.{metric},0) AS n
            FROM dirs d LEFT JOIN totals t ON t.id=d.id WHERE d.id<0 AND ?1 IS NULL"
        )
    };
    format!("{source} ORDER BY {field} {direction},name,1")
}

// Reposition expanded branches by stable directory ID when the order changes.
// Stream IDs off the UI thread instead of retaining all siblings.
pub fn tree_positions(
    db: &Path,
    groups: Vec<(Option<i64>, Vec<i64>)>,
    disk: bool,
    order: Order,
    descending: bool,
) -> Result<std::collections::HashMap<i64, usize>> {
    let c = reader(db)?;
    let mut positions = std::collections::HashMap::new();
    for (parent, ids) in groups {
        let mut wanted: std::collections::HashSet<_> = ids.into_iter().collect();
        let sql = tree_sql(parent, disk, order, descending);
        let mut q = c.prepare_cached(&sql)?;
        let mut rows = q.query([parent])?;
        let mut index = 0;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if wanted.remove(&id) {
                positions.insert(id, index);
                if wanted.is_empty() {
                    break;
                }
            }
            index += 1;
        }
    }
    Ok(positions)
}

// Only join the counters for the requested window. Older indexes still work
// without a rebuild and report direct contents instead of recursive totals.
pub fn tree_rows(
    db: &Path,
    keys: &[Block],
    disk: bool,
    order: Order,
    descending: bool,
) -> Result<Vec<Rows>> {
    let mut c = reader(db)?;
    let tx = c.transaction()?;
    let recursive = tx.column_exists(None, c"totals", c"entries")?;
    let counters = if recursive {
        "select entries,files,folders from totals where id=?"
    } else {
        "select count(*),count(*) filter(where kind=0),count(*) filter(where kind=1) from items where parent=?"
    };
    let mut counts = tx.prepare(counters)?;
    let mut result = Vec::new();
    for &key in keys {
        let path = if let Some(parent) = key.parent {
            tx.query_row("SELECT path FROM dirs WHERE id=?", [parent], |r| r.get(0))?
        } else {
            String::new()
        };
        let source = tree_sql(key.parent, disk, order, descending);
        let sql = format!("{source} LIMIT {BLOCK} OFFSET ?2");
        let mut q = tx.prepare_cached(&sql)?;
        let mut rows = q.query(params![key.parent, key.start as i64])?;
        let mut details = Vec::new();
        while let Some(r) = rows.next()? {
            let node = Node {
                id: r.get(0)?,
                name: r.get(1)?,
                folder: r.get::<_, i64>(2)? == 1,
                bytes: r.get(4)?,
            };
            let (entries, files, folders) = if node.folder {
                counts
                    .query_row([node.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .optional()?
                    .unwrap_or_default()
            } else {
                (0, 0, 0)
            };
            details.push(Detail {
                node,
                modified: r.get(3)?,
                entries,
                files,
                folders,
            });
        }
        result.push(Rows {
            key,
            path,
            details,
            recursive,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drill_and_update() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("demo");
        let db = tmp.path().join("db");
        fs::create_dir_all(root.join("src/nested"))?;
        fs::write(root.join("src/nested/a.bin"), [1; 1200])?;
        fs::write(root.join("b.txt"), [1; 20])?;
        build(&db, std::slice::from_ref(&root), |_| true)?;
        let mut top = browse(&db, None, 0)?;
        load_layer(&db, &mut top, false)?;
        assert_eq!(top.layer.len(), 1);
        assert_eq!(top.layer[0].1.name, "nested");
        assert_eq!(top.layer[0].1.bytes, 1200);
        assert_eq!(top.total, 1220);
        let id = top.children[0].id;
        assert_eq!(browse(&db, Some(id), 0)?.total, 1200);
        let root_id = top.roots[0].id;
        let pos = tree_positions(
            &db,
            vec![(Some(root_id), vec![id])],
            false,
            Order::Name,
            false,
        )?;
        assert_eq!(pos[&id], 1);
        let key = Block {
            parent: Some(id),
            start: 0,
        };
        let counts = || -> Result<(u32, u32, u32)> {
            let rows = tree_rows(
                &db,
                &[Block {
                    parent: None,
                    start: 0,
                }],
                false,
                Order::Size,
                true,
            )?;
            let row = &rows[0].details[0];
            Ok((row.entries, row.files, row.folders))
        };
        assert_eq!(counts()?, (2, 2, 2));
        assert_eq!(
            tree_rows(&db, &[key], true, Order::Name, false)?[0].details[0]
                .node
                .name,
            "nested"
        );
        let c = Connection::open(&db)?;
        c.execute("UPDATE items SET size=33 WHERE name='a.bin'", [])?;
        flush(&c)?;
        assert_eq!(browse(&db, None, 0)?.total, 53);
        c.execute("DELETE FROM items WHERE name='a.bin'", [])?;
        flush(&c)?;
        assert_eq!(counts()?, (2, 1, 2));
        c.execute_batch("ALTER TABLE totals DROP COLUMN entries; ALTER TABLE totals DROP COLUMN files; ALTER TABLE totals DROP COLUMN folders;")?;
        assert_eq!(counts()?, (2, 1, 1));
        c.execute("UPDATE items SET size=31 WHERE name='b.txt'", [])?;
        flush(&c)?;
        assert_eq!(browse(&db, None, 0)?.total, 31);
        Ok(())
    }
}

#[cfg(test)]
mod flush_tests {
    use super::*;

    fn indexed_tree() -> Result<Connection> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY,parent INTEGER,kind INTEGER,size INTEGER,allocated INTEGER);
             CREATE TABLE dirs(id INTEGER PRIMARY KEY,path TEXT);
             INSERT INTO dirs VALUES(-1,'root'),(1,'root/child'),(2,'root/child/grandchild');
             INSERT INTO items VALUES(1,-1,1,0,0),(2,1,1,0,0),(3,2,0,11,16),(4,-1,0,7,8);",
        )?;
        init(&c)?;
        Ok(c)
    }

    #[test]
    fn flush_skips_unchanged_totals() -> Result<()> {
        let c = indexed_tree()?;
        c.execute(
            "UPDATE items SET size=size, allocated=allocated WHERE id=3",
            [],
        )?;
        let before = c.total_changes();
        flush(&c)?;
        // The only write clears the dirty row for the grandchild.
        assert_eq!(c.total_changes() - before, 1);
        Ok(())
    }

    #[test]
    fn flush_updates_recursive_counters_without_size_changes() -> Result<()> {
        let c = indexed_tree()?;
        let counters = |id| -> rusqlite::Result<(i64, i64, i64, i64, i64)> {
            c.query_row(
                "SELECT bytes,disk,entries,files,folders FROM totals WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
        };
        c.execute("INSERT INTO items VALUES(5,2,0,0,0)", [])?;
        flush(&c)?;
        assert_eq!(counters(2)?, (11, 16, 2, 2, 0));
        assert_eq!(counters(1)?, (11, 16, 1, 2, 1));
        assert_eq!(counters(-1)?, (18, 24, 2, 3, 2));

        c.execute_batch(
            "INSERT INTO dirs VALUES(6,'root/child/grandchild/empty');
             INSERT INTO items VALUES(6,2,1,0,0);",
        )?;
        flush(&c)?;
        assert_eq!(counters(2)?, (11, 16, 3, 2, 1));
        assert_eq!(counters(1)?, (11, 16, 1, 2, 2));
        assert_eq!(counters(-1)?, (18, 24, 2, 3, 3));
        Ok(())
    }

    #[test]
    fn flush_supports_legacy_totals() -> Result<()> {
        let c = indexed_tree()?;
        c.execute_batch(
            "ALTER TABLE totals DROP COLUMN entries;
             ALTER TABLE totals DROP COLUMN files;
             ALTER TABLE totals DROP COLUMN folders;",
        )?;
        c.execute("UPDATE items SET size=size WHERE id=3", [])?;
        let before = c.total_changes();
        flush(&c)?;
        assert_eq!(c.total_changes() - before, 1);

        c.execute("UPDATE items SET size=30, allocated=32 WHERE id=3", [])?;
        flush(&c)?;
        let sizes = |id| -> rusqlite::Result<(i64, i64)> {
            c.query_row("SELECT bytes,disk FROM totals WHERE id=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        };
        assert_eq!(sizes(2)?, (30, 32));
        assert_eq!(sizes(1)?, (30, 32));
        assert_eq!(sizes(-1)?, (37, 40));
        Ok(())
    }
}
