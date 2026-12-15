//! `PhotoStore`: poze, etichete, filtre și căutare semantică. Indexul vectorial (produs scalar exact, vectori normalizați
//! => scorul este cosine) stă în RAM și se reconstruiește din SQLite la pornire — căutare exactă, fără aproximare.

pub mod faces;
pub mod genealogy;
pub mod library;
pub mod ops;
pub mod view;

/// Erorile magazinului: `Invalid` = intrare greșită a utilizatorului (API: 400); restul sunt interne (500).
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Invalid(String),
    #[error("bază de date: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ceas de sistem: {0}")]
    Clock(#[from] std::time::SystemTimeError),
    #[error("lock otrăvit")]
    Poisoned,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Membrii de stivă care NU sunt copertă (se ascund din galerie), doar cât timp coperta încă există în bibliotecă
/// (coperta din coș = stiva se desface vizual, iar la restaurare reapare).
const STACKED_MEMBERS: &str = "SELECT si.chash FROM lib.stack_items si JOIN lib.stacks s ON s.id=si.stack_id WHERE si.chash<>s.cover AND s.cover IN (SELECT chash FROM photos)";

fn invalid(m: &str) -> StoreError {
    StoreError::Invalid(m.to_string())
}

use crate::util::{dot, qmarks};
use chrono::{Local, NaiveDate, TimeZone};
use rusqlite::{params_from_iter, types::Value, Connection};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::config::Config;
use crate::db::{f32_to_blob, Db};

/// Poza minimă de scris în index.
#[derive(Debug, Clone, Default)]
pub struct NewPhoto {
    pub path: String,
    pub key: String,
    pub name: String,
    pub mtime: f64,
    pub size: i64,
    pub w: i64,
    pub h: i64,
    pub taken: f64,
    pub fmt: String,
    pub chash: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub gps: i64,
    pub kind: String,
    pub duration: Option<f64>,
    /// (etichetă, tip) — tip: year | folder
    pub tags: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: i64,
    pub name: String,
    pub taken: Option<f64>,
    pub date: String,
    pub tags: Vec<String>,
    pub ntags: usize,
    pub fav: bool,
    pub kind: String,
    pub duration: Option<f64>,
    /// dimensiunile pozei (după orientarea EXIF): interfața le folosește pentru rândurile „justificate" din galerie
    pub w: Option<i64>,
    pub h: Option<i64>,
    /// amprenta conținutului: uz intern (rotații), nu se trimite clientului
    #[serde(skip)]
    pub chash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    /// rotație non-destructivă (0/90/180/270), completată de API
    pub rotation: i64,
    /// numărul de poze din stiva al cărei copertă e aceasta (0 = nu e copertă de stivă)
    #[serde(skip_serializing_if = "is_zero")]
    pub stack: usize,
}

/// Filtre combinabile (tag, kind, album, fav, folder, df, dt, t0, t1).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub tag: Option<String>,
    pub kind: Option<String>,
    pub album: Option<i64>,
    pub fav: bool,
    /// true = DOAR pozele arhivate; altfel arhiva e ascunsă (cu excepția albumelor)
    pub archive: bool,
    pub folder: Option<String>,
    pub df: Option<String>,
    pub dt: Option<String>,
    pub t0: Option<f64>,
    pub t1: Option<f64>,
    /// filtru geografic: poze cu GPS la cel mult `radius_km` de (`lat`, `lon`); cele trei se dau împreună
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub radius_km: Option<f64>,
    /// localitate (`RO|Bucharest`, cheia din `places()`) sau țară (`RO`); se aplică pe locul calculat la indexare
    pub place: Option<String>,
    pub country: Option<String>,
    /// persoană (id din `people()`): pozele în care apare
    pub person: Option<i64>,
    /// căutarea textuală întâmpină și numele persoanelor (date biometrice: cererile de la vizitatori nu o cer)
    pub by_name: bool,
    /// stivă (id din `stacks`): arată membrii ei; fără el, membrii care nu sunt copertă sunt ascunși
    pub stack: Option<i64>,
}

const TAG_CLAUSE: &str = "photos.id IN (\
    SELECT t.photo_id FROM tags t JOIN photos p ON p.id=t.photo_id WHERE t.tag=? AND NOT EXISTS \
    (SELECT 1 FROM lib.suppressed_tags s WHERE s.chash=p.chash AND s.tag=t.tag) \
    UNION SELECT p.id FROM lib.user_tags u JOIN photos p ON p.chash=u.chash WHERE u.tag=?)";

pub fn sort_sql(sort: &str) -> &'static str {
    match sort {
        "date-asc" => "taken ASC, id ASC",
        "title" => "name COLLATE NOCASE ASC, id ASC",
        _ => "taken DESC, id DESC",
    }
}

fn day_ts(s: &str, end: bool) -> Result<f64> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| invalid("Dată invalidă: folosește formatul AAAA-LL-ZZ."))?;
    let ts = Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .ok_or_else(|| invalid("Dată invalidă"))?
        .timestamp() as f64;
    Ok(if end { ts + 86400.0 } else { ts }) // „până la” e exclusiv: începutul zilei următoare
}

pub fn fmt_date(ts: Option<f64>, with_time: bool) -> String {
    match ts.and_then(|t| Local.timestamp_opt(t as i64, 0).single()) {
        Some(d) if ts != Some(0.0) => d.format(if with_time { "%Y-%m-%d %H:%M" } else { "%Y-%m-%d" }).to_string(),
        _ => String::new(),
    }
}

pub fn clean_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').trim().to_lowercase().chars().take(40).collect()
}

/// Vectori în RAM (plat). `ids[i]` <-> `data[i*dim..(i+1)*dim]`.
#[derive(Default)]
pub(crate) struct VecIndex {
    dim: usize,
    ids: Vec<i64>,
    data: Vec<f32>,
    pos: HashMap<i64, usize>,
}

impl VecIndex {
    fn add(&mut self, id: i64, v: &[f32]) {
        if self.dim == 0 {
            self.dim = v.len();
        }
        if v.len() != self.dim {
            return;
        }
        self.pos.insert(id, self.ids.len());
        self.ids.push(id);
        self.data.extend_from_slice(v);
    }

    fn remove(&mut self, id: i64) {
        let Some(i) = self.pos.remove(&id) else { return };
        let last = self.ids.len() - 1;
        let d = self.dim;
        if i != last {
            self.ids.swap(i, last);
            let (a, b) = self.data.split_at_mut(last * d);
            a[i * d..(i + 1) * d].copy_from_slice(&b[..d]);
            self.pos.insert(self.ids[i], i);
        }
        self.ids.pop();
        self.data.truncate(last * d);
    }
}

/// Cache pentru arborele de foldere: (rev, rădăcini, noduri).
pub(crate) type TreeNodes = HashMap<String, (usize, std::collections::BTreeSet<String>)>;

/// O poză din index care așteaptă vectorul.
#[derive(Debug, Clone)]
pub struct PendingEmbed {
    pub id: i64,
    pub path: String,
    pub kind: String,
    pub chash: Option<String>,
    pub duration: Option<f64>,
    pub mtime: f64,
    pub size: i64,
}

pub struct Store {
    pub db: Db,
    pub cfg: Arc<Config>,
    pub(crate) index: RwLock<VecIndex>,
    pub geo: Arc<crate::geo::Geo>,
    pub(crate) rev: AtomicU64,
    pub(crate) tree_cache: std::sync::Mutex<Option<(u64, Vec<String>, Arc<TreeNodes>)>>,
    /// sugestiile de stive pentru `(rev, prag)`: paginarea din interfață nu le recalculează la fiecare pagină
    pub(crate) stack_cache: std::sync::Mutex<Option<(u64, u64, Arc<Vec<crate::stacks::Suggestion>>)>>,
}

fn chunked<T: Clone>(items: &[T], n: usize) -> impl Iterator<Item = &[T]> {
    items.chunks(n)
}

impl Store {
    pub fn open(cfg: Arc<Config>) -> Result<Self> {
        cfg.ensure_dirs()?;
        let db = Db::init(&cfg.data_dir)?;
        let store = Store {
            db,
            cfg,
            geo: crate::geo::Geo::shared(),
            index: RwLock::new(VecIndex::default()),
            rev: AtomicU64::new(0),
            tree_cache: std::sync::Mutex::new(None),
            stack_cache: std::sync::Mutex::new(None),
        };
        store.refresh_places()?;
        store.refresh_faces()?;
        store.reload_vectors()?;
        Ok(store)
    }

