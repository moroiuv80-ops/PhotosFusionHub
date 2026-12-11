//! Exportul unui album: copiere într-un folder sau descărcare .zip în flux.
//! Fișierele originale nu se modifică.

use anyhow::Result;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::importer::{clean_name, safe_filename};
use crate::logbus::log;
use crate::store::Store;
use crate::op_error::OpError;

#[derive(Debug, Clone, Serialize)]
pub struct ExportState {
    pub running: bool,
    pub album: Option<String>,
    pub folder: Option<String>,
    pub total: usize,
    pub done: usize,
    pub copied: usize,
    pub missing: usize,
    pub error: Option<String>,
    pub finished: bool,
}

pub struct ExportJob {
    store: Arc<Store>,
    state: Mutex<ExportState>,
}

fn split_name(name: &str) -> (String, String) {
    let p = Path::new(name);
    (
        p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
    )
}

impl ExportJob {
    pub fn new(store: Arc<Store>) -> Arc<Self> {
        Arc::new(ExportJob {
            store,
            state: Mutex::new(ExportState { running: false, album: None, folder: None, total: 0, done: 0, copied: 0, missing: 0, error: None, finished: false }),
        })
    }

    pub fn snapshot(&self) -> ExportState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, f: impl FnOnce(&mut ExportState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub fn start(self: &Arc<Self>, album_id: i64, folder: &str) -> Result<()> {
        if self.snapshot().running {
            return Err(anyhow::Error::new(OpError::Busy("Un export rulează deja.".into())));
        }
        if !Path::new(folder).is_dir() {
            return Err(anyhow::Error::new(OpError::Invalid(format!("Folderul nu există: {folder}"))));
        }
        let (name, files) = self.store.album_files(album_id)?;
        let Some(name) = name else { return Err(anyhow::Error::new(OpError::Invalid("Album inexistent.".into()))) };
        let clean = clean_name(&name, 80);
        let dest = Path::new(folder).join(if clean.is_empty() { "Album" } else { &clean });
        self.set(|s| {
            *s = ExportState { running: true, album: Some(name), folder: Some(dest.to_string_lossy().into_owned()), total: files.len(), done: 0, copied: 0, missing: 0, error: None, finished: false }
        });
        let me = Arc::clone(self);
        std::thread::spawn(move || me.run(files, dest));
        Ok(())
    }

    fn run(self: Arc<Self>, files: Vec<(String, String)>, dest: PathBuf) {
        // o panică ar lăsa `running = true` și exporturile următoare ar primi „Un export rulează deja”
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (|| -> Result<()> {
            std::fs::create_dir_all(&dest)?;
            log(format!("Export album „{}”: {} poze -> {}", self.snapshot().album.unwrap_or_default(), files.len(), dest.display()));
            for (path, _) in &files {
                self.set(|s| s.done += 1);
                if !Path::new(path).is_file() {
                    self.set(|s| s.missing += 1);
                    continue;
                }
                let (stem, ext) = split_name(&safe_filename(&Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                let (mut target, mut n) = (dest.join(format!("{stem}{ext}")), 1);
                while target.exists() {
                    n += 1;
                    target = dest.join(format!("{stem} ({n}){ext}"));
                }
                std::fs::copy(path, &target)?;
                if let Ok(md) = std::fs::metadata(path) {
                    if let (Ok(t), Ok(f)) = (md.modified(), std::fs::OpenOptions::new().write(true).open(&target)) {
                        let _ = f.set_modified(t); // ca shutil.copy2: data modificării se păstrează
                    }
                }
                self.set(|s| s.copied += 1);
            }
            Ok(())
        })()))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("exportul a căzut neașteptat")));
        match res {
            Ok(()) => {
                self.set(|s| s.finished = true);
                let s = self.snapshot();
                log(format!("Export terminat: {} copiate, {} lipsă.", s.copied, s.missing));
            }
            Err(e) => {
                self.set(|s| s.error = Some(e.to_string()));
                log(format!("Export: EROARE: {e}"));
            }
        }
        self.set(|s| s.running = false);
    }
}

/// Scriitor care trimite fiecare bucată printr-un canal (pentru răspunsul HTTP în flux).
struct ChanWriter(tokio::sync::mpsc::Sender<std::io::Result<axum::body::Bytes>>);

