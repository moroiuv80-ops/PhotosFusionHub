//! Biblioteca utilizatorului din `library.db`: etichete, favorite, albume, căutări salvate, rotiri, evenimente,
//! export/import, backup, conturi și raportul de spațiu. Legate de CONȚINUT (chash), nu de cale.

use crate::util::{now};
use super::{Result, StoreError};
use rusqlite::{params, params_from_iter, Connection, ErrorCode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::config::normpath;
use crate::events::{group_events, MAX_SPAN_S};
use crate::hash::hash_file;
use crate::store::{clean_tag, fmt_date, Card, Filters, Store};
use crate::store::view::User;

const BACKUP_KEEP: usize = 7;
/// Copiile index.db sunt mari (≈250 MB la 65.000 de poze): doar ultimele două.
const INDEX_BACKUP_KEEP: usize = 2;
pub const SORTS: [&str; 4] = ["similarity", "date-desc", "date-asc", "title"];

fn verr(msg: &str) -> StoreError {
    StoreError::Invalid(msg.to_string())
}

/// Nume de album / căutare: spații normalizate, cel mult 60 de caractere.
pub fn album_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `str(spec.get(k) or "")`
fn sval(spec: &Value, k: &str) -> String {
    match spec.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if truthy(Some(v)) => v.to_string(),
        _ => String::new(),
    }
}

