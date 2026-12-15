//! Citiri de nivel API din `Store`: detalii poză, arbore de foldere, rotații, statistici, conturi, resetare.

use crate::util::{qmarks};
use super::Result;
use rusqlite::params_from_iter;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::config::normpath;
use crate::store::{fmt_date, Store, TreeNodes};

#[derive(Debug, Clone)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub pw_hash: String,
    pub role: String,
    pub disabled: bool,
    pub first_name: String,
    pub last_name: String,
}

impl Store {
    /// Calea relativă față de folderul scanat care o conține (cu `/`), altfel doar numele fișierului.
    pub fn rel(&self, path: &str) -> String {
        let p = path.to_lowercase();
        for root in self.cfg.get_folders() {
            let r = normpath(&root);
            let pre = format!("{}\\", r.trim_end_matches('\\')).to_lowercase();
            if p.starts_with(&pre) {
                return path.chars().skip(pre.chars().count()).collect::<String>().replace('\\', "/");
            }
        }
        path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
    }

    /// Rândul pozei (id, path, key, name, mtime, size, w, h, taken, fmt, chash, kind, duration) sau None.
    pub fn get(&self, id: i64) -> Result<Option<Value>> {
        let con = self.db.open()?;
        let row = con.query_row(
            "SELECT id,path,key,name,mtime,size,w,h,taken,fmt,chash,kind,duration FROM photos WHERE id=?1",
            [id],
            |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?, "path": r.get::<_, String>(1)?, "key": r.get::<_, String>(2)?,
                    "name": r.get::<_, String>(3)?, "mtime": r.get::<_, Option<f64>>(4)?, "size": r.get::<_, Option<i64>>(5)?,
                    "w": r.get::<_, Option<i64>>(6)?, "h": r.get::<_, Option<i64>>(7)?, "taken": r.get::<_, Option<f64>>(8)?,
                    "fmt": r.get::<_, Option<String>>(9)?, "chash": r.get::<_, Option<String>>(10)?,
                    "kind": r.get::<_, Option<String>>(11)?, "duration": r.get::<_, Option<f64>>(12)?,
                }))
            },
        );
        Ok(row.ok())
    }

    /// Detaliile pozei pentru lightbox. `exif` (rânduri „Cameră și setări”) și numele locului din GPS vin în etapa 6.
    pub fn detail(&self, id: i64) -> Result<Option<Value>> {
        let Some(mut d) = self.get(id)? else { return Ok(None) };
        let con = self.db.open()?;
        let chash = d["chash"].as_str().map(str::to_string);

        let auto: BTreeSet<String> = {
            let mut st = con.prepare(
                "SELECT t.tag FROM tags t JOIN photos p ON p.id=t.photo_id WHERE t.photo_id=?1 \
                 AND NOT EXISTS (SELECT 1 FROM lib.suppressed_tags s WHERE s.chash=p.chash AND s.tag=t.tag)",
            )?;
            let rows = st.query_map([id], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let user: BTreeSet<String> = match &chash {
            Some(c) => {
                let mut st = con.prepare("SELECT tag FROM lib.user_tags WHERE chash=?1")?;
                let rows = st.query_map([c], |r| r.get::<_, String>(0))?;
                rows.collect::<std::result::Result<_, _>>()?
            }
            None => BTreeSet::new(),
        };
        let all: Vec<&String> = auto.union(&user).collect();
        let only_auto: Vec<&String> = auto.difference(&user).collect();
        let fav = match &chash {
            Some(c) => con.query_row("SELECT 1 FROM lib.favorites WHERE chash=?1", [c], |_| Ok(())).is_ok(),
            None => false,
        };
        let albums: Vec<Value> = match &chash {
            Some(c) => {
                let mut st = con.prepare(
                    "SELECT a.id, a.name FROM lib.albums a JOIN lib.album_items ai ON ai.album_id=a.id \
                     WHERE ai.chash=?1 ORDER BY a.name COLLATE NOCASE",
                )?;
                let rows = st.query_map([c], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?})))?;
                rows.collect::<std::result::Result<_, _>>()?
            }
            None => vec![],
        };
        let (lat, lon, gps): (Option<f64>, Option<f64>, Option<i64>) =
            con.query_row("SELECT lat, lon, gps FROM photos WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let taken = d["taken"].as_f64();
        let path = d["path"].as_str().unwrap_or("").to_string();

        d["tags"] = json!(all);
        d["auto"] = json!(only_auto);
        d["rel"] = json!(self.rel(&path));
        d["date"] = json!(fmt_date(taken, false));
        d["fav"] = json!(fav);
        d["albums"] = json!(albums);
        d["gps"] = match (gps, lat, lon) {
            (Some(1), Some(la), Some(lo)) => json!({"lat": la, "lon": lo}),
            _ => Value::Null,
        };
        d["kind"] = json!(d["kind"].as_str().unwrap_or("image"));
        d["datetime"] = json!(fmt_date(taken, true));
        d["exif"] = json!(crate::exif_info::describe(Path::new(&path), taken));
        if let Some(o) = d.as_object_mut() {
            for k in ["path", "key", "chash"] {
                o.remove(k);
            }
        }
        Ok(Some(d))
    }

    // ------------------------------------------------------------- rotații
    pub fn get_rotations_batch(&self, chashes: &[String]) -> Result<HashMap<String, i64>> {
        let mut out = HashMap::new();
        let con = self.db.open()?;
        for chunk in chashes.chunks(500) {
            let mut st = con.prepare(&format!("SELECT chash, degrees FROM lib.rotations WHERE chash IN ({})", qmarks(chunk.len())))?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for r in rows {
                let (c, d) = r?;
                out.insert(c, d);
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------- statistici pentru /api/status
    pub fn trash_stats(&self) -> Result<Value> {
        let (n, size): (i64, i64) =
            self.db.open()?.query_row("SELECT COUNT(*), COALESCE(SUM(size),0) FROM lib.trash", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(json!({"count": n, "bytes": size}))
    }

    pub fn library_stats(&self) -> Result<Value> {
        let con = self.db.open()?;
        let c = |t: &str| -> i64 { con.query_row(&format!("SELECT COUNT(*) FROM lib.{t}"), [], |r| r.get(0)).unwrap_or(0) };
        let bdir = self.cfg.data_dir.join("backups");
        let backups = std::fs::read_dir(&bdir)
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("library-") && e.file_name().to_string_lossy().ends_with(".db")).count())
            .unwrap_or(0);
        Ok(json!({
            "user_tags": c("user_tags"), "suppressed": c("suppressed_tags"), "excluded": c("excluded"),
            "favorites": c("favorites"), "albums": c("albums"), "saved": c("saved_searches"), "backups": backups,
        }))
    }

    pub fn kind_counts(&self) -> Result<Value> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT COALESCE(kind,'image'), COUNT(*) FROM photos GROUP BY 1")?;
        let rows: Vec<(String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        let get = |k: &str| rows.iter().find(|(n, _)| n == k).map(|(_, c)| *c).unwrap_or(0);
        Ok(json!({"image": get("image"), "video": get("video")}))
    }

    // ------------------------------------------------------------- arbore de foldere
    fn tree_data(&self) -> Result<Arc<TreeNodes>> {
        let roots = self.cfg.get_folders();
        let rev = self.rev();
        if let Some((r, rs, nodes)) = self.tree_cache.lock().map_err(|_| super::StoreError::Poisoned)?.as_ref() {
            if *r == rev && *rs == roots {
                return Ok(nodes.clone());
            }
        }
        let prefixes: Vec<String> = roots.iter().map(|r| format!("{}\\", normpath(r).to_lowercase().trim_end_matches('\\'))).collect();
        let mut nodes: TreeNodes = (0..roots.len()).map(|i| (format!("{i}:"), (0usize, BTreeSet::new()))).collect();
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT path FROM photos")?;
        let paths = st.query_map([], |r| r.get::<_, String>(0))?;
        for path in paths {
            let path = path?;
            let np = path.to_lowercase();
            for (i, pre) in prefixes.iter().enumerate() {
                if np.starts_with(pre.as_str()) {
                    let rest: String = path.chars().skip(pre.chars().count()).collect();
                    let mut parts: Vec<&str> = rest.split('\\').collect();
                    parts.pop(); // numele fișierului
                    let root_key = format!("{i}:");
                    nodes.get_mut(&root_key).unwrap().0 += 1;
                    let mut key = root_key;
                    for part in parts {
                        let child = if key.ends_with(':') { format!("{key}{part}") } else { format!("{key}/{part}") };
                        nodes.get_mut(&key).unwrap().1.insert(child.clone());
                        nodes.entry(child.clone()).or_insert((0, BTreeSet::new())).0 += 1;
                        key = child;
                    }
                    break;
                }
            }
        }
        let nodes = Arc::new(nodes);
        *self.tree_cache.lock().map_err(|_| super::StoreError::Poisoned)? = Some((rev, roots, nodes.clone()));
        Ok(nodes)
    }

    /// Copiii unui nod (key gol = rădăcinile scanate).
    pub fn tree_children(&self, key: &str) -> Result<Vec<Value>> {
        let nodes = self.tree_data()?;
        let roots = self.cfg.get_folders();
        if key.is_empty() {
            return Ok(roots
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let n = &nodes[&format!("{i}:")];
                    json!({"key": format!("{i}:"), "name": r, "count": n.0, "has_children": !n.1.is_empty()})
                })
                .collect());
        }
        let Some(node) = nodes.get(key) else { return Ok(vec![]) };
        let mut kids: Vec<&String> = node.1.iter().collect();
        kids.sort_by_key(|k| k.to_lowercase());
        Ok(kids
            .into_iter()
            .map(|c| {
                let name = match c.rsplit_once('/') {
                    Some((_, n)) => n.to_string(),
                    None => c.split_once(':').map(|x| x.1).unwrap_or(c).to_string(),
                };
                let n = &nodes[c];
                json!({"key": c, "name": name, "count": n.0, "has_children": !n.1.is_empty()})
            })
            .collect())
    }

    // ------------------------------------------------------------- conturi (gestionarea completă vine în etapa 5)
    pub fn get_user_by_name(&self, username: &str) -> Result<Option<User>> {
        let con = self.db.open()?;
        Ok(con
            .query_row("SELECT id,username,pw_hash,role,disabled,first_name,last_name FROM lib.users WHERE username=?1", [username], |r| {
                Ok(User { id: r.get(0)?, username: r.get(1)?, pw_hash: r.get(2)?, role: r.get(3)?, disabled: r.get::<_, i64>(4)? != 0, first_name: r.get(5)?, last_name: r.get(6)? })
            })
            .ok())
    }

    pub fn count_users(&self, enabled_only: bool) -> Result<i64> {
        let sql = if enabled_only { "SELECT COUNT(*) FROM lib.users WHERE disabled=0" } else { "SELECT COUNT(*) FROM lib.users" };
        Ok(self.db.open()?.query_row(sql, [], |r| r.get(0))?)
    }

    pub fn count_admins(&self) -> Result<i64> {
        Ok(self.db.open()?.query_row("SELECT COUNT(*) FROM lib.users WHERE role='admin' AND disabled=0", [], |r| r.get(0))?)
    }

    pub fn touch_user(&self, uid: i64) -> Result<()> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64();
        self.db.open()?.execute("UPDATE lib.users SET last_login=?1 WHERE id=?2", rusqlite::params![now, uid])?;
        Ok(())
    }

    // ------------------------------------------------------------- resetare
    /// Șterge DOAR indexul (derivat). Datele din library.db rămân.
    pub fn reset(&self) -> Result<()> {
        {
            let con = self.db.open()?;
            // `embeddings` primul: rămas, id-urile care reîncep de la 1 ar prelua vectorii vechi; o întrerupere lasă doar poze fără vector (se reanalizează)
            for t in ["embeddings", "photos", "tags", "skipped", "meta", "trash_stash", "faces", "face_scan"] {
                con.execute(&format!("DELETE FROM main.{t}"), [])?;
            }
            let _ = con.execute("DELETE FROM sqlite_sequence", []);
        }
        self.prune_people()?; // grupurile fără nume nu mai au fețe; cele cu nume rămân (se potrivesc din nou la reanalizare)
        *self.index.write().map_err(|_| super::StoreError::Poisoned)? = Default::default();
        self.rev.fetch_add(1, Ordering::Relaxed);
        for sub in ["thumbs", "full", "faces"] {
            let base = self.cfg.data_dir.join(sub);
            if let Ok(rd) = std::fs::read_dir(&base) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        let _ = std::fs::remove_dir_all(&p);
                    } else if p.extension().is_some_and(|x| x == "jpg") {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::store::NewPhoto;

    fn store_with(paths: &[&str]) -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&["C:\\Poze".to_string()]).unwrap();
        let s = Store::open(Arc::new(cfg)).unwrap();
        let recs: Vec<NewPhoto> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| NewPhoto { path: p.to_string(), key: format!("k{i}"), name: format!("n{i}"), chash: format!("h{i}"), taken: 1.7e9, kind: "image".into(), ..Default::default() })
            .collect();
        let vecs = vec![vec![1.0, 0.0]; recs.len()];
        s.add(&recs, &vecs).unwrap();
        (tmp, s)
    }

    #[test]
    fn tree_counts_and_children() {
        let (_t, s) = store_with(&["C:\\Poze\\a.jpg", "C:\\Poze\\2024\\vara\\b.jpg", "C:\\Poze\\2024\\iarna\\c.jpg", "C:\\Poze\\2024\\d.jpg"]);
        let root = s.tree_children("").unwrap();
        assert_eq!((root[0]["key"].as_str(), root[0]["count"].as_i64(), root[0]["has_children"].as_bool()), (Some("0:"), Some(4), Some(true)));
        let k = s.tree_children("0:").unwrap();
        assert_eq!((k.len(), k[0]["name"].as_str(), k[0]["count"].as_i64()), (1, Some("2024"), Some(3)));
        let k = s.tree_children("0:2024").unwrap();
        assert_eq!(k.iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["iarna", "vara"]);
        assert!(s.tree_children("9:nu-exista").unwrap().is_empty());
    }

    #[test]
    fn rel_and_detail() {
        let (_t, s) = store_with(&["C:\\Poze\\2024\\b.jpg"]);
        assert_eq!(s.rel("C:\\POZE\\2024\\b.jpg"), "2024/b.jpg");
        assert_eq!(s.rel("D:\\Altceva\\x.jpg"), "x.jpg");
        let id = s.get(1).unwrap().map(|_| 1).unwrap_or(1);
        let d = s.detail(id).unwrap().unwrap();
        assert_eq!(d["rel"], "2024/b.jpg");
        assert!(d.get("path").is_none() && d.get("chash").is_none());
        assert_eq!(d["fav"], false);
        assert!(s.detail(999).unwrap().is_none());
    }

    #[test]
    fn stats_and_reset() {
        let (_t, s) = store_with(&["C:\\Poze\\a.jpg"]);
        assert_eq!(s.kind_counts().unwrap()["image"], 1);
        assert_eq!(s.trash_stats().unwrap()["count"], 0);
        assert_eq!(s.library_stats().unwrap()["favorites"], 0);
        s.reset().unwrap();
        assert_eq!(s.ntotal(), 0);
        assert_eq!(s.kind_counts().unwrap()["image"], 0);
    }

    #[test]
    fn reset_drops_the_vectors_so_a_new_photo_with_a_reused_id_is_analysed() {
        let (_t, s) = store_with(&["C:\\Poze\\a.jpg", "C:\\Poze\\b.jpg"]);
        s.reset().unwrap();
        let vectors: i64 = s.db.open().unwrap().query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get(0)).unwrap();
        assert_eq!(vectors, 0);
        // id-urile reîncep de la 1: poza nouă trebuie să aștepte analiza, nu să preia vectorul unei poze vechi
        let new = NewPhoto { path: "C:\\Poze\\c.jpg".into(), key: "kc".into(), name: "c".into(), chash: "hc".into(), taken: 1.7e9, kind: "image".into(), ..Default::default() };
        let ids = s.add_pending(&[new]).unwrap();
        assert_eq!(s.pending_embeddings().unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), ids);
    }
}
