//! Import structurat: `An\An-Lună [Eveniment]` în `<primul folder scanat>\Importate`.
//!
//! Flux în 3 pași, cu confirmare:
//! 1. plan   : analiză în fundal (hash de conținut + data din EXIF) -> previzualizare, fără să scrie nimic
//! 2. run    : copiază (implicit) sau mută (explicit) fișierele; mutarea șterge originalul DOAR după ce copia a fost
//!    verificată prin hash și sursa nu s-a schimbat între timp
//! 3. după   : pornește scanarea; pozele apar în galerie (identitatea după conținut păstrează etichetele)
//!
//! Reguli: duplicatele (față de bibliotecă, față de sursă, față de ce e deja importat) se sar; coliziunile de nume primesc
//! sufix „ (2)”; poze excluse anterior de utilizator nu se reimportă; operația e repetabilă în siguranță; fiecare import
//! scrie un jurnal în `data/imports/`.

use anyhow::Result;
use chrono::{Datelike, Local, TimeZone};
use rayon::prelude::*;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::config::{self, Config};
use crate::hash::{hash_file, hash_media};
use crate::indexer::{is_media, valid_ts, Indexer};
use crate::logbus::log;
use crate::store::{clean_tag, Store};
use crate::op_error::OpError;
use crate::{exif_meta, video};

pub const NODATE_DIR: &str = "Fără dată";

fn verr(m: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(OpError::Invalid(m.into()))
}

// ------------------------------------------------------------------ utilitare de nume
/// Nume de folder valid pe Windows: fără caractere interzise, fără puncte/spații la final.
pub fn clean_name(s: &str, maxlen: usize) -> String {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
    let t = rx.replace_all(s, " ");
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(maxlen).collect();
    t.trim_end_matches(['.', ' ']).to_string()
}

pub fn safe_filename(name: &str) -> String {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
    let cleaned = rx.replace_all(name, "_").trim_end_matches(['.', ' ']).to_string();
    let p = Path::new(&cleaned);
    let (mut stem, ext) = (
        p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
    );
    const RESERVED: [&str; 4] = ["con", "prn", "aux", "nul"];
    let low = stem.to_lowercase();
    let numbered = |p: &str| low.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.chars().all(|c| ('1'..='9').contains(&c)));
    if RESERVED.contains(&low.as_str()) || numbered("com") || numbered("lpt") {
        stem = format!("_{stem}");
    }
    format!("{}{ext}", if stem.is_empty() { "poza".to_string() } else { stem })
}

fn inside(child: &Path, parent: &Path) -> bool {
    crate::trash::under(child, parent)
}

// ------------------------------------------------------------------ stare
#[derive(Debug, Clone, Serialize)]
pub struct ImportState {
    pub phase: String,
    pub source: Option<String>,
    pub event: String,
    pub tags: Vec<String>,
    pub mode: String,
    pub nodate: String,
    pub staging: bool,
    pub total: usize,
    pub done: usize,
    pub bytes_total: u64,
    pub bytes_done: u64,
    pub error: Option<String>,
    pub summary: Option<Value>,
    pub result: Option<Value>,
}

impl ImportState {
    fn idle() -> Self {
        ImportState {
            phase: "idle".into(),
            source: None,
            event: String::new(),
            tags: vec![],
            mode: "copy".into(),
            nodate: "file".into(),
            staging: false,
            total: 0,
            done: 0,
            bytes_total: 0,
            bytes_done: 0,
            error: None,
            summary: None,
            result: None,
        }
    }
}

#[derive(Debug, Clone)]
struct PlanItem {
    src: String,
    dest: String,
    chash: String,
    size: u64,
    mtime: f64,
}

struct Probed {
    src: String,
    size: u64,
    mtime: f64,
    chash: String,
    exif: Option<f64>,
}

struct Inner {
    plan: Vec<PlanItem>,
    state: ImportState,
}

pub struct ImportJob {
    store: Arc<Store>,
    cfg: Arc<Config>,
    indexer: Arc<Indexer>,
    inner: Mutex<Inner>,
    cancel: AtomicBool,
}

