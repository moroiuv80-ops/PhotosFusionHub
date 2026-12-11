//! Automatizări: urmărirea folderelor și scanarea programată.
//!
//! * Urmărire (notify): la poze noi/șterse/mutate, după o perioadă de liniște (implicit 20 s, ca să nu pornească în mijlocul
//!   unei copieri) se pornește o scanare incrementală. Evenimentele de citire (opened/closed) sunt ignorate: altfel citirea
//!   pozelor de către indexare ar declanșa la nesfârșit scanări noi.
//!
//! * Scanare programată: zilnic la HH:MM; dacă aplicația era oprită atunci, rulează la prima ocazie în aceeași zi.
//!
//! * Indexare de noapte (`embed_when = "night"`): în fereastra `embed_from`–`embed_until` pornește calculul vectorilor pentru căutare
//!   (o dată pe fereastră) și îl oprește la sfârșitul ferestrei; progresul rămâne salvat, deci noaptea următoare continuă.
//!
//! Toate pornesc doar când nu rulează deja o scanare sau un import.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use notify::{event::ModifyKind, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use regex::Regex;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{self, Config};
use crate::importer::ImportJob;
use crate::indexer::{Indexer, Job};
use crate::logbus::log;
use crate::store::Store;
use crate::trash::{TrashService, OLD_TRASH_DIRNAMES, TRASH_DIRNAME};

/// Un eveniment de sistem de fișiere merită o scanare?
pub fn relevant(ev: &Event) -> bool {
    if matches!(ev.kind, EventKind::Access(_) | EventKind::Other) {
        return false; // citirea nu schimbă nimic
    }
    let in_trash = |p: &Path| {
        p.components().any(|c| {
            let s = c.as_os_str().to_string_lossy();
            s == TRASH_DIRNAME || OLD_TRASH_DIRNAMES.contains(&s.as_ref())
        })
    };
    if ev.paths.iter().any(|p| in_trash(p)) {
        return false; // mutările în/din coș nu cer scanare
    }
    let is_dir = |p: &Path| p.is_dir();
    let is_media_ext = |p: &Path| {
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
        config::IMAGE_EXTS.contains(&ext.as_str()) || config::HEIC_EXTS.contains(&ext.as_str()) || config::RAW_EXTS.contains(&ext.as_str()) || config::VIDEO_EXTS.contains(&ext.as_str())
    };
    let folder_event = matches!(ev.kind, EventKind::Create(notify::event::CreateKind::Folder) | EventKind::Remove(notify::event::RemoveKind::Folder));
    if matches!(ev.kind, EventKind::Modify(ModifyKind::Data(_)) | EventKind::Modify(ModifyKind::Metadata(_)) | EventKind::Modify(ModifyKind::Any)) && ev.paths.iter().all(|p| is_dir(p)) {
        return false; // orice fișier nou „modifică” folderul părinte: ar declanșa și pentru fișiere irelevante
    }
    if folder_event || (!ev.paths.is_empty() && ev.paths.iter().all(|p| is_dir(p))) {
        return true;
    }
    ev.paths.iter().any(|p| is_media_ext(p))
}

/// Dacă `now` e în fereastra de noapte, ziua în care a început fereastra (cheia „o dată pe fereastră”); altfel `None`.
/// Fereastra poate trece peste miezul nopții (22:00–06:00). `until` gol = deschisă de la `from` până la miezul nopții (jobul nu se oprește).
/// `from == until` = fereastră goală.
pub fn window_day(now: NaiveDateTime, from: NaiveTime, until: Option<NaiveTime>) -> Option<NaiveDate> {
    let t = now.time();
    match until {
        None => (t >= from).then(|| now.date()),
        Some(u) if u == from => None,
        Some(u) if from < u => (t >= from && t < u).then(|| now.date()),
        Some(u) => {
            if t >= from {
                Some(now.date())
            } else if t < u {
                now.date().pred_opt()
            } else {
                None
            }
        }
    }
}