impl Write for ChanWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.blocking_send(Ok(axum::body::Bytes::copy_from_slice(buf))).map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "client deconectat"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Numele din arhivă pentru un fișier, unic (insensibil la majuscule) în cadrul arhivei.
pub fn unique_arcname(path: &str, used: &mut std::collections::HashSet<String>) -> String {
    let (stem, ext) = split_name(&safe_filename(&Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let (mut arc, mut n) = (format!("{stem}{ext}"), 1);
    while used.contains(&arc.to_lowercase()) {
        n += 1;
        arc = format!("{stem} ({n}){ext}");
    }
    used.insert(arc.to_lowercase());
    arc
}

/// Câte arhive pot fi transmise simultan: fiecare ține un thread și un buffer de 1 MB, iar rutele sunt deschise și viewerilor.
const MAX_ZIPS: usize = 3;
static ZIPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Ocupă un loc din `counter` dacă mai sunt sub `max`.
fn try_acquire(counter: &std::sync::atomic::AtomicUsize, max: usize) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    counter.try_update(SeqCst, SeqCst, |n| (n < max).then_some(n + 1)).is_ok()
}

/// Eliberează locul ocupat în `ZIPS` când thread-ul se termină (și la panică).
struct ZipSlot;
impl Drop for ZipSlot {
    fn drop(&mut self) {
        ZIPS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Arhivă .zip în flux (fără compresie: pozele sunt deja comprimate; fără fișier temporar). Rulează pe un thread dedicat.
/// `None` = sunt deja `MAX_ZIPS` descărcări în curs.
pub fn zip_stream(files: Vec<(String, String)>) -> Option<tokio_stream::wrappers::ReceiverStream<std::io::Result<axum::body::Bytes>>> {
    if !try_acquire(&ZIPS, MAX_ZIPS) {
        return None;
    }
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    std::thread::spawn(move || {
        let _slot = ZipSlot;
        let res = (|| -> Result<()> {
            use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
            let mut zw = ZipWriter::new_stream(ChanWriter(tx.clone()));
            let mut used = std::collections::HashSet::new();
            for (path, _) in files {
                let Ok(mut src) = std::fs::File::open(&path) else { continue };
                if !Path::new(&path).is_file() {
                    continue;
                }
                let arc = unique_arcname(&path, &mut used);
                zw.start_file(arc, SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(true))?;
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let n = src.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    zw.write_all(&buf[..n])?;
                }
            }
            zw.finish()?;
            Ok(())
        })();
        if let Err(e) = res {
            let _ = tx.blocking_send(Err(std::io::Error::other(e.to_string())));
        }
    });
    Some(tokio_stream::wrappers::ReceiverStream::new(rx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::store::NewPhoto;
    use tokio_stream::StreamExt;

    fn setup() -> (tempfile::TempDir, Arc<Store>, i64, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("poze");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().join("data");
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&[root.to_string_lossy().into_owned()]).unwrap();
        let store = Arc::new(Store::open(Arc::new(cfg)).unwrap());
        let mut ids = vec![];
        for (i, (rel, content)) in [("a.jpg", &b"AAAA"[..]), ("sub/a.jpg", &b"BBBBBB"[..]), ("c.jpg", &b"CC"[..])].into_iter().enumerate() {
            let p = root.join(rel);
            std::fs::write(&p, content).unwrap();
            let h = crate::hash::hash_bytes(content);
            let rec = NewPhoto { path: p.to_string_lossy().into_owned(), key: h.clone(), name: format!("p{i}"), chash: h, size: content.len() as i64, taken: 1.7e9, kind: "image".into(), ..Default::default() };
            ids.push(store.add(&[rec], &[vec![1.0, 0.0]]).unwrap()[0]);
        }
        let a = store.create_album("Vara: 2024?").unwrap();
        store.album_add(a, &ids).unwrap();
        (tmp, store, a, root)
    }

    #[test]
    fn files_outside_the_configured_folders_never_reach_an_archive_or_export() {
        let (tmp, store, a, root) = setup();
        // rând rămas în index după ce folderul a fost scos din setări (sau legătură simbolică spre exterior)
        let secret = tmp.path().join("secret.jpg");
        std::fs::write(&secret, b"SECRET").unwrap();
        let h = crate::hash::hash_bytes(b"SECRET");
        let rec = NewPhoto { path: secret.to_string_lossy().into_owned(), key: h.clone(), name: "secret".into(), chash: h, size: 6, taken: 1.7e9, kind: "image".into(), ..Default::default() };
        let id = store.add(&[rec], &[vec![0.0, 1.0]]).unwrap()[0];
        store.album_add(a, &[id]).unwrap();
        let files = store.album_files(a).unwrap().1;
        assert_eq!(files.len(), 3, "cele trei poze din folder rămân, secretul nu");
        assert!(files.iter().all(|(p, _)| !p.contains("secret")));
        // un fișier dispărut rămâne în listă: exportul îl numără la „lipsă”
        std::fs::remove_file(root.join("c.jpg")).unwrap();
        assert_eq!(store.album_files(a).unwrap().1.len(), 3);
    }

    #[test]
    fn export_copies_with_unique_names() {
        let (tmp, store, a, _root) = setup();
        let out = tmp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let job = ExportJob::new(store);
        assert!(job.start(9999, out.to_str().unwrap()).is_err());
        assert!(job.start(a, "Z:\\nu\\exista").is_err());
        job.start(a, out.to_str().unwrap()).unwrap();
        for _ in 0..100 {
            if !job.snapshot().running {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let s = job.snapshot();
        assert_eq!((s.finished, s.copied, s.missing, s.error), (true, 3, 0, None));
        let dest = out.join("Vara 2024"); // numele albumului, curățat pentru Windows
        let mut names: Vec<String> = std::fs::read_dir(&dest).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["a (2).jpg", "a.jpg", "c.jpg"]); // coliziune de nume rezolvată
    }

    #[test]
    fn zip_slots_are_capped() {
        let c = std::sync::atomic::AtomicUsize::new(0);
        assert!((0..3).all(|_| try_acquire(&c, 3)));
        assert!(!try_acquire(&c, 3), "al patrulea loc e refuzat");
        c.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        assert!(try_acquire(&c, 3), "un loc eliberat se poate ocupa din nou");
    }

    #[test]
    fn zip_stream_produces_valid_archive() {
        let (_tmp, store, a, _root) = setup();
        let files = store.album_files(a).unwrap().1;
        assert_eq!(files.len(), 3);
        let bytes = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
            let mut s = zip_stream(files).expect("loc liber");
            let mut all = vec![];
            while let Some(chunk) = s.next().await {
                all.extend_from_slice(&chunk.unwrap());
            }
            all
        });
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(z.len(), 3);
        let mut got: Vec<(String, Vec<u8>)> = (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut v = vec![];
                f.read_to_end(&mut v).unwrap();
                (f.name().unwrap().to_string(), v)
            })
            .collect();
        got.sort();
        assert_eq!(got, vec![("a (2).jpg".to_string(), b"BBBBBB".to_vec()), ("a.jpg".to_string(), b"AAAA".to_vec()), ("c.jpg".to_string(), b"CC".to_vec())]);
    }

    #[test]
    fn archive_names_are_unique_case_insensitive() {
        let mut used = std::collections::HashSet::new();
        assert_eq!(unique_arcname("C:\\x\\Foto.JPG", &mut used), "Foto.JPG");
        assert_eq!(unique_arcname("C:\\y\\foto.jpg", &mut used), "foto (2).jpg");
        assert_eq!(unique_arcname("C:\\z\\a:b.jpg", &mut used), "a_b.jpg");
    }
}

#[cfg(test)]
mod arcname_tests {
    use super::*;

    #[test]
    fn arcnames_are_unique_case_insensitive_and_safe() {
        let mut used = std::collections::HashSet::new();
        assert_eq!(unique_arcname(r"C:\a\Foto.JPG", &mut used), "Foto.JPG");
        assert_eq!(unique_arcname(r"D:\b\foto.jpg", &mut used), "foto (2).jpg");
        assert_eq!(unique_arcname(r"E:\c\foto.jpg", &mut used), "foto (3).jpg");
        assert_eq!(unique_arcname(r"F:\con.png", &mut used), "_con.png"); // nume rezervat Windows
    }
}
