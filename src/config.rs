//! Configurare centrală: variabile de mediu (+ `.env`) și `data/settings.json`.
//! Variabilele de mediu și fișierul de setări.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

pub const THUMB_SIZE: u32 = 360;
pub const MAX_EMBED_SIDE: u32 = 1024;
pub const IMPORT_DIRNAME: &str = "Importate";

pub const IMAGE_EXTS: &[&str] = &[".jpg", ".jpeg", ".png", ".webp", ".bmp", ".gif", ".tif", ".tiff"];
pub const HEIC_EXTS: &[&str] = &[".heic", ".heif"];
/// RAW: se folosește JPEG-ul încorporat (vezi `raw.rs`); originalul rămâne neatins.
pub const RAW_EXTS: &[&str] = &[".cr2", ".cr3", ".crw", ".nef", ".nrw", ".arw", ".srf", ".sr2", ".dng", ".raf", ".orf", ".rw2", ".pef", ".srw", ".3fr", ".erf", ".mef", ".mrw", ".kdc", ".dcr"];
pub const BROWSER_EXTS: &[&str] = &[".jpg", ".jpeg", ".png", ".webp", ".gif"];
pub const SKIP_DIRS: &[&str] = &["$recycle.bin", "system volume information", "node_modules"];
pub const VIDEO_MIME: &[(&str, &str)] = &[
    (".mp4", "video/mp4"), (".m4v", "video/mp4"), (".mov", "video/quicktime"), (".webm", "video/webm"),
    (".mkv", "video/x-matroska"), (".avi", "video/x-msvideo"), (".3gp", "video/3gpp"), (".3g2", "video/3gpp2"),
    (".mts", "video/mp2t"), (".m2ts", "video/mp2t"), (".wmv", "video/x-ms-wmv"), (".mpg", "video/mpeg"), (".mpeg", "video/mpeg"),
];
pub const VIDEO_EXTS: &[&str] = &[
    ".mp4", ".m4v", ".mov", ".webm", ".mkv", ".avi", ".3gp", ".3g2", ".mts", ".m2ts", ".wmv", ".mpg", ".mpeg",
];

fn env_str(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}
fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    env_str(key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}
fn env_flag(key: &str, default: bool) -> bool {
    match env_str(key) {
        Some(v) => v == "1",
        None => default,
    }
}

/// Setări persistente editate din UI (`data/settings.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub watch: bool,
    /// "HH:MM" sau gol = dezactivat
    pub schedule: String,
    /// "trash" | "library"
    pub delete_mode: String,
    /// zile până la golirea definitivă a coșului (0 = niciodată)
    pub trash_days: u32,
    /// recunoaștere facială (persoane): oprită implicit, date biometrice
    pub faces: bool,
    /// când se calculează vectorii pentru căutare: "auto" (la fiecare scanare), "night" (în fereastra `embed_from`–`embed_until`) sau "manual"
    pub embed_when: String,
    /// "HH:MM"; fereastra de noapte pentru vectori (poate trece peste miezul nopții). `embed_until` gol = până termină
    pub embed_from: String,
    pub embed_until: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            watch: false,
            schedule: String::new(),
            delete_mode: "trash".into(),
            trash_days: 30,
            faces: false,
            embed_when: "auto".into(),
            embed_from: "01:00".into(),
            embed_until: "07:00".into(),
        }
    }
}

/// Folderul implicit de poze: `photos/` în folderul curent (gol la prima pornire; fără poze de test moștenite).
fn default_photos_dir() -> String {
    std::env::current_dir().unwrap_or_default().join("photos").to_string_lossy().replace('\\', "/")
}

