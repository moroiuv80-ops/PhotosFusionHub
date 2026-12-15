//! Jurnal în memorie (ultimele 500 de mesaje), afișat în panoul AI din interfață; după `persist_to` fiecare mesaj se scrie și într-un fișier.

use serde::Serialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub seq: u64,
    pub t: String,
    pub msg: String,
}

struct Bus {
    seq: u64,
    buf: VecDeque<Entry>,
}

static BUS: Mutex<Bus> = Mutex::new(Bus { seq: 0, buf: VecDeque::new() });
const CAP: usize = 500;

/// Peste atâția octeți, `pfh.log` trece în `pfh.log.1` (o singură generație veche: ~2× limita pe disc).
const FILE_MAX: u64 = 5 * 1024 * 1024;
static FILE: OnceLock<PathBuf> = OnceLock::new();

/// De acum fiecare mesaj se scrie și în `path` (`data/pfh.log`): cele 500 din memorie se pierd la repornire, iar fereastra de noapte rulează nesupravegheată.
/// Se setează o singură dată, la pornire; un al doilea apel nu schimbă nimic.
pub fn persist_to(path: PathBuf) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = FILE.set(path);
}

/// Adaugă o linie cu data în `path`; peste `max` octeți fișierul trece în `<nume>.log.1` (înlocuiește generația veche, și pe Windows).
/// Linia se scrie dintr-o bucată, ca mesajele a două thread-uri să nu se amestece. Erorile de scriere se ignoră: jurnalul nu are voie să oprească lucrul.
pub fn append_rotating(path: &Path, line: &str, max: u64) {
    use std::io::Write;
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{ts} {line}\n").as_bytes());
    }
}

pub fn log(msg: impl Into<String>) {
    let msg = msg.into();
    let t = chrono::Local::now().format("%H:%M:%S").to_string();
    println!("[{t}] {msg}");
    if let Some(p) = FILE.get() {
        append_rotating(p, &msg, FILE_MAX);
    }
    if let Ok(mut b) = BUS.lock() {
        b.seq += 1;
        let seq = b.seq;
        if b.buf.len() == CAP {
            b.buf.pop_front();
        }
        b.buf.push_back(Entry { seq, t, msg });
    }
}

/// Mesajele cu `seq > after`.
pub fn since(after: u64) -> Vec<Entry> {
    BUS.lock().map(|b| b.buf.iter().filter(|e| e.seq > after).cloned().collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_file_rotates_and_keeps_one_old_generation() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("access.log");
        for i in 0..40 {
            append_rotating(&p, &format!("linia {i:03} {}", "x".repeat(40)), 500);
        }
        let old = d.path().join("access.log.1");
        assert!(old.is_file(), "s-a făcut rotația");
        let size = |f: &Path| std::fs::metadata(f).unwrap().len();
        assert!(size(&p) <= 500 + 100 && size(&old) <= 500 + 100, "ambele fișiere rămân mici: {} / {}", size(&p), size(&old));
        let all = std::fs::read_to_string(&p).unwrap();
        assert!(all.contains("linia 039"), "cea mai nouă linie e în fișierul curent");
        assert!(std::fs::read_dir(d.path()).unwrap().count() == 2, "doar curentul și o generație veche");
        let first = all.lines().next().unwrap();
        assert!(first.len() > 20 && first.as_bytes()[4] == b'-' && first.as_bytes()[10] == b' ', "linia începe cu data: {first}");
    }
}