    /// Recalculează localitatea pozelor cu GPS când s'au schimbat datele sau regula (`GEO_VERSION`); altfel nu face nimic.
    pub fn refresh_places(&self) -> Result<()> {
        let mut con = self.con()?;
        let ver: Option<String> = con.query_row("SELECT v FROM meta WHERE k='geo_version'", [], |r| r.get(0)).ok();
        if ver.as_deref() == Some(crate::geo::GEO_VERSION) {
            return Ok(());
        }
        let rows: Vec<(i64, f64, f64)> = {
            let mut st = con.prepare("SELECT id, lat, lon FROM photos WHERE lat IS NOT NULL AND lon IS NOT NULL")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        let tx = con.transaction()?;
        for (id, lat, lon) in rows {
            tx.execute("UPDATE photos SET place=?1 WHERE id=?2", rusqlite::params![self.geo.nearest(lat, lon).map(|p| p.key()), id])?;
        }
        tx.execute("INSERT OR REPLACE INTO meta VALUES('geo_version', ?1)", [crate::geo::GEO_VERSION])?;
        tx.commit()?;
        Ok(())
    }

    /// Când se schimbă detecția de fețe (`faces::VERSION`), pozele se reiau la următoarea scanare: fețele și persoanele fără nume se șterg,
    /// cele cu nume rămân (fețele noi se potrivesc cu ele).
    pub fn refresh_faces(&self) -> Result<()> {
        let con = self.con()?;
        let ver: Option<String> = con.query_row("SELECT v FROM meta WHERE k='faces_version'", [], |r| r.get(0)).ok();
        if ver.as_deref() == Some(crate::faces::VERSION) {
            return Ok(());
        }
        con.execute_batch("DELETE FROM faces; DELETE FROM face_scan; UPDATE lib.people SET avatar_face=NULL;")?;
        con.execute(&format!("DELETE FROM lib.people WHERE {}", genealogy::EMPTY_PERSON), [])?;
        let _ = std::fs::remove_dir_all(self.cfg.data_dir.join("faces"));
        con.execute("INSERT OR REPLACE INTO meta VALUES('faces_version', ?1)", [crate::faces::VERSION])?;
        Ok(())
    }

    pub fn reload_vectors(&self) -> Result<()> {
        let (ids, data, dim) = self.db.load_vectors()?;
        let mut idx = VecIndex { dim, ..Default::default() };
        idx.pos = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        idx.ids = ids;
        idx.data = data;
        *self.index.write().map_err(|_| StoreError::Poisoned)? = idx;
        Ok(())
    }

    /// Dimensiunea vectorilor din index (0 cât timp e gol).
    pub fn dim(&self) -> usize {
        self.index.read().map(|i| i.dim).unwrap_or(0)
    }

    pub fn ntotal(&self) -> usize {
        self.index.read().map(|i| i.ids.len()).unwrap_or(0)
    }

    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Relaxed)
    }

    fn con(&self) -> Result<Connection> {
        Ok(self.db.open()?)
    }

    pub fn thumb_path(&self, key: &str) -> PathBuf {
        self.cfg.data_dir.join("thumbs").join(&key[..2.min(key.len())]).join(format!("{key}.jpg"))
    }

    // ------------------------------------------------------------- stare pentru scanare
    /// {cale: (id, mtime, size, chash)}
    pub fn known(&self) -> Result<HashMap<String, (i64, f64, i64, Option<String>)>> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT id,path,mtime,size,chash FROM photos")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(1)?, (r.get(0)?, r.get::<_, Option<f64>>(2)?.unwrap_or(0.0), r.get::<_, Option<i64>>(3)?.unwrap_or(0), r.get(4)?)))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn skipped(&self) -> Result<HashMap<String, (f64, i64)>> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT path,mtime,size FROM skipped")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, f64>(1)?, r.get::<_, i64>(2)?))))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// (căi excluse, hash-uri excluse)
    pub fn excluded(&self) -> Result<(HashSet<String>, HashSet<String>)> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT path, chash FROM lib.excluded")?;
        let rows: Vec<(String, Option<String>)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok((rows.iter().map(|r| r.0.clone()).collect(), rows.iter().filter_map(|r| r.1.clone()).collect()))
    }

    pub fn mark_skipped(&self, records: &[(String, f64, i64)], reason: &str) -> Result<()> {
        let mut con = self.con()?;
        let tx = con.transaction()?;
        for (p, m, s) in records {
            tx.execute("INSERT OR REPLACE INTO skipped(path,mtime,size,reason) VALUES(?1,?2,?3,?4)", rusqlite::params![p, m, s, reason])?;
        }
        Ok(tx.commit()?)
    }

    /// Fișierele sărite (cale, motiv) care încă există pe disc, în ordinea căii; cele șterse între timp nu mai interesează.
    pub fn skipped_files(&self) -> Result<Vec<(String, String)>> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT path, COALESCE(reason,'') FROM skipped ORDER BY path")?;
        let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows.into_iter().filter(|(p, _)| Path::new(p).exists()).collect())
    }

    /// Fișierele sărite se încearcă din nou la următoarea scanare: semnătura salvată (mărimea = -1) nu se mai potrivește cu niciun fișier,
    /// iar rândurile rămân în listă până reușește indexarea (`insert_photo` le șterge) sau eșuează din nou (`mark_skipped` le rescrie). Întoarce câte sunt.
    pub fn retry_skipped(&self) -> Result<usize> {
        Ok(self.con()?.execute("UPDATE skipped SET size = -1", [])?)
    }

    pub fn add_excluded(&self, path: &str, chash: Option<&str>) -> Result<()> {
        self.con()?.execute("INSERT OR REPLACE INTO lib.excluded(path, chash) VALUES(?1,?2)", rusqlite::params![path, chash])?;
        Ok(())
    }

    pub fn find_by_chash(&self, chash: &str) -> Result<Option<(i64, String)>> {
        Ok(self
            .con()?
            .query_row("SELECT id, key FROM photos WHERE chash=?1 LIMIT 1", [chash], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok())
    }

    pub fn emb_of_chash(&self, chash: &str) -> Result<Option<Vec<f32>>> {
        let blob: Option<Vec<u8>> = self.con()?.query_row("SELECT e.vec FROM photos p JOIN embeddings e ON e.photo_id=p.id WHERE p.chash=?1 LIMIT 1", [chash], |r| r.get(0)).ok();
        Ok(blob.map(|b| blob_to_f32(&b)))
    }

    pub fn emb_of_id(&self, id: i64) -> Result<Option<Vec<f32>>> {
        let blob: Option<Vec<u8>> = self.con()?.query_row("SELECT vec FROM embeddings WHERE photo_id=?1", [id], |r| r.get(0)).ok();
        Ok(blob.map(|b| blob_to_f32(&b)))
    }

    /// (id, cale, taken) pentru pozele fără amprentă.
    pub fn chash_pending(&self) -> Result<Vec<(i64, String, f64)>> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT id,path,taken FROM photos WHERE chash IS NULL")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<f64>>(2)?.unwrap_or(0.0))))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn set_chash(&self, id: i64, chash: &str, tags: &[(String, String)]) -> Result<()> {
        let con = self.con()?;
        con.execute("UPDATE photos SET chash=?1 WHERE id=?2", rusqlite::params![chash, id])?;
        for (t, k) in tags {
            con.execute("INSERT OR IGNORE INTO tags(photo_id,tag,kind) VALUES(?1,?2,?3)", rusqlite::params![id, t, k])?;
        }
        Ok(())
    }

    pub fn set_sig(&self, id: i64, mtime: f64, size: i64) -> Result<()> {
        self.con()?.execute("UPDATE photos SET mtime=?1, size=?2 WHERE id=?3", rusqlite::params![mtime, size, id])?;
        Ok(())
    }

    /// După scrierea EXIF în fișier: noua dată/GPS (`None` = neschimbat), noua amprentă și semnătură. Favoritele, albumele,
    /// etichetele și rotirile (legate prin `chash`) trec pe amprenta nouă, dacă nicio altă poză nu mai folosește pe cea veche.
    /// `key` (miniatura) rămâne neschimbat.
    pub fn set_taken_gps(&self, id: i64, taken: Option<f64>, gps: Option<(f64, f64)>, chash: &str, mtime: f64, size: i64) -> Result<()> {
        let mut con = self.con()?;
        let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let old: Option<String> = tx.query_row("SELECT chash FROM photos WHERE id=?1", [id], |r| r.get(0)).ok().flatten();
        tx.execute("UPDATE photos SET chash=?1, mtime=?2, size=?3 WHERE id=?4", rusqlite::params![chash, mtime, size, id])?;
        if let Some(t) = taken {
            tx.execute("UPDATE photos SET taken=?1 WHERE id=?2", rusqlite::params![t, id])?;
        }
        if let Some((lat, lon)) = gps {
            let place = self.geo.nearest(lat, lon).map(|p| p.key());
            tx.execute("UPDATE photos SET lat=?1, lon=?2, gps=1, place=?3 WHERE id=?4", rusqlite::params![lat, lon, place, id])?;
        }
        if let Some(old) = old.filter(|o| o != chash) {
            let shared: i64 = tx.query_row("SELECT COUNT(*) FROM photos WHERE chash=?1", [&old], |r| r.get(0))?;
            if shared == 0 {
                for t in ["user_tags", "suppressed_tags", "favorites", "archived", "album_items", "rotations", "excluded", "stack_items"] {
                    tx.execute(&format!("UPDATE OR IGNORE lib.{t} SET chash=?1 WHERE chash=?2"), rusqlite::params![chash, old])?;
                }
                tx.execute("UPDATE lib.stacks SET cover=?1 WHERE cover=?2", rusqlite::params![chash, old])?;
            }
        }
        tx.commit()?;
        self.rev.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Același conținut, altă cale: păstrăm id-ul, vectorul, miniatura și etichetele.
    pub fn move_photo(&self, id: i64, new_path: &str, mtime: f64, size: i64, folder_tag: Option<&str>) -> Result<()> {
        self.rev.fetch_add(1, Ordering::Relaxed);
        let name = Path::new(new_path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let con = self.con()?;
        con.execute("UPDATE photos SET path=?1, name=?2, mtime=?3, size=?4 WHERE id=?5", rusqlite::params![new_path, name, mtime, size, id])?;
        con.execute("DELETE FROM tags WHERE photo_id=?1 AND kind='folder'", [id])?;
        if let Some(t) = folder_tag {
            con.execute("INSERT OR IGNORE INTO tags(photo_id,tag,kind) VALUES(?1,?2,'folder')", rusqlite::params![id, t])?;
        }
        Ok(())
    }

    /// {cale: [etichete manuale]} pentru poze care urmează să fie reindexate după modificare.
    pub fn user_tags_by_path(&self, ids: &[i64]) -> Result<HashMap<String, Vec<String>>> {
        let con = self.con()?;
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for chunk in chunked(ids, 500) {
            let sql = format!("SELECT p.path, u.tag FROM photos p JOIN lib.user_tags u ON u.chash=p.chash WHERE p.id IN ({})", qmarks(chunk.len()));
            let mut st = con.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for r in rows {
                let (p, t) = r?;
                out.entry(p).or_default().push(t);
            }
        }
        Ok(out)
    }

    pub fn add_user_tags(&self, chash: &str, tags: &[String]) -> Result<()> {
        let con = self.con()?;
        for t in tags {
            con.execute("INSERT OR IGNORE INTO lib.user_tags VALUES(?1,?2)", rusqlite::params![chash, t])?;
        }
        Ok(())
    }

    // ------------------------------------------------------------- scriere poze
    /// Inserează rândul unei poze (fără vector), etichetele ei automate și șterge urma din `skipped`. Întoarce id-ul.
    fn insert_photo(&self, tx: &rusqlite::Transaction, r: &NewPhoto) -> Result<i64> {
        tx.execute(
            "INSERT INTO photos(path,key,name,mtime,size,w,h,taken,fmt,chash,lat,lon,gps,kind,duration,place) \n             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            rusqlite::params![
                r.path, r.key, r.name, r.mtime, r.size, r.w, r.h, r.taken, r.fmt, r.chash, r.lat, r.lon, r.gps,
                if r.kind.is_empty() { "image" } else { &r.kind }, r.duration,
                r.lat.zip(r.lon).and_then(|(a, b)| self.geo.nearest(a, b)).map(|p| p.key())
            ],
        )?;
        let id = tx.last_insert_rowid();
        for (t, k) in r.tags.iter().filter(|(t, _)| !t.is_empty()) {
            tx.execute("INSERT OR IGNORE INTO tags(photo_id,tag,kind) VALUES(?1,?2,?3)", rusqlite::params![id, t, k])?;
        }
        tx.execute("DELETE FROM skipped WHERE path=?1", [&r.path])?;
        Ok(id)
    }

    pub fn add(&self, recs: &[NewPhoto], vectors: &[Vec<f32>]) -> Result<Vec<i64>> {
        if recs.is_empty() {
            return Ok(vec![]);
        }
        let mut ids = Vec::with_capacity(recs.len());
        {
            let mut con = self.con()?;
            let tx = con.transaction()?;
            for (r, v) in recs.iter().zip(vectors) {
                let id = self.insert_photo(&tx, r)?;
                tx.execute("INSERT INTO embeddings(photo_id,dim,vec) VALUES(?1,?2,?3)", rusqlite::params![id, v.len() as i64, f32_to_blob(v)])?;
                ids.push(id);
            }
            tx.commit()?;
        }
        let mut idx = self.index.write().map_err(|_| StoreError::Poisoned)?;
        for (id, v) in ids.iter().zip(vectors) {
            idx.add(*id, v);
        }
        self.rev.fetch_add(1, Ordering::Relaxed);
        Ok(ids)
    }

    /// Poze vizibile imediat în galerie, înainte de analiza modelului: rândul există, vectorul nu (vezi `pending_embeddings` și
    /// `set_vectors`). Până la analiză poza nu apare în căutarea semantică (care folosește doar indexul de vectori).
    pub fn add_pending(&self, recs: &[NewPhoto]) -> Result<Vec<i64>> {
        if recs.is_empty() {
            return Ok(vec![]);
        }
        let mut con = self.con()?;
        let tx = con.transaction()?;
        let ids = recs.iter().map(|r| self.insert_photo(&tx, r)).collect::<Result<Vec<_>>>()?;
        tx.commit()?;
        self.rev.fetch_add(1, Ordering::Relaxed);
        Ok(ids)
    }

    /// Vectorii pozelor adăugate cu `add_pending`: se scriu în baza de date și în indexul din RAM.
    pub fn set_vectors(&self, items: &[(i64, Vec<f32>)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        {
            let mut con = self.con()?;
            let tx = con.transaction()?;
            for (id, v) in items {
                tx.execute("INSERT OR REPLACE INTO embeddings(photo_id,dim,vec) VALUES(?1,?2,?3)", rusqlite::params![id, v.len() as i64, f32_to_blob(v)])?;
            }
            tx.commit()?;
        }
        let mut idx = self.index.write().map_err(|_| StoreError::Poisoned)?;
        for (id, v) in items {
            idx.remove(*id); // un vector scris de două ori nu are voie să apară dublu în index
            idx.add(*id, v);
        }
        self.rev.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Pozele fără vector (id, cale, tip, amprentă, durată): de analizat. Cele mai noi întâi.
    pub fn pending_embeddings(&self) -> Result<Vec<PendingEmbed>> {
        let con = self.con()?;
        let mut st = con.prepare(
            "SELECT p.id, p.path, p.kind, p.chash, p.duration, p.mtime, p.size FROM photos p LEFT JOIN embeddings e ON e.photo_id=p.id \n             WHERE e.photo_id IS NULL ORDER BY p.taken DESC, p.id DESC",
        )?;
        let rows = st.query_map([], |r| Ok(PendingEmbed { id: r.get(0)?, path: r.get(1)?, kind: r.get(2)?, chash: r.get(3)?, duration: r.get(4)?, mtime: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0), size: r.get::<_, Option<i64>>(6)?.unwrap_or(0) }))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn count_photos(&self) -> Result<i64> {
        Ok(self.con()?.query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0))?)
    }

    pub fn remove(&self, ids: &[i64]) -> Result<()> {
        self.remove_inner(ids, true)
    }

    /// Ca `remove`, dar păstrează miniaturile: pentru coș (poza se poate restaura fără regenerarea lor).
    pub fn remove_keep_thumbs(&self, ids: &[i64]) -> Result<()> {
        self.remove_inner(ids, false)
    }

    fn remove_inner(&self, ids: &[i64], delete_thumbs: bool) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.rev.fetch_add(1, Ordering::Relaxed);
        {
            let mut idx = self.index.write().map_err(|_| StoreError::Poisoned)?;
            for id in ids {
                idx.remove(*id);
            }
        }
        let con = self.con()?;
        for chunk in chunked(ids, 500) {
            let q = qmarks(chunk.len());
            let keys: Vec<String> = {
                let mut st = con.prepare(&format!("SELECT key FROM photos WHERE id IN ({q})"))?;
                let rows = st.query_map(params_from_iter(chunk.iter()), |r| r.get::<_, String>(0))?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            self.remove_faces_of(&con, chunk)?;
            con.execute(&format!("DELETE FROM tags WHERE photo_id IN ({q})"), params_from_iter(chunk.iter()))?;
            con.execute(&format!("DELETE FROM embeddings WHERE photo_id IN ({q})"), params_from_iter(chunk.iter()))?;
            con.execute(&format!("DELETE FROM photos WHERE id IN ({q})"), params_from_iter(chunk.iter()))?;
            for k in keys {
                if !delete_thumbs {
                    continue;
                }
                // miniatura se șterge doar dacă nu o mai folosește altă poză (duplicate)
                let used: bool = con.query_row("SELECT 1 FROM photos WHERE key=?1 LIMIT 1", [&k], |_| Ok(())).is_ok()
                    || con.query_row("SELECT 1 FROM trash_stash WHERE key=?1 LIMIT 1", [&k], |_| Ok(())).is_ok(); // o poză din coș o poate cere înapoi
                if !used {
                    let _ = std::fs::remove_file(self.thumb_path(&k));
                    let _ = std::fs::remove_file(self.cfg.data_dir.join("full").join(format!("{k}.jpg")));
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------- filtre
    /// `folder` = „idx:cale/relativă” -> prefix absolut cu separator final.
    pub fn folder_prefix(&self, key: &str) -> Option<String> {
        let (idx, rel) = key.split_once(':')?;
        let folders = self.cfg.get_folders();
        let root = folders.get(idx.parse::<usize>().ok()?)?;
        let mut p = PathBuf::from(root);
        for part in rel.split('/').filter(|p| !p.is_empty() && *p != "..") {
            p.push(part);
        }
        let mut s = crate::config::normpath(&p.to_string_lossy());
        if !s.ends_with('\\') {
            s.push('\\');
        }
        Some(s)
    }

    pub fn check_filters(&self, f: &Filters) -> Result<()> {
        for v in [&f.df, &f.dt].into_iter().flatten() {
            day_ts(v, false)?;
        }
        if let Some(fo) = &f.folder {
            if self.folder_prefix(fo).is_none() {
                return Err(invalid("Folder necunoscut."));
            }
        }
        if !matches!(f.kind.as_deref(), None | Some("") | Some("image") | Some("video")) {
            return Err(invalid("Tip necunoscut (image sau video)."));
        }
        if f.country.as_deref().is_some_and(|c| !c.is_empty() && !(c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()))) {
            return Err(invalid("Țară necunoscută (cod de două litere, ex. RO)."));
        }
        match (f.lat, f.lon, f.radius_km) {
            (None, None, None) => {}
            (Some(lat), Some(lon), Some(r)) => {
                if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                    return Err(invalid("Coordonate invalide (lat între -90 și 90, lon între -180 și 180)."));
                }
                if !(r > 0.0 && r <= 20_000.0) {
                    return Err(invalid("Raza trebuie să fie între 0 și 20000 km."));
                }
            }
            _ => return Err(invalid("Filtrul geografic cere lat, lon și radius_km împreună.")),
        }
        Ok(())
    }

    fn where_clause(&self, f: &Filters) -> Result<(String, Vec<Value>)> {
        let (mut parts, mut args): (Vec<String>, Vec<Value>) = (vec![], vec![]);
        if let Some(t) = f.tag.as_ref().filter(|t| !t.is_empty()) {
            parts.push(TAG_CLAUSE.into());
            args.extend([Value::Text(t.clone()), Value::Text(t.clone())]);
        }
        if let Some(k) = f.kind.as_deref().filter(|k| *k == "image" || *k == "video") {
            parts.push("photos.kind=?".into());
            args.push(Value::Text(k.into()));
        }
        if let Some(a) = f.album {
            parts.push("photos.chash IN (SELECT chash FROM lib.album_items WHERE album_id=?)".into());
            args.push(Value::Integer(a));
        }
        if f.fav {
            parts.push("photos.chash IN (SELECT chash FROM lib.favorites)".into());
        }
        if f.archive {
            parts.push("photos.chash IN (SELECT chash FROM lib.archived)".into());
        } else if f.album.is_none() {
            parts.push("photos.chash NOT IN (SELECT chash FROM lib.archived)".into());
        }
        match f.stack {
            Some(s) => {
                parts.push("photos.chash IN (SELECT chash FROM lib.stack_items WHERE stack_id=?)".into());
                args.push(Value::Integer(s));
            }
            None => parts.push(format!("photos.chash NOT IN ({STACKED_MEMBERS})")),
        }
        if let Some(fo) = f.folder.as_ref().filter(|s| !s.is_empty()) {
            let prefix = self.folder_prefix(fo).ok_or_else(|| invalid("Folder necunoscut."))?;
            parts.push("substr(photos.path,1,?)=?".into());
            args.push(Value::Integer(prefix.chars().count() as i64));
            args.push(Value::Text(prefix));
        }
        if let Some(d) = f.df.as_ref().filter(|s| !s.is_empty()) {
            parts.push("photos.taken>=?".into());
            args.push(Value::Real(day_ts(d, false)?));
        }
        if let Some(d) = f.dt.as_ref().filter(|s| !s.is_empty()) {
            parts.push("photos.taken<?".into());
            args.push(Value::Real(day_ts(d, true)?));
        }
        if let Some(t) = f.t0 {
            parts.push("photos.taken>=?".into());
            args.push(Value::Real(t));
        }
        if let Some(t) = f.t1 {
            parts.push("photos.taken<=?".into());
            args.push(Value::Real(t));
        }
        if let Some(p) = f.place.as_deref().filter(|p| !p.is_empty()) {
            parts.push("photos.place=?".into());
            args.push(Value::Text(p.to_string()));
        }
        if let Some(p) = f.person {
            parts.push("photos.id IN (SELECT photo_id FROM faces WHERE person_id=?)".into());
            args.push(Value::Integer(p));
        }
        if let Some(c) = f.country.as_deref().filter(|c| !c.is_empty()) {
            parts.push("photos.place LIKE ?".into()); // codul de țară e validat în `check_filters`: două litere, fără metacaractere
            args.push(Value::Text(format!("{c}|%")));
        }
        if let (Some(lat), Some(lon), Some(r)) = (f.lat, f.lon, f.radius_km) {
            // întâi un dreptunghi ieftin (poate folosi doar comparații), apoi distanța exactă doar pentru ce a rămas
            const KM_PER_DEG: f64 = 111.195;
            let dlat = r / KM_PER_DEG;
            parts.push("photos.lat BETWEEN ? AND ?".into());
            args.extend([Value::Real(lat - dlat), Value::Real(lat + dlat)]);
            let dlon = r / (KM_PER_DEG * lat.to_radians().cos().abs().max(1e-6));
            if dlon < 180.0 && lon - dlon >= -180.0 && lon + dlon <= 180.0 {
                // fără dreptunghi pe longitudine lângă poli sau lângă linia de schimbare a datei: distanța exactă decide
                parts.push("photos.lon BETWEEN ? AND ?".into());
                args.extend([Value::Real(lon - dlon), Value::Real(lon + dlon)]);
            }
            parts.push("pfh_km(photos.lat, photos.lon, ?, ?) <= ?".into());
            args.extend([Value::Real(lat), Value::Real(lon), Value::Real(r)]);
        }
        Ok((parts.join(" AND "), args))
    }

    // ------------------------------------------------------------- citire / carduri
    fn cards(&self, con: &Connection, ids: &[i64]) -> Result<HashMap<i64, Card>> {
        let mut rows: HashMap<i64, Card> = HashMap::new();
        for chunk in chunked(ids, 500) {
            let q = qmarks(chunk.len());
            let mut st = con.prepare(&format!("SELECT id,name,taken,kind,duration,chash,w,h FROM photos WHERE id IN ({q})"))?;
            let it = st.query_map(params_from_iter(chunk.iter()), |r| {
                let taken: Option<f64> = r.get(2)?;
                Ok(Card {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    taken,
                    date: fmt_date(taken, false),
                    tags: vec![],
                    ntags: 0,
                    fav: false,
                    kind: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "image".into()),
                    duration: r.get(4)?,
                    chash: r.get(5)?,
                    w: r.get(6)?,
                    h: r.get(7)?,
                    score: None,
                    rotation: 0,
                    stack: 0,
                })
            })?;
            for c in it {
                let c = c?;
                rows.insert(c.id, c);
            }
            // etichete automate (ne-ascunse) + manuale
            let mut tags: HashMap<i64, std::collections::BTreeSet<String>> = HashMap::new();
            let mut st = con.prepare(&format!(
                "SELECT t.photo_id, t.tag FROM tags t JOIN photos p ON p.id=t.photo_id WHERE t.photo_id IN ({q}) \
                 AND NOT EXISTS (SELECT 1 FROM lib.suppressed_tags s WHERE s.chash=p.chash AND s.tag=t.tag)"
            ))?;
            for r in st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (i, t) = r?;
                tags.entry(i).or_default().insert(t);
            }
            let mut st = con.prepare(&format!(
                "SELECT p.id, u.tag FROM photos p JOIN lib.user_tags u ON u.chash=p.chash WHERE p.id IN ({q})"
            ))?;
            for r in st.query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (i, t) = r?;
                tags.entry(i).or_default().insert(t);
            }
            let mut st = con.prepare(&format!(
                "SELECT p.id FROM photos p JOIN lib.favorites f ON f.chash=p.chash WHERE p.id IN ({q})"
            ))?;
            let favs: HashSet<i64> =
                st.query_map(params_from_iter(chunk.iter()), |r| r.get::<_, i64>(0))?.collect::<std::result::Result<_, _>>()?;
            let mut st = con.prepare(&format!(
                "SELECT p.id, (SELECT COUNT(DISTINCT p2.chash) FROM lib.stack_items i2 JOIN photos p2 ON p2.chash=i2.chash WHERE i2.stack_id=si.stack_id) \n                 FROM photos p JOIN lib.stack_items si ON si.chash=p.chash JOIN lib.stacks s ON s.id=si.stack_id AND s.cover=p.chash WHERE p.id IN ({q})"
            ))?;
            let stacks: HashMap<i64, usize> = st
                .query_map(params_from_iter(chunk.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as usize)))?
                .collect::<std::result::Result<_, _>>()?;
            for id in chunk {
                if let Some(c) = rows.get_mut(id) {
                    let all: Vec<String> = tags.remove(id).unwrap_or_default().into_iter().collect();
                    c.ntags = all.len();
                    c.tags = all.into_iter().take(3).collect();
                    c.fav = favs.contains(id);
                    c.stack = stacks.get(id).copied().filter(|n| *n >= 2).unwrap_or(0);
                }
            }
        }
        Ok(rows)
    }

    pub fn list_photos(&self, offset: usize, limit: usize, sort: &str, filters: &Filters) -> Result<(i64, Vec<Card>)> {
        let (clause, mut args) = self.where_clause(filters)?;
        let where_ = if clause.is_empty() { String::new() } else { format!("WHERE {clause}") };
        let con = self.con()?;
        let total: i64 = con.query_row(&format!("SELECT COUNT(*) FROM photos {where_}"), params_from_iter(args.iter()), |r| r.get(0))?;
        args.push(Value::Integer(limit as i64));
        args.push(Value::Integer(offset as i64));
        let ids: Vec<i64> = {
            let mut st = con.prepare(&format!("SELECT id FROM photos {where_} ORDER BY {} LIMIT ? OFFSET ?", sort_sql(sort)))?;
            let rows = st.query_map(params_from_iter(args.iter()), |r| r.get::<_, i64>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut cards = self.cards(&con, &ids)?;
        Ok((total, ids.iter().filter_map(|i| cards.remove(i)).collect()))
    }

    /// Pozele cu o etichetă MANUALĂ care se potrivește textului căutat (cele mai noi întâi), cu filtrele aplicate.
    /// Potrivire pe cuvânt sau frază întreagă, fără diacritice și majuscule.
    /// shortcut: fără flexiuni (eticheta „cal” nu se potrivește cu „calul” sau „cai”); de rafinat dacă e nevoie.
    pub fn tag_hits(&self, text: &str, filters: &Filters, limit: usize) -> Result<Vec<Card>> {
        let norm = crate::nlquery::normalize(text);
        if norm.is_empty() {
            return Ok(vec![]);
        }
        let (terms, padded): (Vec<&str>, String) = (norm.split(' ').collect(), format!(" {norm} "));
        let con = self.con()?;
        let names: Vec<String> = {
            let mut st = con.prepare("SELECT DISTINCT tag FROM lib.user_tags")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let wanted: Vec<String> = names
            .into_iter()
            .filter(|t| {
                let f = crate::nlquery::normalize(t);
                !f.is_empty() && (terms.contains(&f.as_str()) || (f.contains(' ') && padded.contains(&format!(" {f} "))))
            })
            .collect();
        if wanted.is_empty() {
            return Ok(vec![]);
        }
        let (clause, mut args) = self.where_clause(filters)?;
        let mut sql = format!("SELECT photos.id FROM photos WHERE photos.chash IN (SELECT chash FROM lib.user_tags WHERE tag IN ({}))", qmarks(wanted.len()));
        let mut all: Vec<Value> = wanted.into_iter().map(Value::Text).collect();
        if !clause.is_empty() {
            sql.push_str(&format!(" AND {clause}"));
            all.append(&mut args);
        }
        sql.push_str(" ORDER BY taken DESC, id DESC LIMIT ?");
        all.push(Value::Integer(limit as i64));
        let ids: Vec<i64> = {
            let mut st = con.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(all.iter()), |r| r.get::<_, i64>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut cards = self.cards(&con, &ids)?;
        Ok(ids.iter().filter_map(|i| cards.remove(i)).collect())
    }

    /// Pozele persoanelor cu nume al căror nume apare în text (cele mai noi întâi), cu filtrele aplicate. Se iau persoanele cu cele mai multe
    /// cuvinte din nume găsite în text („Ana Popescu” bate „Ana Maria”). A doua valoare: textul e format doar din cuvintele numelui.
    /// shortcut: potrivire pe cuvinte întregi (min. 2 litere), fără flexiuni („Anei” nu găsește „Ana”).
    pub fn person_hits(&self, text: &str, filters: &Filters, limit: usize) -> Result<(Vec<Card>, bool)> {
        let norm = crate::nlquery::normalize(text);
        let terms: Vec<&str> = norm.split(' ').filter(|t| t.chars().count() >= 2).collect();
        if terms.is_empty() {
            return Ok((vec![], false));
        }
        let con = self.con()?;
        let named: Vec<(i64, String)> = {
            let mut st = con.prepare("SELECT id, name FROM lib.people WHERE name<>''")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let scored: Vec<(i64, Vec<String>)> = named
            .into_iter()
            .map(|(id, n)| (id, crate::nlquery::normalize(&n).split(' ').filter(|w| terms.contains(w)).map(String::from).collect::<Vec<_>>()))
            .filter(|(_, m)| !m.is_empty())
            .collect();
        let Some(best) = scored.iter().map(|(_, m)| m.len()).max() else { return Ok((vec![], false)) };
        let top: Vec<&(i64, Vec<String>)> = scored.iter().filter(|(_, m)| m.len() == best).collect();
        let only_name = terms.iter().all(|t| top.iter().any(|(_, m)| m.iter().any(|w| w == t))) && norm.split(' ').count() == terms.len();
        let (clause, mut args) = self.where_clause(filters)?;
        let mut sql = format!("SELECT photos.id FROM photos WHERE photos.id IN (SELECT photo_id FROM faces WHERE person_id IN ({}))", qmarks(top.len()));
        let mut all: Vec<Value> = top.iter().map(|(id, _)| Value::Integer(*id)).collect();
        if !clause.is_empty() {
            sql.push_str(&format!(" AND {clause}"));
            all.append(&mut args);
        }
        sql.push_str(" ORDER BY taken DESC, id DESC LIMIT ?");
        all.push(Value::Integer(limit as i64));
        let ids: Vec<i64> = {
            let mut st = con.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(all.iter()), |r| r.get::<_, i64>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut cards = self.cards(&con, &ids)?;
        Ok((ids.iter().filter_map(|i| cards.remove(i)).collect(), only_name))
    }

    /// Cele mai apropiate `k` poze de `vec` (normalizat). `sort`: similarity | date-desc | date-asc | title.
    pub fn search(&self, vec: &[f32], k: usize, sort: &str, filters: &Filters, exclude_id: Option<i64>) -> Result<Vec<Card>> {
        enum Vis {
            All,
            Only(HashSet<i64>),
            Except(HashSet<i64>),
        }
        let (clause, args) = self.where_clause(filters)?;
        let ids_of = |sql: &str, a: &[Value]| -> Result<HashSet<i64>> {
            let con = self.con()?;
            let mut st = con.prepare(sql)?;
            let rows = st.query_map(params_from_iter(a.iter()), |r| r.get::<_, i64>(0))?;
            Ok(rows.collect::<std::result::Result<_, _>>()?)
        };
        let vis = if clause.is_empty() {
            Vis::All
        } else if clause == self.where_clause(&Filters::default())?.0 {
            // doar regulile implicite (arhivă + membri de stivă): se ascunde un grup mic, deci e mult mai ieftin să-l listăm pe el
            // decât pe toate pozele permise (~26 ms din ~35 ms la 65.000 de poze). Fără chash = ascunsă, ca în clauza completă.
            Vis::Except(ids_of(
                &format!("SELECT id FROM photos WHERE chash IS NULL OR chash IN (SELECT chash FROM lib.archived) OR chash IN ({STACKED_MEMBERS})"),
                &[],
            )?)
        } else {
            Vis::Only(ids_of(&format!("SELECT id FROM photos WHERE {clause}"), &args)?)
        };

        let mut scored: Vec<(i64, f32)> = {
            let idx = self.index.read().map_err(|_| StoreError::Poisoned)?;
            if idx.ids.is_empty() || vec.len() != idx.dim {
                return Ok(vec![]);
            }
            // shortcut: scanare exactă paralelă (rayon), ~10 ms la 50k poze; HNSW abia peste ~1M vectori
            idx.ids
                .par_iter()
                .enumerate()
                .filter(|(_, id)| {
                    Some(**id) != exclude_id
                        && match &vis {
                            Vis::All => true,
                            Vis::Only(a) => a.contains(id),
                            Vis::Except(h) => !h.contains(id),
                        }
                })
                .map(|(i, id)| {
                    let row = &idx.data[i * idx.dim..(i + 1) * idx.dim];
                    (*id, dot(row, vec))
                })
                .collect()
        };
        let k = k.min(scored.len());
        if k == 0 {
            return Ok(vec![]);
        }
        let desc = |a: &(i64, f32), b: &(i64, f32)| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal);
        if k < scored.len() {
            scored.select_nth_unstable_by(k - 1, desc);
            scored.truncate(k);
        }
        scored.sort_by(desc);

        let con = self.con()?;
        let mut cards = self.cards(&con, &scored.iter().map(|p| p.0).collect::<Vec<_>>())?;
        let mut out: Vec<Card> = scored
            .iter()
            .filter_map(|(id, s)| cards.remove(id).map(|mut c| { c.score = Some((s * 10000.0).round() / 10000.0); c }))
            .collect();
        match sort {
            "date-desc" => out.sort_by(|a, b| b.taken.unwrap_or(0.0).partial_cmp(&a.taken.unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal)),
            "date-asc" => out.sort_by(|a, b| a.taken.unwrap_or(0.0).partial_cmp(&b.taken.unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal)),
            "title" => out.sort_by_key(|c| c.name.to_lowercase()),
            _ => {}
        }
        Ok(out)
    }

    /// Ani și luni cu număr de poze; `undated` = fără dată plauzibilă.
    /// Locurile pozelor: țări cu localitățile lor și numărul de poze, cele mai multe întâi; `fara_loc` = poze fără GPS sau fără localitate
    /// în raza de 80 km.
    pub fn places(&self) -> Result<serde_json::Value> {
        let con = self.con()?;
        let mut st = con.prepare("SELECT place, COUNT(*) FROM photos WHERE place IS NOT NULL GROUP BY place")?;
        let rows: Vec<(String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        let mut by_cc: std::collections::BTreeMap<String, Vec<(String, i64)>> = Default::default();
        for (key, n) in rows {
            if let Some((cc, city)) = key.split_once('|') {
                by_cc.entry(cc.to_string()).or_default().push((city.to_string(), n));
            }
        }
        let mut countries: Vec<serde_json::Value> = by_cc
            .into_iter()
            .map(|(cc, mut cities)| {
                cities.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let n: i64 = cities.iter().map(|c| c.1).sum();
                serde_json::json!({"cc": cc, "country": self.geo.country_name(&cc), "n": n,
                    "cities": cities.into_iter().map(|(city, n)| serde_json::json!({"city": city, "n": n})).collect::<Vec<_>>()})
            })
            .collect();
        countries.sort_by(|a, b| b["n"].as_i64().cmp(&a["n"].as_i64()).then_with(|| a["country"].as_str().cmp(&b["country"].as_str())));
        let without: i64 = con.query_row("SELECT COUNT(*) FROM photos WHERE place IS NULL", [], |r| r.get(0))?;
        Ok(serde_json::json!({"countries": countries, "fara_loc": without}))
    }

    /// Ani/luni cu numărul de poze, doar pentru pozele care trec de `filters` (ca în galerie): bara de cronologie își calculează pozițiile din ele.
    /// „În această zi”: pentru fiecare an trecut, câte poze (ne-arhivate) au fost făcute în aceeași zi și lună ca azi.
    /// shortcut: scanare completă a `photos` la fiecare cerere (nu există index pe zi-lună); de ținut minte pe zi dacă durează.
    pub fn memories(&self) -> Result<serde_json::Value> {
        let now = Local::now();
        let (md, year) = (now.format("%m-%d").to_string(), now.format("%Y").to_string());
        let con = self.con()?;
        let mut st = con.prepare(
            &format!("SELECT strftime('%Y', taken, 'unixepoch', 'localtime') y, COUNT(*), MIN(id) FROM photos              WHERE taken >= 631152000 AND strftime('%m-%d', taken, 'unixepoch', 'localtime') = ?1              AND chash NOT IN (SELECT chash FROM lib.archived) AND chash NOT IN ({STACKED_MEMBERS}) GROUP BY y HAVING y <> ?2 ORDER BY y DESC"),
        )?;
        let rows: Vec<(String, i64, i64)> =
            st.query_map([&md, &year], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok(serde_json::Value::Array(
            rows.into_iter().map(|(y, n, id)| serde_json::json!({"year": y, "date": format!("{y}-{md}"), "count": n, "cover_id": id})).collect(),
        ))
    }

    /// Puncte pentru hartă: poze cu GPS (ne-arhivate) grupate în celule de ~1 km → `[[lat, lon, n, cover_id], …]`.
    /// shortcut: fără filtre și fără limită de rânduri; de limitat dacă harta ajunge la zeci de mii de celule.
    pub fn map_points(&self) -> Result<serde_json::Value> {
        let con = self.con()?;
        let mut st = con.prepare(
            &format!("SELECT ROUND(lat, 2), ROUND(lon, 2), COUNT(*), MIN(id) FROM photos              WHERE gps = 1 AND lat IS NOT NULL AND lon IS NOT NULL AND chash NOT IN (SELECT chash FROM lib.archived) AND chash NOT IN ({STACKED_MEMBERS}) GROUP BY 1, 2"),
        )?;
        let rows: Vec<serde_json::Value> = st
            .query_map([], |r| Ok(serde_json::json!([r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?])))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(serde_json::Value::Array(rows))
    }

    pub fn timeline(&self, filters: &Filters) -> Result<serde_json::Value> {
        let (clause, args) = self.where_clause(filters)?;
        let extra = if clause.is_empty() { String::new() } else { format!(" AND ({clause})") };
        let con = self.con()?;
        let mut st = con.prepare(&format!(
            "SELECT strftime('%Y-%m', taken, 'unixepoch', 'localtime') ym, COUNT(*) c FROM photos \
             WHERE taken >= 631152000{extra} GROUP BY ym ORDER BY ym DESC"
        ))?;
        let rows: Vec<(String, i64)> = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        let undated: i64 = con.query_row(
            &format!("SELECT COUNT(*) FROM photos WHERE (taken IS NULL OR taken < 631152000){extra}"),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        let mut years: Vec<serde_json::Value> = vec![];
        for (ym, c) in rows {
            let (y, m) = (ym[..4].to_string(), ym[5..].to_string());
            if years.last().is_none_or(|l| l["year"] != y.as_str()) {
                years.push(serde_json::json!({"year": y, "count": 0, "months": []}));
            }
            let last = years.last_mut().unwrap();
            last["count"] = (last["count"].as_i64().unwrap_or(0) + c).into();
            last["months"].as_array_mut().unwrap().push(serde_json::json!({"month": m, "count": c}));
        }
        Ok(serde_json::json!({"years": years, "undated": undated}))
    }

    pub fn top_tags(&self, limit: usize) -> Result<Vec<(String, i64)>> {
        let con = self.con()?;
        let mut st = con.prepare(
            "SELECT tag, COUNT(*) c FROM (
                SELECT t.tag AS tag, t.photo_id AS pid FROM tags t JOIN photos p ON p.id=t.photo_id
                 WHERE NOT EXISTS (SELECT 1 FROM lib.suppressed_tags s WHERE s.chash=p.chash AND s.tag=t.tag)
                UNION
                SELECT u.tag, p.id FROM lib.user_tags u JOIN photos p ON p.chash=u.chash
             ) GROUP BY tag ORDER BY c DESC, tag LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

fn blob_to_f32(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        cfg.default_photos_dir = "C:/Photos".into();
        (tmp, Store::open(Arc::new(cfg)).unwrap())
    }

    fn photo(path: &str, taken: f64, chash: &str) -> NewPhoto {
        NewPhoto {
            path: path.into(),
            key: chash.into(),
            name: path.rsplit('\\').next().unwrap().trim_end_matches(".jpg").into(),
            mtime: taken,
            size: 10,
            w: 100,
            h: 100,
            taken,
            fmt: "JPEG".into(),
            chash: chash.into(),
            kind: "image".into(),
            tags: vec![("2024".into(), "year".into()), ("vacanta".into(), "folder".into())],
            ..Default::default()
        }
    }

    #[test]
    fn default_search_hides_archived_and_stacked_members_like_the_full_clause() {
        let (_t, s) = store();
        let recs: Vec<NewPhoto> = ["aa", "bb", "cc", "dd"].iter().map(|h| photo(&format!("C:\\Photos\\{h}.jpg"), 1_700_000_000.0, h)).collect();
        let vecs = vec![vec![1.0, 0.0], vec![0.9, 0.1], vec![0.8, 0.2], vec![0.7, 0.3]];
        let ids = s.add(&recs, &vecs).unwrap();
        s.set_archived(&[ids[0]], true).unwrap();
        s.create_stack(&[ids[1], ids[2]], "manual", None).unwrap(); // bb = copertă, cc = membru ascuns
        let sorted = |f: &Filters| {
            let mut v: Vec<i64> = s.search(&[1.0, 0.0], 10, "similarity", f, None).unwrap().into_iter().map(|c| c.id).collect();
            v.sort();
            v
        };
        let fast = sorted(&Filters::default()); // calea „Except”: doar regulile implicite
        let general = sorted(&Filters { kind: Some("image".into()), ..Default::default() }); // calea „Only”: clauza completă
        assert_eq!(fast, vec![ids[1], ids[3]]);
        assert_eq!(fast, general);
        // stiva desfăcută: membrul reapare pe ambele căi
        let sid = s.stack_info(ids[1]).unwrap().unwrap()["id"].as_i64().unwrap();
        s.unstack(sid).unwrap();
        assert_eq!(sorted(&Filters::default()), vec![ids[1], ids[2], ids[3]]);
    }

    #[test]
    fn add_search_remove() {
        let (_t, s) = store();
        let recs = vec![photo("C:\\Photos\\a.jpg", 1_700_000_000.0, "aa"), photo("C:\\Photos\\b.jpg", 1_710_000_000.0, "bb"), photo("C:\\Photos\\c.jpg", 1_720_000_000.0, "cc")];
        let vecs = vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![0.6, 0.8]];
        let ids = s.add(&recs, &vecs).unwrap();
        assert_eq!(s.ntotal(), 3);

        let r = s.search(&[1.0, 0.0], 2, "similarity", &Filters::default(), None).unwrap();
        assert_eq!(r.iter().map(|c| c.id).collect::<Vec<_>>(), vec![ids[0], ids[2]]);
        assert_eq!(r[0].score, Some(1.0));
        assert_eq!(r[0].tags, vec!["2024", "vacanta"]);

        // exclude_id (căutare „similare”)
        let r = s.search(&[1.0, 0.0], 5, "similarity", &Filters::default(), Some(ids[0])).unwrap();
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|c| c.id != ids[0]));

        // sortare după dată
        let r = s.search(&[1.0, 0.0], 3, "date-desc", &Filters::default(), None).unwrap();
        assert_eq!(r[0].id, ids[2]);

        // remove: swap_remove păstrează corespondența id <-> vector
        s.remove(&[ids[0]]).unwrap();
        assert_eq!(s.ntotal(), 2);
        let r = s.search(&[0.0, 1.0], 1, "similarity", &Filters::default(), None).unwrap();
        assert_eq!(r[0].id, ids[1]);
        // reîncărcare din SQLite dă același rezultat
        s.reload_vectors().unwrap();
        assert_eq!(s.ntotal(), 2);
        let r = s.search(&[0.6, 0.8], 1, "similarity", &Filters::default(), None).unwrap();
        assert_eq!(r[0].id, ids[2]);
    }

    #[test]
    fn geo_filter_radius_and_validation() {
        let (_t, s) = store();
        let at = |name: &str, h: &str, gps: Option<(f64, f64)>| {
            let mut p = photo(&format!("C:\\Photos\\{name}.jpg"), 1_700_000_000.0, h);
            if let Some((la, lo)) = gps {
                p.lat = Some(la);
                p.lon = Some(lo);
                p.gps = 1;
            }
            p
        };
        let recs = vec![
            at("bucuresti", "b1", Some((44.4268, 26.1025))),
            at("otopeni", "b2", Some((44.5711, 26.0850))), // ~16 km nord de centrul Bucureștiului
            at("cluj", "b3", Some((46.7712, 23.6236))),    // ~320 km
            at("fara_gps", "b4", None),
            at("fiji", "b5", Some((-17.7134, 178.0650))),
            at("taveuni", "b6", Some((-16.85, -179.95))),  // de cealaltă parte a liniei de schimbare a datei, ~110 km de Fiji
        ];
        s.add(&recs, &vec![vec![1.0, 0.0]; 6]).unwrap();
        let names = |f: &Filters| -> Vec<String> {
            let mut n: Vec<String> = s.list_photos(0, 20, "title", f).unwrap().1.into_iter().map(|c| c.name).collect();
            n.sort();
            n
        };
        let near = |lat, lon, r| Filters { lat: Some(lat), lon: Some(lon), radius_km: Some(r), ..Default::default() };
        assert_eq!(names(&near(44.4268, 26.1025, 5.0)), vec!["bucuresti"]);
        assert_eq!(names(&near(44.4268, 26.1025, 30.0)), vec!["bucuresti", "otopeni"]);
        assert_eq!(names(&near(44.4268, 26.1025, 400.0)), vec!["bucuresti", "cluj", "otopeni"]); // fără_gps nu apare niciodată
        // rază care trece peste linia de schimbare a datei: dreptunghiul pe longitudine se omite, distanța exactă decide
        // (centrul e la ~110 km de Fiji și ~120 km de Taveuni; lon + dlon trece de 180°)
        assert_eq!(names(&near(-17.3, 179.0, 150.0)), vec!["fiji", "taveuni"]);
        assert_eq!(names(&near(-17.3, 179.0, 100.0)), Vec::<String>::new());
        // aceeași filtrare și la căutarea semantică
        let r = s.search(&[1.0, 0.0], 10, "similarity", &near(44.4268, 26.1025, 30.0), None).unwrap();
        assert_eq!(r.len(), 2);
        // validare: cele trei parametri împreună, în limite
        assert!(s.check_filters(&Filters { lat: Some(44.0), ..Default::default() }).is_err());
        assert!(s.check_filters(&near(95.0, 0.0, 5.0)).is_err());
        assert!(s.check_filters(&near(44.0, 26.0, 0.0)).is_err());
        assert!(s.check_filters(&near(44.0, 26.0, f64::NAN)).is_err());
        assert!(s.check_filters(&near(44.0, 26.0, 5.0)).is_ok());
    }

    #[test]
    fn archive_hides_and_memories_count() {
        use chrono::Datelike;
        let (_t, s) = store();
        let now = Local::now();
        let ts = |back: i32| now.with_year(now.year() - back).unwrap().timestamp() as f64;
        let recs = vec![
            photo("C:\\Photos\\a.jpg", ts(4), "aa"),
            photo("C:\\Photos\\b.jpg", ts(4), "bb"),
            photo("C:\\Photos\\c.jpg", ts(8), "cc"),
            photo("C:\\Photos\\d.jpg", ts(0), "dd"), // anul curent: nu e „amintire”
        ];
        s.add(&recs, &[vec![1.0, 0.0], vec![0.0, 1.0], vec![1.0, 1.0], vec![0.5, 0.5]]).unwrap();
        let all = Filters::default();
        assert_eq!(s.list_photos(0, 10, "date-desc", &all).unwrap().0, 4);
        let m = s.memories().unwrap();
        assert_eq!(m.as_array().unwrap().len(), 2);
        assert_eq!(m[0]["count"], 2); // anul cel mai recent întâi

        let ids: Vec<i64> = s.list_photos(0, 10, "date-desc", &all).unwrap().1.iter().filter(|c| c.name == "a").map(|c| c.id).collect();
        assert_eq!(s.set_archived(&ids, true).unwrap(), 1);
        assert_eq!(s.list_photos(0, 10, "date-desc", &all).unwrap().0, 3);
        assert_eq!(s.memories().unwrap()[0]["count"], 1);
        let only = Filters { archive: true, ..Default::default() };
        let (n, list) = s.list_photos(0, 10, "date-desc", &only).unwrap();
        assert_eq!((n, list[0].name.as_str()), (1, "a"));
        s.set_archived(&ids, false).unwrap();
        assert_eq!(s.list_photos(0, 10, "date-desc", &all).unwrap().0, 4);
    }

    #[test]
    fn map_points_group_and_skip_archived() {
        let (_t, s) = store();
        let at = |name: &str, h: &str, gps: Option<(f64, f64)>| {
            let mut p = photo(&format!(r"C:\Photos\{name}.jpg"), 1.7e9, h);
            p.name = name.into();
            if let Some((la, lo)) = gps {
                (p.lat, p.lon, p.gps) = (Some(la), Some(lo), 1);
            }
            p
        };
        let recs = vec![
            at("b1", "h1", Some((44.4268, 26.1025))),
            at("b2", "h2", Some((44.4271, 26.1028))), // aceeași celulă (~1 km) ca b1
            at("c1", "h3", Some((46.77, 23.59))),
            at("fara_gps", "h4", None),
            at("arhivata", "h5", Some((48.8566, 2.3522))),
        ];
        s.add(&recs, &vec![vec![1.0, 0.0]; 5]).unwrap();
        let ids: Vec<i64> = s.list_photos(0, 10, "title", &Filters::default()).unwrap().1.iter().filter(|c| c.name == "arhivata").map(|c| c.id).collect();
        s.set_archived(&ids, true).unwrap();
        let m = s.map_points().unwrap();
        let mut counts: Vec<i64> = m.as_array().unwrap().iter().map(|p| p[2].as_i64().unwrap()).collect();
        counts.sort();
        assert_eq!(counts, vec![1, 2]);
    }

    #[test]
    fn filters_tags_fav_dates() {
        let (_t, s) = store();
        let recs = vec![photo("C:\\Photos\\a.jpg", 1_700_000_000.0, "aa"), photo("C:\\Photos\\b.jpg", 1_710_000_000.0, "bb")];
        s.add(&recs, &[vec![1.0, 0.0], vec![0.0, 1.0]]).unwrap();
        s.add_user_tags("bb", &["mare".to_string()]).unwrap();
        s.con().unwrap().execute("INSERT INTO lib.favorites(chash) VALUES('aa')", []).unwrap();

        let by_tag = Filters { tag: Some("mare".into()), ..Default::default() };
        let (n, list) = s.list_photos(0, 10, "date-desc", &by_tag).unwrap();
        assert_eq!((n, list[0].name.as_str()), (1, "b"));

        let (n, list) = s.list_photos(0, 10, "date-desc", &Filters { fav: true, ..Default::default() }).unwrap();
        assert_eq!((n, list[0].fav), (1, true));

        // 1_700_000_000 = 2023-11-14, 1_710_000_000 = 2024-03-09
        let f = Filters { df: Some("2024-01-01".into()), dt: Some("2024-12-31".into()), ..Default::default() };
        let (n, list) = s.list_photos(0, 10, "date-desc", &f).unwrap();
        assert_eq!((n, list[0].name.as_str()), (1, "b"));

        let r = s.search(&[1.0, 0.0], 5, "similarity", &f, None).unwrap();
        assert_eq!(r.len(), 1);

        assert!(s.check_filters(&Filters { df: Some("31/12/2024".into()), ..Default::default() }).is_err());
        assert!(s.check_filters(&Filters { kind: Some("audio".into()), ..Default::default() }).is_err());

        let tl = s.timeline(&Filters::default()).unwrap();
        let only_tag = s.timeline(&Filters { tag: Some("vacanta".into()), ..Default::default() }).unwrap();
        assert!(only_tag["years"][0]["count"].as_i64().unwrap() <= tl["years"][0]["count"].as_i64().unwrap());
        let none = s.timeline(&Filters { tag: Some("nu-exista".into()), ..Default::default() }).unwrap();
        assert_eq!((none["years"].as_array().unwrap().len(), none["undated"].as_i64()), (0, Some(0)));
        assert_eq!(tl["years"][0]["year"], "2024");
        assert_eq!(tl["undated"], 0);
        assert!(s.top_tags(5).unwrap().iter().any(|(t, c)| t == "vacanta" && *c == 2));
    }

    #[test]
    fn move_keeps_vector_and_tags() {
        let (_t, s) = store();
        let ids = s.add(&[photo("C:\\Photos\\old\\a.jpg", 1_700_000_000.0, "aa")], &[vec![1.0, 0.0]]).unwrap();
        s.move_photo(ids[0], "C:\\Photos\\new\\z.jpg", 1.0, 10, Some("nou")).unwrap();
        let (_, list) = s.list_photos(0, 5, "date-desc", &Filters::default()).unwrap();
        assert_eq!(list[0].name, "z");
        assert!(list[0].tags.contains(&"nou".to_string()) && !list[0].tags.contains(&"vacanta".to_string()));
        assert_eq!(s.ntotal(), 1);
    }
}

#[cfg(test)]
mod scale_bench {
    use super::*;

    /// Timp de căutare exactă pe vectori sintetici. Rulează cu: cargo test --release --lib scale_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn exact_search_time_by_size() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        let s = Store::open(Arc::new(cfg)).unwrap();
        let dim = 768;
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2000) as f32 / 1000.0 - 1.0
        };
        let q: Vec<f32> = (0..dim).map(|_| rnd()).collect();
        for n in [10_000usize, 50_000, 200_000] {
            {
                let mut idx = s.index.write().unwrap();
                *idx = VecIndex { dim, ..Default::default() };
                idx.ids = (0..n as i64).collect();
                idx.data = (0..n * dim).map(|_| rnd()).collect();
            }
            let t = std::time::Instant::now();
            for _ in 0..5 {
                s.search(&q, 50, "similarity", &Filters::default(), None).unwrap();
            }
            println!("{n} vectori: {:?} / căutare", t.elapsed() / 5);
        }
    }
}

#[cfg(test)]
mod search_cost_bench {
    use super::*;

    /// Cât costă căutarea pe 65.000 de poze reale (rânduri în `photos`), cu regulile implicite de ascundere (arhivă + stive).
    /// Rulează cu: cargo test --release --lib search_cost_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn default_hide_rules_at_65k() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        let s = Store::open(Arc::new(cfg)).unwrap();
        let (n, dim) = (65_000usize, 64usize);
        let mut seed = 99u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2000) as f32 / 1000.0 - 1.0
        };
        let mut ids = vec![];
        for chunk in (0..n).collect::<Vec<_>>().chunks(1000) {
            let recs: Vec<NewPhoto> = chunk
                .iter()
                .map(|i| NewPhoto { path: format!("C:\\Photos\\p{i}.jpg"), key: format!("k{i}"), name: format!("p{i}"), chash: format!("h{i}"), kind: "image".into(), taken: 1_700_000_000.0 + *i as f64, ..Default::default() })
                .collect();
            let vecs: Vec<Vec<f32>> = chunk.iter().map(|_| (0..dim).map(|_| rnd()).collect()).collect();
            ids.extend(s.add(&recs, &vecs).unwrap());
        }
        s.set_archived(&ids[..150], true).unwrap();
        for g in 0..100 {
            s.create_stack(&ids[1000 + g * 3..1003 + g * 3], "manual", None).unwrap();
        }
        let q: Vec<f32> = (0..dim).map(|_| rnd()).collect();
        let f = Filters::default();
        let (clause, args) = s.where_clause(&f).unwrap();
        let t = std::time::Instant::now();
        let allowed: HashSet<i64> = {
            let con = s.con().unwrap();
            let mut st = con.prepare(&format!("SELECT id FROM photos WHERE {clause}")).unwrap();
            st.query_map(params_from_iter(args.iter()), |r| r.get::<_, i64>(0)).unwrap().collect::<std::result::Result<_, _>>().unwrap()
        };
        println!("mulțimea `allowed`: {:?} ({} din {n})", t.elapsed(), allowed.len());
        let t = std::time::Instant::now();
        for _ in 0..5 {
            s.search(&q, 50, "similarity", &f, None).unwrap();
        }
        println!("search complet (dim {dim}): {:?} / căutare", t.elapsed() / 5);
        let t = std::time::Instant::now();
        for _ in 0..5 {
            s.list_photos(0, 200, "date-desc", &f).unwrap();
        }
        println!("list_photos (pagina de 200, cu COUNT): {:?} / pagină", t.elapsed() / 5);
        let t = std::time::Instant::now();
        for _ in 0..5 {
            s.memories().ok();
            s.map_points().ok();
        }
        println!("memories + map_points: {:?} / pereche", t.elapsed() / 5);
    }
}