#[derive(Debug, Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    pub model_dir: PathBuf,
    /// grafurile ONNX fp32 (lm, vision_<T>) + tokenizer.json; vezi MODEL.md
    pub onnx_dir: PathBuf,
    /// thread-uri ONNX Runtime per inferență (0 = toate nucleele logice)
    pub ort_threads: usize,
    pub default_photos_dir: String,
    pub host: String,
    pub port: u16,

    // securitate
    pub strict_local: bool,
    pub allowed_hosts: Vec<String>,
    pub lan_access: bool,
    /// Conexiunile de pe aceeași mașină (loopback, fără antete de proxy) primesc rolul admin fără autentificare. `LOCAL_AUTO_ADMIN=0` îl oprește:
    /// obligatoriu când în fața aplicației stă un proxy invers pe aceeași mașină (nginx etc.), altfel toți clienții lui trec drept „locali”.
    pub local_auto_admin: bool,
    /// HTTPS opțional: certificat + cheie privată în format PEM (`TLS_CERT` / `TLS_KEY`); ambele sau niciuna
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    /// Certificatul e auto-semnat și îl generează aplicația (`data/tls/`): `LAN_ACCESS=1` fără `TLS_CERT`/`TLS_KEY`; `TLS_AUTO=0` îl oprește.
    pub tls_auto: bool,
    pub access_password: String,
    pub lan_readonly: bool,
    pub lan_session_hours: f64,
    /// Minute de inactivitate după care sesiunea din rețea se închide (0 = fără limită).
    pub session_idle_minutes: f64,
    pub max_upload_mb: u64,

    // model
    pub offline: bool,
    pub batch_size: usize,
    pub image_soft_tokens: u32,
    pub embed_dim: usize,

    // pipeline
    pub prep_workers: usize,
    pub video: bool,
    pub video_frames: u32,
    pub video_soft_tokens: u32,
    pub video_sample_mb: u64,
    pub watch_quiet: f64,
    pub watch_tick: f64,

    /// Conținutul lui `settings.json` ținut în memorie (cheia = calea); partajat între clone.
    settings_cache: Arc<Mutex<Option<(PathBuf, Map<String, Value>)>>>,
}