fn truncate(s: String, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Store {
    // ------------------------------------------------------------- amprente
    pub fn ensure_chash(&self, id: i64) -> Result<Option<String>> {
        self.ensure_chash_on(&self.db.open()?, id)
    }

    fn ensure_chash_on(&self, con: &Connection, id: i64) -> Result<Option<String>> {
        let row: Option<(Option<String>, String)> = con.query_row("SELECT chash, path FROM photos WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        let Some((chash, path)) = row else { return Ok(None) };
        if chash.is_some() {
            return Ok(chash);
        }
        let Ok(h) = hash_file(Path::new(&path)) else { return Ok(None) };
        con.execute("UPDATE photos SET chash=?1 WHERE id=?2", params![h, id])?;
        Ok(Some(h))
    }

    /// Amprentele pozelor (le calculează dacă lipsesc), fără dubluri, în ordine.
    /// O singură conexiune pentru tot lotul (înainte: una per id) și deduplicare în O(n), nu cu `contains` pe un vector.
    pub(crate) fn chashes(&self, ids: &[i64]) -> Result<Vec<String>> {
        let con = self.db.open()?;
        let (mut out, mut seen) = (Vec::with_capacity(ids.len()), std::collections::HashSet::new());
        for id in ids {
            if let Some(h) = self.ensure_chash_on(&con, *id)? {
                if seen.insert(h.clone()) {
                    out.push(h);
                }
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------- etichete
    pub fn add_tag(&self, id: i64, tag: &str) -> Result<bool> {
        let tag = clean_tag(tag);
        if tag.is_empty() {
            return Ok(false);
        }
        let Some(chash) = self.ensure_chash(id)? else { return Ok(false) };
        let con = self.db.open()?;
        con.execute("INSERT OR IGNORE INTO lib.user_tags VALUES(?1,?2)", params![chash, tag])?;
        con.execute("DELETE FROM lib.suppressed_tags WHERE chash=?1 AND tag=?2", params![chash, tag])?;
        Ok(true)
    }

    pub fn remove_tag(&self, id: i64, tag: &str) -> Result<()> {
        let tag = clean_tag(tag);
        let Some(chash) = self.ensure_chash(id)? else { return Ok(()) };
        let con = self.db.open()?;
        con.execute("DELETE FROM lib.user_tags WHERE chash=?1 AND tag=?2", params![chash, tag])?;
        let automatic = con.query_row("SELECT 1 FROM tags WHERE photo_id=?1 AND tag=?2", params![id, tag], |_| Ok(())).is_ok();
        if automatic {
            con.execute("INSERT OR IGNORE INTO lib.suppressed_tags VALUES(?1,?2)", params![chash, tag])?; // nu reapare la reindexare
        }
        Ok(())
    }

    pub fn set_favorite(&self, ids: &[i64], value: bool) -> Result<usize> {
        let hs = self.chashes(ids)?;
        let mut con = self.db.open()?;
        let tx = con.transaction()?; // un commit pentru tot lotul, nu unul per poză
        for h in &hs {
            if value {
                tx.execute("INSERT OR IGNORE INTO lib.favorites VALUES(?1)", [h])?;
            } else {
                tx.execute("DELETE FROM lib.favorites WHERE chash=?1", [h])?;
            }
        }
        tx.commit()?;
        Ok(hs.len())
    }

    pub fn set_archived(&self, ids: &[i64], value: bool) -> Result<usize> {
        let hs = self.chashes(ids)?;
        let mut con = self.db.open()?;
        let tx = con.transaction()?;
        for h in &hs {
            if value {
                tx.execute("INSERT OR IGNORE INTO lib.archived VALUES(?1)", [h])?;
            } else {
                tx.execute("DELETE FROM lib.archived WHERE chash=?1", [h])?;
            }
        }
        tx.commit()?;
        Ok(hs.len())
    }

// ------------------------------------------------------------- sugestii de stive (vezi `stacks.rs`)
    /// Pozele care pot intra într-o stivă: imagini cu amprentă, nearhivate și încă în nicio stivă.
    pub fn stack_candidates(&self) -> Result<Vec<crate::stacks::Cand>> {
        let con = self.db.open()?;
        let mut st = con.prepare(
            "SELECT id, path, name, taken, chash FROM photos WHERE kind='image' AND chash IS NOT NULL AND taken IS NOT NULL \
             AND chash NOT IN (SELECT chash FROM lib.stack_items) AND chash NOT IN (SELECT chash FROM lib.archived)",
        )?;
        let rows = st
            .query_map([], |r| Ok(crate::stacks::Cand { id: r.get(0)?, path: r.get(1)?, name: r.get(2)?, taken: r.get(3)?, chash: r.get(4)? }))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Vectorii (unitari) ai pozelor cerute; cele fără vector lipsesc din rezultat.
    pub fn vectors_of(&self, ids: &[i64]) -> Result<HashMap<i64, Vec<f32>>> {
        let con = self.db.open()?;
        let mut out = HashMap::new();
        for chunk in ids.chunks(500) {
            let mut st = con.prepare(&format!("SELECT photo_id, vec FROM embeddings WHERE photo_id IN ({})", vec!["?"; chunk.len()].join(",")))?;
            for r in st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))? {
                let (id, blob) = r?;
                out.insert(id, blob.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
            }
        }
        Ok(out)
    }

    /// „Ignoră” o sugestie de stivă: nu mai e propusă (cheia are prefixul `stk:`, deci nu atinge lista de duplicate).
    pub fn ignore_stack_suggestion(&self, ids: &[i64]) -> Result<String> {
        let hs = self.chashes(ids)?;
        let key = format!("stk:{}", crate::store::ops::group_key(hs.iter().map(|s| s.as_str())));
        self.db.open()?.execute("INSERT OR IGNORE INTO lib.dup_ignored VALUES(?1)", [&key])?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // invalidează sugestiile din cache
        Ok(key)
    }

    /// `stacks::suggest` cu rezultatul ținut minte cât timp biblioteca și pragul nu se schimbă.
    pub fn stack_suggestions(&self, thr: f64) -> Result<std::sync::Arc<Vec<crate::stacks::Suggestion>>> {
        let (rev, bits) = (self.rev(), thr.to_bits());
        if let Some((r, t, v)) = self.stack_cache.lock().map_err(|_| StoreError::Poisoned)?.as_ref() {
            if (*r, *t) == (rev, bits) {
                return Ok(v.clone());
            }
        }
        let v = std::sync::Arc::new(crate::stacks::suggest(self, thr)?);
        *self.stack_cache.lock().map_err(|_| StoreError::Poisoned)? = Some((rev, bits, v.clone()));
        Ok(v)
    }

    // ------------------------------------------------------------- stive
    /// Strânge pozele într-o stivă (cel puțin două `chash` diferite). Pozele care erau deja în alte stive se mută; stivele rămase cu
    /// mai puțin de două poze se desfac. Coperta e `cover` (dacă e printre ele), altfel prima poză din listă.
    pub fn create_stack(&self, ids: &[i64], kind: &str, cover: Option<i64>) -> Result<i64> {
        if !STACK_KINDS.contains(&kind) {
            return Err(StoreError::Invalid("Tip de stivă necunoscut.".into()));
        }
        let hs = self.chashes(ids)?;
        if hs.len() < 2 {
            return Err(StoreError::Invalid("O stivă are nevoie de cel puțin două poze diferite.".into()));
        }
        let cover_h = match cover {
            Some(c) => self.ensure_chash(c)?.filter(|h| hs.contains(h)).ok_or_else(|| StoreError::Invalid("Coperta trebuie să fie una dintre poze.".into()))?,
            None => hs[0].clone(),
        };
        let mut con = self.db.open()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut old: Vec<i64> = vec![];
        for h in &hs {
            if let Ok(s) = tx.query_row("SELECT stack_id FROM lib.stack_items WHERE chash=?1", [h], |r| r.get::<_, i64>(0)) {
                old.push(s);
            }
            tx.execute("DELETE FROM lib.stack_items WHERE chash=?1", [h])?;
        }
        tx.execute("INSERT INTO lib.stacks(cover, kind, created) VALUES(?1,?2,?3)", params![cover_h, kind, now()])?;
        let id = tx.last_insert_rowid();
        for h in &hs {
            tx.execute("INSERT INTO lib.stack_items(chash, stack_id) VALUES(?1,?2)", params![h, id])?;
        }
        old.sort_unstable();
        old.dedup();
        for s in old {
            prune_stack(&tx, s)?;
        }
        tx.commit()?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(id)
    }

    /// Desface stiva (pozele rămân, doar nu mai sunt grupate). `false` = nu exista.
    pub fn unstack(&self, stack_id: i64) -> Result<bool> {
        let mut con = self.db.open()?;
        let tx = con.transaction()?;
        tx.execute("DELETE FROM lib.stack_items WHERE stack_id=?1", [stack_id])?;
        let n = tx.execute("DELETE FROM lib.stacks WHERE id=?1", [stack_id])?;
        tx.commit()?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(n > 0)
    }

    /// Schimbă coperta; poza trebuie să fie membră a stivei.
    pub fn set_stack_cover(&self, stack_id: i64, photo_id: i64) -> Result<()> {
        let h = self.ensure_chash(photo_id)?.ok_or_else(|| StoreError::Invalid("Poză necunoscută.".into()))?;
        let con = self.db.open()?;
        if con.query_row("SELECT 1 FROM lib.stack_items WHERE stack_id=?1 AND chash=?2", params![stack_id, h], |_| Ok(())).is_err() {
            return Err(StoreError::Invalid("Poza nu face parte din această stivă.".into()));
        }
        con.execute("UPDATE lib.stacks SET cover=?1 WHERE id=?2", params![h, stack_id])?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// Scoate o poză din stiva ei (dacă era coperta, alt membru devine copertă; o stivă rămasă cu o poză se desface).
    pub fn remove_from_stack(&self, photo_id: i64) -> Result<bool> {
        let Some(h) = self.ensure_chash(photo_id)? else { return Ok(false) };
        let mut con = self.db.open()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Ok(s) = tx.query_row("SELECT stack_id FROM lib.stack_items WHERE chash=?1", [&h], |r| r.get::<_, i64>(0)) else { return Ok(false) };
        tx.execute("DELETE FROM lib.stack_items WHERE chash=?1", [&h])?;
        prune_stack(&tx, s)?;
        tx.commit()?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(true)
    }

    /// Stiva din care face parte poza: `{id, kind, cover, members: [Card…]}` (membrii care nu mai sunt în bibliotecă lipsesc); `None` = nu e în stivă.
    pub fn stack_info(&self, photo_id: i64) -> Result<Option<Value>> {
        let Some(h) = self.ensure_chash(photo_id)? else { return Ok(None) };
        let con = self.db.open()?;
        let Ok((sid, kind, cover_h)) = con.query_row(
            "SELECT s.id, s.kind, s.cover FROM lib.stack_items si JOIN lib.stacks s ON s.id=si.stack_id WHERE si.chash=?1",
            [&h],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
        ) else {
            return Ok(None);
        };
        let mut st = con.prepare("SELECT MIN(p.id) FROM photos p JOIN lib.stack_items si ON si.chash=p.chash WHERE si.stack_id=?1 GROUP BY p.chash ORDER BY MIN(p.taken), MIN(p.id)")?;
        let ids: Vec<i64> = st.query_map([sid], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<_, _>>()?;
        let cover: Option<i64> = con.query_row("SELECT MIN(id) FROM photos WHERE chash=?1", [&cover_h], |r| r.get(0)).unwrap_or(None);
        let mut cards = self.cards(&con, &ids)?;
        let members: Vec<Card> = ids.iter().filter_map(|i| cards.remove(i)).collect();
        Ok(Some(json!({"id": sid, "kind": kind, "cover": cover, "members": members})))
    }

    pub fn bulk_tag(&self, ids: &[i64], tag: &str, add: bool) -> Result<usize> {
        if clean_tag(tag).is_empty() {
            return Ok(0);
        }
        let mut n = 0;
        for id in ids {
            if add {
                n += self.add_tag(*id, tag)? as usize;
            } else {
                self.remove_tag(*id, tag)?;
                n += 1;
            }
        }
        Ok(n)
    }

    // ------------------------------------------------------------- albume
    pub fn list_albums(&self) -> Result<Vec<Value>> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT id, name FROM lib.albums ORDER BY name COLLATE NOCASE")?;
        let rows: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        let mut out = vec![];
        for (id, name) in rows {
            let count: i64 = con.query_row(
                "SELECT COUNT(*) FROM photos p WHERE p.chash IN (SELECT chash FROM lib.album_items WHERE album_id=?1)",
                [id],
                |r| r.get(0),
            )?;
            let cover: Option<i64> = con
                .query_row(
                    "SELECT p.id FROM lib.album_items ai JOIN photos p ON p.chash=ai.chash WHERE ai.album_id=?1 ORDER BY ai.added DESC LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .ok();
            out.push(json!({"id": id, "name": name, "count": count, "cover": cover}));
        }
        Ok(out)
    }

    pub fn create_album(&self, name: &str) -> Result<i64> {
        let name = album_name(name);
        if name.is_empty() {
            return Err(verr("Numele albumului e gol."));
        }
        let con = self.db.open()?;
        if let Ok(id) = con.query_row("SELECT id FROM lib.albums WHERE name=?1", [&name], |r| r.get::<_, i64>(0)) {
            return Ok(id);
        }
        con.execute("INSERT INTO lib.albums(name, created) VALUES(?1,?2)", params![name, now()])?;
        Ok(con.last_insert_rowid())
    }

    pub fn rename_album(&self, id: i64, name: &str) -> Result<()> {
        let name = album_name(name);
        if name.is_empty() {
            return Err(verr("Numele albumului e gol."));
        }
        let con = self.db.open()?;
        if con.query_row("SELECT 1 FROM lib.albums WHERE name=?1 AND id<>?2", params![name, id], |_| Ok(())).is_ok() {
            return Err(verr("Există deja un album cu acest nume."));
        }
        con.execute("UPDATE lib.albums SET name=?1 WHERE id=?2", params![name, id])?;
        Ok(())
    }

    pub fn delete_album(&self, id: i64) -> Result<()> {
        let con = self.db.open()?;
        con.execute("DELETE FROM lib.album_items WHERE album_id=?1", [id])?;
        con.execute("DELETE FROM lib.albums WHERE id=?1", [id])?;
        Ok(())
    }

    /// Adaugă pozele în album; `Ok(None)` dacă albumul nu există.
    pub fn album_add(&self, album_id: i64, ids: &[i64]) -> Result<Option<usize>> {
        let hs = self.chashes(ids)?;
        let con = self.db.open()?;
        if con.query_row("SELECT 1 FROM lib.albums WHERE id=?1", [album_id], |_| Ok(())).is_err() {
            return Ok(None);
        }
        let mut n = 0;
        for h in hs {
            n += con.execute("INSERT OR IGNORE INTO lib.album_items VALUES(?1,?2,?3)", params![album_id, h, now()])?;
        }
        Ok(Some(n))
    }

    pub fn album_remove(&self, album_id: i64, ids: &[i64]) -> Result<usize> {
        let hs = self.chashes(ids)?;
        let con = self.db.open()?;
        let mut n = 0;
        for h in hs {
            n += con.execute("DELETE FROM lib.album_items WHERE album_id=?1 AND chash=?2", params![album_id, h])?;
        }
        Ok(n)
    }

    /// Album cu toate pozele dintr-un interval (ex.: un eveniment). -> (id_album, adăugate)
    pub fn album_from_range(&self, name: &str, t0: f64, t1: f64, include_video: bool) -> Result<(i64, usize)> {
        let aid = self.create_album(name)?;
        let con = self.db.open()?;
        let sql = format!(
            "INSERT OR IGNORE INTO lib.album_items SELECT ?1, chash, ?2 FROM photos WHERE taken BETWEEN ?3 AND ?4 AND chash IS NOT NULL{}",
            if include_video { "" } else { " AND COALESCE(kind,'image')='image'" }
        );
        let added = con.execute(&sql, params![aid, now(), t0, t1])?;
        Ok((aid, added))
    }

    // ------------------------------------------------------------- căutări salvate (albume inteligente)
    /// Normalizează definiția unei căutări salvate; doar chei cunoscute, valori validate.
    pub fn clean_spec(&self, spec: &Value) -> Result<Value> {
        for k in ["df", "dt"] {
            let v = sval(spec, k);
            if !v.is_empty() {
                self.check_filters(&Filters { df: if k == "df" { Some(v.clone()) } else { None }, dt: if k == "dt" { Some(v) } else { None }, ..Default::default() })
                    .map_err(|_| verr("Dată invalidă: folosește formatul AAAA-LL-ZZ."))?;
            }
        }
        let k_res = match spec.get("k") {
            Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x != 0.0) => n.as_f64().unwrap_or(60.0) as i64,
            Some(Value::String(s)) if !s.is_empty() => s.trim().parse::<i64>().unwrap_or(60),
            _ => 60,
        }
        .clamp(1, 1000);
        let sort = spec.get("sort").and_then(|s| s.as_str()).filter(|s| SORTS.contains(s)).unwrap_or("similarity");
        let nl_off = matches!(spec.get("nl"), Some(Value::Number(n)) if n.as_f64() == Some(0.0))
            || matches!(spec.get("nl"), Some(Value::Bool(false)))
            || matches!(spec.get("nl"), Some(Value::String(s)) if s == "0");
        Ok(json!({
            "q": truncate(sval(spec, "q").trim().to_string(), 500),
            "tag": if truthy(spec.get("tag")) { clean_tag(&sval(spec, "tag")) } else { String::new() },
            "album": truncate(sval(spec, "album"), 60),
            "fav": truthy(spec.get("fav")),
            "folder": truncate(sval(spec, "folder"), 1000),
            "folder_label": truncate(sval(spec, "folder_label"), 200),
            "df": sval(spec, "df"), "dt": sval(spec, "dt"),
            "sort": sort, "k": k_res, "nl": if nl_off { 0 } else { 1 }, "video": truthy(spec.get("video")),
        }))
    }

    /// Calea absolută a unui folder -> cheia „idx:rel” din lista curentă de foldere scanate (sau None).
    pub fn folder_key_for_path(&self, path: &str) -> Option<String> {
        if path.is_empty() {
            return None;
        }
        let p = normpath(path);
        let pl = p.to_lowercase();
        for (idx, root) in self.cfg.get_folders().iter().enumerate() {
            let r = normpath(root);
            let rl = r.to_lowercase();
            if pl == rl {
                return Some(format!("{idx}:"));
            }
            let pre = format!("{}\\", rl.trim_end_matches('\\'));
            if pl.starts_with(&pre) {
                let rel: String = p.chars().skip(pre.chars().count()).collect();
                return Some(format!("{idx}:{}", rel.replace('\\', "/")));
            }
        }
        None
    }

    pub fn saved_upsert(&self, name: &str, spec: &Value) -> Result<i64> {
        let name = album_name(name);
        if name.is_empty() {
            return Err(verr("Numele căutării salvate e gol."));
        }
        let data = serde_json::to_string(&self.clean_spec(spec)?)?;
        let con = self.db.open()?;
        if let Ok(id) = con.query_row("SELECT id FROM lib.saved_searches WHERE name=?1", [&name], |r| r.get::<_, i64>(0)) {
            con.execute("UPDATE lib.saved_searches SET spec=?1 WHERE id=?2", params![data, id])?;
            return Ok(id);
        }
        con.execute("INSERT INTO lib.saved_searches(name,spec,created) VALUES(?1,?2,?3)", params![name, data, now()])?;
        Ok(con.last_insert_rowid())
    }

    pub fn saved_rename(&self, id: i64, name: &str) -> Result<()> {
        let name = album_name(name);
        if name.is_empty() {
            return Err(verr("Numele căutării salvate e gol."));
        }
        let con = self.db.open()?;
        if con.query_row("SELECT 1 FROM lib.saved_searches WHERE name=?1 AND id<>?2", params![name, id], |_| Ok(())).is_ok() {
            return Err(verr("Există deja o căutare salvată cu acest nume."));
        }
        con.execute("UPDATE lib.saved_searches SET name=?1 WHERE id=?2", params![name, id])?;
        Ok(())
    }

    pub fn saved_delete(&self, id: i64) -> Result<()> {
        self.db.open()?.execute("DELETE FROM lib.saved_searches WHERE id=?1", [id])?;
        Ok(())
    }

    /// Căutările salvate, cu elementele „rezolvate” pe starea curentă (album după nume, folder după cale) și numărul de poze
    /// pentru cele fără text (cele cu text cer modelul, deci numărul nu se calculează aici).
    pub fn saved_list(&self) -> Result<Vec<Value>> {
        let con = self.db.open()?;
        let rows: Vec<(i64, String, String)> = {
            let mut st = con.prepare("SELECT id, name, spec FROM lib.saved_searches ORDER BY name COLLATE NOCASE")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let albums: HashMap<String, i64> = {
            let mut st = con.prepare("SELECT id, name FROM lib.albums")?;
            let it = st.query_map([], |r| Ok((r.get::<_, String>(1)?.to_lowercase(), r.get::<_, i64>(0)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let mut out = vec![];
        for (id, name, spec_json) in rows {
            let spec: Value = serde_json::from_str(&spec_json).unwrap_or(json!({}));
            let album = spec["album"].as_str().unwrap_or("");
            let folder = spec["folder"].as_str().unwrap_or("");
            let album_id = if album.is_empty() { None } else { albums.get(&album.to_lowercase()).copied() };
            let fkey = if folder.is_empty() { None } else { self.folder_key_for_path(folder) };
            let broken = (!album.is_empty() && album_id.is_none()) || (!folder.is_empty() && fkey.is_none());
            let mut count = Value::Null;
            if spec["q"].as_str().unwrap_or("").is_empty() && !broken {
                let nz = |k: &str| spec[k].as_str().filter(|s| !s.is_empty()).map(String::from);
                let f = Filters { tag: nz("tag"), album: album_id, fav: truthy(spec.get("fav")), folder: fkey.clone(), df: nz("df"), dt: nz("dt"), ..Default::default() };
                count = json!(self.list_photos(0, 1, "date-desc", &f)?.0);
            }
            out.push(json!({"id": id, "name": name, "spec": spec, "count": count, "broken": broken,
                            "resolved": {"album_id": album_id, "folder_key": fkey}}));
        }
        Ok(out)
    }

    // ------------------------------------------------------------- evenimente
    pub fn gps_pending(&self) -> Result<i64> {
        Ok(self.db.open()?.query_row("SELECT COUNT(*) FROM photos WHERE gps IS NULL", [], |r| r.get(0))?)
    }

    /// Evenimente după timp ȘI loc. -> (total, ascunse, pagina cerută). `place.name` îl adaugă API-ul (din `Geo`).
    /// Sugestiile care au deja album (creat din ele) nu se mai arată: `ascunse` = câte grupuri au fost scoase din listă.
    pub fn events(&self, gap_hours: f64, min_n: usize, offset: usize, limit: usize, km: f64, trip_days: f64, include_video: bool) -> Result<(usize, usize, Vec<Value>)> {
        let gap = gap_hours.clamp(0.25, 24.0 * 30.0) * 3600.0;
        let con = self.db.open()?;
        let sql = format!(
            "SELECT id, taken, lat, lon FROM photos WHERE taken >= 631152000 {}ORDER BY taken, id",
            if include_video { "" } else { "AND COALESCE(kind,'image')='image' " }
        );
        let rows: Vec<crate::events::Row> = {
            let mut st = con.prepare(&sql)?;
            let it = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, Option<f64>>(3)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let mut groups: Vec<_> = group_events(&rows, gap, km, trip_days * 86400.0, MAX_SPAN_S).into_iter().filter(|g| g.n >= min_n.max(2)).collect();
        groups.sort_by(|a, b| b.t0.partial_cmp(&a.t0).unwrap_or(std::cmp::Ordering::Equal));
        // Un album „acoperă” un eveniment dacă are ≥80% din pozele lui ȘI cel puțin jumătate din pozele albumului sunt în interval:
        // un album creat din sugestie (`album_from_range`) are 100%/100%, iar unul larg (ex. un an întreg) nu ascunde evenimentele pe care nu le-a creat nimeni din sugestie.
        let covers = {
            let mut st = con.prepare(&format!(
                "SELECT ai.album_id, p.taken FROM lib.album_items ai JOIN photos p ON p.chash=ai.chash WHERE p.taken >= 631152000 {}ORDER BY ai.album_id, p.taken",
                if include_video { "" } else { "AND COALESCE(p.kind,'image')='image' " }
            ))?;
            let mut per: Vec<Vec<f64>> = vec![];
            let mut last = None;
            for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))? {
                let (a, t) = r?;
                if last != Some(a) { per.push(vec![]); last = Some(a); }
                per.last_mut().expect("tocmai adăugat").push(t);
            }
            per
        };
        let before = groups.len();
        groups.retain(|g| !covers.iter().any(|t| {
            let inside = t.partition_point(|x| *x <= g.t1) - t.partition_point(|x| *x < g.t0);
            inside * 5 >= g.n * 4 && inside * 2 >= t.len()
        }));
        let hidden = before - groups.len();
        let total = groups.len();
        let mut items = vec![];
        for g in groups.iter().skip(offset).take(limit) {
            let hint: Option<String> = con
                .query_row(
                    "SELECT t.tag FROM tags t JOIN photos p ON p.id=t.photo_id WHERE p.taken BETWEEN ?1 AND ?2 AND t.kind='folder' \
                     GROUP BY t.tag ORDER BY COUNT(*) DESC LIMIT 1",
                    params![g.t0, g.t1],
                    |r| r.get(0),
                )
                .ok();
            let place = if g.n_gps > 0 { json!({"lat": g.lat, "lon": g.lon, "n_gps": g.n_gps}) } else { Value::Null };
            items.push(json!({"t0": g.t0, "t1": g.t1, "n": g.n, "cover": g.cover, "hint": hint.unwrap_or_default(), "place": place}));
        }
        Ok((total, hidden, items))
    }

    // ------------------------------------------------------------- rotații non-destructive
    pub fn get_rotation(&self, chash: &str) -> Result<i64> {
        Ok(self.db.open()?.query_row("SELECT degrees FROM lib.rotations WHERE chash=?1", [chash], |r| r.get(0)).unwrap_or(0))
    }

    /// Setează rotația (0 șterge înregistrarea).
    pub fn set_rotation(&self, chash: &str, degrees: i64) -> Result<()> {
        let d = degrees.rem_euclid(360);
        let con = self.db.open()?;
        if d == 0 {
            con.execute("DELETE FROM lib.rotations WHERE chash=?1", [chash])?;
        } else {
            let t = now();
            con.execute(
                "INSERT INTO lib.rotations(chash, degrees, created, updated) VALUES(?1,?2,?3,?3) ON CONFLICT(chash) DO UPDATE SET degrees=?2, updated=?3",
                params![chash, d, t],
            )?;
        }
        Ok(())
    }

    // ------------------------------------------------------------- export / import / backup
    pub fn export_library(&self) -> Result<Value> {
        let con = self.db.open()?;
        let pairs = |sql: &str| -> Result<Vec<Value>> {
            let mut st = con.prepare(sql)?;
            let it = st.query_map([], |r| Ok(json!([r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?])))?;
            Ok(it.collect::<std::result::Result<_, _>>()?)
        };
        let singles = |sql: &str| -> Result<Vec<Value>> {
            let mut st = con.prepare(sql)?;
            let it = st.query_map([], |r| Ok(json!(r.get::<_, String>(0)?)))?;
            Ok(it.collect::<std::result::Result<_, _>>()?)
        };
        let albums: Vec<(i64, String)> = {
            let mut st = con.prepare("SELECT id, name FROM lib.albums")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let mut alb = vec![];
        for (id, name) in albums {
            let mut st = con.prepare("SELECT chash FROM lib.album_items WHERE album_id=?1")?;
            let items: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
            alb.push(json!({"name": name, "items": items}));
        }
        let saved: Vec<Value> = {
            let mut st = con.prepare("SELECT name, spec FROM lib.saved_searches")?;
            let it = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            it.filter_map(|r| r.ok()).map(|(n, s)| json!({"name": n, "spec": serde_json::from_str::<Value>(&s).unwrap_or(json!({}))})).collect()
        };
        let rotations: Vec<Value> = {
            let mut st = con.prepare("SELECT chash, degrees FROM lib.rotations")?;
            let it = st.query_map([], |r| Ok(json!([r.get::<_, String>(0)?, r.get::<_, i64>(1)?])))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let stacks: Vec<Value> = {
            let mut st = con.prepare("SELECT id, cover, kind FROM lib.stacks")?;
            let rows: Vec<(i64, String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
            let mut out = vec![];
            for (id, cover, kind) in rows {
                let mut it = con.prepare("SELECT chash FROM lib.stack_items WHERE stack_id=?1")?;
                let items: Vec<String> = it.query_map([id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
                out.push(json!({"cover": cover, "kind": kind, "items": items}));
            }
            out
        };
        // persoanele și relațiile nu intră: depind de id-urile locale ale fețelor; pentru ele există copia completă `backup_library`
        Ok(json!({
            "format": "photofusionhub-library", "version": 2,
            "exported": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
            "archived": singles("SELECT chash FROM lib.archived")?,
            "rotations": rotations,
            "stacks": stacks,
            "user_tags": pairs("SELECT chash, tag FROM lib.user_tags")?,
            "suppressed_tags": pairs("SELECT chash, tag FROM lib.suppressed_tags")?,
            "excluded": pairs("SELECT path, chash FROM lib.excluded")?,
            "favorites": singles("SELECT chash FROM lib.favorites")?,
            "albums": alb,
            "dup_ignored": singles("SELECT key FROM lib.dup_ignored")?,
            "saved_searches": saved,
        }))
    }

    pub fn import_library(&self, data: &Value) -> Result<Value> {
        let fmt = data.get("format").and_then(|f| f.as_str());
        if !matches!(fmt, Some("photofusionhub-library") | Some("gemmalens-library")) {
            return Err(verr("Fișier de bibliotecă invalid."));
        }
        self.backup_library(true)?;
        let (mut tags, mut supp, mut excl, mut fav, mut albums, mut saved) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        let mut con = self.db.open()?;
        let tx = con.transaction()?;
        let arr = |k: &str| data.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let text = |v: &Value| v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
        for p in arr("user_tags") {
            if let Some(pair) = p.as_array().filter(|a| a.len() == 2) {
                tags += tx.execute("INSERT OR IGNORE INTO lib.user_tags VALUES(?1,?2)", params![text(&pair[0]), clean_tag(&text(&pair[1]))])?;
            }
        }
        for p in arr("suppressed_tags") {
            if let Some(pair) = p.as_array().filter(|a| a.len() == 2) {
                supp += tx.execute("INSERT OR IGNORE INTO lib.suppressed_tags VALUES(?1,?2)", params![text(&pair[0]), clean_tag(&text(&pair[1]))])?;
            }
        }
        for p in arr("excluded") {
            if let Some(pair) = p.as_array().filter(|a| a.len() == 2) {
                let ch = pair[1].as_str().map(String::from);
                excl += tx.execute("INSERT OR IGNORE INTO lib.excluded(path, chash) VALUES(?1,?2)", params![text(&pair[0]), ch])?;
            }
        }
        for c in arr("favorites") {
            fav += tx.execute("INSERT OR IGNORE INTO lib.favorites VALUES(?1)", [text(&c)])?;
        }
        for alb in arr("albums") {
            let name = album_name(alb.get("name").and_then(|n| n.as_str()).unwrap_or(""));
            if name.is_empty() {
                continue;
            }
            let aid = match tx.query_row("SELECT id FROM lib.albums WHERE name=?1", [&name], |r| r.get::<_, i64>(0)) {
                Ok(id) => id,
                Err(_) => {
                    tx.execute("INSERT INTO lib.albums(name, created) VALUES(?1,?2)", params![name, now()])?;
                    albums += 1;
                    tx.last_insert_rowid()
                }
            };
            for c in alb.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default() {
                tx.execute("INSERT OR IGNORE INTO lib.album_items VALUES(?1,?2,?3)", params![aid, text(&c), now()])?;
            }
        }
        for k in arr("dup_ignored") {
            tx.execute("INSERT OR IGNORE INTO lib.dup_ignored VALUES(?1)", [text(&k)])?;
        }
        let (mut arch, mut rots, mut stks) = (0usize, 0usize, 0usize);
        for c in arr("archived") {
            arch += tx.execute("INSERT OR IGNORE INTO lib.archived VALUES(?1)", [text(&c)])?;
        }
        for p in arr("rotations") {
            // o rotație deja setată aici are prioritate
            let d = p.get(1).and_then(|d| d.as_i64()).map(|d| d.rem_euclid(360)).filter(|d| *d != 0);
            if let (Some(c), Some(d)) = (p.get(0).and_then(|c| c.as_str()), d) {
                rots += tx.execute("INSERT OR IGNORE INTO lib.rotations(chash, degrees, created, updated) VALUES(?1,?2,?3,?3)", params![c, d, now()])?;
            }
        }
        for s in arr("stacks") {
            let kind = s.get("kind").and_then(|k| k.as_str()).filter(|k| STACK_KINDS.contains(k));
            let (Some(kind), Some(cover)) = (kind, s.get("cover").and_then(|c| c.as_str())) else { continue };
            // doar pozele care nu sunt deja într-o stivă locală; sub două poze nu se creează nimic
            let mut free: Vec<String> = vec![];
            for c in s.get("items").and_then(|i| i.as_array()).into_iter().flatten().filter_map(|c| c.as_str()) {
                let taken = tx.query_row("SELECT 1 FROM lib.stack_items WHERE chash=?1", [c], |_| Ok(())).is_ok();
                if !taken && !free.iter().any(|f| f == c) {
                    free.push(c.to_string());
                }
            }
            if free.len() < 2 {
                continue;
            }
            let cover = if free.iter().any(|f| f == cover) { cover.to_string() } else { free[0].clone() };
            tx.execute("INSERT INTO lib.stacks(cover, kind, created) VALUES(?1,?2,?3)", params![cover, kind, now()])?;
            let sid = tx.last_insert_rowid();
            for h in &free {
                tx.execute("INSERT INTO lib.stack_items(chash, stack_id) VALUES(?1,?2)", params![h, sid])?;
            }
            stks += 1;
        }
        for it in arr("saved_searches") {
            let Ok(spec) = self.clean_spec(it.get("spec").unwrap_or(&json!({}))) else { continue };
            let name = album_name(it.get("name").and_then(|n| n.as_str()).unwrap_or(""));
            if !name.is_empty() {
                saved += tx.execute(
                    "INSERT OR IGNORE INTO lib.saved_searches(name,spec,created) VALUES(?1,?2,?3)",
                    params![name, serde_json::to_string(&spec)?, now()],
                )?;
            }
        }
        tx.commit()?;
        self.rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // arhiva și stivele schimbă ce se vede în galerie
        Ok(json!({"user_tags": tags, "suppressed_tags": supp, "excluded": excl, "favorites": fav, "albums": albums, "saved": saved, "archived": arch, "rotations": rots, "stacks": stks}))
    }

    /// Are library.db ceva ce nu se poate reconstrui din poze? Doar atunci merită un backup automat.
    /// Contează și arborele (persoane/relații), conturile, stivele, rotirile și arhiva, nu doar etichetele și albumele.
    fn has_library_data(&self) -> Result<bool> {
        let con = self.db.open()?;
        // numele sunt constante; un tabel care lipsește ar fi o eroare, nu „zero”, ca să nu pierdem tăcut backup-ul
        let sql = ["user_tags", "suppressed_tags", "excluded", "favorites", "albums", "saved_searches", "people", "users", "stacks", "rotations", "archived"]
            .iter()
            .map(|t| format!("EXISTS(SELECT 1 FROM lib.{t})"))
            .collect::<Vec<_>>()
            .join(" OR ");
        Ok(con.query_row(&format!("SELECT {sql}"), [], |r| r.get(0))?)
    }

    /// Copie de siguranță a library.db (VACUUM INTO). Maxim una la 12 ore; păstrează ultimele 7.
    pub fn backup_library(&self, force: bool) -> Result<Option<PathBuf>> {
        if !force && !self.has_library_data()? {
            return Ok(None);
        }
        self.rotating_backup(&self.db.lib_path, "library-", BACKUP_KEEP, force)
    }

    /// Copie rulantă a index.db (`backups/index-auto-*.db`): vectorii înseamnă ore sau zile de calcul. Un index fără vectori nu se copiază.
    pub fn backup_index(&self, force: bool) -> Result<Option<PathBuf>> {
        if self.ntotal() == 0 {
            return Ok(None);
        }
        self.rotating_backup(&self.db.index_path, "index-auto-", INDEX_BACKUP_KEEP, force)
    }

    /// `VACUUM INTO backups/<prefix><dată>.db`, păstrând ultimele `keep`; fără `force`, cel mult una la 12 ore. Se scrie întâi în `.part`
    /// (o copie întreruptă nu ajunge în listă și nu scoate una bună) și doar dacă pe disc e loc de 4× baza.
    fn rotating_backup(&self, src: &Path, prefix: &str, keep: usize, force: bool) -> Result<Option<PathBuf>> {
        let bdir = self.cfg.data_dir.join("backups");
        std::fs::create_dir_all(&bdir)?;
        let mut existing: Vec<PathBuf> = std::fs::read_dir(&bdir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix) && n.to_string_lossy().ends_with(".db")))
            .collect();
        existing.sort();
        if !force {
            if let Some(last) = existing.last() {
                let age = std::fs::metadata(last).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(u64::MAX);
                if age < 12 * 3600 {
                    return Ok(None);
                }
            }
        }
        let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
        if fs2::available_space(&bdir).is_ok_and(|free| free < size.saturating_mul(4)) {
            return Err(verr("prea puțin spațiu liber pentru copia de siguranță"));
        }
        // milisecunde în nume: ordinea alfabetică e cronologică (cu sufixul `-N` dintre două copii din aceeași secundă, rotația ar fi scos-o pe cea mai nouă)
        let stamp = || chrono::Local::now().format("%Y%m%d-%H%M%S%3f");
        let mut dst = bdir.join(format!("{prefix}{}.db", stamp()));
        let mut i = 1;
        while dst.exists() {
            dst = bdir.join(format!("{prefix}{}-{i}.db", stamp()));
            i += 1;
        }
        let part = dst.with_extension("part");
        let _ = std::fs::remove_file(&part); // rest dintr-o copie întreruptă (VACUUM INTO refuză un fișier existent)
        if let Err(e) = Connection::open(src).and_then(|con| con.execute("VACUUM INTO ?1", [part.to_string_lossy().as_ref()])) {
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
        std::fs::rename(&part, &dst)?;
        existing.push(dst.clone());
        existing.sort();
        let excess = existing.len().saturating_sub(keep);
        for old in existing.into_iter().take(excess) {
            let _ = std::fs::remove_file(old);
        }
        Ok(Some(dst))
    }

    // ------------------------------------------------------------- conturi
    pub fn add_user(&self, username: &str, pw_hash: &str, role: &str) -> Result<i64> {
        let con = self.db.open()?;
        match con.execute("INSERT INTO lib.users(username, pw_hash, role, created) VALUES(?1,?2,?3,?4)", params![username, pw_hash, role, now()]) {
            Ok(_) => Ok(con.last_insert_rowid()),
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => Err(verr("Există deja un utilizator cu acest nume.")),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list_users(&self) -> Result<Vec<Value>> {
        let con = self.db.open()?;
        let mut st = con.prepare("SELECT id, username, role, disabled, created, last_login, first_name, last_name FROM lib.users ORDER BY username COLLATE NOCASE")?;
        let it = st.query_map([], |r| {
            Ok(json!({"id": r.get::<_, i64>(0)?, "username": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "disabled": r.get::<_, i64>(3)?,
                      "created": r.get::<_, f64>(4)?, "last_login": r.get::<_, Option<f64>>(5)?, "first_name": r.get::<_, String>(6)?, "last_name": r.get::<_, String>(7)?}))
        })?;
        Ok(it.collect::<std::result::Result<_, _>>()?)
    }

    pub fn get_user(&self, uid: i64) -> Result<Option<User>> {
        Ok(self
            .db
            .open()?
            .query_row("SELECT id,username,pw_hash,role,disabled,first_name,last_name FROM lib.users WHERE id=?1", [uid], |r| {
                Ok(User { id: r.get(0)?, username: r.get(1)?, pw_hash: r.get(2)?, role: r.get(3)?, disabled: r.get::<_, i64>(4)? != 0, first_name: r.get(5)?, last_name: r.get(6)? })
            })
            .ok())
    }

    /// Preferințele contului (JSON: `lang`, `theme`); `{}` dacă nu există.
    pub fn prefs(&self, uid: i64) -> Result<Value> {
        let s: String = self.db.open()?.query_row("SELECT prefs FROM lib.users WHERE id=?1", [uid], |r| r.get(0)).unwrap_or_default();
        Ok(serde_json::from_str(&s).unwrap_or_else(|_| json!({})))
    }

    pub fn set_prefs(&self, uid: i64, prefs: &Value) -> Result<bool> {
        Ok(self.db.open()?.execute("UPDATE lib.users SET prefs=?1 WHERE id=?2", params![prefs.to_string(), uid])? > 0)
    }

    pub fn set_profile(&self, uid: i64, first: &str, last: &str) -> Result<bool> {
        Ok(self.db.open()?.execute("UPDATE lib.users SET first_name=?1, last_name=?2 WHERE id=?3", params![first, last, uid])? > 0)
    }

    pub fn update_user(&self, uid: i64, role: Option<&str>, pw_hash: Option<&str>, disabled: Option<bool>) -> Result<bool> {
        let mut sets: Vec<&str> = vec![];
        let mut args: Vec<rusqlite::types::Value> = vec![];
        if let Some(r) = role {
            sets.push("role=?");
            args.push(r.to_string().into());
        }
        if let Some(h) = pw_hash {
            sets.push("pw_hash=?");
            args.push(h.to_string().into());
        }
        if let Some(d) = disabled {
            sets.push("disabled=?");
            args.push((d as i64).into());
        }
        if sets.is_empty() {
            return Ok(false);
        }
        args.push(uid.into());
        let sql = format!("UPDATE lib.users SET {} WHERE id=?", sets.join(", "));
        Ok(self.db.open()?.execute(&sql, params_from_iter(args.iter()))? > 0)
    }

    pub fn delete_user(&self, uid: i64) -> Result<bool> {
        Ok(self.db.open()?.execute("DELETE FROM lib.users WHERE id=?1", [uid])? > 0)
    }

    // ------------------------------------------------------------- raport de spațiu
    fn thumbs_bytes(&self) -> u64 {
        let mut total = 0;
        for sub in ["thumbs", "full"] {
            for e in walkdir::WalkDir::new(self.cfg.data_dir.join(sub)).into_iter().flatten() {
                if e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "jpg") {
                    total += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
            }
        }
        total
    }

    pub fn space_report(&self, largest: usize) -> Result<Value> {
        let con = self.db.open()?;
        let (n, total, avg): (i64, i64, f64) =
            con.query_row("SELECT COUNT(*), COALESCE(SUM(size),0), COALESCE(AVG(size),0) FROM photos", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let years: Vec<Value> = {
            let mut st = con.prepare(
                "SELECT CASE WHEN taken >= 631152000 THEN strftime('%Y', taken, 'unixepoch', 'localtime') END y, COUNT(*), COALESCE(SUM(size),0) \
                 FROM photos GROUP BY y ORDER BY y DESC",
            )?;
            let it = st.query_map([], |r| Ok(json!({"year": r.get::<_, Option<String>>(0)?.unwrap_or_else(|| "fără dată".into()), "count": r.get::<_, i64>(1)?, "bytes": r.get::<_, i64>(2)?})))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let formats: Vec<Value> = {
            let mut st = con.prepare("SELECT fmt, COUNT(*), COALESCE(SUM(size),0) FROM photos GROUP BY fmt ORDER BY SUM(size) DESC")?;
            let it = st.query_map([], |r| Ok(json!({"format": r.get::<_, Option<String>>(0)?.unwrap_or_else(|| "?".into()), "count": r.get::<_, i64>(1)?, "bytes": r.get::<_, i64>(2)?})))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let big: Vec<Value> = {
            let mut st = con.prepare("SELECT id,name,size,w,h,taken,path FROM photos ORDER BY size DESC LIMIT ?1")?;
            let it = st.query_map([largest as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<f64>>(5)?, r.get::<_, String>(6)?))
            })?;
            it.filter_map(|r| r.ok())
                .map(|(id, name, size, w, h, taken, path)| json!({"id": id, "name": name, "size": size, "w": w, "h": h, "date": fmt_date(taken, false), "rel": self.rel(&path)}))
                .collect()
        };
        let (g, extra_files, extra_bytes): (i64, i64, i64) = con.query_row(
            "SELECT COUNT(*), COALESCE(SUM(n-1),0), COALESCE(SUM(s-mx),0) FROM (SELECT COUNT(*) n, SUM(size) s, MAX(size) mx \
             FROM photos WHERE chash IS NOT NULL GROUP BY chash HAVING COUNT(*) > 1)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let rows: Vec<(String, i64)> = {
            let mut st = con.prepare("SELECT path, COALESCE(size,0) FROM photos")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let roots: Vec<String> = self.cfg.get_folders().iter().map(|r| format!("{}\\", normpath(r).to_lowercase().trim_end_matches('\\'))).collect();
        let (mut d1, mut d2): (Vec<(String, [i64; 2])>, Vec<(String, [i64; 2])>) = (vec![], vec![]);
        let bump = |d: &mut Vec<(String, [i64; 2])>, k: String, size: i64| match d.iter_mut().find(|(n, _)| *n == k) {
            Some((_, c)) => {
                c[0] += 1;
                c[1] += size;
            }
            None => d.push((k, [1, size])),
        };
        for (path, size) in &rows {
            let np = path.to_lowercase();
            if let Some(pre) = roots.iter().find(|p| np.starts_with(p.as_str())) {
                let rest: String = path.chars().skip(pre.chars().count()).collect();
                let mut parts: Vec<&str> = rest.split('\\').collect();
                parts.pop();
                let k1 = parts.first().map(|s| s.to_string()).unwrap_or_else(|| "(direct în folderul rădăcină)".into());
                let k2 = if parts.len() >= 2 { parts[..2].join("/") } else { k1.clone() };
                bump(&mut d1, k1, *size);
                bump(&mut d2, k2, *size);
            }
        }
        let top = |mut d: Vec<(String, [i64; 2])>| -> Vec<Value> {
            d.sort_by(|a, b| b.1[1].cmp(&a.1[1]));
            d.into_iter().take(12).map(|(f, v)| json!({"folder": f, "count": v[0], "bytes": v[1]})).collect()
        };
        let tr = self.trash_stats()?;
        let fsize = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        Ok(json!({
            "photos": n, "bytes": total, "avg": avg as i64, "years": years, "formats": formats, "largest": big,
            "folders": top(d1), "subfolders": top(d2),
            "duplicates": {"groups": g, "extra_files": extra_files, "extra_bytes": extra_bytes},
            "trash": tr.clone(),
            "data": {"index_db": fsize(&self.db.index_path), "library_db": fsize(&self.db.lib_path), "thumbs": self.thumbs_bytes()},
            "reclaimable": extra_bytes + tr["bytes"].as_i64().unwrap_or(0),
        }))
    }
}

const STACK_KINDS: [&str; 3] = ["burst", "pair", "manual"];

/// După o schimbare: stiva cu mai puțin de două poze se desface; dacă și-a pierdut coperta, un alt membru o preia.
fn prune_stack(con: &Connection, stack_id: i64) -> std::result::Result<(), rusqlite::Error> {
    let n: i64 = con.query_row("SELECT COUNT(*) FROM lib.stack_items WHERE stack_id=?1", [stack_id], |r| r.get(0))?;
    if n < 2 {
        con.execute("DELETE FROM lib.stack_items WHERE stack_id=?1", [stack_id])?;
        con.execute("DELETE FROM lib.stacks WHERE id=?1", [stack_id])?;
        return Ok(());
    }
    let has_cover: bool = con
        .query_row("SELECT 1 FROM lib.stacks s JOIN lib.stack_items i ON i.stack_id=s.id AND i.chash=s.cover WHERE s.id=?1", [stack_id], |_| Ok(()))
        .is_ok();
    if !has_cover {
        con.execute("UPDATE lib.stacks SET cover=(SELECT chash FROM lib.stack_items WHERE stack_id=?1 ORDER BY rowid LIMIT 1) WHERE id=?1", [stack_id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::store::NewPhoto;
    use std::sync::Arc;

    fn setup() -> (tempfile::TempDir, Store, Vec<i64>) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&["C:\\Poze".to_string()]).unwrap();
        let s = Store::open(Arc::new(cfg)).unwrap();
        let mk = |i: usize, taken: f64| NewPhoto {
            path: format!("C:\\Poze\\vacanta\\p{i}.jpg"),
            key: format!("k{i}"),
            name: format!("p{i}"),
            chash: format!("h{i}"),
            taken,
            size: 1000 * (i as i64 + 1),
            fmt: "JPEG".into(),
            kind: "image".into(),
            tags: vec![("vacanta".into(), "folder".into())],
            ..Default::default()
        };
        let ids = s.add(&[mk(0, 1.7e9), mk(1, 1.7e9 + 100.0), mk(2, 1.8e9)], &[vec![1.0, 0.0], vec![0.0, 1.0], vec![0.6, 0.8]]).unwrap();
        (tmp, s, ids)
    }

    #[test]
    fn tags_add_remove_and_suppress_auto() {
        let (_t, s, ids) = setup();
        assert!(s.add_tag(ids[0], "  #Familie ").unwrap());
        assert!(!s.add_tag(ids[0], "   ").unwrap() && !s.add_tag(9999, "x").unwrap());
        let d = s.detail(ids[0]).unwrap().unwrap();
        assert!(d["tags"].as_array().unwrap().iter().any(|t| t == "familie"));
        // ștergerea unei etichete automate o ascunde (nu reapare la reindexare)
        s.remove_tag(ids[0], "vacanta").unwrap();
        let d = s.detail(ids[0]).unwrap().unwrap();
        assert!(!d["tags"].as_array().unwrap().iter().any(|t| t == "vacanta"));
        // re-adăugarea manuală o readuce
        s.add_tag(ids[0], "vacanta").unwrap();
        assert!(s.detail(ids[0]).unwrap().unwrap()["tags"].as_array().unwrap().iter().any(|t| t == "vacanta"));
        assert_eq!(s.bulk_tag(&ids, "grup", true).unwrap(), 3);
        assert_eq!(s.bulk_tag(&ids, "", true).unwrap(), 0);
        assert_eq!(s.bulk_tag(&ids, "grup", false).unwrap(), 3);
        assert!(!s.detail(ids[1]).unwrap().unwrap()["tags"].as_array().unwrap().iter().any(|t| t == "grup"));
    }

    #[test]
    fn favorites_and_albums() {
        let (_t, s, ids) = setup();
        assert_eq!(s.set_favorite(&ids[..2], true).unwrap(), 2);
        assert_eq!(s.list_photos(0, 10, "title", &Filters { fav: true, ..Default::default() }).unwrap().0, 2);
        s.set_favorite(&ids[..1], false).unwrap();
        assert_eq!(s.list_photos(0, 10, "title", &Filters { fav: true, ..Default::default() }).unwrap().0, 1);

        let a = s.create_album("  Vara   2024 ").unwrap();
        assert_eq!(s.create_album("vara 2024").unwrap(), a); // același nume (insensibil la majuscule) -> același album
        assert!(s.create_album("   ").is_err());
        assert_eq!(s.album_add(a, &ids).unwrap(), Some(3));
        assert_eq!(s.album_add(a, &ids).unwrap(), Some(0)); // fără dubluri
        assert_eq!(s.album_add(9999, &ids).unwrap(), None);
        let l = s.list_albums().unwrap();
        assert_eq!((l[0]["name"].as_str(), l[0]["count"].as_i64()), (Some("Vara 2024"), Some(3)));
        assert!(l[0]["cover"].is_number());
        assert_eq!(s.list_photos(0, 10, "title", &Filters { album: Some(a), ..Default::default() }).unwrap().0, 3);
        s.create_album("Altul").unwrap();
        assert!(s.rename_album(a, "altul").is_err());
        s.rename_album(a, "Concediu").unwrap();
        assert_eq!(s.album_remove(a, &ids[..1]).unwrap(), 1);
        assert_eq!(s.album_from_range("Eveniment", 1.7e9, 1.7e9 + 200.0, true).unwrap().1, 2);
        s.delete_album(a).unwrap();
        assert_eq!(s.list_albums().unwrap().len(), 2);
    }

    #[test]
    fn saved_searches_resolve_against_current_state() {
        let (_t, s, ids) = setup();
        let a = s.create_album("Top").unwrap();
        s.album_add(a, &ids[..2]).unwrap();
        let spec = json!({"q": "", "album": "Top", "fav": 0, "folder": "C:\\Poze\\vacanta", "df": "2020-01-01", "sort": "zbor", "k": "5000", "nl": "0", "extra": 1});
        let id = s.saved_upsert("  Cautare   mea ", &spec).unwrap();
        assert_eq!(s.saved_upsert("cautare mea", &json!({"q": "x"})).unwrap(), id); // upsert după nume
        s.saved_upsert("Cautare mea", &spec).unwrap();
        let l = s.saved_list().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0]["spec"]["sort"], "similarity");
        assert_eq!((l[0]["spec"]["k"].as_i64(), l[0]["spec"]["nl"].as_i64()), (Some(1000), Some(0)));
        assert!(l[0]["spec"].get("extra").is_none());
        assert_eq!((l[0]["broken"].clone(), l[0]["count"].clone()), (json!(false), json!(2)));
        assert_eq!(l[0]["resolved"]["folder_key"], "0:vacanta");
        // albumul dispare -> „broken”, fără număr
        s.delete_album(a).unwrap();
        let l = s.saved_list().unwrap();
        assert_eq!((l[0]["broken"].clone(), l[0]["count"].clone()), (json!(true), Value::Null));
        // dată invalidă
        assert!(s.saved_upsert("x", &json!({"df": "31/12/2024"})).is_err());
        s.saved_rename(id, "Nou").unwrap();
        s.saved_delete(id).unwrap();
        assert!(s.saved_list().unwrap().is_empty());
    }

    #[test]
    fn rotations() {
        let (_t, s, _) = setup();
        assert_eq!(s.get_rotation("h0").unwrap(), 0);
        s.set_rotation("h0", 90).unwrap();
        s.set_rotation("h0", 450).unwrap(); // 450 % 360 = 90
        assert_eq!(s.get_rotation("h0").unwrap(), 90);
        assert_eq!(s.get_rotations_batch(&["h0".to_string(), "h1".to_string()]).unwrap().len(), 1);
        s.set_rotation("h0", 0).unwrap();
        assert_eq!(s.get_rotation("h0").unwrap(), 0);
    }

    #[test]
    fn export_import_roundtrip_and_backup() {
        let (_t, s, ids) = setup();
        s.add_tag(ids[0], "x").unwrap();
        s.set_favorite(&ids[..1], true).unwrap();
        let a = s.create_album("Alb").unwrap();
        s.album_add(a, &ids).unwrap();
        s.saved_upsert("S", &json!({"tag": "x"})).unwrap();
        let data = s.export_library().unwrap();
        assert_eq!(data["format"], "photofusionhub-library");
        assert_eq!(data["user_tags"].as_array().unwrap().len(), 1);
        assert_eq!(data["albums"][0]["items"].as_array().unwrap().len(), 3);
        assert!(data.get("users").is_none()); // hash-urile parolelor nu intră în export

        // import într-o altă bibliotecă
        let (_t2, s2, _) = setup();
        let n = s2.import_library(&data).unwrap();
        assert_eq!((n["user_tags"].as_i64(), n["favorites"].as_i64(), n["albums"].as_i64(), n["saved"].as_i64()), (Some(1), Some(1), Some(1), Some(1)));
        assert_eq!(s2.list_albums().unwrap()[0]["count"], 3);
        // al doilea import nu dublează
        let n = s2.import_library(&data).unwrap();
        assert_eq!((n["user_tags"].as_i64(), n["albums"].as_i64()), (Some(0), Some(0)));
        assert!(s2.import_library(&json!({"format": "altceva"})).is_err());
        assert!(s2.library_stats().unwrap()["backups"].as_i64().unwrap() >= 1); // import face backup forțat
    }

    #[test]
    fn backup_rotation_and_rate_limit() {
        let (_t, s, ids) = setup();
        assert!(s.backup_library(false).unwrap().is_none()); // bibliotecă goală: fără backup
        s.add_tag(ids[0], "x").unwrap();
        assert!(s.backup_library(false).unwrap().is_some());
        assert!(s.backup_library(false).unwrap().is_none()); // o dată la 12 ore
        for _ in 0..10 {
            s.backup_library(true).unwrap();
        }
        assert_eq!(s.library_stats().unwrap()["backups"], BACKUP_KEEP as i64);
    }

    #[test]
    fn index_snapshots_rotate_skip_an_empty_index_and_stay_separate_from_library_backups() {
        let (_t, s, _) = setup();
        let snaps = |s: &Store| std::fs::read_dir(s.cfg.data_dir.join("backups")).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("index-auto-")).count()).unwrap_or(0);
        let first = s.backup_index(false).unwrap().expect("index cu vectori: se copiază");
        {
            // conexiunea se închide aici: pe Windows rotația nu poate șterge un fișier SQLite deschis
            let copy = Connection::open(&first).unwrap();
            assert_eq!(copy.query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get::<_, i64>(0)).unwrap(), 3, "copia conține vectorii");
        }
        assert!(s.backup_index(false).unwrap().is_none(), "o dată la 12 ore");
        let mut last = first;
        for _ in 0..5 {
            last = s.backup_index(true).unwrap().unwrap();
        }
        assert_eq!(snaps(&s), INDEX_BACKUP_KEEP);
        assert!(last.is_file(), "rotația păstrează cea mai nouă copie, nu o șterge");
        assert_eq!(s.library_stats().unwrap()["backups"], 0, "copiile de index nu se numără ca backup-uri ale bibliotecii");
        assert!(std::fs::read_dir(s.cfg.data_dir.join("backups")).unwrap().flatten().all(|e| e.path().extension().is_some_and(|x| x == "db")), "fără resturi .part");
        s.reset().unwrap();
        let before = snaps(&s);
        assert!(s.backup_index(true).unwrap().is_none() && snaps(&s) == before, "index gol: nu scoate copiile bune");
    }

    #[test]
    fn a_family_tree_alone_is_enough_for_an_automatic_backup() {
        let (_t, s, _) = setup();
        assert!(s.backup_library(false).unwrap().is_none());
        // doar arborele: nicio etichetă, niciun album, niciun favorit
        s.create_person(&crate::store::genealogy::Profile { name: Some("Ion".into()), ..Default::default() }).unwrap();
        assert!(s.backup_library(false).unwrap().is_some());
    }

    #[test]
    fn users_crud() {
        let (_t, s, _) = setup();
        let id = s.add_user("maria", "scrypt$aa$bb", "editor").unwrap();
        assert!(s.add_user("MARIA", "x", "viewer").is_err()); // nume unic, insensibil la majuscule
        assert_eq!(s.list_users().unwrap()[0]["username"], "maria");
        assert!(s.list_users().unwrap()[0].get("pw_hash").is_none());
        assert!(s.update_user(id, Some("viewer"), None, Some(true)).unwrap());
        let u = s.get_user(id).unwrap().unwrap();
        assert_eq!((u.role.as_str(), u.disabled), ("viewer", true));
        assert!(!s.update_user(id, None, None, None).unwrap());
        assert_eq!(s.count_users(true).unwrap(), 0);
        assert!(s.delete_user(id).unwrap() && !s.delete_user(id).unwrap());
    }

    #[test]
    fn events_and_space_report() {
        let (_t, s, ids) = setup();
        let (total, hidden, items) = s.events(12.0, 2, 0, 10, 50.0, 0.0, true).unwrap();
        assert_eq!((total, hidden), (1, 0)); // p0+p1 sunt apropiate; p2 e singur (min 2)
        assert_eq!((items[0]["n"].as_i64(), items[0]["hint"].as_str()), (Some(2), Some("vacanta")));
        assert!(items[0]["place"].is_null());
        assert_eq!(s.events(12.0, 1, 0, 10, 50.0, 0.0, true).unwrap().0, 1); // min_n minim 2
        // sugestia dispare după ce a devenit album și reapare când albumul e șters; un album larg nu o ascunde
        let (aid, added) = s.album_from_range("Vacanță", 1.7e9 - 1.0, 1.7e9 + 101.0, true).unwrap();
        assert_eq!(added, 2);
        let (total, hidden, items) = s.events(12.0, 2, 0, 10, 50.0, 0.0, true).unwrap();
        assert_eq!((total, hidden, items.len()), (0, 1, 0));
        s.delete_album(aid).unwrap();
        assert_eq!(s.events(12.0, 2, 0, 10, 50.0, 0.0, true).unwrap().1, 0);
        let part = s.create_album("Doar una").unwrap();
        s.album_add(part, &ids[..1]).unwrap();
        assert_eq!(s.events(12.0, 2, 0, 10, 50.0, 0.0, true).unwrap().1, 0, "un album cu doar jumătate din poze nu ascunde sugestia");
        let r = s.space_report(5).unwrap();
        assert_eq!((r["photos"].as_i64(), r["bytes"].as_i64()), (Some(3), Some(6000)));
        assert_eq!(r["folders"][0]["folder"], "vacanta");
        assert_eq!(r["formats"][0]["format"], "JPEG");
        assert_eq!(r["largest"][0]["name"], "p2");
        assert_eq!(s.gps_pending().unwrap(), 0); // indexerul Rust scrie gps=0/1 din start (NULL doar în indexuri vechi)
    }
}