#[cfg(test)]
mod dot_tests {
    use super::dot;

    #[test]
    fn dot_matches_naive_for_any_length() {
        for n in [0usize, 1, 7, 8, 9, 768, 771] {
            let a: Vec<f32> = (0..n).map(|i| (i % 7) as f32 - 3.0).collect();
            let b: Vec<f32> = (0..n).map(|i| (i % 5) as f32 * 0.5).collect();
            let naive: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
            assert!((dot(&a, &b) - naive).abs() < 1e-3, "n={n}");
        }
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;
    use serde_json::json;

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        (tmp, Store::open(Arc::new(cfg)).unwrap())
    }

    fn at(name: &str, h: &str, gps: Option<(f64, f64)>) -> NewPhoto {
        let mut p = NewPhoto { path: format!(r"C:\Photos\{name}.jpg"), key: h.into(), name: name.into(), chash: h.into(), taken: 1.7e9, kind: "image".into(), ..Default::default() };
        if let Some((la, lo)) = gps {
            (p.lat, p.lon, p.gps) = (Some(la), Some(lo), 1);
        }
        p
    }


    #[test]
    fn person_places_group_by_country_and_city_count_each_photo_once() {
        use crate::store::faces::NewFace;
        let (_t, s) = store();
        let recs = vec![
            at("b1", "h1", Some((44.4268, 26.1025))),
            at("b2", "h2", Some((44.4300, 26.1000))),
            at("c1", "h3", Some((46.77, 23.59))),
            at("p1", "h4", Some((48.8566, 2.3522))),
            at("fara_gps", "h5", None),
        ];
        s.add(&recs, &vec![vec![1.0, 0.0]; 5]).unwrap();
        let ids: Vec<i64> = s.list_photos(0, 20, "title", &Filters::default()).unwrap().1.into_iter().map(|c| c.id).collect();
        let f = |v: f32| NewFace { x: 0.1, y: 0.1, w: 0.2, h: 0.2, score: 0.9, vec: crate::faces::unit(vec![v, 1.0, 0.0]) };
        let mut idx = s.load_people().unwrap();
        // „Ana” apare în toate pozele (două fețe în prima: se numără o dată), „Dan” doar în una cu loc
        for id in &ids {
            s.add_faces(*id, &[f(1.0)], &mut idx).unwrap();
        }
        let ana = idx.ids[0];
        let dan = {
            s.add_faces(ids[0], &[f(-50.0)], &mut idx).unwrap();
            idx.ids[1]
        };
        let p = s.person_places(ana).unwrap();
        assert_eq!((p["total"].as_i64(), p["no_place"].as_i64()), (Some(5), Some(1)), "fără GPS: raportat separat");
        let c = p["countries"].as_array().unwrap();
        assert_eq!((c[0]["cc"].as_str(), c[0]["n"].as_i64()), (Some("RO"), Some(3)));
        assert_eq!((c[0]["cities"][0]["city"].as_str(), c[0]["cities"][0]["n"].as_i64(), c[0]["cities"][0]["key"].as_str()), (Some("Bucharest"), Some(2), Some("RO|Bucharest")));
        assert_eq!(c[1]["cc"], "FR");
        assert!(c[0]["first"].as_str().unwrap().len() == 7 && c[0]["country"] == "Romania");
        let d = s.person_places(dan).unwrap();
        assert_eq!((d["total"].as_i64(), d["countries"].as_array().unwrap().len()), (Some(1), 1));
        // persoană fără poze / inexistentă: gol, nu eroare
        let z = s.person_places(9999).unwrap();
        assert_eq!((z["total"].as_i64(), z["countries"].as_array().unwrap().len()), (Some(0), 0));
    }