impl Config {
    /// Încarcă `.env` (dacă există), apoi citește mediul.
    pub fn load() -> Self {
        let _ = dotenvy::dotenv(); // .env din folderul curent (sau părinți)
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
            let _ = dotenvy::from_path(dir.join(".env")); // și cel de lângă executabil (instalare portabilă); nu suprascrie mediul
        }
        let cfg = Self::from_env();
        cfg.ensure_default_photos_dir();
        cfg
    }

    /// Prima pornire: folderul implicit `photos/` se creează gol, ca utilizatorul să aibă unde pune pozele.
    /// Un folder ales explicit (PHOTOS_DIR sau din interfață) nu se creează: dacă lipsește, `pfh check` îl semnalează.
    fn ensure_default_photos_dir(&self) {
        if std::env::var_os("PHOTOS_DIR").is_none() && self.read_raw().get("folders").is_none() {
            let _ = std::fs::create_dir_all(&self.default_photos_dir);
        }
    }

    /// Serverul rulează pe HTTPS (certificat și cheie setate, ale utilizatorului sau generate automat).
    pub fn tls(&self) -> bool {
        self.tls_cert.is_some() && self.tls_key.is_some()
    }

    /// Schema URL a aplicației: determină verificarea `Origin` și atributul `Secure` al cookie-ului de sesiune.
    pub fn scheme(&self) -> &'static str {
        if self.tls() { "https" } else { "http" }
    }

    /// Adresa la care se deschide aplicația din browser (0.0.0.0 devine 127.0.0.1).
    pub fn public_url(&self) -> String {
        let host = if self.host == "0.0.0.0" { "127.0.0.1" } else { &self.host };
        format!("{}://{}:{}", self.scheme(), host, self.port)
    }

    /// Cale relativă: se caută întâi în folderul curent, apoi lângă executabil (ca instalarea portabilă să meargă din orice folder).
    fn near_exe(p: PathBuf) -> PathBuf {
        if p.is_absolute() || p.exists() {
            return p;
        }
        match std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&p))) {
            Some(alt) if alt.exists() => alt,
            _ => p,
        }
    }

    pub fn from_env() -> Self {
        let data_dir = env_str("DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data"));
        let model_dir = Self::near_exe(env_str("MODEL_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("models").join("embeddinggemma-2")));
        let onnx_dir = Self::near_exe(env_str("ONNX_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("models").join("onnx")));
        let lan_access = env_flag("LAN_ACCESS", false);
        let (tls_cert, tls_key) = (env_str("TLS_CERT"), env_str("TLS_KEY"));
        let tls_auto = lan_access && tls_cert.is_none() && tls_key.is_none() && env_flag("TLS_AUTO", true);
        let auto = |f: &str| tls_auto.then(|| data_dir.join("tls").join(f));
        let (auto_cert, auto_key) = (auto("cert.pem"), auto("key.pem"));
        let default_host = if lan_access { "0.0.0.0" } else { "127.0.0.1" };
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Self {
            data_dir,
            offline: env_flag("OFFLINE", model_dir.is_dir()),
            model_dir,
            onnx_dir,
            ort_threads: env_parse("ORT_THREADS", 0),
            default_photos_dir: env_str("PHOTOS_DIR").unwrap_or_else(default_photos_dir),
            host: env_str("HOST").unwrap_or_else(|| default_host.into()),
            port: env_parse("PORT", 8000),

            strict_local: env_str("STRICT_LOCAL").as_deref() != Some("0"),
            allowed_hosts: env_str("ALLOWED_HOSTS")
                .map(|v| v.split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect())
                .unwrap_or_default(),
            lan_access,
            local_auto_admin: env_str("LOCAL_AUTO_ADMIN").as_deref() != Some("0"),
            tls_cert: tls_cert.map(|p| Self::near_exe(PathBuf::from(p))).or(auto_cert),
            tls_key: tls_key.map(|p| Self::near_exe(PathBuf::from(p))).or(auto_key),
            tls_auto,
            access_password: env_str("ACCESS_PASSWORD").unwrap_or_default(),
            lan_readonly: env_str("LAN_READONLY").as_deref() != Some("0"),
            lan_session_hours: env_parse("LAN_SESSION_HOURS", 12.0),
            session_idle_minutes: env_parse("SESSION_IDLE_MINUTES", 30.0),
            max_upload_mb: env_parse("MAX_UPLOAD_MB", 2048),

            batch_size: env_parse("BATCH_SIZE", 8),
            image_soft_tokens: env_parse("IMAGE_SOFT_TOKENS", 140),
            embed_dim: env_parse("EMBED_DIM", 768),

            prep_workers: env_parse("PREP_WORKERS", cpus.min(4)),
            video: env_flag("VIDEO", true),
            video_frames: env_parse("VIDEO_FRAMES", 4),
            video_soft_tokens: env_parse("VIDEO_SOFT_TOKENS", 70),
            video_sample_mb: env_parse("VIDEO_SAMPLE_MB", 64),
            watch_quiet: env_parse("WATCH_QUIET", 20.0),
            watch_tick: env_parse("WATCH_TICK", 2.0),
            settings_cache: Arc::default(),
        }
    }

    /// Semnătura configurației de indexare: dacă se schimbă, vectorii vechi nu mai sunt comparabili.
    pub fn index_signature(&self) -> String {
        format!("dim={};tokens={}", self.embed_dim, self.image_soft_tokens)
    }

    /// Modelele de fețe: `faces/` lângă grafurile ONNX.
    pub fn faces_dir(&self) -> PathBuf {
        self.onnx_dir.parent().map(|p| p.join("faces")).unwrap_or_else(|| PathBuf::from("faces"))
    }

    pub fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    /// Creează `data/`, `data/thumbs`, `data/full`.
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.data_dir.join("thumbs"))?;
        std::fs::create_dir_all(self.data_dir.join("full"))
    }

    /// Citește fișierul; unul care există dar nu se poate interpreta e copiat în `settings.json.bad` ca să nu fie suprascris în tăcere.
    fn load_settings_file(path: &Path) -> Map<String, Value> {
        let Ok(text) = std::fs::read_to_string(path) else { return Map::new() };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => m,
            _ => {
                eprintln!("settings.json nu poate fi citit; se păstrează o copie în settings.json.bad");
                let _ = std::fs::copy(path, path.with_extension("json.bad"));
                Map::new()
            }
        }
    }

    /// Cache-ul încărcat pentru calea curentă (blocarea se ține cât durează citirea-îmbinarea-scrierea).
    // shortcut: o modificare manuală a fișierului cât rulează serverul nu se vede până la repornire sau până la următoarea salvare din aplicație.
    fn settings_locked(&self) -> MutexGuard<'_, Option<(PathBuf, Map<String, Value>)>> {
        let mut g = self.settings_cache.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.settings_path();
        if !g.as_ref().is_some_and(|(p, _)| *p == path) {
            let m = Self::load_settings_file(&path);
            *g = Some((path, m));
        }
        g
    }

    fn read_raw(&self) -> Map<String, Value> {
        self.settings_locked().as_ref().map(|(_, m)| m.clone()).unwrap_or_default()
    }

    pub fn get_settings(&self) -> Settings {
        // cheile necunoscute (ex. "folders") sunt ignorate de serde; tipurile greșite cad pe default
        serde_json::from_value(Value::Object(self.read_raw())).unwrap_or_default()
    }

    /// Îmbină `patch` peste fișier, păstrând cheile necunoscute. Scrierea e atomică (fișier temporar + redenumire).
    pub fn update_settings(&self, patch: Map<String, Value>) -> std::io::Result<()> {
        let mut g = self.settings_locked();
        let (path, cur) = g.as_mut().expect("încărcat de settings_locked");
        let mut next = cur.clone();
        next.extend(patch);
        let text = serde_json::to_string_pretty(&Value::Object(next.clone())).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &*path)?;
        *cur = next;
        Ok(())
    }

    pub fn get_folders(&self) -> Vec<String> {
        match self.read_raw().get("folders") {
            Some(Value::Array(a)) if !a.is_empty() => {
                a.iter().filter_map(|v| v.as_str()).map(normpath).collect()
            }
            _ => vec![normpath(&self.default_photos_dir)],
        }
    }

    pub fn set_folders(&self, folders: &[String]) -> std::io::Result<()> {
        let mut m = Map::new();
        m.insert("folders".into(), Value::from(folders.to_vec()));
        self.update_settings(m)
    }

    /// Destinația importurilor: `<primul folder>/Importate`.
    pub fn import_root(&self) -> PathBuf {
        Path::new(&self.get_folders()[0]).join(IMPORT_DIRNAME)
    }
}

