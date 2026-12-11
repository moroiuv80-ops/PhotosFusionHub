//! Operații de `Store` pentru coș, excluderi și duplicate (etapa 7).

use crate::util::{qmarks, now};
use super::Result;
use blake2::{
    digest::{Update, VariableOutput},
    Blake2bVar,
};
use rusqlite::{params, params_from_iter};
use std::path::Path;
use serde::Serialize;
use serde_json::{json, Value};

use crate::store::{fmt_date, Store};

#[derive(Debug, Clone, Serialize)]
pub struct TrashRow {
    pub id: i64,
    pub orig_path: String,
    pub trash_path: String,
    pub chash: Option<String>,
    pub name: String,
    pub size: i64,
    pub deleted: f64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DupGroup {
    pub key: String,
    pub kind: String,
    pub score: f64,
    pub ids: Vec<i64>,
}

/// Cheia unui grup de duplicate = blake2b pe 12 octeți din amprentele sortate.
pub fn group_key<'a>(chashes: impl IntoIterator<Item = &'a str>) -> String {
    let mut v: Vec<&str> = chashes.into_iter().collect();
    v.sort();
    v.dedup();
    let mut h = Blake2bVar::new(12).expect("lungime validă");
    h.update(v.join("|").as_bytes());
    let mut out = [0u8; 12];
    h.finalize_variable(&mut out).expect("buffer de 12 octeți");
    out.iter().map(|b| format!("{b:02x}")).collect()
}

fn map_trash(r: &rusqlite::Row) -> rusqlite::Result<TrashRow> {
    Ok(TrashRow {
        id: r.get(0)?,
        orig_path: r.get(1)?,
        trash_path: r.get(2)?,
        chash: r.get(3)?,
        name: r.get(4)?,
        size: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
        deleted: r.get(6)?,
        reason: r.get(7)?,
    })
}

const TRASH_COLS: &str = "id, orig_path, trash_path, chash, name, size, deleted, reason";

impl Store {
    // ------------------------------------------------------------- coș (metadate)
    pub fn trash_add(&self, orig_path: &str, trash_path: &str, chash: Option<&str>, name: &str, size: i64, reason: &str) -> Result<i64> {
        let con = self.db.open()?;
        con.execute(
            "INSERT INTO lib.trash(orig_path,trash_path,chash,name,size,deleted,reason) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![orig_path, trash_path, chash, name, size, now(), reason],
        )?;
        Ok(con.last_insert_rowid())
    }

    /// `None` = tot coșul (cele mai noi întâi).
    pub fn trash_get(&self, ids: Option<&[i64]>) -> Result<Vec<TrashRow>> {
        let con = self.db.open()?;
        let mut out = vec![];
        match ids {
            None => {
                let mut st = con.prepare(&format!("SELECT {TRASH_COLS} FROM lib.trash ORDER BY deleted DESC"))?;
                for r in st.query_map([], map_trash)? {
                    out.push(r?);
                }
            }
            Some(ids) => {
                for chunk in ids.chunks(500) {
                    let mut st = con.prepare(&format!("SELECT {TRASH_COLS} FROM lib.trash WHERE id IN ({})", qmarks(chunk.len())))?;
                    for r in st.query_map(params_from_iter(chunk.iter()), map_trash)? {
                        out.push(r?);
                    }
                }
            }
        }
        Ok(out)
    }