fn mtime_secs(md: &std::fs::Metadata) -> f64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl ImportJob {
    pub fn new(store: Arc<Store>, cfg: Arc<Config>, indexer: Arc<Indexer>) -> Arc<Self> {
        let me = Arc::new(ImportJob { store, cfg, indexer, inner: Mutex::new(Inner { plan: vec![], state: ImportState::idle() }), cancel: AtomicBool::new(false) });
        me.clean_old_staging();
        me
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        f(&mut self.inner.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn snapshot(&self) -> Value {
        let st = self.with(|i| i.state.clone());
        let mut v = serde_json::to_value(st).unwrap_or(json!({}));
        v["dest_root"] = json!(self.cfg.import_root().to_string_lossy());
        v
    }

    /// Rulează o fază a importului; o panică ar lăsa faza „analyzing”/„copying” pe veci, iar `busy()` ar bloca importurile,
    /// urmărirea folderelor și indexarea de noapte până la repornire.
    #[doc(hidden)] // pub doar ca testele de integrare să poată simula o panică
    pub fn guarded(self: Arc<Self>, phase: fn(Arc<Self>)) {
        let me = Arc::clone(&self);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| phase(me))).is_err() {
            self.with(|i| {
                i.state.phase = "error".into();
                i.state.error = Some("Importul a căzut neașteptat; verifică jurnalul și încearcă din nou.".into());
            });
            log("Import: EROARE: thread căzut (panică).");
        }
    }

    pub fn busy(&self) -> bool {
        self.with(|i| matches!(i.state.phase.as_str(), "listing" | "analyzing" | "copying"))
    }

    pub fn staging_dir(&self, batch: &str) -> PathBuf {
        self.cfg.data_dir.join("staging").join(batch)
    }

    fn clean_old_staging(&self) {
        let base = self.cfg.data_dir.join("staging");
        let Ok(rd) = std::fs::read_dir(&base) else { return };
        for d in rd.flatten() {
            let old = d.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() > 86400);
            if d.path().is_dir() && old {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
    }

    fn cleanup_staging(&self) {
        let (staging, source) = self.with(|i| (i.state.staging, i.state.source.clone()));
        if let (true, Some(s)) = (staging, source) {
            let _ = std::fs::remove_dir_all(s);
        }
    }

    // ------------------------------------------------------------------ pasul 1: plan
    pub fn start_plan(self: &Arc<Self>, source: Option<&str>, batch: Option<&str>, event: &str, tags: &str, mode: &str, nodate: &str) -> Result<()> {
        if self.busy() {
            return Err(anyhow::Error::new(OpError::Busy("Un import rulează deja.".into())));
        }
        if self.with(|i| matches!(i.state.phase.as_str(), "ready" | "done" | "error" | "cancelled")) {
            self.cleanup_staging();
        }
        let staging = batch.is_some_and(|b| !b.is_empty());
        let (source, mode) = if staging {
            let b = batch.unwrap();
            static BATCH_RE: OnceLock<Regex> = OnceLock::new();
            if !BATCH_RE.get_or_init(|| Regex::new(r"^[0-9a-f]{8,32}$").unwrap()).is_match(b) {
                return Err(verr("Lot de încărcare invalid."));
            }
            (self.staging_dir(b).to_string_lossy().into_owned(), "move".to_string())
        } else {
            (source.unwrap_or("").to_string(), mode.to_string())
        };
        if source.is_empty() || !Path::new(&source).is_dir() {
            return Err(verr(format!("Folderul sursă nu există: {source}")));
        }
        if !["copy", "move"].contains(&mode.as_str()) || !["file", "folder"].contains(&nodate) {
            return Err(verr("Opțiuni invalide."));
        }
        let first = self.cfg.get_folders().into_iter().next().unwrap_or_default();
        if !Path::new(&first).is_dir() {
            return Err(verr(format!("Primul folder scanat nu există ({first}). Adaugă un folder valid în Panou.")));
        }
        let root = self.cfg.import_root();
        if inside(Path::new(&source), &root) {
            return Err(verr("Sursa se află deja în folderul Importate."));
        }
        let mut tag_list: Vec<String> = vec![];
        for t in tags.split(',') {
            let t = clean_tag(t);
            if !t.is_empty() && !tag_list.contains(&t) {
                tag_list.push(t);
            }
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.with(|i| {
            i.plan.clear();
            i.state = ImportState {
                phase: "listing".into(),
                source: Some(source.clone()),
                event: clean_name(event, 80),
                tags: tag_list.into_iter().take(10).collect(),
                mode,
                nodate: nodate.to_string(),
                staging,
                ..ImportState::idle()
            };
        });
        let me = Arc::clone(self);
        std::thread::spawn(move || me.guarded(Self::analyze));
        Ok(())
    }

    fn list_files(&self, source: &str, root: &Path) -> Vec<String> {
        let rootl = crate::trash::under;
        let mut files: Vec<String> = vec![];
        let walker = walkdir::WalkDir::new(source).into_iter().filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let n = e.file_name().to_string_lossy().to_lowercase();
            !config::SKIP_DIRS.contains(&n.as_str()) && !n.starts_with('.') && !(rootl(e.path(), root) && rootl(root, e.path()))
        });
        for e in walker.flatten() {
            if e.file_type().is_file() && is_media(e.path()) {
                files.push(e.path().to_string_lossy().into_owned());
            }
        }
        files.sort_by_key(|f| f.to_lowercase());
        files
    }

    fn probe(&self, path: &str) -> std::result::Result<Probed, String> {
        let p = Path::new(path);
        let md = std::fs::metadata(p).map_err(|e| e.to_string())?;
        let mtime = mtime_secs(&md);
        let chash = hash_media(p, self.cfg.video_sample_mb).map_err(|e| e.to_string())?;
        let exif = if video::is_video(path) {
            // data din metadatele clipului (nu din EXIF); fără ele -> data fișierului
            let pr = video::probe(p, Some(mtime)).map_err(|e| e.to_string())?;
            (pr.taken_src == "metadate").then_some(pr.taken)
        } else if crate::media::is_heic(p) {
            let data = std::fs::read(p).map_err(|e| e.to_string())?;
            match heic::DecoderConfig::new().extract_exif(&data) {
                Ok(Some(raw)) => exif_meta::read_tiff(&raw).taken,
                _ => None,
            }
        } else if crate::raw::is_raw(p) {
            let data = std::fs::read(p).map_err(|e| e.to_string())?;
            let pv = crate::raw::preview(&data).ok_or("RAW fără previzualizare JPEG")?;
            crate::raw::meta(&data, &pv).taken
        } else {
            let data = std::fs::read(p).map_err(|e| e.to_string())?;
            // un fișier care nu e imagine validă e „ilizibil” (ca la `Image.open` din Python)
            image::guess_format(&data).map_err(|e| e.to_string())?;
            exif_meta::read(&data).taken
        };
        Ok(Probed { src: path.to_string(), size: md.len(), mtime, chash, exif })
    }

    fn analyze(self: Arc<Self>) {
        let res = (|| -> Result<bool> {
            let root = self.cfg.import_root();
            let source = self.with(|i| i.state.source.clone().unwrap_or_default());
            let files = self.list_files(&source, &root);
            self.with(|i| {
                i.state.phase = "analyzing".into();
                i.state.total = files.len();
                i.state.done = 0;
            });
            let mut probes: Vec<std::result::Result<Probed, (String, String)>> = vec![];
            let pool = rayon::ThreadPoolBuilder::new().num_threads(self.cfg.prep_workers.max(1)).build()?;
            for chunk in files.chunks(256) {
                if self.cancel.load(Ordering::SeqCst) {
                    return Ok(false);
                }
                let part: Vec<_> = pool.install(|| chunk.par_iter().map(|f| self.probe(f).map_err(|e| (f.clone(), e))).collect());
                probes.extend(part);
                let n = probes.len();
                self.with(|i| i.state.done = n);
            }
            self.classify(probes, &root);
            Ok(true)
        })();
        match res {
            Ok(true) => {
                let n = self.with(|i| {
                    i.state.phase = "ready".into();
                    (i.plan.len(), i.state.total)
                });
                log(format!("Import: analiză gata — {} de importat din {} fișiere găsite.", n.0, n.1));
            }
            Ok(false) => {
                self.with(|i| i.state.phase = "cancelled".into());
                log("Import anulat.");
                self.cleanup_staging();
            }
            Err(e) => {
                self.with(|i| {
                    i.state.phase = "error".into();
                    i.state.error = Some(e.to_string());
                });
                log(format!("Import: EROARE la analiză: {e}"));
                self.cleanup_staging();
            }
        }
    }

    fn resolve_date(&self, p: &Probed, nodate: &str) -> (Option<f64>, &'static str) {
        if valid_ts(p.exif) {
            return (p.exif, "exif");
        }
        if nodate == "file" && valid_ts(Some(p.mtime)) {
            return (Some(p.mtime), "file");
        }
        (None, "none")
    }

    fn dest_folder(root: &Path, ts: Option<f64>, event: &str) -> PathBuf {
        match ts.and_then(|t| Local.timestamp_opt(t as i64, 0).single()) {
            None => {
                let b = root.join(NODATE_DIR);
                if event.is_empty() { b } else { b.join(event) }
            }
            Some(dt) => {
                let month = format!("{}-{:02}{}", dt.year(), dt.month(), if event.is_empty() { String::new() } else { format!(" {event}") });
                root.join(dt.year().to_string()).join(month)
            }
        }
    }

    /// (cale_destinație, deja_importată). Același nume + același conținut = deja importată.
    fn unique_dest(&self, folder: &Path, name: &str, chash: &str, size: u64, planned: &HashSet<String>) -> (PathBuf, bool) {
        let p = Path::new(name);
        let (stem, ext) = (
            p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
        );
        let (mut n, mut cand) = (1, name.to_string());
        loop {
            let path = folder.join(&cand);
            if !planned.contains(&path.to_string_lossy().to_lowercase()) {
                if !path.exists() {
                    return (path, false);
                }
                if std::fs::metadata(&path).map(|m| m.len() == size).unwrap_or(false) && hash_file(&path).ok().as_deref() == Some(chash) {
                    return (path, true);
                }
            }
            n += 1;
            cand = format!("{stem} ({n}){ext}");
        }
    }

    fn classify(&self, probes: Vec<std::result::Result<Probed, (String, String)>>, root: &Path) {
        let (nodate, event) = self.with(|i| (i.state.nodate.clone(), i.state.event.clone()));
        let lib_hashes = self.store.all_chashes().unwrap_or_default();
        let ex_hashes = self.store.excluded().map(|e| e.1).unwrap_or_default();
        let (mut seen, mut planned): (HashSet<String>, HashSet<String>) = (HashSet::new(), HashSet::new());
        let mut skip: BTreeMap<&str, usize> = BTreeMap::new();
        let mut examples: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let (mut folders, mut dates): (BTreeMap<String, usize>, BTreeMap<&str, usize>) = (BTreeMap::new(), BTreeMap::new());
        let (mut items, mut total_bytes) = (vec![], 0u64);
        let found = probes.len();
        let base = |p: &str| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut skipped = |kind: &'static str, p: &str| {
            *skip.entry(kind).or_default() += 1;
            let e = examples.entry(kind).or_default();
            if e.len() < 8 {
                e.push(base(p));
            }
        };
        for pr in probes {
            let p = match pr {
                Err((src, _)) => {
                    skipped("unreadable", &src);
                    continue;
                }
                Ok(p) => p,
            };
            if ex_hashes.contains(&p.chash) {
                skipped("excluded", &p.src);
            } else if lib_hashes.contains(&p.chash) {
                skipped("library", &p.src);
            } else if seen.contains(&p.chash) {
                skipped("source", &p.src);
            } else {
                seen.insert(p.chash.clone());
                let (ts, kind) = self.resolve_date(&p, &nodate);
                let folder = Self::dest_folder(root, ts, &event);
                let (dest, already) = self.unique_dest(&folder, &safe_filename(&base(&p.src)), &p.chash, p.size, &planned);
                if already {
                    skipped("already", &p.src);
                    continue;
                }
                planned.insert(dest.to_string_lossy().to_lowercase());
                let rel = dest.parent().and_then(|d| d.strip_prefix(root).ok()).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                *folders.entry(rel).or_default() += 1;
                *dates.entry(kind).or_default() += 1;
                total_bytes += p.size;
                items.push(PlanItem { src: p.src, dest: dest.to_string_lossy().into_owned(), chash: p.chash, size: p.size, mtime: p.mtime });
            }
        }
        let n_folders = folders.len();
        let summary = json!({
            "found": found, "to_import": items.len(), "bytes": total_bytes, "skip": skip, "examples": examples, "dates": dates,
            "folders": folders.into_iter().take(60).collect::<Vec<_>>(), "n_folders": n_folders,
        });
        self.with(|i| {
            i.plan = items;
            i.state.bytes_total = total_bytes;
            i.state.summary = Some(summary);
        });
    }

    // ------------------------------------------------------------------ pasul 2: execuție
    pub fn run(self: &Arc<Self>, confirm_move: bool) -> Result<()> {
        let (phase, mode, staging, n, bytes) = self.with(|i| (i.state.phase.clone(), i.state.mode.clone(), i.state.staging, i.plan.len(), i.state.bytes_total));
        if phase != "ready" {
            return Err(verr("Nu există un plan de import gata de executat."));
        }
        if n == 0 {
            return Err(verr("Nimic de importat."));
        }
        if mode == "move" && !staging && !confirm_move {
            return Err(verr("Mutarea șterge fișierele originale: confirmarea lipsește."));
        }
        let mut anchor = self.cfg.import_root();
        while !anchor.exists() {
            match anchor.parent() {
                Some(p) => anchor = p.to_path_buf(),
                None => break,
            }
        }
        if let Ok(free) = fs2::available_space(&anchor) {
            if (free as f64) < bytes as f64 * 1.02 + 50.0 * 1048576.0 {
                return Err(verr(format!("Spațiu insuficient pe disc: necesar {} MB, liber {} MB.", bytes / 1048576, free / 1048576)));
            }
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.with(|i| {
            i.state.phase = "copying".into();
            i.state.total = n;
            i.state.done = 0;
            i.state.bytes_done = 0;
            i.state.result = None;
        });
        let me = Arc::clone(self);
        std::thread::spawn(move || me.guarded(Self::execute));
        Ok(())
    }

    fn execute(self: Arc<Self>) {
        let (plan, mode, source, staging, tags, event) =
            self.with(|i| (i.plan.clone(), i.state.mode.clone(), i.state.source.clone().unwrap_or_default(), i.state.staging, i.state.tags.clone(), i.state.event.clone()));
        let mv = mode == "move";
        let (mut copied, mut bytes, mut removed) = (0usize, 0u64, 0usize);
        let mut failed: Vec<Value> = vec![];
        let (mut cancelled, mut manifest) = (false, vec![]);
        log(format!("Import: pornesc {} a {} poze din {source}", if mv { "mutarea" } else { "copierea" }, plan.len()));
        for mut it in plan {
            if self.cancel.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let status = match self.transfer(&mut it, mv, &tags) {
                Ok("copied") => {
                    copied += 1;
                    bytes += it.size;
                    if mv {
                        removed += 1;
                    }
                    "copied"
                }
                Ok(s) => s,
                Err(e) => {
                    failed.push(json!([Path::new(&it.src).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), e.to_string().chars().take(160).collect::<String>()]));
                    "failed"
                }
            };
            manifest.push(json!({"src": it.src, "dest": it.dest, "hash": it.chash, "status": status}));
            let done = self.with(|i| {
                i.state.done += 1;
                i.state.bytes_done += it.size;
                i.state.done
            });
            if done.is_multiple_of(500) {
                log(format!("Import: {done}/{}", manifest.len().max(done)));
            }
        }
        failed.truncate(50);
        let mut res = json!({"copied": copied, "bytes": bytes, "removed_sources": removed, "failed": failed, "cancelled": cancelled, "scan_started": false});
        res["manifest"] = json!(self.write_manifest(&manifest, &res, &source, &mode, &event, &tags));
        if copied > 0 {
            res["scan_started"] = json!(self.indexer.start());
        }
        let nfailed = res["failed"].as_array().map_or(0, |a| a.len());
        self.with(|i| {
            i.state.phase = if cancelled { "cancelled".into() } else { "done".into() };
            i.state.result = Some(res);
        });
        if staging {
            self.cleanup_staging();
        }
        log(format!("Import terminat: {copied} copiate, {nfailed} eșuate{}.", if mv { format!(", {removed} originale șterse") } else { String::new() }));
    }

    /// "copied" | "already"; Err = eșec (fișierul parțial se curăță).
    fn transfer(&self, it: &mut PlanItem, mv: bool, tags: &[String]) -> Result<&'static str> {
        let (src, dest) = (PathBuf::from(&it.src), PathBuf::from(&it.dest));
        let mut part = PathBuf::from(format!("{}.part", it.dest));
        let res = (|| -> Result<&'static str> {
            if let Some(d) = dest.parent() {
                std::fs::create_dir_all(d)?;
            }
            let mut fin = dest.clone();
            if fin.exists() {
                // apărut între analiză și execuție
                let (folder, name) = (fin.parent().unwrap().to_path_buf(), fin.file_name().unwrap().to_string_lossy().into_owned());
                let (f, already) = self.unique_dest(&folder, &name, &it.chash, it.size, &HashSet::new());
                if already {
                    return Ok("already");
                }
                fin = f;
            }
            part = PathBuf::from(format!("{}.part", fin.to_string_lossy()));
            std::fs::copy(&src, &part)?;
            // păstrăm data modificării a originalului (ca shutil.copy2)
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&part) {
                let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(it.mtime.max(0.0)));
            }
            std::fs::rename(&part, &fin)?;
            if std::fs::metadata(&fin)?.len() != it.size {
                anyhow::bail!("dimensiune diferită după copiere");
            }
            if mv {
                // Verificarea înainte de a șterge originalul e MEREU pe conținut complet (amprenta pe eșantion a clipurilor mari
                // ar lăsa nevăzută o copie stricată în afara eșantionului).
                let ok = if video::is_video(&fin.to_string_lossy()) { hash_file(&fin)? == hash_file(&src)? } else { hash_media(&fin, self.cfg.video_sample_mb)? == it.chash };
                if !ok {
                    let _ = std::fs::remove_file(&fin);
                    anyhow::bail!("verificarea hash a eșuat; originalul a fost păstrat");
                }
                let md = std::fs::metadata(&src)?;
                if md.len() != it.size || (mtime_secs(&md) - it.mtime).abs() > 1.0 {
                    anyhow::bail!("sursa s-a modificat în timpul importului; originalul a fost păstrat");
                }
                std::fs::remove_file(&src)?;
            }
            if !tags.is_empty() {
                self.store.add_user_tags(&it.chash, tags)?;
            }
            it.dest = fin.to_string_lossy().into_owned();
            Ok("copied")
        })();
        if res.is_err() && part.exists() {
            let _ = std::fs::remove_file(&part);
        }
        res
    }

    fn write_manifest(&self, manifest: &[Value], res: &Value, source: &str, mode: &str, event: &str, tags: &[String]) -> Option<String> {
        let d = self.cfg.data_dir.join("imports");
        std::fs::create_dir_all(&d).ok()?;
        let path = d.join(format!("import-{}.json", Local::now().format("%Y%m%d-%H%M%S")));
        let mut result = res.clone();
        if let Some(o) = result.as_object_mut() {
            o.remove("manifest");
        }
        let body = json!({"created": Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(), "source": source, "mode": mode, "event": event,
                          "tags": tags, "result": result, "items": manifest});
        std::fs::write(&path, serde_json::to_string_pretty(&body).ok()?).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    // ------------------------------------------------------------------ anulare / resetare
    /// `true` dacă importul rula și s-a cerut oprirea; `false` dacă doar a resetat starea.
    pub fn cancel(&self) -> bool {
        if self.busy() {
            self.cancel.store(true, Ordering::SeqCst);
            true
        } else {
            self.cleanup_staging();
            self.with(|i| {
                i.plan.clear();
                i.state = ImportState::idle();
            });
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_cleaning() {
        assert_eq!(clean_name("  Nunta: Ana & Ion?  ", 80), "Nunta Ana & Ion");
        assert_eq!(clean_name("Vacanță...", 80), "Vacanță");
        assert_eq!(clean_name("a/b\\c", 80), "a b c");
        assert_eq!(clean_name(&"x".repeat(200), 80).len(), 80);
        assert_eq!(safe_filename("a:b?.jpg"), "a_b_.jpg");
        assert_eq!(safe_filename("CON.jpg"), "_CON.jpg");
        assert_eq!(safe_filename("lpt3.png"), "_lpt3.png");
        assert_eq!(safe_filename("com10.png"), "com10.png"); // doar com1..com9 sunt rezervate
        assert_eq!(safe_filename(".jpg"), ".jpg");
    }

    #[test]
    fn destination_folders() {
        let root = Path::new("C:\\Poze\\Importate");
        let ts = Local.with_ymd_and_hms(2021, 3, 4, 12, 0, 0).unwrap().timestamp() as f64;
        assert_eq!(ImportJob::dest_folder(root, Some(ts), ""), root.join("2021").join("2021-03"));
        assert_eq!(ImportJob::dest_folder(root, Some(ts), "Nunta"), root.join("2021").join("2021-03 Nunta"));
        assert_eq!(ImportJob::dest_folder(root, None, ""), root.join(NODATE_DIR));
        assert_eq!(ImportJob::dest_folder(root, None, "Nunta"), root.join(NODATE_DIR).join("Nunta"));
    }
}
