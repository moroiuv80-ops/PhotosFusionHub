//! Scanare incrementală în fundal.
//!
//! Faze: scanare (cale + mtime + size) → amprente lipsă → mutări (același conținut, altă cale: se păstrează vectorul,
//! miniatura și etichetele) → indexare (doar pozele noi/modificate; duplicatele exacte refolosesc vectorul).
//! Pipeline: thread-uri decodează/hash-uiesc/fac miniaturi cât timp modelul lucrează la lotul anterior.
//! Fiecare lot se comite imediat în SQLite => oprire / cădere de curent / reluare fără pierderi.
//!
//! Imagini (JPEG/PNG/WebP/BMP/GIF/TIFF), HEIC/HEIF (decodor Rust pur) și videoclipuri (ffmpeg/ffprobe externe, dacă există).

use anyhow::{anyhow, Result};
use chrono::{Datelike, Local, TimeZone};
use image::{imageops::FilterType, DynamicImage, ImageDecoder, ImageReader, RgbImage};
use rayon::prelude::*;
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

use crate::config::{self, Config};
use crate::embed::{preprocess, Embed};
use crate::exif_meta;
use crate::hash::{hash_bytes, hash_media};
use crate::video;
use crate::logbus::log;
use crate::store::{NewPhoto, PendingEmbed, Store};

const MTIME_EPS: f64 = 0.01; // toleranță la rotunjirea mtime (float vs sistemul de fișiere)

#[derive(Debug, Clone, Serialize, Default)]
pub struct IndexState {
    pub running: bool,
    pub phase: String,
    pub total: usize,
    pub done: usize,
    /// faza de analiză (vectori): câte poze așteaptă și câte sunt gata; `total`/`done` rămân pentru ingestie
    pub embed_total: usize,
    pub embed_done: usize,
    /// faza „persoane”: poze de analizat pentru fețe și câte sunt gata
    pub faces_total: usize,
    pub faces_done: usize,
    /// ce a pornit scanarea: "scan" (sincronizare + etapele din setări), "faces" (doar persoane), "embed" (doar vectori pentru căutare)
    pub job: String,
    pub failed: usize,
    pub removed: usize,
    pub moved: usize,
    pub dups: usize,
    pub excluded: usize,
    pub speed: f64,
    pub eta: Option<u64>,
    pub stopping: bool,
    pub error: Option<String>,
}

impl IndexState {
    fn fresh(job: Job) -> Self {
        IndexState { running: true, phase: "scanning".into(), job: job.name().into(), ..Default::default() }
    }
    fn idle() -> Self {
        IndexState { phase: "idle".into(), job: "scan".into(), ..Default::default() }
    }
}

/// Ce pornește o scanare. Sincronizarea cu discul și adăugarea pozelor în galerie rulează mereu (rapid); etapele grele sunt separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// scanare obișnuită: fețe dacă sunt activate, vectori doar dacă `embed_when == "auto"`
    Scan,
    /// doar analiza fețelor (persoane)
    Faces,
    /// doar vectorii pentru căutarea semantică
    Embed,
}

impl Job {
    pub fn name(self) -> &'static str {
        match self {
            Job::Scan => "scan",
            Job::Faces => "faces",
            Job::Embed => "embed",
        }
    }
    pub fn parse(s: &str) -> Option<Job> {
        match s {
            "scan" => Some(Job::Scan),
            "faces" => Some(Job::Faces),
            "embed" => Some(Job::Embed),
            _ => None,
        }
    }
}

/// Etapele grele ale unei scanări, în ordinea rulării: fețele (prioritare) apoi vectorii.
#[derive(Debug, Clone, Copy)]
struct Stages {
    faces: bool,
    embed: bool,
}

// ---------------------------------------------------------------------------------------------- utilitare

pub fn valid_ts(ts: Option<f64>) -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    matches!(ts, Some(t) if (631_152_000.0..=now + 172_800.0).contains(&t))
}

fn normcase(p: &str) -> String {
    p.to_lowercase()
}

/// Eticheta din numele folderului părinte; prefixul de dată (An / An-Lună) nu intră în etichetă.
pub fn folder_tags(path: &str, roots: &[String]) -> Vec<(String, String)> {
    static DATE_PREFIX: OnceLock<Regex> = OnceLock::new();
    let rx = DATE_PREFIX.get_or_init(|| Regex::new(r"^\d{4}(?:-\d{2}){0,2}\s*[-_–]*\s*(.*)$").unwrap());
    let parent = Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if roots.iter().any(|r| normcase(r) == normcase(&parent)) {
        return vec![];
    }
    let mut name = Path::new(&parent).file_name().map(|n| n.to_string_lossy().trim().to_string()).unwrap_or_default();
    if let Some(m) = rx.captures(&name) {
        name = m[1].trim().to_string();
    }
    let t: String = name.to_lowercase().chars().take(30).collect();
    if t.is_empty() { vec![] } else { vec![(t, "folder".into())] }
}

/// Etichete automate: anul fotografiei și numele folderului părinte.
pub fn auto_tags(path: &str, taken: f64, roots: &[String]) -> Vec<(String, String)> {
    let mut tags = vec![];
    if valid_ts(Some(taken)) {
        if let Some(d) = Local.timestamp_opt(taken as i64, 0).single() {
            tags.push((d.year().to_string(), "year".into()));
        }
    }
    tags.extend(folder_tags(path, roots));
    tags
}

fn mtime_of(md: &std::fs::Metadata) -> f64 {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Imagini + HEIC; videoclipurile doar dacă ffmpeg/ffprobe sunt disponibile.
pub fn is_media(path: &Path) -> bool {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    config::IMAGE_EXTS.contains(&ext.as_str())
        || config::HEIC_EXTS.contains(&ext.as_str())
        || config::RAW_EXTS.contains(&ext.as_str())
        || (video::available() && config::VIDEO_EXTS.contains(&ext.as_str()))
}

/// Parcurge recursiv folderele; produce (cale, mtime, size).
pub fn iter_photos(roots: &[String]) -> Vec<(String, f64, i64)> {
    let mut out = vec![];
    let mut errors = 0usize;
    for root in roots {
        let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let n = e.file_name().to_string_lossy().to_lowercase();
            !config::SKIP_DIRS.contains(&n.as_str()) && !n.starts_with('.')
        });
        for e in walker {
            match e {
                Ok(e) if e.file_type().is_file() && is_media(e.path()) => match e.metadata() {
                    Ok(md) => out.push((config::normpath(&e.path().to_string_lossy()), mtime_of(&md), md.len() as i64)),
                    Err(_) => errors += 1,
                },
                Ok(_) => {}
                Err(_) => errors += 1,
            }
        }
    }
    if errors > 0 {
        log(format!("Parcurgere: {errors} intrări ilizibile; pozele lor din index se păstrează dacă nu e confirmat că lipsesc."));
    }
    out
}