    /// (total, bytes, pagina)
    pub fn trash_list(&self, offset: usize, limit: usize) -> Result<(i64, i64, Vec<TrashRow>)> {
        let con = self.db.open()?;
        let mut st = con.prepare(&format!("SELECT {TRASH_COLS} FROM lib.trash ORDER BY deleted DESC, id DESC LIMIT ?1 OFFSET ?2"))?;
        let rows = st.query_map([limit as i64, offset as i64], map_trash)?.collect::<std::result::Result<Vec<_>, _>>()?;
        let (n, size): (i64, i64) = con.query_row("SELECT COUNT(*), COALESCE(SUM(size),0) FROM lib.trash", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((n, size, rows))
    }

    pub fn trash_delete_rows(&self, ids: &[i64]) -> Result<()> {
        let con = self.db.open()?;
        for id in ids {
            con.execute("DELETE FROM lib.trash WHERE id=?1", [id])?;
        }
        Ok(())
    }

    pub fn trash_expired(&self, cutoff: f64) -> Result<Vec<i64>> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT id FROM lib.trash WHERE deleted < ?1")?;
        let ids = st.query_map([cutoff], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(ids)
    }

    /// La restaurare: poza nu mai e „exclusă” (nici pe cale, nici pe conținut).
    pub fn clear_exclusion(&self, path: &str, chash: Option<&str>) -> Result<()> {
        self.db.open()?.execute("DELETE FROM lib.excluded WHERE path=?1 OR (chash IS NOT NULL AND chash=?2)", params![path, chash])?;
        Ok(())
    }

    /// Scoate poza din bibliotecă (fișierul rămâne pe disc). Implicit excluderea urmărește CONȚINUTUL;
    /// `by_hash=false` exclude doar această cale (pentru copii identice, când păstrezi alta).
    pub fn exclude(&self, id: i64, by_hash: bool) -> Result<bool> {
        let Some(row) = self.get(id)? else { return Ok(false) };
        let chash = if by_hash { self.ensure_chash(id)? } else { None };
        self.add_excluded(row["path"].as_str().unwrap_or(""), chash.as_deref())?;
        self.remove(&[id])?;
        Ok(true)
    }

    /// (nume album, [(cale, nume)]) — o singură cale pe conținut, în ordinea id-urilor. `None` dacă albumul nu există.
    pub fn album_files(&self, album_id: i64) -> Result<(Option<String>, Vec<(String, String)>)> {
        let con = self.db.open()?;
        let name: Option<String> = con.query_row("SELECT name FROM lib.albums WHERE id=?1", [album_id], |r| r.get(0)).ok();
        let mut st = con.prepare(
            "SELECT p.path, p.name FROM lib.album_items ai JOIN photos p ON p.chash=ai.chash WHERE ai.album_id=?1 GROUP BY ai.chash ORDER BY MIN(p.id)",
        )?;
        let mut files: Vec<(String, String)> = st.query_map([album_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<std::result::Result<_, _>>()?;
        // Aceeași regulă ca la servirea unei poze (`row_for`): după ce scoți un folder din setări, rândurile rămân în index până la
        // următoarea scanare, iar un symlink către exterior ar intra în .zip. Ce nu e sub un folder configurat se sare.
        let roots = self.cfg.get_folders();
        // un fișier absent nu poate scurge nimic: rămâne în listă ca exportul să-l numere la „lipsă”
        files.retain(|(p, _)| crate::media::under_roots(p, &roots) || !Path::new(p).exists());
        Ok((name, files))
    }

    // ------------------------------------------------------------- coș: păstrarea datelor derivate pentru restaurare rapidă
    /// Copiază rândul pozei (vector, metadate) și etichetele ei în `trash_stash`, legat de calea din coș.
    pub fn stash_photo(&self, id: i64, trash_path: &str) -> Result<bool> {
        let con = self.db.open()?;
        let n = con.execute(
            "INSERT OR REPLACE INTO trash_stash(trash_path,path,key,name,mtime,size,w,h,taken,fmt,chash,lat,lon,gps,kind,duration,dim,vec,tags) \
             SELECT ?1,p.path,p.key,p.name,p.mtime,p.size,p.w,p.h,p.taken,p.fmt,p.chash,p.lat,p.lon,p.gps,p.kind,p.duration,e.dim,e.vec, \
                    COALESCE((SELECT json_group_array(json_array(tag,kind)) FROM tags WHERE photo_id=p.id),'[]') \
             FROM photos p JOIN embeddings e ON e.photo_id=p.id WHERE p.id=?2",
            params![trash_path, id],
        )?;
        Ok(n > 0)
    }

    /// Reinserează în index poza din coș restaurată la `new_path` (același vector, aceeași miniatură), fără scanare.
    /// `false` = nu există date păstrate (ex. a fost pusă în coș de o versiune veche): poza se reindexează la scanare.
    pub fn unstash_photo(&self, trash_path: &str, new_path: &str) -> Result<bool> {
        let con = self.db.open()?;
        let row = con.query_row(
            "SELECT key,w,h,taken,fmt,vec,chash,lat,lon,gps,kind,duration,tags FROM trash_stash WHERE trash_path=?1",
            [trash_path],
            |r| {
                Ok((
                    r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<f64>>(3)?,
                    r.get::<_, Option<String>>(4)?, r.get::<_, Vec<u8>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, Option<f64>>(7)?,
                    r.get::<_, Option<f64>>(8)?, r.get::<_, Option<i64>>(9)?, r.get::<_, Option<String>>(10)?, r.get::<_, Option<f64>>(11)?,
                    r.get::<_, String>(12)?,
                ))
            },
        );
        let Ok((key, w, h, taken, fmt, emb, chash, lat, lon, gps, kind, duration, tags)) = row else { return Ok(false) };
        let md = std::fs::metadata(new_path)?;
        let mtime = md.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_secs_f64();
        let tags: Vec<(String, String)> = serde_json::from_str::<Vec<(String, String)>>(&tags).unwrap_or_default();
        let rec = crate::store::NewPhoto {
            path: new_path.to_string(),
            key,
            name: std::path::Path::new(new_path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            mtime,
            size: md.len() as i64,
            w: w.unwrap_or(0),
            h: h.unwrap_or(0),
            taken: taken.unwrap_or(mtime),
            fmt: fmt.unwrap_or_default(),
            chash: chash.unwrap_or_default(),
            lat,
            lon,
            gps: gps.unwrap_or(0),
            kind: kind.unwrap_or_else(|| "image".into()),
            duration,
            tags,
        };
        let v: Vec<f32> = emb.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        self.add(&[rec], &[v])?;
        con.execute("DELETE FROM trash_stash WHERE trash_path=?1", [trash_path])?;
        Ok(true)
    }

    /// Șterge datele păstrate ale unui element din coș (la golire definitivă) și miniatura, dacă nu o mai folosește nimeni.
    pub fn drop_stash(&self, trash_path: &str) -> Result<()> {
        let con = self.db.open()?;
        let key: Option<String> = con.query_row("SELECT key FROM trash_stash WHERE trash_path=?1", [trash_path], |r| r.get(0)).ok();
        con.execute("DELETE FROM trash_stash WHERE trash_path=?1", [trash_path])?;
        if let Some(k) = key {
            let used = con.query_row("SELECT 1 FROM photos WHERE key=?1 LIMIT 1", [&k], |_| Ok(())).is_ok()
                || con.query_row("SELECT 1 FROM trash_stash WHERE key=?1 LIMIT 1", [&k], |_| Ok(())).is_ok();
            if !used {
                let _ = std::fs::remove_file(self.thumb_path(&k));
                let _ = std::fs::remove_file(self.cfg.data_dir.join("full").join(format!("{k}.jpg")));
            }
        }
        Ok(())
    }

    /// Toate amprentele din bibliotecă (pentru import: ce există deja).
    pub fn all_chashes(&self) -> Result<std::collections::HashSet<String>> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT chash FROM photos WHERE chash IS NOT NULL")?;
        let hs = st.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(hs)
    }

    // ------------------------------------------------------------- duplicate
    pub fn ignored_keys(&self) -> Result<std::collections::HashSet<String>> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT key FROM lib.dup_ignored")?;
        let keys = st.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(keys)
    }

    pub fn ignore_group(&self, ids: &[i64]) -> Result<String> {
        let hs = self.chashes(ids)?;
        let key = group_key(hs.iter().map(|s| s.as_str()));
        self.db.open()?.execute("INSERT OR IGNORE INTO lib.dup_ignored VALUES(?1)", [&key])?;
        Ok(key)
    }

    /// (ids, matrice plată, dimensiune, chash-uri) pentru căutarea de aproape-duplicate. Doar imagini: un clip nu se grupează
    /// cu o poză (vectorul lui e media cadrelor); duplicatele EXACTE de videoclipuri se găsesc după amprentă.
    pub fn all_vectors(&self) -> Result<(Vec<i64>, Vec<f32>, usize, Vec<Option<String>>)> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT p.id, e.vec, p.chash FROM photos p JOIN embeddings e ON e.photo_id=p.id WHERE p.kind='image' ORDER BY p.id")?;
        let (mut ids, mut data, mut dim, mut hs) = (vec![], vec![], 0usize, vec![]);
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Option<String>>(2)?)))? {
            let (id, blob, ch) = r?;
            let v = blob.len() / 4;
            if dim == 0 {
                dim = v;
            }
            if v != dim {
                continue;
            }
            ids.push(id);
            hs.push(ch);
            data.extend(blob.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        }
        Ok((ids, data, dim, hs))
    }

    pub fn exact_groups(&self) -> Result<Vec<DupGroup>> {
        let ignored = self.ignored_keys()?;
        let con = self.db.open()?;
        let hs: Vec<String> = {
            let mut st = con.prepare("SELECT chash FROM photos WHERE chash IS NOT NULL GROUP BY chash HAVING COUNT(*)>1")?;
            let it = st.query_map([], |r| r.get::<_, String>(0))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let mut groups = vec![];
        for h in hs {
            let key = group_key([h.as_str()]);
            if ignored.contains(&key) {
                continue;
            }
            let mut st = con.prepare("SELECT id FROM photos WHERE chash=?1 ORDER BY id")?;
            let ids: Vec<i64> = st.query_map([&h], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<_, _>>()?;
            groups.push(DupGroup { key, kind: "exact".into(), score: 1.0, ids });
        }
        groups.sort_by(|a, b| b.ids.len().cmp(&a.ids.len()).then(a.ids[0].cmp(&b.ids[0])));
        Ok(groups)
    }

    /// Detalii pentru ecranul de revizuire + sugestia „păstrează”: rezoluție mai mare, apoi fișier mai mare.
    pub fn dup_members(&self, ids: &[i64]) -> Result<Vec<Value>> {
        let con = self.db.open()?;
        let mut rows: Vec<(i64, String, String, Option<i64>, Option<i64>, Option<i64>, Option<f64>, Option<String>)> = vec![];
        for chunk in ids.chunks(500) {
            let mut st = con.prepare(&format!("SELECT id,path,name,w,h,size,taken,chash FROM photos WHERE id IN ({})", qmarks(chunk.len())))?;
            for r in st.query_map(params_from_iter(chunk.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
            })? {
                rows.push(r?);
            }
        }
        let favs: std::collections::HashSet<i64> = {
            let mut s = std::collections::HashSet::new();
            for chunk in ids.chunks(500) {
                let mut st = con.prepare(&format!("SELECT p.id FROM photos p JOIN lib.favorites f ON f.chash=p.chash WHERE p.id IN ({})", qmarks(chunk.len())))?;
                for r in st.query_map(params_from_iter(chunk.iter()), |r| r.get::<_, i64>(0))? {
                    s.insert(r?);
                }
            }
            s
        };
        let mut mem: Vec<(i64, i64, String, Value)> = rows
            .into_iter()
            .map(|(id, path, name, w, h, size, taken, chash)| {
                let rel = self.rel(&path);
                let area = w.unwrap_or(0) * h.unwrap_or(0);
                let v = json!({"id": id, "name": name, "rel": rel, "w": w, "h": h, "size": size, "date": fmt_date(taken, false), "fav": favs.contains(&id), "chash": chash});
                (area, size.unwrap_or(0), rel.to_lowercase(), v)
            })
            .collect();
        mem.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        Ok(mem.into_iter().map(|m| m.3).collect())
    }

    /// La rezolvarea unui grup, favoritele/albumele/etichetele manuale ale copiilor trec la poza păstrată.
    pub fn merge_metadata(&self, keep_id: i64, others: &[i64]) -> Result<()> {
        let Some(keep) = self.ensure_chash(keep_id)? else { return Ok(()) };
        for o in others {
            let Some(h) = self.ensure_chash(*o)? else { continue };
            if h == keep {
                continue;
            }
            let con = self.db.open()?;
            con.execute("INSERT OR IGNORE INTO lib.user_tags SELECT ?1, tag FROM lib.user_tags WHERE chash=?2", params![keep, h])?;
            con.execute("INSERT OR IGNORE INTO lib.album_items SELECT album_id, ?1, added FROM lib.album_items WHERE chash=?2", params![keep, h])?;
            if con.query_row("SELECT 1 FROM lib.favorites WHERE chash=?1", [&h], |_| Ok(())).is_ok() {
                con.execute("INSERT OR IGNORE INTO lib.favorites VALUES(?1)", [&keep])?;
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
    use std::sync::Arc;

    fn setup() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&["C:\\Poze".to_string()]).unwrap();
        (tmp, Store::open(Arc::new(cfg)).unwrap())
    }

    fn mk(i: usize, chash: &str, w: i64, size: i64) -> NewPhoto {
        NewPhoto { path: format!("C:\\Poze\\p{i}.jpg"), key: format!("k{i}"), name: format!("p{i}"), chash: chash.into(), w, h: w, size, taken: 1.7e9, kind: "image".into(), ..Default::default() }
    }

    #[test]
    fn group_key_matches_python() {
        // valori produse de hashlib.blake2b("|".join(sorted(set(hs))).encode(), digest_size=12).hexdigest()
        assert_eq!(group_key(["h2", "h1", "h1"]), "92224471b315f8cfd85ce526");
        assert_eq!(group_key(["abc"]), "48b4f1f9042a2d5033b382b5");
        assert_eq!(group_key(["h1"]), "790f61f7fcdf6dbf8023b6ec");
    }

    #[test]
    fn trash_rows_lifecycle() {
        let (_t, s) = setup();
        let a = s.trash_add("C:\\Poze\\a.jpg", "C:\\Poze\\.t\\1_a.jpg", Some("ha"), "a.jpg", 100, "galerie").unwrap();
        let b = s.trash_add("C:\\Poze\\b.jpg", "C:\\Poze\\.t\\2_b.jpg", None, "b.jpg", 50, "duplicat").unwrap();
        let (n, size, rows) = s.trash_list(0, 10).unwrap();
        assert_eq!((n, size, rows.len()), (2, 150, 2));
        assert_eq!(s.trash_get(Some(&[a])).unwrap()[0].reason.as_deref(), Some("galerie"));
        assert_eq!(s.trash_get(None).unwrap().len(), 2);
        assert!(s.trash_expired(0.0).unwrap().is_empty());
        assert_eq!(s.trash_expired(now() + 10.0).unwrap().len(), 2);
        s.trash_delete_rows(&[a, b]).unwrap();
        assert_eq!(s.trash_list(0, 10).unwrap().0, 0);
    }

    #[test]
    fn exclusion_and_clearing() {
        let (_t, s) = setup();
        let ids = s.add(&[mk(0, "h0", 10, 1), mk(1, "h1", 10, 1)], &[vec![1.0, 0.0], vec![0.0, 1.0]]).unwrap();
        assert!(s.exclude(ids[0], true).unwrap());
        assert!(s.exclude(ids[1], false).unwrap()); // doar pe cale
        assert!(!s.exclude(9999, true).unwrap());
        let (paths, hashes) = s.excluded().unwrap();
        assert_eq!((paths.len(), hashes.len()), (2, 1));
        s.clear_exclusion("C:\\Poze\\p0.jpg", Some("h0")).unwrap();
        assert_eq!(s.excluded().unwrap().0.len(), 1);
        assert_eq!(s.ntotal(), 0);
    }

    #[test]
    fn exact_groups_members_ignore_and_merge() {
        let (_t, s) = setup();
        let v = vec![1.0f32, 0.0];
        let ids = s
            .add(&[mk(0, "same", 100, 500), mk(1, "same", 200, 900), mk(2, "same", 200, 400), mk(3, "solo", 50, 10)], &[v.clone(), v.clone(), v.clone(), v])
            .unwrap();
        let g = s.exact_groups().unwrap();
        assert_eq!((g.len(), g[0].ids.len(), g[0].kind.as_str()), (1, 3, "exact"));
        // sugestia „păstrează”: rezoluție mai mare, apoi fișier mai mare
        let m = s.dup_members(&g[0].ids).unwrap();
        assert_eq!(m.iter().map(|x| x["id"].as_i64().unwrap()).collect::<Vec<_>>(), vec![ids[1], ids[2], ids[0]]);
        // vectori: doar imagini
        let (vi, _, dim, hs) = s.all_vectors().unwrap();
        assert_eq!((vi.len(), dim, hs.len()), (4, 2, 4));
        // ignorare
        s.ignore_group(&g[0].ids).unwrap();
        assert!(s.exact_groups().unwrap().is_empty());
        // metadate combinate: etichetele/favoritele/albumele copiilor trec la poza păstrată
        s.add_user_tags("same", &["x".to_string()]).unwrap();
        let (a, b) = (s.create_album("Alb").unwrap(), 0);
        let _ = b;
        s.album_add(a, &[ids[3]]).unwrap();
        s.set_favorite(&[ids[3]], true).unwrap();
        s.merge_metadata(ids[0], &[ids[3]]).unwrap();
        assert!(s.list_photos(0, 10, "title", &crate::store::Filters { fav: true, ..Default::default() }).unwrap().1.iter().any(|c| c.id == ids[0]));
        assert!(s.list_albums().unwrap()[0]["count"].as_i64().unwrap() >= 2);
    }
}
