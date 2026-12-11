//! Coșul aplicației: ce ștergi din galerie sau din duplicate se MUTĂ aici, iar după N zile (setat de tine)
//! se elimină definitiv.
//!
//! * Coșul e un folder ascuns pe ACELAȘI disc cu poza: `<folder scanat>/.photofusionhub-trash/AAAA-LL-ZZ/` (mutarea e
//!   instantanee și nu umple alt disc). Scanarea ignoră folderele care încep cu „.”, deci pozele din coș nu se indexează.
//! * Metadatele coșului (calea originală, hash, data ștergerii) stau în library.db -> restaurarea pune fișierul înapoi exact
//!   unde era; etichetele, favoritele și albumele reapar singure (sunt legate de conținut).
//! * Setări: `delete_mode` = "trash" (implicit) sau "library" (doar scoate din bibliotecă, fișierul rămâne);
//!   `trash_days` = zile până la eliminarea definitivă (0 = nu se golește automat).
//! * Singurul loc unde aplicația șterge definitiv fișiere este golirea coșului: manual, sau automat după expirare.

use anyhow::Result;
use chrono::{Duration, Local, NaiveDate};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::config::Config;
use crate::logbus::log;
use crate::store::Store;

pub const TRASH_DIRNAME: &str = ".photofusionhub-trash";
pub const OLD_TRASH_DIRNAMES: [&str; 1] = [".gemmalens-trash"]; // versiuni anterioare: elementele vechi rămân valide

fn abs_lower(p: &Path) -> PathBuf {
    let a = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    PathBuf::from(a.to_string_lossy().to_lowercase())
}

/// `path` se află sub `root` (comparație pe componente, insensibilă la majuscule).
pub fn under(path: &Path, root: &Path) -> bool {
    abs_lower(path).starts_with(abs_lower(root))
}

fn hide(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("attrib").arg("+h").arg(path).creation_flags(0x0800_0000).output();
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Mută un fișier: redenumire (instantanee pe același disc), altfel copiere + ștergere.
fn move_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    std::fs::remove_file(src)
}

fn rmdir_parent(path: &Path) {
    if let Some(p) = path.parent() {
        let _ = std::fs::remove_dir(p); // doar dacă e gol
    }
}

pub enum Moved {
    Unknown,
    Missing,
    Failed(String, String),
    Done(i64),
}

pub struct TrashService {
    store: Arc<Store>,
    cfg: Arc<Config>,
    lock: Mutex<()>,
    /// ultima mutare proprie (în coș sau înapoi): evenimentele de sistem de fișiere apărute imediat după ea nu cer scanare
    last_move: Mutex<Option<std::time::Instant>>,
}

impl TrashService {
    pub fn new(store: Arc<Store>, cfg: Arc<Config>) -> Self {
        TrashService { store, cfg, lock: Mutex::new(()), last_move: Mutex::new(None) }
    }

    fn touch(&self) {
        if let Ok(mut l) = self.last_move.lock() {
            *l = Some(std::time::Instant::now());
        }
    }

    /// A mutat coșul un fișier în ultimele `within`? Pe Windows mutarea apare ca `Rename From` cu calea veche (în afara coșului),
    /// pe care urmărirea folderelor ar lua-o drept poză dispărută; `touch` se cheamă la fiecare fișier, deci acoperă și mutările în masă.
    pub fn moved_within(&self, within: std::time::Duration) -> bool {
        self.last_move.lock().ok().and_then(|l| *l).is_some_and(|t| t.elapsed() < within)
    }