/// Starea indexării de noapte: ziua ferestrei în care a pornit deja și dacă jobul curent a fost pornit de ea (doar acela se oprește automat).
#[derive(Default)]
struct Night {
    last: Option<NaiveDate>,
    active: bool,
}

pub struct AutoScan {
    night: Mutex<Night>,
    cfg: Arc<Config>,
    indexer: Arc<Indexer>,
    importer: Arc<ImportJob>,
    trash: Option<Arc<TrashService>>,
    store: Arc<Store>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    dirty: Arc<Mutex<Option<Instant>>>,
    stop: AtomicBool,
    last_day: Mutex<Option<String>>,
    last_purge: Mutex<Option<Instant>>,
    last_backup: Mutex<Option<Instant>>,
}

impl AutoScan {
    pub fn new(cfg: Arc<Config>, indexer: Arc<Indexer>, importer: Arc<ImportJob>, trash: Option<Arc<TrashService>>, store: Arc<Store>) -> Arc<Self> {
        Arc::new(AutoScan {
            night: Mutex::new(Night::default()),
            store,
            last_backup: Mutex::new(None),
            cfg,
            indexer,
            importer,
            trash,
            watcher: Mutex::new(None),
            dirty: Arc::new(Mutex::new(None)),
            stop: AtomicBool::new(false),
            last_day: Mutex::new(None),
            last_purge: Mutex::new(None),
        })
    }

    pub fn available(&self) -> bool {
        true
    }

    pub fn watching(&self) -> bool {
        self.watcher.lock().map(|w| w.is_some()).unwrap_or(false)
    }

    pub fn pending(&self) -> bool {
        self.dirty.lock().map(|d| d.is_some()).unwrap_or(false)
    }

    pub fn mark(&self) {
        if let Ok(mut d) = self.dirty.lock() {
            *d = Some(Instant::now());
        }
    }