    #[test]
    fn places_are_named_grouped_and_filterable() {
        let (_t, s) = store();
        let recs = vec![
            at("b1", "h1", Some((44.4268, 26.1025))),
            at("b2", "h2", Some((44.4300, 26.1000))),
            at("c1", "h3", Some((46.77, 23.59))),
            at("p1", "h4", Some((48.8566, 2.3522))),
            at("oceanul", "h5", Some((45.0, -30.0))),
            at("fara_gps", "h6", None),
        ];
        s.add(&recs, &vec![vec![1.0, 0.0]; 6]).unwrap();
        let p = s.places().unwrap();
        let c = p["countries"].as_array().unwrap();
        assert_eq!((c[0]["cc"].as_str(), c[0]["country"].as_str(), c[0]["n"].as_i64()), (Some("RO"), Some("Romania"), Some(3)));
        assert_eq!(c[0]["cities"][0], json!({"city": "Bucharest", "n": 2}));
        assert_eq!(c[0]["cities"][1], json!({"city": "Cluj-Napoca", "n": 1}));
        assert_eq!(c[1]["cc"], "FR");
        assert_eq!(p["fara_loc"], 2); // fără GPS + în mijlocul oceanului
        let names = |f: &Filters| -> Vec<String> {
            let mut n: Vec<String> = s.list_photos(0, 20, "title", f).unwrap().1.into_iter().map(|c| c.name).collect();
            n.sort();
            n
        };
        assert_eq!(names(&Filters { place: Some("RO|Bucharest".into()), ..Default::default() }), vec!["b1", "b2"]);
        assert_eq!(names(&Filters { country: Some("RO".into()), ..Default::default() }), vec!["b1", "b2", "c1"]);
        assert!(s.check_filters(&Filters { country: Some("ro%".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn places_are_recomputed_when_geo_version_changes() {
        let (_t, s) = store();
        s.add(&[at("b1", "h1", Some((44.4268, 26.1025)))], &[vec![1.0, 0.0]]).unwrap();
        let con = s.con().unwrap();
        con.execute("UPDATE photos SET place=NULL", []).unwrap();
        con.execute("UPDATE meta SET v='vechi' WHERE k='geo_version'", []).unwrap();
        drop(con);
        s.refresh_places().unwrap();
        assert_eq!(s.places().unwrap()["countries"][0]["cities"][0]["city"], "Bucharest");
        // aceeași versiune: nu se mai atinge nimic
        s.con().unwrap().execute("UPDATE photos SET place=NULL", []).unwrap();
        s.refresh_places().unwrap();
        assert_eq!(s.places().unwrap()["countries"].as_array().unwrap().len(), 0);
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        (tmp, Store::open(Arc::new(cfg)).unwrap())
    }

    /// `n` poze (a, b, c, …) făcute la câte o secundă una după alta, cu `chash` = numele; întoarce id-urile în ordine.
    fn add(s: &Store, names: &[&str], gps: Option<(f64, f64)>) -> Vec<i64> {
        let recs: Vec<NewPhoto> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut p = NewPhoto { path: format!(r"C:\Photos\{n}.jpg"), key: (*n).into(), name: (*n).into(), chash: (*n).into(), taken: 1.7e9 + i as f64, kind: "image".into(), ..Default::default() };
                if let Some((la, lo)) = gps {
                    (p.lat, p.lon, p.gps) = (Some(la + i as f64 * 0.5), Some(lo), 1); // celule de hartă diferite
                }
                p
            })
            .collect();
        s.add(&recs, &vec![vec![1.0, 0.0]; names.len()]).unwrap()
    }

    fn shown(s: &Store) -> Vec<(String, usize)> {
        s.list_photos(0, 50, "date-asc", &Filters::default()).unwrap().1.into_iter().map(|c| (c.name, c.stack)).collect()
    }

    #[test]
    fn stacked_members_are_hidden_and_the_cover_carries_the_count() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c", "d"], None);
        let sid = s.create_stack(&[id[0], id[1], id[2]], "burst", Some(id[1])).unwrap();
        assert_eq!(shown(&s), vec![("b".to_string(), 3), ("d".to_string(), 0)]);
        assert_eq!(s.list_photos(0, 50, "date-asc", &Filters::default()).unwrap().0, 2, "totalul nu numără membrii ascunși");
        let (n, members) = s.list_photos(0, 50, "date-asc", &Filters { stack: Some(sid), ..Default::default() }).unwrap();
        assert_eq!((n, members.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()), (3, vec!["a", "b", "c"]));
        let info = s.stack_info(id[2]).unwrap().unwrap();
        assert_eq!((info["kind"].as_str(), info["cover"].as_i64(), info["members"].as_array().unwrap().len()), (Some("burst"), Some(id[1]), 3));
        assert!(s.stack_info(id[3]).unwrap().is_none());
        assert!(s.unstack(sid).unwrap() && !s.unstack(sid).unwrap());
        assert_eq!(shown(&s).len(), 4);
        assert!(shown(&s).iter().all(|(_, n)| *n == 0));
    }

    #[test]
    fn create_stack_validates_its_input() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c"], None);
        assert!(matches!(s.create_stack(&[id[0]], "manual", None), Err(StoreError::Invalid(_))));
        assert!(matches!(s.create_stack(&[id[0], id[0]], "manual", None), Err(StoreError::Invalid(_))), "aceeași poză de două ori");
        assert!(matches!(s.create_stack(&[id[0], id[1]], "altceva", None), Err(StoreError::Invalid(_))));
        assert!(matches!(s.create_stack(&[id[0], id[1]], "manual", Some(id[2])), Err(StoreError::Invalid(_))), "coperta trebuie să fie între ele");
        assert_eq!(shown(&s).len(), 3);
    }

    #[test]
    fn a_photo_lives_in_one_stack_and_emptied_stacks_dissolve() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c", "d"], None);
        s.create_stack(&[id[0], id[1]], "pair", None).unwrap();
        s.create_stack(&[id[1], id[2], id[3]], "manual", None).unwrap(); // b se mută; din {a,b} rămâne doar a → se desface
        assert_eq!(shown(&s), vec![("a".to_string(), 0), ("b".to_string(), 3)]);
        // scoaterea copertei: alt membru preia coperta; scoaterea ultimului „extra” desface stiva
        assert!(s.remove_from_stack(id[1]).unwrap());
        assert_eq!(shown(&s).iter().filter(|(_, n)| *n == 2).count(), 1);
        assert_eq!(shown(&s).len(), 3);
        assert!(s.remove_from_stack(id[2]).unwrap());
        assert!(shown(&s).iter().all(|(_, n)| *n == 0) && shown(&s).len() == 4);
        assert!(!s.remove_from_stack(id[2]).unwrap(), "nu mai e în nicio stivă");
    }