/// Echivalent aproximativ cu `os.path.normpath` pe Windows (separatori `\`, fără `.`/`..` redundante).
pub fn normpath(p: &str) -> String {
    let mut out = PathBuf::new();
    for c in Path::new(&p.replace('/', "\\")).components() {
        use std::path::Component::*;
        match c {
            CurDir => {}
            ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    let s = out.to_string_lossy().into_owned();
    if s.is_empty() { ".".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_in(dir: &Path) -> Config {
        let mut c = Config::from_env();
        c.data_dir = dir.to_path_buf();
        c.default_photos_dir = "C:/Photos".into();
        c
    }

    #[test]
    fn settings_defaults_and_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg_in(tmp.path());
        assert_eq!(c.get_settings(), Settings::default());

        let mut patch = Map::new();
        patch.insert("trash_days".into(), Value::from(1));
        patch.insert("watch".into(), Value::from(true));
        c.update_settings(patch).unwrap();
        c.set_folders(&["D:/Poze".to_string()]).unwrap();

        let s = c.get_settings();
        assert_eq!(s.trash_days, 1);
        assert!(s.watch);
        assert_eq!(c.get_folders(), vec!["D:\\Poze".to_string()]); // "folders" a supraviețuit îmbinării
    }

    #[test]
    fn default_folder_and_bad_json() {
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg_in(tmp.path());
        assert_eq!(c.get_folders(), vec!["C:\\Photos".to_string()]);

        // fișier stricat înainte de prima citire: valorile implicite, iar originalul se păstrează în .bad
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg_in(tmp.path());
        std::fs::write(c.settings_path(), "nu e json").unwrap();
        assert_eq!(c.get_settings(), Settings::default());
        assert_eq!(std::fs::read_to_string(tmp.path().join("settings.json.bad")).unwrap(), "nu e json");
    }

    #[test]
    fn concurrent_settings_updates_are_not_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg_in(tmp.path());
        let hs: Vec<_> = (0..8)
            .map(|i| {
                let c = c.clone();
                std::thread::spawn(move || {
                    let mut p = Map::new();
                    p.insert(format!("k{i}"), Value::from(i));
                    c.update_settings(p).unwrap();
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(c.settings_path()).unwrap()).unwrap();
        assert_eq!(raw.as_object().unwrap().len(), 8, "nicio actualizare pierdută: {raw}");
        assert!(!tmp.path().join("settings.json.tmp").exists());
    }

    #[test]
    fn signature_format() {
        let mut c = Config::from_env();
        c.embed_dim = 768;
        c.image_soft_tokens = 140;
        assert_eq!(c.index_signature(), "dim=768;tokens=140");
    }
}