/// Fișierul lipsește CU CERTITUDINE (sistemul de fișiere a răspuns „nu există”). O eroare (disc nemontat, acces refuzat, I/O)
/// nu dovedește dispariția: pozele din index nu se scot pe baza ei.
fn confirmed_missing(path: &str) -> bool {
    matches!(Path::new(path).try_exists(), Ok(false))
}

/// Citirea eșuează acum dintr-un motiv care nu ține de fișier (acces refuzat, I/O, disc care ezită), nu fiindcă lipsește sau e corupt:
/// poza se reia la următoarea scanare în loc să fie marcată „sărită”.
/// shortcut: verificarea se face după eșec; dacă eroarea a trecut între timp, poza e marcată ca înainte (o reindexare o reia).
fn transient_io(path: &str) -> bool {
    matches!(std::fs::File::open(path), Err(e) if e.kind() != std::io::ErrorKind::NotFound)
}

/// Videoclipuri când ffmpeg/ffprobe lipsesc: intrările lor din index trebuie lăsate neatinse cât timp fișierul există, altfel
/// un index creat (pe alt calculator) și-ar pierde videoclipurile doar fiindcă lipsesc instrumentele.
fn is_unsupported_but_present(path: &str, video_ok: bool) -> bool {
    is_unsupported_video(path, video_ok, Path::new(path).exists())
}

/// Partea pură (testabilă) a regulii de mai sus.
pub fn is_unsupported_video(path: &str, video_ok: bool, exists: bool) -> bool {
    let ext = Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    !video_ok && exists && config::VIDEO_EXTS.contains(&ext.as_str())
}

fn same_sig(a: (f64, i64), b: (f64, i64)) -> bool {
    a.1 == b.1 && (a.0 - b.0).abs() < MTIME_EPS
}

// ---------------------------------------------------------------------------------------------- pregătire

/// Rezultatul ingestiei unui fișier (pe thread-uri de lucru): rândul pentru `photos`; imaginea pentru model se pregătește abia în faza de analiză.
pub struct Prepared {
    pub rec: NewPhoto,
    /// același conținut există deja în index: poza refolosește vectorul existent
    pub dup: bool,
    pub excluded: bool,
}

fn format_name(data: &[u8], path: &Path) -> String {
    match image::guess_format(data) {
        Ok(f) => match f {
            image::ImageFormat::Jpeg => "JPEG",
            image::ImageFormat::Png => "PNG",
            image::ImageFormat::WebP => "WEBP",
            image::ImageFormat::Bmp => "BMP",
            image::ImageFormat::Gif => "GIF",
            image::ImageFormat::Tiff => "TIFF",
            _ => "IMAGE",
        }
        .to_string(),
        Err(_) => path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default(),
    }
}

/// Opțiuni de pregătire (din configurație).
#[derive(Debug, Clone, Copy)]
pub struct PrepOpts {
    pub video_sample_mb: u64,
}

impl PrepOpts {
    pub fn from_cfg(cfg: &Config) -> Self {
        PrepOpts { video_sample_mb: cfg.video_sample_mb }
    }
}

/// Scrie miniatura (360 px, JPEG q80) pentru `key`; dacă nu se poate scrie, se generează la cerere.
fn save_thumb(store: &Store, key: &str, rgb: &RgbImage) {
    let (tw, th) = fit_within(rgb.width(), rgb.height(), config::THUMB_SIZE);
    let thumb = image::imageops::resize(rgb, tw, th, FilterType::Lanczos3);
    let tp = store.thumb_path(key);
    if let Some(dir) = tp.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // atomic: un proces oprit în mijlocul scrierii nu lasă un JPEG trunchiat care ar fi servit apoi la nesfârșit
    let _ = crate::media::write_jpeg_atomic(&tp, 80, &DynamicImage::ImageRgb8(thumb));
}

/// Poză nouă: se scrie miniatura; imaginea se aruncă (analiza o reîncarcă, vezi `load_for_analysis`).
fn finish_fresh(store: &Store, mut rec: NewPhoto, rgb: RgbImage) -> Prepared {
    // miniatura se face din imaginea deja redusă la ≤1024 px (nu din originalul de 12+ MP): același rezultat vizual, mult mai ieftin
    let img = preprocess::fit_rgb(rgb);
    save_thumb(store, &rec.chash, &img);
    rec.key = rec.chash.clone();
    Prepared { rec, dup: false, excluded: false }
}

fn heic_exif(data: &[u8]) -> exif_meta::ExifMeta {
    match heic::DecoderConfig::new().extract_exif(data) {
        Ok(Some(raw)) => exif_meta::read_tiff(&raw),
        _ => exif_meta::ExifMeta { orientation: 1, ..Default::default() },
    }
}

/// Citește fișierul O SINGURĂ DATĂ: hash + metadate + imagine pentru model + miniatură. `None` = ilegibil.
/// Imaginile și HEIC trec prin aceeași cale; videoclipurile prin `prepare_video`.
pub fn prepare(
    store: &Store,
    path: &str,
    mtime: f64,
    size: i64,
    roots: &[String],
    ex_hashes: &HashSet<String>,
    opts: &PrepOpts,
) -> Option<Prepared> {
    if video::is_video(path) {
        return prepare_video(store, path, mtime, size, roots, ex_hashes, opts);
    }
    let data = std::fs::read(path).ok()?;
    let chash = hash_bytes(&data);
    let name = Path::new(path).file_stem()?.to_string_lossy().into_owned();
    let mut rec = NewPhoto { path: path.into(), name, mtime, size, chash: chash.clone(), kind: "image".into(), ..Default::default() };
    if ex_hashes.contains(&chash) {
        return Some(Prepared { rec, dup: false, excluded: true });
    }
    let existing = store.find_by_chash(&chash).ok().flatten();

    let apply = |rec: &mut NewPhoto, ex: &exif_meta::ExifMeta| {
        rec.taken = ex.taken.unwrap_or(mtime);
        if let Some((lat, lon)) = ex.gps {
            rec.lat = Some(lat);
            rec.lon = Some(lon);
            rec.gps = 1;
        }
        rec.tags = auto_tags(path, rec.taken, roots);
    };

    if crate::media::is_heic(Path::new(path)) {
        let ex = heic_exif(&data);
        apply(&mut rec, &ex);
        rec.fmt = "HEIF".into();
        if let Some((_, key)) = existing {
            // duplicat exact: dimensiunile din antet, fără decodare completă
            let info = heic::ImageInfo::from_bytes(&data).ok()?;
            rec.w = info.width as i64;
            rec.h = info.height as i64;
            rec.key = key;
            return Some(Prepared { rec, dup: true, excluded: false });
        }
        let rgb = crate::media::decode_heic(&data)?;
        rec.w = rgb.width() as i64;
        rec.h = rgb.height() as i64;
        return Some(finish_fresh(store, rec, rgb));
    }

    if crate::raw::is_raw(Path::new(path)) {
        let pv = crate::raw::preview(&data)?;
        let ex = crate::raw::meta(&data, &pv);
        apply(&mut rec, &ex);
        rec.fmt = "RAW".into();
        let (w, h) = if matches!(ex.orientation, 5..=8) { (pv.h, pv.w) } else { (pv.w, pv.h) };
        rec.w = w as i64;
        rec.h = h as i64;
        if let Some((_, key)) = existing {
            rec.key = key; // duplicat exact: fără embedding și fără miniatură noi
            return Some(Prepared { rec, dup: true, excluded: false });
        }
        let rgb = crate::raw::decode_preview(&pv, &ex)?;
        return Some(finish_fresh(store, rec, rgb));
    }

    let ex = exif_meta::read(&data);
    let decoder = ImageReader::new(Cursor::new(&data)).with_guessed_format().ok()?.into_decoder().ok()?;
    let (mut w, mut h) = decoder.dimensions();
    crate::media::check_pixels(w, h).ok()?; // antet ostil/corupt: poza intră în „sărite”, nu se alocă
    if matches!(ex.orientation, 5..=8) {
        std::mem::swap(&mut w, &mut h);
    }
    rec.w = w as i64;
    rec.h = h as i64;
    rec.fmt = format_name(&data, Path::new(path));
    apply(&mut rec, &ex);

    if let Some((_, key)) = existing {
        rec.key = key; // duplicat exact: fără embedding și fără miniatură noi
        return Some(Prepared { rec, dup: true, excluded: false });
    }

    let mut decoder = decoder;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    Some(finish_fresh(store, rec, img.to_rgb8()))
}