    #[test]
    fn cover_can_change_but_only_to_a_member() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c"], None);
        let sid = s.create_stack(&[id[0], id[1]], "manual", None).unwrap();
        assert_eq!(shown(&s)[0].0, "a");
        s.set_stack_cover(sid, id[1]).unwrap();
        assert_eq!(shown(&s).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["b", "c"]);
        assert!(matches!(s.set_stack_cover(sid, id[2]), Err(StoreError::Invalid(_))));
    }

    #[test]
    fn members_reappear_while_the_cover_is_gone_and_stack_returns_with_it() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c"], None);
        s.create_stack(&[id[0], id[1], id[2]], "burst", None).unwrap(); // coperta = a
        s.remove(&[id[0]]).unwrap(); // coperta ajunge în coș
        assert_eq!(shown(&s).iter().map(|(n, c)| (n.as_str(), *c)).collect::<Vec<_>>(), vec![("b", 0), ("c", 0)], "fără copertă nu dispar pozele");
        add(&s, &["a"], None); // restaurarea (aceeași amprentă): stiva reapare
        assert_eq!(shown(&s).iter().map(|(n, c)| (n.as_str(), *c)).collect::<Vec<_>>(), vec![("a", 3)]);
    }

    #[test]
    fn stack_follows_the_content_hash_when_exif_is_rewritten() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b"], None);
        let sid = s.create_stack(&[id[0], id[1]], "manual", None).unwrap();
        s.set_taken_gps(id[0], None, None, "a2", 1.0, 10).unwrap(); // coperta își schimbă amprenta
        assert_eq!(shown(&s), vec![("a".to_string(), 2)]);
        assert_eq!(s.stack_info(id[1]).unwrap().unwrap()["id"].as_i64(), Some(sid));
    }

    #[test]
    fn map_and_memories_do_not_count_hidden_members() {
        let (_t, s) = store();
        let id = add(&s, &["a", "b", "c"], Some((44.0, 26.0)));
        assert_eq!(s.map_points().unwrap().as_array().unwrap().len(), 3);
        s.create_stack(&[id[0], id[1]], "burst", None).unwrap();
        assert_eq!(s.map_points().unwrap().as_array().unwrap().len(), 2);
        assert!(s.memories().is_ok());
    }
}