    pub fn start(self: &Arc<Self>) {
        self.refresh();
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            while !me.stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs_f64(me.cfg.watch_tick.max(0.05)));
                // o panică într-un tick nu trebuie să oprească pentru totdeauna scanările programate, indexarea de noapte și golirea coșului
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.tick())).is_err() {
                    log("Automatizări: o rundă a căzut (panică); continui cu următoarea.");
                }
            }
        });
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut w) = self.watcher.lock() {
            *w = None;
        }
    }

    /// (Re)pornește urmărirea după o schimbare de setări sau de foldere.
    pub fn refresh(&self) {
        let Ok(mut slot) = self.watcher.lock() else { return };
        *slot = None;
        if !self.cfg.get_settings().watch {
            return;
        }
        let dirty = Arc::clone(&self.dirty);
        let trash = self.trash.clone();
        let handler = move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                // shortcut: o poză copiată de tine chiar în secundele unei mutări în coș nu pornește singură scanarea (o prinde scanarea programată sau cea manuală)
                let own_move = trash.as_ref().is_some_and(|t| t.moved_within(Duration::from_secs(5)));
                if relevant(&ev) && !own_move {
                    if let Ok(mut d) = dirty.lock() {
                        *d = Some(Instant::now());
                    }
                }
            }
        };
        let mut w = match notify::recommended_watcher(handler) {
            Ok(w) => w,
            Err(e) => {
                log(format!("Urmărire: nu pot porni: {e}"));
                return;
            }
        };
        let mut n = 0;
        for root in self.cfg.get_folders() {
            if Path::new(&root).is_dir() {
                match w.watch(Path::new(&root), RecursiveMode::Recursive) {
                    Ok(()) => n += 1,
                    Err(e) => log(format!("Urmărire: nu pot urmări {root}: {e}")),
                }
            }
        }
        if n > 0 {
            log(format!("Urmărire activă pe {n} foldere."));
            *slot = Some(w);
        }
    }

    /// Pornește vectorii în fereastra de noapte (o dată pe fereastră) și îi oprește când fereastra se închide.
    fn night_tick(&self) {
        let s = self.cfg.get_settings();
        let t = |v: &str| NaiveTime::parse_from_str(v, "%H:%M").ok();
        let win = if s.embed_when == "night" {
            t(&s.embed_from).and_then(|from| window_day(chrono::Local::now().naive_local(), from, t(&s.embed_until)))
        } else {
            None
        };
        let Ok(mut n) = self.night.lock() else { return };
        let running = self.indexer.snapshot().running;
        if n.active {
            if !running {
                n.active = false;
            } else if win.is_none() {
                self.indexer.stop();
                n.active = false;
                log("Indexare de noapte: s-a încheiat fereastra, opresc (progresul e salvat; continuă noaptea următoare).");
            }
            return;
        }
        if let Some(day) = win {
            if !running && !self.importer.busy() && n.last != Some(day) && self.indexer.embed_backlog() > 0 && self.indexer.start_job(Job::Embed) {
                (n.last, n.active) = (Some(day), true);
                log("Indexare de noapte: pornesc calculul vectorilor pentru căutare.");
            }
        }
    }

    /// Backup automat al bibliotecii: la pornire și apoi cât timp aplicația rămâne deschisă (săptămâni, pe un server mereu pornit).
    /// `backup_library(false)` ține singur regula „o dată la 12 ore” și sare peste o bibliotecă goală; aici doar nu-l chemăm la fiecare tick.
    fn backup_tick(&self) {
        let due = self.last_backup.lock().map(|l| l.is_none_or(|i| i.elapsed() > Duration::from_secs(600))).unwrap_or(false);
        if !due {
            return;
        }
        if let Ok(mut l) = self.last_backup.lock() {
            *l = Some(Instant::now());
        }
        match self.store.backup_library(false) {
            Ok(Some(p)) => log(format!("Backup bibliotecă: {}", p.display())),
            Err(e) => log(format!("Backup bibliotecă: EROARE: {e}")),
            Ok(None) => {}
        }
    }

    fn tick(&self) {
        self.backup_tick();
        if let Some(t) = &self.trash {
            let due = self.last_purge.lock().map(|l| l.is_none_or(|i| i.elapsed() > Duration::from_secs(600))).unwrap_or(false);
            if due {
                if let Ok(mut l) = self.last_purge.lock() {
                    *l = Some(Instant::now()); // golire automată a coșului (la ~10 minute)
                }
                match t.purge_expired() {
                    Ok(n) if n > 0 => log(format!("Coș: {n} fișiere au depășit perioada de păstrare și au fost șterse definitiv.")),
                    Err(e) => log(format!("Automatizări: {e}")),
                    _ => {}
                }
            }
        }
        self.night_tick();
        let busy = self.indexer.snapshot().running || self.importer.busy();
        let quiet = Duration::from_secs_f64(self.cfg.watch_quiet.max(0.0));
        let ready = self.dirty.lock().map(|d| d.is_some_and(|t| t.elapsed() >= quiet)).unwrap_or(false);
        if ready && !busy {
            if let Ok(mut d) = self.dirty.lock() {
                *d = None;
            }
            log("Urmărire: modificări detectate în foldere — pornesc scanarea incrementală.");
            self.indexer.start();
            return;
        }
        let sched = self.cfg.get_settings().schedule;
        static HHMM: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let hhmm = HHMM.get_or_init(|| Regex::new(r"^([01]\d|2[0-3]):[0-5]\d$").unwrap());
        if !busy && hhmm.is_match(&sched) {
            let now = chrono::Local::now();
            let today = now.format("%Y-%m-%d").to_string();
            let mut last = self.last_day.lock().unwrap_or_else(|e| e.into_inner());
            if last.as_deref() != Some(&today) && now.format("%H:%M").to_string() >= sched {
                *last = Some(today);
                drop(last);
                log(format!("Scanare programată ({sched}): pornesc scanarea incrementală."));
                self.indexer.start();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, RemoveKind, RenameMode};
    use std::path::PathBuf;

    fn ev(kind: EventKind, path: &str) -> Event {
        Event { kind, paths: vec![PathBuf::from(path)], attrs: Default::default() }
    }

    #[test]
    fn which_events_trigger_a_scan() {
        // fișier media nou / șters / redenumit: DA
        assert!(relevant(&ev(EventKind::Create(CreateKind::File), "C:\\Poze\\nou.jpg")));
        assert!(relevant(&ev(EventKind::Remove(RemoveKind::File), "C:\\Poze\\vechi.HEIC")));
        assert!(relevant(&ev(EventKind::Modify(ModifyKind::Name(RenameMode::To)), "C:\\Poze\\x.mp4")));
        // citirea fișierelor (indexarea însăși) NU
        assert!(!relevant(&ev(EventKind::Access(AccessKind::Any), "C:\\Poze\\nou.jpg")));
        // fișiere care nu sunt media NU
        assert!(!relevant(&ev(EventKind::Create(CreateKind::File), "C:\\Poze\\note.txt")));
        assert!(!relevant(&ev(EventKind::Create(CreateKind::File), "C:\\Poze\\Thumbs.db")));
        // mutările în/din coș NU
        assert!(!relevant(&ev(EventKind::Create(CreateKind::File), "C:\\Poze\\.photofusionhub-trash\\2024-01-01\\1_a.jpg")));
        assert!(!relevant(&ev(EventKind::Remove(RemoveKind::File), "C:\\Poze\\.gemmalens-trash\\2024-01-01\\1_a.jpg")));
        // foldere create/șterse DA (pot conține poze)
        assert!(relevant(&ev(EventKind::Create(CreateKind::Folder), "C:\\Poze\\Album nou")));
        assert!(relevant(&ev(EventKind::Remove(RemoveKind::Folder), "C:\\Poze\\Album vechi")));
    }

    #[test]
    fn night_window_handles_midnight_and_open_end() {
        let d = |day: u32, h: u32, m: u32| NaiveDate::from_ymd_opt(2026, 11, day).unwrap().and_hms_opt(h, m, 0).unwrap();
        let t = |h: u32, m: u32| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let day = |n: u32| NaiveDate::from_ymd_opt(2026, 11, n);
        // 01:00–07:00 (în aceeași zi)
        assert_eq!(window_day(d(10, 3, 0), t(1, 0), Some(t(7, 0))), day(10));
        assert_eq!(window_day(d(10, 1, 0), t(1, 0), Some(t(7, 0))), day(10), "începutul e inclus");
        assert_eq!(window_day(d(10, 7, 0), t(1, 0), Some(t(7, 0))), None, "sfârșitul e exclus");
        assert_eq!(window_day(d(10, 12, 0), t(1, 0), Some(t(7, 0))), None);
        // 22:00–06:00 (peste miezul nopții): cheia e ziua în care a început fereastra
        assert_eq!(window_day(d(10, 23, 0), t(22, 0), Some(t(6, 0))), day(10));
        assert_eq!(window_day(d(11, 2, 0), t(22, 0), Some(t(6, 0))), day(10));
        assert_eq!(window_day(d(11, 6, 0), t(22, 0), Some(t(6, 0))), None);
        assert_eq!(window_day(d(11, 12, 0), t(22, 0), Some(t(6, 0))), None);
        // fără sfârșit: deschisă de la `from` până la miezul nopții; from == until = niciodată
        assert_eq!(window_day(d(10, 23, 59), t(1, 0), None), day(10));
        assert_eq!(window_day(d(10, 0, 30), t(1, 0), None), None);
        assert_eq!(window_day(d(10, 3, 0), t(3, 0), Some(t(3, 0))), None);
    }

    #[test]
    fn directory_modification_is_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().to_string_lossy().into_owned();
        assert!(!relevant(&ev(EventKind::Modify(ModifyKind::Any), &d)));
        assert!(!relevant(&ev(EventKind::Modify(ModifyKind::Metadata(notify::event::MetadataKind::Any)), &d)));
    }
}