/// Ca `prepare`, pentru un videoclip: NU citește fișierul în memorie; amprentă (pe eșantion la fișiere mari), metadate,
/// miniatură (cadrul de la ~10%); cadrele din care se face vectorul se iau în faza de analiză.
fn prepare_video(
    store: &Store,
    path: &str,
    mtime: f64,
    size: i64,
    roots: &[String],
    ex_hashes: &HashSet<String>,
    opts: &PrepOpts,
) -> Option<Prepared> {
    let p = Path::new(path);
    let chash = hash_media(p, opts.video_sample_mb).ok()?;
    let name = p.file_stem()?.to_string_lossy().into_owned();
    let mut rec = NewPhoto { path: path.into(), name, mtime, size, chash: chash.clone(), kind: "video".into(), ..Default::default() };
    if ex_hashes.contains(&chash) {
        return Some(Prepared { rec, dup: false, excluded: true });
    }
    let existing = store.find_by_chash(&chash).ok().flatten();
    let pr = video::probe(p, Some(mtime)).ok()?;
    rec.w = pr.w as i64;
    rec.h = pr.h as i64;
    rec.taken = pr.taken;
    rec.fmt = p.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
    rec.duration = Some(pr.duration);
    rec.lat = pr.lat;
    rec.lon = pr.lon;
    rec.gps = pr.lat.is_some() as i64;
    rec.tags = auto_tags(path, rec.taken, roots);
    if let Some((_, key)) = existing {
        rec.key = key; // duplicat exact: fără cadre și fără miniatură noi
        return Some(Prepared { rec, dup: true, excluded: false });
    }
    // durata vine din `probe`-ul de mai sus: `grab_known` nu mai cheamă `ffprobe` de încă două ori pe același clip
    let poster = video::grab_known(p, pr.duration, &[0.10], config::MAX_EMBED_SIDE).ok()?.into_iter().next()?;
    save_thumb(store, &chash, &poster);
    rec.key = chash;
    Some(Prepared { rec, dup: false, excluded: false })
}

