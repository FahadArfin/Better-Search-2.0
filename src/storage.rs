use super::*;
pub(super) fn init(c: &Connection) -> Result<()> {
    c.execute_batch("BEGIN; CREATE TABLE totals(id INTEGER PRIMARY KEY,bytes INTEGER,disk INTEGER);
 INSERT INTO totals SELECT parent, sum(CASE WHEN kind=0 THEN size ELSE 0 END),sum(CASE WHEN kind=0 THEN max(0,allocated) ELSE 0 END) FROM items GROUP BY parent;
 CREATE TABLE dirty(id INTEGER PRIMARY KEY);
 CREATE TRIGGER track_add AFTER INSERT ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(new.parent);END;
 CREATE TRIGGER track_drop AFTER DELETE ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(old.parent); DELETE FROM totals WHERE id=old.id;END;
 CREATE TRIGGER track_size AFTER UPDATE OF size,allocated ON items BEGIN INSERT OR IGNORE INTO dirty VALUES(new.parent);END;
 CREATE TEMP TABLE roll AS SELECT i.id,i.parent FROM dirs d JOIN items i ON i.id=d.id ORDER BY length(d.path) DESC;")?;
    let mut put=c.prepare("UPDATE totals SET bytes=bytes+coalesce((SELECT bytes FROM totals WHERE id=?1),0),disk=disk+coalesce((SELECT disk FROM totals WHERE id=?1),0) WHERE id=?2")?;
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
    for id in ids {
        c.prepare_cached("INSERT OR REPLACE INTO totals SELECT ?1,coalesce(sum(CASE WHEN kind=0 THEN size ELSE coalesce(t.bytes,0) END),0),coalesce(sum(CASE WHEN kind=0 THEN max(0,i.allocated) ELSE coalesce(t.disk,0) END),0) FROM items i LEFT JOIN totals t ON t.id=i.id WHERE i.parent=?1")?.execute([id])?;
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
        let c = Connection::open(&db)?;
        c.execute("UPDATE items SET size=33 WHERE name='a.bin'", [])?;
        flush(&c)?;
        assert_eq!(browse(&db, None, 0)?.total, 53);
        Ok(())
    }
}