    /// Doar fișierele din coș pot fi șterse definitiv (protecție împotriva unei căi greșite din baza de date).
    pub fn is_trash_path(&self, path: &Path) -> bool {
        let comp = |n: &std::ffi::OsStr| n.to_string_lossy().into_owned();
        let in_names = std::path::absolute(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .components()
            .any(|c| {
                let s = comp(c.as_os_str());
                s == TRASH_DIRNAME || OLD_TRASH_DIRNAMES.contains(&s.as_str())
            });
        in_names || under(path, &self.cfg.data_dir.join("trash"))
    }

    fn trash_dir(&self, path: &Path) -> std::io::Result<PathBuf> {
        let root = self.cfg.get_folders().into_iter().find(|r| under(path, Path::new(r)));
        let base = match root {
            Some(r) => Path::new(&r).join(TRASH_DIRNAME),
            None => self.cfg.data_dir.join("trash"),
        };
        let day = base.join(Local::now().format("%Y-%m-%d").to_string());
        let fresh = !base.exists();
        std::fs::create_dir_all(&day)?;
        if fresh {
            hide(&base); // pe Windows e un proces `attrib`: o dată per coș, nu per poză (o ștergere în masă ar porni mii)
        }
        Ok(day)
    }

    fn move_one(&self, id: i64, reason: &str, exclude_hash: bool) -> Result<Moved> {
        let Some(row) = self.store.get(id)? else { return Ok(Moved::Unknown) };
        let path = row["path"].as_str().unwrap_or("").to_string();
        let name = row["name"].as_str().unwrap_or("").to_string();
        if !Path::new(&path).is_file() {
            self.store.remove(&[id])?; // a dispărut deja de pe disc: doar curățăm indexul
            return Ok(Moved::Missing);
        }
        let chash = self.store.ensure_chash(id)?;
        let base = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = match self.trash_dir(Path::new(&path)) {
            Ok(f) => f,
            Err(e) => return Ok(Moved::Failed(name, e.to_string())),
        };
        let mut dest = folder.join(format!("{id}_{base}"));
        let mut n = 1;
        while dest.exists() {
            n += 1;
            dest = folder.join(format!("{id}_{n}_{base}"));
        }
        self.touch(); // înainte de mutare: evenimentul poate ajunge la urmărire înainte să se întoarcă `move_file`
        if let Err(e) = move_file(Path::new(&path), &dest) {
            return Ok(Moved::Failed(name, e.to_string()));
        }
        self.touch();
        // Fișierul s-a mutat deja: dacă baza de date eșuează, fără rând în coș ar rămâne un fișier orfan pe care `sweep_orphans`
        // îl șterge definitiv după `trash_days`+1 zile. Deci la eroare îl punem înapoi (indexul păstrează poza la locul ei).
        match self.record_move(id, &path, &dest, chash.as_deref(), &base, row["size"].as_i64().unwrap_or(0), reason, exclude_hash) {
            Ok(tid) => Ok(Moved::Done(tid)),
            Err(e) => {
                let back = move_file(&dest, Path::new(&path));
                self.touch();
                match back {
                    Ok(()) => Ok(Moved::Failed(name, format!("baza de date: {e}; fișierul a rămas la locul lui"))),
                    Err(be) => {
                        log(format!("Coș: EROARE: „{}” e în {} dar nu e în baza de date, și nu l-am putut pune înapoi ({be}): {e}", name, dest.display()));
                        Err(e)
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_move(&self, id: i64, path: &str, dest: &Path, chash: Option<&str>, base: &str, size: i64, reason: &str, exclude_hash: bool) -> Result<i64> {
        let tid = self.store.trash_add(path, &dest.to_string_lossy(), chash, base, size, reason)?;
        let rest = (|| -> Result<()> {
            // păstrăm vectorul, metadatele și miniatura: la restaurare poza revine imediat, fără reindexare
            self.store.stash_photo(id, &dest.to_string_lossy())?;
            self.store.remove_keep_thumbs(&[id])?;
            if let (true, Some(h)) = (exclude_hash, chash) {
                self.store.add_excluded(path, Some(h))?; // același conținut nu mai intră la un import viitor
            }
            Ok(())
        })();
        if let Err(e) = rest {
            let _ = self.store.trash_delete_rows(&[tid]); // rândul n-ar mai arăta spre nimic
            return Err(e);
        }
        Ok(tid)
    }

    /// Mod „trash”: mută fișierele în coș. Mod „library”: doar le scoate din bibliotecă (comportamentul vechi).
    pub fn remove_photos(&self, ids: &[i64], reason: &str, exclude_hash: bool) -> Result<Value> {
        if self.cfg.get_settings().delete_mode == "library" {
            let mut n = 0;
            for id in ids {
                n += self.store.exclude(*id, exclude_hash)? as usize;
            }
            return Ok(json!({"mode": "library", "moved": 0, "excluded": n, "missing": 0, "failed": [], "trash_ids": []}));
        }
        let (mut moved, mut missing) = (0, 0);
        let (mut failed, mut tids): (Vec<Value>, Vec<i64>) = (vec![], vec![]);
        {
            let _g = self.lock.lock().map_err(|_| anyhow::anyhow!("lock"))?;
            for id in ids {
                match self.move_one(*id, reason, exclude_hash)? {
                    Moved::Done(t) => {
                        moved += 1;
                        tids.push(t);
                    }
                    Moved::Missing => missing += 1,
                    Moved::Failed(n, e) => failed.push(json!([n, e.chars().take(140).collect::<String>()])),
                    Moved::Unknown => {}
                }
            }
        }
        if moved > 0 {
            log(format!("Coș: {moved} fișiere mutate (motiv: {reason})."));
        }
        for f in failed.iter().take(5) {
            log(format!("Coș: nu am putut muta „{}”: {}", f[0].as_str().unwrap_or(""), f[1].as_str().unwrap_or("")));
        }
        Ok(json!({"mode": "trash", "moved": moved, "excluded": 0, "missing": missing, "failed": failed, "trash_ids": tids}))
    }

    pub fn restore(&self, ids: &[i64]) -> Result<Value> {
        let (mut restored, mut missing, mut needs_scan) = (0, 0, 0);
        let mut failed: Vec<Value> = vec![];
        for r in self.store.trash_get(Some(ids))? {
            let tp = PathBuf::from(&r.trash_path);
            if !tp.is_file() {
                self.store.trash_delete_rows(&[r.id])?;
                missing += 1;
                continue;
            }
            let orig = PathBuf::from(&r.orig_path);
            let mut dest = orig.clone();
            let res = (|| -> std::io::Result<()> {
                if let Some(d) = orig.parent() {
                    std::fs::create_dir_all(d)?;
                }
                let stem = orig.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let ext = orig.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                let mut n = 1;
                while dest.exists() {
                    // în locul vechi a apărut între timp altceva
                    dest = orig.with_file_name(format!("{stem} (restaurat{}){ext}", if n == 1 { String::new() } else { format!(" {n}") }));
                    n += 1;
                }
                self.touch();
                let moved = move_file(&tp, &dest);
                self.touch();
                moved
            })();
            if let Err(e) = res {
                failed.push(json!([r.name, e.to_string().chars().take(140).collect::<String>()]));
                continue;
            }
            self.store.clear_exclusion(&r.orig_path, r.chash.as_deref())?;
            // poza revine în index imediat (același vector și aceeași miniatură); fără date păstrate, o va indexa scanarea
            match self.store.unstash_photo(&r.trash_path, &dest.to_string_lossy()) {
                Ok(true) => {}
                Ok(false) => needs_scan += 1,
                Err(e) => {
                    log(format!("Coș: nu am putut reinsera „{}” în index ({e}); va fi reindexată la scanare.", r.name));
                    needs_scan += 1;
                }
            }
            self.store.trash_delete_rows(&[r.id])?;
            rmdir_parent(&tp);
            restored += 1;
        }
        if restored > 0 {
            log(format!("Coș: {restored} fișiere restaurate{}.", if needs_scan > 0 { format!(" ({needs_scan} se reindexează)") } else { String::new() }));
        }
        Ok(json!({"restored": restored, "missing": missing, "failed": failed, "needs_scan": needs_scan}))
    }

    /// Șterge DEFINITIV din coș (`None` -> tot coșul). Atinge doar fișiere aflate în foldere de coș.
    pub fn purge(&self, ids: Option<&[i64]>) -> Result<usize> {
        let mut n = 0;
        for r in self.store.trash_get(ids)? {
            let p = PathBuf::from(&r.trash_path);
            if p.is_file() {
                if !self.is_trash_path(&p) {
                    log(format!("Coș: refuz să șterg {} (în afara coșului).", r.trash_path));
                    continue;
                }
                if let Err(e) = std::fs::remove_file(&p) {
                    log(format!("Coș: nu am putut șterge {}: {e}", r.trash_path));
                    continue;
                }
            }
            self.store.drop_stash(&r.trash_path)?;
            self.store.trash_delete_rows(&[r.id])?;
            rmdir_parent(&p);
            n += 1;
        }
        if n > 0 {
            log(format!("Coș: {n} fișiere șterse definitiv."));
        }
        Ok(n)
    }

    fn bases(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for r in self.cfg.get_folders() {
            for n in std::iter::once(TRASH_DIRNAME).chain(OLD_TRASH_DIRNAMES) {
                v.push(Path::new(&r).join(n));
            }
        }
        v.push(self.cfg.data_dir.join("trash"));
        v.into_iter().filter(|b| b.is_dir()).collect()
    }

    /// Fișiere din foldere de coș mai vechi de `days` (după data din numele folderului) care nu mai au rând în baza de date
    /// (ex. library.db pierdut): fără rând nu pot fi restaurate din aplicație, așa că nu le lăsăm să crească la nesfârșit.
    pub fn sweep_orphans(&self, days: i64) -> Result<usize> {
        let cutoff = (Local::now() - Duration::days(days + 1)).date_naive();
        let known: std::collections::HashSet<String> = self.store.trash_get(None)?.into_iter().map(|r| r.trash_path).collect();
        let mut n = 0;
        for base in self.bases() {
            let Ok(rd) = std::fs::read_dir(&base) else { continue };
            for day in rd.flatten() {
                let folder = day.path();
                let Ok(when) = NaiveDate::parse_from_str(&day.file_name().to_string_lossy(), "%Y-%m-%d") else { continue };
                if when >= cutoff || !folder.is_dir() {
                    continue;
                }
                if let Ok(files) = std::fs::read_dir(&folder) {
                    for f in files.flatten() {
                        let p = f.path();
                        if !known.contains(&p.to_string_lossy().to_string()) && p.is_file() && self.is_trash_path(&p) && std::fs::remove_file(&p).is_ok() {
                            n += 1;
                        }
                    }
                }
                let _ = std::fs::remove_dir(&folder);
            }
        }
        Ok(n)
    }

    pub fn purge_expired(&self) -> Result<usize> {
        let days = self.cfg.get_settings().trash_days as i64;
        if days <= 0 {
            return Ok(0);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64();
        let ids = self.store.trash_expired(now - days as f64 * 86400.0)?;
        let purged = if ids.is_empty() { 0 } else { self.purge(Some(&ids))? };
        Ok(purged + self.sweep_orphans(days)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewPhoto;
    use serde_json::Map;

    struct T {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        store: Arc<Store>,
        svc: TrashService,
        cfg: Arc<Config>,
    }

    fn setup() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("poze");
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().join("data");
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&[root.to_string_lossy().into_owned()]).unwrap();
        let cfg = Arc::new(cfg);
        let store = Arc::new(Store::open(cfg.clone()).unwrap());
        T { _tmp: tmp, root, svc: TrashService::new(store.clone(), cfg.clone()), store, cfg }
    }

    fn photo(t: &T, name: &str, content: &[u8]) -> i64 {
        let p = t.root.join(name);
        std::fs::write(&p, content).unwrap();
        let rec = NewPhoto {
            path: p.to_string_lossy().into_owned(),
            key: crate::hash::hash_bytes(content),
            name: name.trim_end_matches(".jpg").into(),
            chash: crate::hash::hash_bytes(content),
            size: content.len() as i64,
            taken: 1.7e9,
            kind: "image".into(),
            tags: vec![("2024".into(), "year".into()), ("vacanta".into(), "folder".into())],
            ..Default::default()
        };
        // miniatură „generată la indexare" (conținut simbolic)
        let tp = t.store.thumb_path(&rec.key);
        std::fs::create_dir_all(tp.parent().unwrap()).unwrap();
        std::fs::write(&tp, b"jpeg").unwrap();
        t.store.add(&[rec], &[vec![1.0, 0.0]]).unwrap()[0]
    }

    fn key_of(content: &[u8]) -> String {
        crate::hash::hash_bytes(content)
    }

    #[test]
    fn move_to_trash_then_restore() {
        let t = setup();
        let id = photo(&t, "a.jpg", b"continut-a");
        let orig = t.root.join("a.jpg");
        assert!(!t.svc.moved_within(std::time::Duration::from_secs(5)), "nicio mutare încă");
        let r = t.svc.remove_photos(&[id], "galerie", true).unwrap();
        assert!(t.svc.moved_within(std::time::Duration::from_secs(5)), "urmărirea folderelor ignoră evenimentele mutării proprii");
        assert_eq!((r["mode"].as_str(), r["moved"].as_i64()), (Some("trash"), Some(1)));
        assert!(!orig.exists());
        assert_eq!(t.store.ntotal(), 0);
        let rows = t.store.trash_get(None).unwrap();
        assert_eq!(rows.len(), 1);
        let tp = PathBuf::from(&rows[0].trash_path);
        assert!(tp.is_file() && tp.to_string_lossy().contains(TRASH_DIRNAME) && tp.file_name().unwrap().to_string_lossy().starts_with(&format!("{id}_")));
        // același conținut nu mai poate fi reimportat
        assert_eq!(t.store.excluded().unwrap().1.len(), 1);

        // în locul vechi a apărut între timp altceva -> restaurare cu sufix
        std::fs::write(&orig, b"alt-continut").unwrap();
        let r = t.svc.restore(&[rows[0].id]).unwrap();
        assert_eq!(r["restored"], 1);
        assert_eq!(std::fs::read(&orig).unwrap(), b"alt-continut");
        assert_eq!(std::fs::read(t.root.join("a (restaurat).jpg")).unwrap(), b"continut-a");
        assert_eq!(t.store.trash_get(None).unwrap().len(), 0);
        assert!(t.store.excluded().unwrap().1.is_empty(), "restaurarea anulează excluderea");
        assert!(!tp.parent().unwrap().exists(), "folderul zilei, gol, se șterge");
    }

    #[test]
    fn a_database_failure_after_the_move_puts_the_file_back() {
        let t = setup();
        let id = photo(&t, "d.jpg", b"continut-d");
        let orig = t.root.join("d.jpg");
        // stricăm tabelul coșului ca `trash_add` să eșueze după ce fișierul a fost mutat
        rusqlite::Connection::open(t.cfg.data_dir.join("library.db")).unwrap().execute("DROP TABLE trash", []).unwrap();
        let r = t.svc.remove_photos(&[id], "galerie", false).unwrap();
        assert_eq!(r["moved"], 0);
        assert_eq!(r["failed"].as_array().unwrap().len(), 1, "eroarea e raportată, nu înghițită");
        assert_eq!(std::fs::read(&orig).unwrap(), b"continut-d", "fișierul a revenit la locul lui");
        assert_eq!(t.store.ntotal(), 1, "poza rămâne în index");
        let leftovers = walkdir::WalkDir::new(t.root.join(TRASH_DIRNAME)).into_iter().flatten().filter(|e| e.file_type().is_file()).count();
        assert_eq!(leftovers, 0, "niciun fișier orfan în coș");
    }

    #[test]
    fn restore_brings_the_photo_back_instantly_without_reindexing() {
        let t = setup();
        let id = photo(&t, "r.jpg", b"continut-r");
        let thumb = t.store.thumb_path(&key_of(b"continut-r"));
        t.svc.remove_photos(&[id], "galerie", true).unwrap();
        assert_eq!(t.store.ntotal(), 0);
        assert!(thumb.is_file(), "miniatura se păstrează cât poza e în coș");
        let tid = t.store.trash_get(None).unwrap()[0].id;

        // restaurare: FĂRĂ Indexer, poza e în index imediat
        let r = t.svc.restore(&[tid]).unwrap();
        assert_eq!((r["restored"].as_i64(), r["needs_scan"].as_i64()), (Some(1), Some(0)), "{r}");
        assert_eq!(t.store.ntotal(), 1);
        let (_, cards) = t.store.list_photos(0, 10, "title", &crate::store::Filters::default()).unwrap();
        assert_eq!((cards.len(), cards[0].name.as_str()), (1, "r"));
        assert_eq!(cards[0].tags, vec!["2024", "vacanta"], "etichetele automate revin");
        // același vector: căutarea îl găsește cu scor 1
        let hit = t.store.search(&[1.0, 0.0], 1, "similarity", &crate::store::Filters::default(), None).unwrap();
        assert_eq!((hit[0].id, hit[0].score), (cards[0].id, Some(1.0)));
        assert!(thumb.is_file(), "miniatura rămâne la locul ei");
        // stash-ul s-a consumat
        let left: i64 = t.store.db.open().unwrap().query_row("SELECT COUNT(*) FROM trash_stash", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        // dimensiunea/data fișierului vin din fișierul real: scanerul nu îl vede ca „schimbat"
        let known = t.store.known().unwrap();
        let (_, mtime, size, _) = known[&t.root.join("r.jpg").to_string_lossy().into_owned()];
        let md = std::fs::metadata(t.root.join("r.jpg")).unwrap();
        assert_eq!(size, md.len() as i64);
        assert!((mtime - md.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()).abs() < 0.01);
    }

    #[test]
    fn restore_without_stash_falls_back_to_scanning() {
        let t = setup();
        let id = photo(&t, "s.jpg", b"continut-s");
        t.svc.remove_photos(&[id], "galerie", true).unwrap();
        // ca pentru un element pus în coș de o versiune veche: fără date păstrate
        t.store.db.open().unwrap().execute("DELETE FROM trash_stash", []).unwrap();
        let tid = t.store.trash_get(None).unwrap()[0].id;
        let r = t.svc.restore(&[tid]).unwrap();
        assert_eq!((r["restored"].as_i64(), r["needs_scan"].as_i64()), (Some(1), Some(1)));
        assert_eq!(t.store.ntotal(), 0, "fără stash, poza o indexează scanarea");
        assert!(t.root.join("s.jpg").exists());
    }

    #[test]
    fn purge_drops_stash_and_orphan_thumbnail() {
        let t = setup();
        let (a, b) = (photo(&t, "p1.jpg", b"unu"), photo(&t, "p2.jpg", b"doi"));
        t.svc.remove_photos(&[a, b], "galerie", true).unwrap();
        let rows = t.store.trash_get(None).unwrap();
        let (tk1, tk2) = (t.store.thumb_path(&key_of(b"unu")), t.store.thumb_path(&key_of(b"doi")));
        assert!(tk1.is_file() && tk2.is_file());
        let first = rows.iter().find(|r| r.name == "p1.jpg").unwrap().id;
        assert_eq!(t.svc.purge(Some(&[first])).unwrap(), 1);
        assert!(!tk1.exists() && tk2.is_file(), "doar miniatura elementului șters definitiv dispare");
        let stash: i64 = t.store.db.open().unwrap().query_row("SELECT COUNT(*) FROM trash_stash", [], |r| r.get(0)).unwrap();
        assert_eq!(stash, 1);
        assert_eq!(t.svc.purge(None).unwrap(), 1);
        assert!(!tk2.exists());
    }

    #[test]
    fn shared_thumbnail_survives_while_a_duplicate_is_still_in_the_trash() {
        // două poze cu același conținut (aceeași cheie/miniatură): una în coș, cealaltă ștearsă de scaner; miniatura rămâne
        let t = setup();
        let a = photo(&t, "d1.jpg", b"identic");
        let thumb = t.store.thumb_path(&key_of(b"identic"));
        t.svc.remove_photos(&[a], "galerie", true).unwrap();
        // o copie identică apare și e scoasă normal din index (ca la o ștergere de pe disc): miniatura trebuie să rămână
        let b = photo(&t, "d2.jpg", b"identic");
        t.store.remove(&[b]).unwrap();
        assert!(thumb.is_file(), "o poză din coș o poate cere înapoi");
    }

    #[test]
    fn missing_unknown_and_library_mode() {
        let t = setup();
        let id = photo(&t, "m.jpg", b"x");
        std::fs::remove_file(t.root.join("m.jpg")).unwrap();
        let r = t.svc.remove_photos(&[id, 9999], "galerie", true).unwrap();
        assert_eq!((r["moved"].as_i64(), r["missing"].as_i64()), (Some(0), Some(1)));
        assert_eq!(t.store.ntotal(), 0); // intrarea orfană s-a curățat

        let id = photo(&t, "l.jpg", b"y");
        let mut m = Map::new();
        m.insert("delete_mode".into(), "library".into());
        t.cfg.update_settings(m).unwrap();
        let r = t.svc.remove_photos(&[id], "galerie", true).unwrap();
        assert_eq!((r["mode"].as_str(), r["excluded"].as_i64()), (Some("library"), Some(1)));
        assert!(t.root.join("l.jpg").exists(), "în modul library fișierul rămâne pe disc");
    }

    #[test]
    fn purge_only_touches_trash_files() {
        let t = setup();
        let id = photo(&t, "p.jpg", b"de-sters");
        t.svc.remove_photos(&[id], "galerie", true).unwrap();
        let tp = PathBuf::from(&t.store.trash_get(None).unwrap()[0].trash_path);
        // un rând de coș care arată spre un fișier din afara coșului NU se șterge
        let outside = t.root.join("important.jpg");
        std::fs::write(&outside, b"nu-ma-sterge").unwrap();
        t.store.trash_add("C:\\x.jpg", &outside.to_string_lossy(), None, "important.jpg", 10, "test").unwrap();
        assert_eq!(t.svc.purge(None).unwrap(), 1);
        assert!(!tp.exists());
        assert!(outside.exists(), "fișierul din afara coșului trebuie să rămână");
        assert_eq!(t.store.trash_get(None).unwrap().len(), 1); // rândul periculos rămâne, ca să fie vizibil
        assert!(!t.svc.is_trash_path(&outside));
        assert!(t.svc.is_trash_path(&t.root.join(TRASH_DIRNAME).join("2024-01-01").join("x.jpg")));
        assert!(t.svc.is_trash_path(&t.root.join(".gemmalens-trash").join("2024-01-01").join("x.jpg")));
    }

    #[test]
    fn expired_items_and_orphans_are_swept() {
        let t = setup();
        let id = photo(&t, "e.jpg", b"vechi");
        t.svc.remove_photos(&[id], "galerie", true).unwrap();
        let rows = t.store.trash_get(None).unwrap();
        // 30 de zile implicit: nu a expirat
        assert_eq!(t.svc.purge_expired().unwrap(), 0);
        // îmbătrânim intrarea
        t.store.db.open().unwrap().execute("UPDATE lib.trash SET deleted = deleted - 40*86400", []).unwrap();
        // plus un fișier orfan într-un folder de coș vechi (fără rând în baza de date)
        let old = t.root.join(TRASH_DIRNAME).join("2000-01-01");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("orfan.jpg"), b"orfan").unwrap();
        assert_eq!(t.svc.purge_expired().unwrap(), 2);
        assert!(!PathBuf::from(&rows[0].trash_path).exists() && !old.exists());
        // trash_days = 0 -> nu se golește automat
        let mut m = Map::new();
        m.insert("trash_days".into(), 0.into());
        t.cfg.update_settings(m).unwrap();
        assert_eq!(t.svc.purge_expired().unwrap(), 0);
    }
}