fn fit_within(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w.max(h) <= side {
        return (w, h);
    }
    let s = side as f64 / w.max(h) as f64;
    (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
}

// ---------------------------------------------------------------------------------------------- indexer

pub struct Indexer {
    store: Arc<Store>,
    cfg: Arc<Config>,
    embedder: Arc<dyn Embed>,
    pub state: Arc<Mutex<IndexState>>,
    stop: Arc<AtomicBool>,
    /// semnătura configurației de indexare (dim/tokens) — dacă diferă de cea din index, scanarea se oprește
    signature: String,
}

impl Indexer {
    pub fn new(store: Arc<Store>, cfg: Arc<Config>, embedder: Arc<dyn Embed>) -> Self {
        let signature = cfg.index_signature();
        Indexer { store, cfg, embedder, state: Arc::new(Mutex::new(IndexState::idle())), stop: Arc::new(AtomicBool::new(false)), signature }
    }

    /// Poze din bibliotecă fără vector (încă necăutabile).
    pub fn embed_backlog(&self) -> i64 {
        (self.store.count_photos().unwrap_or(0) - self.store.ntotal() as i64).max(0)
    }

    pub fn snapshot(&self) -> IndexState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Amprentele de conținut în paralel; `None` = fișier ilizibil.
    fn hash_all<'a>(&self, paths: impl Iterator<Item = &'a str>) -> Vec<Option<String>> {
        let mb = self.cfg.video_sample_mb;
        paths.collect::<Vec<_>>().par_iter().map(|p| hash_media(Path::new(p), mb).ok()).collect()
    }

    /// `hash_all` pe pool-ul de `prep_workers` fire, nu pe cel global rayon (toate nucleele): pe un disc lent sau în timp ce lucrezi, `PREP_WORKERS` trebuie respectat.
    fn hash_on_pool<'a>(&self, paths: impl Iterator<Item = &'a str>) -> Vec<Option<String>> {
        let paths: Vec<&str> = paths.collect();
        match self.pool() {
            Ok(pool) => pool.install(|| self.hash_all(paths.iter().copied())),
            Err(_) => self.hash_all(paths.iter().copied()), // fără pool propriu, mai bine pe cel global decât fără amprente
        }
    }

    fn set(&self, f: impl FnOnce(&mut IndexState)) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s);
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.set(|s| s.stopping = true);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Pornește scanarea într-un thread; `false` dacă rulează deja.
    pub fn start(self: &Arc<Self>) -> bool {
        self.start_job(Job::Scan)
    }

    /// Ca `start`, dar cu alegerea jobului (doar fețe / doar vectori). `false` dacă rulează deja ceva.
    pub fn start_job(self: &Arc<Self>, job: Job) -> bool {
        {
            let Ok(mut s) = self.state.lock() else { return false };
            if s.running {
                return false;
            }
            self.stop.store(false, Ordering::SeqCst);
            *s = IndexState::fresh(job);
        }
        let stages = self.stages(job);
        let me = Arc::clone(self);
        std::thread::spawn(move || me.run_inner(stages));
        true
    }

    fn stages(&self, job: Job) -> Stages {
        match job {
            Job::Scan => {
                let st = self.cfg.get_settings();
                Stages { faces: st.faces, embed: st.embed_when == "auto" }
            }
            Job::Faces => Stages { faces: true, embed: false },
            Job::Embed => Stages { faces: false, embed: true },
        }
    }

    /// Scanare sincronă (CLI / teste): cere explicit tot (vectorii indiferent de `embed_when`; fețele doar dacă sunt activate). Returnează starea finală.
    pub fn run_blocking(&self) -> IndexState {
        self.run_blocking_job(Job::Scan, true)
    }

    /// Scanare sincronă pentru un job anume; `all` = ca `run_blocking` (toate etapele pentru `Job::Scan`).
    pub fn run_blocking_job(&self, job: Job, all: bool) -> IndexState {
        {
            let Ok(mut s) = self.state.lock() else { return IndexState::default() };
            if s.running {
                return s.clone();
            }
            self.stop.store(false, Ordering::SeqCst);
            *s = IndexState::fresh(job);
        }
        let mut stages = self.stages(job);
        if all && job == Job::Scan {
            stages.embed = true;
        }
        self.run_inner(stages);
        self.snapshot()
    }

    fn run_inner(&self, stages: Stages) {
        // o panică (decodor, ffmpeg, bug) nu are voie să lase `running = true` pentru totdeauna: altfel `start()` refuză orice scanare până la repornire
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run(stages)))
            .unwrap_or_else(|p| Err(anyhow!("scanarea s-a oprit neașteptat: {}", panic_text(&*p))));
        if let Err(e) = res {
            log(format!("EROARE: {e}"));
            self.set(|s| {
                s.error = Some(e.to_string());
                s.phase = "error".into();
            });
        }
        self.set(|s| {
            s.running = false;
            s.stopping = false;
            s.eta = None;
        });
    }

    fn finish_stopped(&self) -> Result<()> {
        self.set(|s| s.phase = "stopped".into());
        log("Scanare oprită (progresul e salvat; poți continua oricând).");
        Ok(())
    }

    fn run(&self, stages: Stages) -> Result<()> {
        if !self.store.db.signature_ok(&self.signature)? {
            return Err(anyhow!(
                "Configurația (EMBED_DIM / IMAGE_SOFT_TOKENS) diferă de cea a indexului existent. Resetează indexul sau revino la setările vechi."
            ));
        }
        let configured = self.cfg.get_folders();
        let roots: Vec<String> = configured.iter().filter(|r| Path::new(r).is_dir()).cloned().collect();
        if roots.is_empty() {
            return Err(anyhow!("Niciun folder de poze valid. Adaugă unul în Panou."));
        }
        log(format!("Scanare foldere: {}", roots.join(", ")));

        let mut known = self.store.known()?;
        let skipped = self.store.skipped()?;
        let (ex_paths, ex_hashes) = self.store.excluded()?;
        let on_disk: HashMap<String, (f64, i64)> =
            iter_photos(&roots).into_iter().filter(|(p, _, _)| !ex_paths.contains(p)).map(|(p, m, s)| (p, (m, s))).collect();

        // ---- amprente pentru pozele fără chash
        let pending: Vec<_> = self.store.chash_pending()?.into_iter().filter(|(_, p, _)| on_disk.contains_key(p)).collect();
        if !pending.is_empty() {
            self.fingerprint(&pending, &roots)?;
            known = self.store.known()?;
        }
        if self.stopped() {
            return self.finish_stopped();
        }

        // ---- clasificare
        // Un folder configurat care lipsește sau n-a dat nicio poză (disc scos, partajare nemontată) nu dovedește că pozele lui au dispărut.
        // shortcut: un folder golit de tine intenționat își păstrează intrările până îl scoți din setări sau apare o poză în el.
        let unscanned: Vec<&String> = configured
            .iter()
            .filter(|r| !Path::new(r.as_str()).is_dir() || !on_disk.keys().any(|p| crate::trash::under(Path::new(p), Path::new(r.as_str()))))
            .collect();
        if !unscanned.is_empty() {
            log(format!("Foldere fără poze la scanare (intrările lor se păstrează): {}", unscanned.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        let gone: HashMap<String, (i64, f64, i64, Option<String>)> = known
            .iter()
            .filter(|(p, _)| {
                !on_disk.contains_key(*p)
                    // sub un folder configurat, „nevăzut la parcurgere” nu înseamnă „dispărut”; un folder scos din setări iese oricum din index
                    && (!configured.iter().any(|r| crate::trash::under(Path::new(p.as_str()), Path::new(r.as_str()))) || confirmed_missing(p))
                    && !is_unsupported_but_present(p, video::available())
                    && !unscanned.iter().any(|r| crate::trash::under(Path::new(p.as_str()), Path::new(r.as_str())))
            })
            .map(|(p, v)| (p.clone(), v.clone()))
            .collect();
        let mut changed: HashMap<String, (i64, f64, i64, Option<String>)> = known
            .iter()
            .filter(|(p, v)| on_disk.get(*p).is_some_and(|d| !same_sig((v.1, v.2), *d)))
            .map(|(p, v)| (p.clone(), v.clone()))
            .collect();
        for p in self.same_content(&changed, &on_disk) {
            changed.remove(&p);
        }
        let mut new: Vec<(String, f64, i64)> = on_disk
            .iter()
            .filter(|(p, (m, s))| {
                (!known.contains_key(*p) || changed.contains_key(*p)) && !skipped.get(*p).is_some_and(|sk| same_sig(*sk, (*m, *s)))
            })
            .map(|(p, (m, s))| (p.clone(), *m, *s))
            .collect();

        // ---- mutări / redenumiri
        let moved = self.detect_moves(&new, &gone, &roots)?;
        new.retain(|x| !moved.contains_key(&x.0));
        self.set(|s| s.moved = moved.len());
        if self.stopped() {
            return self.finish_stopped();
        }

        // ---- eliminări
        let moved_from: HashSet<&String> = moved.values().collect();
        let gone_ids: Vec<i64> = gone.iter().filter(|(p, _)| !moved_from.contains(p)).map(|(_, v)| v.0).collect();
        let changed_ids: Vec<i64> = changed.values().map(|v| v.0).collect();
        let carry = self.store.user_tags_by_path(&changed_ids)?; // etichetele tale trec la versiunea modificată
        self.store.remove(&[gone_ids.clone(), changed_ids].concat())?;
        self.set(|s| s.removed = gone_ids.len());

        new.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0))); // cele mai noi întâi
        self.set(|s| s.total = new.len());
        log(format!(
            "{} poze pe disc · {} de indexat · {} mutate/redenumite · {} dispărute · {} modificate",
            on_disk.len(), new.len(), moved.len(), gone_ids.len(), changed.len()
        ));

        // faza 1: pozele noi apar în galerie imediat, fără model
        if !new.is_empty() {
            self.set(|s| s.phase = "ingesting".into());
            self.ingest(&new, &roots, &ex_hashes, carry)?;
        }
        if self.stopped() {
            return self.finish_stopped();
        }

        // faza 2 — persoane (opt-in): înaintea vectorilor, fiindcă sunt prioritare și mult mai puține de refăcut la o scanare incrementală
        if stages.faces {
            self.scan_faces()?;
            if self.stopped() {
                return self.finish_stopped();
            }
        }
        // faza 3: vectorii pozelor care îi așteaptă (și ai celor rămase fără vector dintr-o scanare oprită sau căzută)
        let mut pending = if stages.embed { self.store.pending_embeddings()? } else { vec![] };
        if !video::available() {
            pending.retain(|p| p.kind != "video"); // fără ffmpeg clipurile rămân în bibliotecă, dar nu pot fi analizate
        }
        let embedded = !pending.is_empty();
        if !pending.is_empty() {
            if !self.embedder.ready() {
                self.set(|s| s.phase = "loading_model".into());
                log("Se încarcă modelul…");
                self.embedder.wait_ready()?; // altfel fișierele ar fi marcate greșit ca ilizibile
            }
            // grafurile vision se încarcă la cerere (căutarea nu le folosește): aici, ca o eroare de încărcare să oprească rularea, nu să marcheze poze ca ilizibile
            self.set(|s| s.phase = "loading_model".into());
            self.embedder.warm_up(pending.iter().any(|p| p.kind == "video"))?;
            let n = pending.len();
            self.set(|s| {
                s.phase = "indexing".into();
                s.embed_total = n;
                s.embed_done = 0;
                s.speed = 0.0;
                s.eta = None;
            });
            self.embed_pending(pending)?;
        }
        if self.stopped() {
            return self.finish_stopped();
        }
        let st = self.snapshot();
        self.set(|s| s.phase = "done".into());
        log(format!("Gata. {} vectori în index · duplicate exacte: {} · excluse: {}", self.store.ntotal(), st.dups, st.excluded));
        if embedded {
            // vectorii înseamnă ore sau zile de calcul: după un job terminat se păstrează o copie a indexului (cel mult una la 12 ore, ultimele 2)
            match self.store.backup_index(false) {
                Ok(Some(p)) => log(format!("Copie index: {}", p.display())),
                Err(e) => log(format!("Copie index: EROARE: {e}")),
                Ok(None) => {}
            }
        }
        Ok(())
    }

    /// Faza 3 — persoane (opt-in, date biometrice): fețele pozelor încă neanalizate. Fără modele sau cu funcția oprită nu face nimic.
    /// Decodarea merge pe thread-urile de lucru, inferența pe rând (sesiunile ONNX sunt partajate).
    fn scan_faces(&self) -> Result<()> {
        if !self.cfg.get_settings().faces {
            return Ok(());
        }
        let todo = self.store.faces_pending()?;
        if todo.is_empty() {
            return Ok(());
        }
        let models = match crate::faces::FaceModels::load(&self.cfg) {
            Ok(m) => m,
            Err(e) => {
                log(format!("Persoane: {e}"));
                return Ok(());
            }
        };
        let n = todo.len();
        self.set(|s| {
            s.phase = "faces".into();
            (s.faces_total, s.faces_done, s.speed, s.eta) = (n, 0, 0.0, None);
        });
        log(format!("Persoane: analizez fețele a {n} poze"));
        let mut people = self.store.load_people()?;
        let (pool, t0) = (self.pool()?, Instant::now());
        std::fs::create_dir_all(self.cfg.data_dir.join("faces"))?;
        let mut done = 0usize;
        for chunk in todo.chunks(16) {
            if self.stopped() {
                break;
            }
            let imgs: Vec<Option<RgbImage>> = pool.install(|| {
                chunk
                    .par_iter()
                    .map(|(_, p)| {
                        std::panic::catch_unwind(|| preprocess::load_file_max(std::path::Path::new(p), crate::faces::MAX_SIDE).ok()).unwrap_or(None)
                    })
                    .collect()
            });
            for ((id, path), img) in chunk.iter().zip(imgs) {
                // o poză ilizibilă sau care strică modelul se marchează ca analizată (fără fețe), ca să nu se reîncerce la nesfârșit
                let found = img.map(|im| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| face_rows(&models, &im))).unwrap_or_else(|_| Err(anyhow!("panică"))).map(|r| (im, r)));
                let (rows, crops) = match found {
                    Some(Ok((im, r))) => {
                        let crops: Vec<Option<Vec<u8>>> = r.iter().map(|(f, _)| crate::faces::crop_jpeg(&im, f).ok()).collect();
                        (r.into_iter().map(|(_, n)| n).collect::<Vec<_>>(), crops)
                    }
                    Some(Err(e)) => {
                        log(format!("Persoane: {path}: {e}"));
                        (vec![], vec![])
                    }
                    None => (vec![], vec![]),
                };
                let ids = self.store.add_faces(*id, &rows, &mut people)?;
                for (fid, jpg) in ids.iter().zip(crops) {
                    if let Some(b) = jpg {
                        let _ = std::fs::write(self.store.face_file(*fid), b);
                    }
                }
                done += 1;
            }
            let el = t0.elapsed().as_secs_f64().max(1e-6);
            self.set(|s| {
                s.faces_done = done;
                s.speed = ((done as f64 / el) * 100.0).round() / 100.0;
                s.eta = if s.speed > 0.0 { Some(((n - done) as f64 / s.speed) as u64) } else { None };
            });
        }
        self.store.prune_people()?;
        log(format!("Persoane: {done} poze analizate"));
        Ok(())
    }

    fn pool(&self) -> Result<rayon::ThreadPool> {
        Ok(rayon::ThreadPoolBuilder::new().num_threads(self.cfg.prep_workers.max(1)).build()?)
    }

    fn fingerprint(&self, pending: &[(i64, String, f64)], roots: &[String]) -> Result<()> {
        self.set(|s| {
            s.phase = "fingerprint".into();
            s.total = pending.len();
            s.done = 0;
        });
        log(format!("Calculez amprentele de conținut pentru {} poze deja indexate…", pending.len()));
        let pool = self.pool()?;
        let hashes: Vec<Option<String>> = pool.install(|| self.hash_all(pending.iter().map(|(_, p, _)| p.as_str())));
        for ((id, path, taken), h) in pending.iter().zip(hashes) {
            if self.stopped() {
                break;
            }
            if let Some(h) = h {
                self.store.set_chash(*id, &h, &auto_tags(path, *taken, roots))?;
            }
            self.set(|s| s.done += 1);
        }
        self.set(|s| {
            s.done = 0;
            s.total = 0;
        });
        Ok(())
    }

    /// Fișiere cu mtime/size schimbat, dar același hash de conținut: doar actualizăm semnătura.
    fn same_content(&self, changed: &HashMap<String, (i64, f64, i64, Option<String>)>, on_disk: &HashMap<String, (f64, i64)>) -> Vec<String> {
        let cands: Vec<_> = changed.iter().filter(|(_, v)| v.3.is_some()).collect();
        if cands.is_empty() {
            return vec![];
        }
        let hashes = self.hash_on_pool(cands.iter().map(|(p, _)| p.as_str()));
        let mut same = vec![];
        for ((p, v), h) in cands.into_iter().zip(hashes) {
            if h.is_some() && h == v.3 {
                let (m, s) = on_disk[p];
                let _ = self.store.set_sig(v.0, m, s);
                same.push(p.clone());
            }
        }
        same
    }

    /// Potrivește fișiere „noi” cu fișiere „dispărute”: aceeași mărime + același hash. Returnează {cale_nouă: cale_veche}.
    fn detect_moves(
        &self,
        new: &[(String, f64, i64)],
        gone: &HashMap<String, (i64, f64, i64, Option<String>)>,
        roots: &[String],
    ) -> Result<HashMap<String, String>> {
        let mut by_size: HashMap<i64, Vec<(String, i64, String)>> = HashMap::new();
        for (p, (id, _, sz, ch)) in gone {
            if let Some(ch) = ch {
                by_size.entry(*sz).or_default().push((p.clone(), *id, ch.clone()));
            }
        }
        let cands: Vec<_> = new.iter().filter(|x| by_size.contains_key(&x.2)).collect();
        let mut moved = HashMap::new();
        if cands.is_empty() {
            return Ok(moved);
        }
        self.set(|s| {
            s.phase = "moves".into();
            s.total = cands.len();
            s.done = 0;
        });
        log(format!("Verific {} fișiere noi ca posibile mutări/redenumiri…", cands.len()));
        let hashes = self.hash_on_pool(cands.iter().map(|(p, _, _)| p.as_str()));
        for ((p, m, sz), h) in cands.into_iter().zip(hashes) {
            if self.stopped() {
                break;
            }
            self.set(|s| s.done += 1);
            let Some(h) = h else { continue };
            let list = by_size.get_mut(sz).unwrap();
            if let Some(pos) = list.iter().position(|g| g.2 == h) {
                let (old_path, id, _) = list.remove(pos);
                let ftag = folder_tags(p, roots).into_iter().next().map(|t| t.0);
                self.store.move_photo(id, p, *m, *sz, ftag.as_deref())?;
                moved.insert(p.clone(), old_path);
            }
        }
        self.set(|s| {
            s.done = 0;
            s.total = 0;
        });
        if !moved.is_empty() {
            log(format!("{} poze mutate/redenumite: păstrez embedding-ul, miniatura și etichetele.", moved.len()));
        }
        Ok(moved)
    }

    /// Faza 1 — ingestie: pozele noi intră în `photos` (cu miniatură, metadate și loc) fără să aștepte modelul, în loturi mici, deci
    /// apar în galerie pe măsură ce sunt citite. Vectorii se calculează apoi, în `embed_pending`.
    fn ingest(
        &self,
        todo: &[(String, f64, i64)],
        roots: &[String],
        ex_hashes: &HashSet<String>,
        mut carry: HashMap<String, Vec<String>>,
    ) -> Result<()> {
        const BATCH: usize = 50;
        const MAX_WAIT: Duration = Duration::from_millis(300); // un lot parțial se scrie după atât: poza apare fără să aștepte celelalte
        let opts = PrepOpts::from_cfg(&self.cfg);
        let pool = self.pool()?;
        let t0 = Instant::now();
        let (tx, rx) = mpsc::sync_channel::<(usize, Option<Prepared>)>(BATCH * 4);
        let stop = self.stop.clone();
        let mut last_log = 0usize;

        std::thread::scope(|scope| -> Result<()> {
            // producător: pregătește fișierele în paralel și le trimite imediat ce sunt gata; canalul plin pune firele în așteptare
            // `move`: `tx` trebuie să se închidă când producătorul termină, altfel consumatorul așteaptă la nesfârșit
            scope.spawn(move || {
                let closed = AtomicBool::new(false);
                pool.install(|| {
                    todo.par_iter().enumerate().for_each_with(tx, |tx, (i, (p, m, s))| {
                        if closed.load(Ordering::Relaxed) || stop.load(Ordering::SeqCst) {
                            return;
                        }
                        let r = prepare_guarded(&self.store, p, *m, *s, roots, ex_hashes, &opts);
                        if tx.send((i, r)).is_err() {
                            closed.store(true, Ordering::Relaxed);
                        }
                    });
                });
            });

            let mut batch: Vec<(usize, Option<Prepared>)> = Vec::with_capacity(BATCH);
            let mut last_flush = Instant::now();
            loop {
                let item = rx.recv_timeout(MAX_WAIT);
                let finished = matches!(item, Err(mpsc::RecvTimeoutError::Disconnected));
                if let Ok(it) = item {
                    batch.push(it);
                }
                let stopped = self.stopped();
                if !batch.is_empty() && (batch.len() >= BATCH || finished || stopped || last_flush.elapsed() >= MAX_WAIT) {
                    self.ingest_batch(std::mem::take(&mut batch), todo, &mut carry)?;
                    last_flush = Instant::now();
                    let elapsed = t0.elapsed().as_secs_f64().max(1e-6);
                    self.set(|s| {
                        s.speed = ((s.done as f64 / elapsed) * 100.0).round() / 100.0;
                        s.eta = if s.speed > 0.0 { Some(((s.total.saturating_sub(s.done)) as f64 / s.speed) as u64) } else { None };
                    });
                    let st = self.snapshot();
                    if st.done - last_log >= 500 {
                        last_log = st.done;
                        log(format!("Adăugate în bibliotecă {}/{} · {} poze/s · eșuate: {}", st.done, st.total, st.speed, st.failed));
                    }
                }
                if finished {
                    break;
                }
                if stopped {
                    drop(rx);
                    break;
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Scrie un lot de poze pregătite: rândurile ajung în `photos` (vizibile imediat), cele excluse/ilizibile se țin evidența ca până acum.
    fn ingest_batch(&self, batch: Vec<(usize, Option<Prepared>)>, todo: &[(String, f64, i64)], carry: &mut HashMap<String, Vec<String>>) -> Result<()> {
        let n = batch.len();
        let mut bad: Vec<(String, f64, i64)> = vec![];
        let mut retry = 0usize;
        let mut rows: Vec<NewPhoto> = vec![];
        for (i, r) in batch {
            match r {
                None if transient_io(&todo[i].0) => {
                    log(format!("Citire eșuată (se reia la următoarea scanare): {}", todo[i].0));
                    retry += 1;
                }
                None => bad.push(todo[i].clone()),
                Some(p) if p.excluded => {
                    self.store.add_excluded(&p.rec.path, Some(&p.rec.chash))?; // același conținut ca o poză exclusă de tine
                    self.set(|s| s.excluded += 1);
                }
                Some(p) => {
                    if p.dup {
                        self.set(|s| s.dups += 1);
                    }
                    rows.push(p.rec);
                }
            }
        }
        if !rows.is_empty() {
            self.store.add_pending(&rows)?;
            for r in &rows {
                if let Some(t) = carry.remove(&r.path) {
                    self.store.add_user_tags(&r.chash, &t)?; // etichetele manuale ale unei poze modificate
                }
            }
        }
        if !bad.is_empty() {
            self.store.mark_skipped(&bad, "nu s-a putut citi sau decoda")?;
        }
        self.set(|s| {
            s.failed += bad.len() + retry;
            s.done += n;
        });
        Ok(())
    }

    /// Faza 2 — analiză: vectorii pozelor care îi așteaptă. Duplicatele exacte refolosesc vectorul existent; restul se pregătesc pe
    /// thread-urile de lucru (în paralel cu inferența) și se vectorizează în loturi, fiecare lot comis imediat.
    fn embed_pending(&self, pending: Vec<PendingEmbed>) -> Result<()> {
        let step = self.cfg.batch_size.max(1);
        let pool = self.pool()?;
        let budget = self.embedder.prepared_budget();
        let video_frames = self.cfg.video_frames;
        let t0 = Instant::now();
        let mut done = 0usize;

        // duplicate: același conținut are deja vector -> se copiază; între cele fără vector se calculează o singură dată
        let mut leaders: Vec<PendingEmbed> = vec![];
        let mut followers: HashMap<String, Vec<PendingEmbed>> = HashMap::new();
        for p in pending {
            if let Some(h) = &p.chash {
                if let Some(v) = self.store.emb_of_chash(h)? {
                    self.store.set_vectors(&[(p.id, v)])?;
                    done += 1;
                    continue;
                }
                if let Some(f) = followers.get_mut(h) {
                    f.push(p);
                    continue;
                }
                followers.insert(h.clone(), vec![]);
            }
            leaders.push(p);
        }
        self.set(|s| s.embed_done = done);
        let chash_of: HashMap<i64, String> = leaders.iter().filter_map(|p| p.chash.clone().map(|h| (p.id, h))).collect();
        let by_id: HashMap<i64, &PendingEmbed> = leaders.iter().map(|p| (p.id, p)).collect();
        let (tx, rx) = mpsc::sync_channel::<(usize, Option<Loaded>)>(step * 3);
        let stop = self.stop.clone();
        let mut last_log = 0usize;

        std::thread::scope(|scope| -> Result<()> {
            let leaders = &leaders;
            scope.spawn(move || {
                let closed = AtomicBool::new(false);
                pool.install(|| {
                    leaders.par_iter().enumerate().for_each_with(tx, |tx, (i, p)| {
                        if closed.load(Ordering::Relaxed) || stop.load(Ordering::SeqCst) {
                            return;
                        }
                        if tx.send((i, load_guarded(p, budget, video_frames))).is_err() {
                            closed.store(true, Ordering::Relaxed);
                        }
                    });
                });
            });

            let mut batch: Vec<(usize, Option<Loaded>)> = Vec::with_capacity(step);
            let mut done_here = done;
            loop {
                let item = rx.recv();
                let finished = item.is_err();
                if let Ok(it) = item {
                    batch.push(it);
                }
                if batch.len() >= step || (finished && !batch.is_empty()) {
                    let mut ok: Vec<Loaded> = vec![];
                    let mut bad: Vec<PendingEmbed> = vec![]; // nu s-au putut citi/vectoriza: se scot din bibliotecă
                    for (i, l) in std::mem::take(&mut batch) {
                        match l {
                            Some(l) => ok.push(l),
                            None => bad.push(leaders[i].clone()),
                        }
                    }
                    let (vectors, failed) = self.embed_loaded(ok);
                    bad.extend(failed.into_iter().filter_map(|id| by_id.get(&id).map(|p| (*p).clone())));
                    let mut writes: Vec<(i64, Vec<f32>)> = vec![];
                    for (id, v) in vectors {
                        if let Some(f) = chash_of.get(&id).and_then(|h| followers.get(h)) {
                            writes.extend(f.iter().map(|p| (p.id, v.clone())));
                            done_here += f.len();
                        }
                        writes.push((id, v));
                        done_here += 1;
                    }
                    self.store.set_vectors(&writes)?;
                    // citire eșuată din motive de I/O: poza rămâne în bibliotecă, fără vector, și se reia la următoarea scanare
                    let (retry, bad): (Vec<PendingEmbed>, Vec<PendingEmbed>) = bad.into_iter().partition(|p| transient_io(&p.path));
                    if !retry.is_empty() {
                        log(format!("{} poze nu s-au putut citi acum; se reiau la următoarea scanare.", retry.len()));
                        done_here += retry.len();
                        self.set(|s| s.failed += retry.len());
                    }
                    if !bad.is_empty() {
                        let mut gone: Vec<PendingEmbed> = bad.clone();
                        for p in &bad {
                            if let Some(f) = p.chash.as_ref().and_then(|h| followers.get(h)) {
                                gone.extend(f.iter().cloned());
                            }
                        }
                        self.store.remove(&gone.iter().map(|p| p.id).collect::<Vec<_>>())?;
                        self.store.mark_skipped(&gone.iter().map(|p| (p.path.clone(), p.mtime, p.size)).collect::<Vec<_>>(), "nu s-a putut analiza; scoasă din bibliotecă")?;
                        done_here += gone.len();
                        self.set(|s| s.failed += gone.len());
                    }
                    let elapsed = t0.elapsed().as_secs_f64().max(1e-6);
                    self.set(|s| {
                        s.embed_done = done_here;
                        s.speed = (((done_here - done) as f64 / elapsed) * 100.0).round() / 100.0;
                        s.eta = if s.speed > 0.0 { Some(((s.embed_total.saturating_sub(s.embed_done)) as f64 / s.speed) as u64) } else { None };
                    });
                    let st = self.snapshot();
                    if st.embed_done - last_log >= 500 {
                        last_log = st.embed_done;
                        log(format!("Analizate {}/{} · {} poze/s · eșuate: {}", st.embed_done, st.embed_total, st.speed, st.failed));
                    }
                }
                if finished {
                    break;
                }
                if self.stopped() {
                    drop(rx);
                    break;
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Vectorizează un lot: (id, vector) pentru reușite și id-urile celor care au eșuat.
    fn embed_loaded(&self, items: Vec<Loaded>) -> (Vec<(i64, Vec<f32>)>, Vec<i64>) {
        let mut out: Vec<(i64, Vec<f32>)> = vec![];
        let mut bad: Vec<i64> = vec![];
        let (clips, rest): (Vec<Loaded>, Vec<Loaded>) = items.into_iter().partition(|r| r.frames.is_some());

        // videoclipuri: un vector per clip = media vectorilor cadrelor
        for r in clips {
            match self.embedder.embed_video(r.frames.as_deref().unwrap_or(&[])) {
                Ok(v) => out.push((r.id, v)),
                Err(e) => {
                    log(format!("Videoclip nevectorizat (id {}): {e}", r.id));
                    bad.push(r.id);
                }
            }
        }

        // intrările pregătite pe thread-urile de lucru merg direct la model; restul (imagini prea mici, embedder fals) pe calea veche
        let (mut prepped, mut raw): (Vec<Loaded>, Vec<Loaded>) = rest.into_iter().partition(|r| r.input.is_some());
        if !prepped.is_empty() {
            let inputs: Vec<preprocess::ImageInput> = prepped.iter_mut().filter_map(|r| r.input.take()).collect();
            match self.embedder.embed_prepared(&inputs) {
                Ok(v) if v.len() == prepped.len() => out.extend(prepped.iter().map(|r| r.id).zip(v)),
                other => {
                    log(format!("Lot eșuat ({}); reîncerc individual", other.err().map(|e| e.to_string()).unwrap_or_else(|| "număr de vectori greșit".into())));
                    for (r, inp) in prepped.into_iter().zip(inputs) {
                        match self.embedder.embed_prepared(std::slice::from_ref(&inp)) {
                            Ok(mut v) if v.len() == 1 => out.push((r.id, v.remove(0))),
                            _ => bad.push(r.id),
                        }
                    }
                }
            }
        }
        if !raw.is_empty() {
            let owned: Vec<RgbImage> = raw.iter_mut().filter_map(|r| r.img.take()).collect();
            match self.embedder.embed_images(&owned) {
                Ok(v) if v.len() == raw.len() => out.extend(raw.iter().map(|r| r.id).zip(v)),
                other => {
                    log(format!("Lot eșuat ({}); reîncerc individual", other.err().map(|e| e.to_string()).unwrap_or_else(|| "număr de vectori greșit".into())));
                    for (r, im) in raw.into_iter().zip(owned) {
                        match self.embedder.embed_images(std::slice::from_ref(&im)) {
                            Ok(mut v) if v.len() == 1 => out.push((r.id, v.remove(0))),
                            _ => bad.push(r.id),
                        }
                    }
                }
            }
        }
        (out, bad)
    }
}

/// O poză încărcată pentru analiză: intrarea modelului (pregătită pe thread-urile de lucru), imaginea (dacă e prea mică pentru asta)
/// sau cadrele unui clip.
struct Loaded {
    id: i64,
    input: Option<preprocess::ImageInput>,
    img: Option<RgbImage>,
    frames: Option<Vec<RgbImage>>,
}

/// Citește din nou fișierul unei poze deja intrate în bibliotecă și îl pregătește pentru model. `None` = ilizibil.
fn load_for_analysis(p: &PendingEmbed, budget: Option<usize>, video_frames: u32) -> Option<Loaded> {
    if p.kind == "video" {
        let path = Path::new(&p.path);
        let fractions = video::fractions(video_frames);
        let frames = match p.duration.filter(|d| *d > 0.0) {
            Some(d) => video::grab_known(path, d, &fractions, config::MAX_EMBED_SIDE),
            None => video::grab(path, &fractions, config::MAX_EMBED_SIDE),
        }
        .ok()?;
        return Some(Loaded { id: p.id, input: None, img: None, frames: Some(frames) });
    }
    let img = preprocess::load_file_max(Path::new(&p.path), config::MAX_EMBED_SIDE).ok()?; // imagini, HEIC și RAW, cu orientarea aplicată, ≤1024 px
    // resize + patchify aici, în paralel cu inferența; dacă imaginea e prea mică rămâne `img` (eroarea apare la embed)
    Some(match budget.and_then(|b| preprocess::prepare(&img, b)) {
        Some(input) => Loaded { id: p.id, input: Some(input), img: None, frames: None },
        None => Loaded { id: p.id, input: None, img: Some(img), frames: None },
    })
}

/// `load_for_analysis` cu panicile izolate (ca `prepare_guarded`).
fn load_guarded(p: &PendingEmbed, budget: Option<usize>, video_frames: u32) -> Option<Loaded> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_for_analysis(p, budget, video_frames))) {
        Ok(None) => {
            log(format!("Ilizibil la analiză, îl scot din bibliotecă: {}", p.path));
            None
        }
        Ok(r) => r,
        Err(e) => {
            log(format!("Ilizibil la analiză (decodorul a căzut: {}), îl scot din bibliotecă: {}", panic_text(&*e), p.path));
            None
        }
    }
}

/// Fețele unei imagini: (față detectată, rând de salvat cu poziția în fracții din imagine).
fn face_rows(models: &crate::faces::FaceModels, img: &RgbImage) -> Result<Vec<(crate::faces::Face, crate::store::faces::NewFace)>> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    models
        .detect(img)?
        .into_iter()
        .map(|f| {
            let vec = models.embed(img, &f)?;
            let n = crate::store::faces::NewFace { x: (f.x / w).max(0.0), y: (f.y / h).max(0.0), w: f.w / w, h: f.h / h, score: f.score, vec };
            Ok((f, n))
        })
        .collect()
}

/// Textul unei panici capturate.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panică".into())
}

/// `prepare` cu panicile izolate: un fișier care strică un decodor devine „ilizibil” (se marchează și se continuă), nu oprește scanarea.
fn prepare_guarded(
    store: &Store,
    path: &str,
    mtime: f64,
    size: i64,
    roots: &[String],
    ex_hashes: &HashSet<String>,
    opts: &PrepOpts,
) -> Option<Prepared> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(store, path, mtime, size, roots, ex_hashes, opts))) {
        Ok(None) => {
            log(format!("Ilizibil (decodare eșuată), îl sar: {path}"));
            None
        }
        Ok(r) => r,
        Err(p) => {
            log(format!("Ilizibil (decodorul a căzut: {}), îl sar: {path}", panic_text(&*p)));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_definite_not_found_counts_as_missing() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.jpg");
        std::fs::write(&f, b"x").unwrap();
        assert!(!confirmed_missing(&f.to_string_lossy()));
        assert!(confirmed_missing(&d.path().join("lipsa.jpg").to_string_lossy()));
        assert!(!transient_io(&f.to_string_lossy()), "fișier citibil");
        assert!(!transient_io(&d.path().join("lipsa.jpg").to_string_lossy()), "lipsa nu e eroare tranzitorie");
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_is_a_transient_read_error_not_a_missing_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.jpg");
        std::fs::write(&f, b"x").unwrap();
        let _lock = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&f).unwrap(); // acces exclusiv
        assert!(transient_io(&f.to_string_lossy()));
        assert!(!confirmed_missing(&f.to_string_lossy()), "un fișier blocat există");
    }

    #[test]
    fn folder_tag_rules() {
        let roots = vec!["C:\\Photos".to_string()];
        assert!(folder_tags("C:\\Photos\\a.jpg", &roots).is_empty()); // direct în rădăcină
        assert_eq!(folder_tags("C:\\Photos\\Vacanta Mare\\a.jpg", &roots)[0].0, "vacanta mare");
        assert_eq!(folder_tags("C:\\Photos\\2025-08 Nunta\\a.jpg", &roots)[0].0, "nunta");
        assert!(folder_tags("C:\\Photos\\Importate\\2025\\2025-08\\a.jpg", &roots).is_empty()); // doar prefix de dată
        let long = folder_tags("C:\\Photos\\".to_string().as_str(), &roots);
        assert!(long.is_empty());
    }

    #[test]
    fn year_tag_needs_valid_date() {
        let roots = vec!["C:\\Photos".to_string()];
        assert_eq!(auto_tags("C:\\Photos\\a.jpg", 1_724_000_000.0, &roots), vec![("2024".to_string(), "year".to_string())]);
        assert!(auto_tags("C:\\Photos\\a.jpg", 0.0, &roots).is_empty());
        assert!(!valid_ts(None));
    }

    #[test]
    fn signature_tolerates_float_noise() {
        assert!(same_sig((1000.0000001, 5), (1000.0, 5)));
        assert!(!same_sig((1000.0, 5), (1000.0, 6)));
        assert!(!same_sig((1000.5, 5), (1000.0, 5)));
    }
}
