//! Indexare end-to-end cu un embedder fals (rapid, fără model): scanare, duplicate, mutări, ștergeri, modificări, căutare.

use pfh::embed::Result;
use image::{Rgb, RgbImage};
use pfh::config::Config;
use pfh::embed::Embed;
use pfh::indexer::{Indexer, Job};
use pfh::search::search_text;
use pfh::store::{Filters, Store};
use std::path::Path;
use std::sync::Arc;

/// Vector 3D = culoarea medie normalizată; textul "red"/"green"/"blue" -> axa respectivă.
struct Fake;

impl Embed for Fake {
    fn embed_text(&self, q: &str) -> Result<Vec<f32>> {
        Ok(match q {
            "red" => vec![1.0, 0.0, 0.0],
            "green" => vec![0.0, 1.0, 0.0],
            _ => vec![0.0, 0.0, 1.0],
        })
    }
    fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        Ok(pfh::embed::mean_normalized(&self.embed_images(frames)?))
    }
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        Ok(imgs
            .iter()
            .map(|im| {
                let mut s = [0f64; 3];
                for p in im.pixels() {
                    for c in 0..3 {
                        s[c] += p[c] as f64;
                    }
                }
                let n = s.iter().map(|x| x * x).sum::<f64>().sqrt().max(1.0);
                s.iter().map(|x| (*x / n) as f32).collect()
            })
            .collect())
    }
}

fn save(dir: &Path, rel: &str, rgb: [u8; 3], size: u32) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    RgbImage::from_pixel(size, size, Rgb(rgb)).save(&p).unwrap();
}

struct Env {
    _tmp: tempfile::TempDir,
    photos: std::path::PathBuf,
    cfg: Arc<Config>,
    store: Arc<Store>,
    idx: Indexer,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let photos = tmp.path().join("poze");
    std::fs::create_dir_all(&photos).unwrap();
    let mut cfg = Config::from_env();
    cfg.data_dir = tmp.path().join("data");
    cfg.batch_size = 2;
    cfg.prep_workers = 2;
    let cfg = Arc::new(cfg);
    cfg.ensure_dirs().unwrap();
    cfg.set_folders(&[photos.to_string_lossy().into_owned()]).unwrap();
    let store = Arc::new(Store::open(cfg.clone()).unwrap());
    let idx = Indexer::new(store.clone(), cfg.clone(), Arc::new(Fake));
    Env { _tmp: tmp, photos, cfg, store, idx }
}

fn names(e: &Env) -> Vec<String> {
    let mut v: Vec<String> = e.store.list_photos(0, 100, "title", &Filters::default()).unwrap().1.into_iter().map(|c| c.name).collect();
    v.sort();
    v
}

#[test]
fn full_lifecycle() {
    let e = env();
    save(&e.photos, "a.png", [250, 5, 5], 64); // roșu
    save(&e.photos, "b.png", [5, 250, 5], 64); // verde
    save(&e.photos, "Vacanta/c.png", [5, 5, 250], 64); // albastru, în folder cu etichetă
    std::fs::copy(e.photos.join("a.png"), e.photos.join("a_copie.png")).unwrap(); // duplicat exact

    // ---- prima scanare
    let st = e.idx.run_blocking();
    assert_eq!(st.error, None, "{:?}", st);
    // (duplicatele pregătite în același lot nu se văd încă în index — la fel ca în Python; detectarea e testată mai jos)
    assert_eq!((st.done, st.failed), (4, 0), "{st:?}");
    assert_eq!(e.store.ntotal(), 4);
    assert_eq!(names(&e), vec!["a", "a_copie", "b", "c"]);
    // miniaturi create (duplicatul nu are una proprie: aceeași cheie)
    let (_, cards) = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap();
    let c = cards.iter().find(|c| c.name == "c").unwrap();
    assert!(c.tags.contains(&"vacanta".to_string()), "{:?}", c.tags);
    assert!(e.store.thumb_path(c.chash.as_ref().unwrap()).is_file());

    // ---- a doua scanare: nimic de făcut
    let st = e.idx.run_blocking();
    assert_eq!((st.total, st.done, st.removed, st.moved), (0, 0, 0, 0), "{st:?}");

    // ---- duplicat exact apărut ulterior: refolosește vectorul și miniatura, fără model
    std::fs::copy(e.photos.join("b.png"), e.photos.join("b_dup.png")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.dups, st.failed), (1, 1, 0), "{st:?}");
    assert_eq!(e.store.ntotal(), 5);
    std::fs::remove_file(e.photos.join("b_dup.png")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!(st.removed, 1, "{st:?}");
    let b = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1.into_iter().find(|c| c.name == "b").unwrap();
    assert!(e.store.thumb_path(b.chash.as_ref().unwrap()).is_file(), "miniatura lui b trebuie să rămână (o folosea și duplicatul)");

    // ---- căutare
    let r = search_text(&e.store, &Fake, "red", 2, "similarity", true, Filters::default()).unwrap();
    assert_eq!(r.results.len(), 2);
    assert!(r.results.iter().all(|c| c.name.starts_with('a')), "{:?}", r.results.iter().map(|c| &c.name).collect::<Vec<_>>());
    let r = search_text(&e.store, &Fake, "blue", 1, "similarity", true, Filters::default()).unwrap();
    assert_eq!(r.results[0].name, "c");

    // ---- mutare + redenumire: se păstrează id-ul, vectorul și etichetele manuale
    let id_c = e.store.find_by_chash(c.chash.as_ref().unwrap()).unwrap().unwrap().0;
    e.store.add_user_tags(c.chash.as_ref().unwrap(), &["munte".to_string()]).unwrap();
    std::fs::create_dir_all(e.photos.join("Altul")).unwrap();
    std::fs::rename(e.photos.join("Vacanta/c.png"), e.photos.join("Altul/c_nou.png")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.moved, st.removed, st.done), (1, 0, 0), "{st:?}");
    let (_, cards) = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap();
    let moved = cards.iter().find(|c| c.name == "c_nou").expect("poza mutată");
    assert_eq!(moved.id, id_c);
    assert!(moved.tags.contains(&"altul".to_string()) && moved.tags.contains(&"munte".to_string()), "{:?}", moved.tags);
    assert!(!moved.tags.contains(&"vacanta".to_string()));

    // ---- ștergere
    std::fs::remove_file(e.photos.join("b.png")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.removed, st.moved), (1, 0), "{st:?}");
    assert_eq!(e.store.ntotal(), 3);

    // ---- modificare: poza se reindexează, etichetele manuale trec la versiunea nouă
    let id_a = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1.into_iter().find(|c| c.name == "a_copie").unwrap();
    e.store.add_user_tags(id_a.chash.as_ref().unwrap(), &["familie".to_string()]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    save(&e.photos, "a_copie.png", [5, 5, 240], 64); // acum albastru
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.failed), (1, 0), "{st:?}");
    let r = search_text(&e.store, &Fake, "blue", 5, "similarity", true, Filters::default()).unwrap();
    let top: Vec<&str> = r.results.iter().map(|c| c.name.as_str()).collect();
    assert!(top[..2].contains(&"a_copie") && top[..2].contains(&"c_nou"), "{top:?}");
    let newc = r.results.iter().find(|c| c.name == "a_copie").unwrap();
    assert!(newc.tags.contains(&"familie".to_string()), "{:?}", newc.tags);
}

#[test]
fn photos_of_an_unavailable_folder_stay_in_the_index() {
    let e = env();
    let second = e._tmp.path().join("disc2");
    save(&e.photos, "a.png", [250, 5, 5], 64);
    save(&second, "b.png", [5, 250, 5], 64);
    e.cfg.set_folders(&[e.photos.to_string_lossy().into_owned(), second.to_string_lossy().into_owned()]).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.removed), (2, 0), "{st:?}");

    // discul 2 e scos: folderul lipsește
    let away = e._tmp.path().join("disc2-scos");
    std::fs::rename(&second, &away).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.removed, st.error.as_deref()), (0, None), "{st:?}");
    assert_eq!(names(&e), vec!["a", "b"]);

    // discul 2 e montat gol (punct de montare fără conținut)
    std::fs::create_dir_all(&second).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!(st.removed, 0, "{st:?}");
    assert_eq!(names(&e), vec!["a", "b"]);

    // revine cu pozele: nimic de refăcut
    std::fs::remove_dir(&second).unwrap();
    std::fs::rename(&away, &second).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.total, st.removed), (0, 0), "{st:?}");

    // folderul scos din setări: pozele lui dispar din index, ca înainte
    e.cfg.set_folders(&[e.photos.to_string_lossy().into_owned()]).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!(st.removed, 1, "{st:?}");
    assert_eq!(names(&e), vec!["a"]);
}

fn sample(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

#[test]
fn video_entries_from_python_index_are_left_alone() {
    // regresie: un index creat de Python conține videoclipuri; o scanare nu trebuie să le șteargă sau să le reindexeze
    if !pfh::video::available() {
        eprintln!("SKIP: ffmpeg indisponibil");
        return;
    }
    let e = env();
    let clip = e.photos.join("clip.mp4");
    std::fs::copy(sample("clip.mp4"), &clip).unwrap();
    let md = std::fs::metadata(&clip).unwrap();
    let mtime = md.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let chash = pfh::hash::hash_media(&clip, 64).unwrap();
    let rec = pfh::store::NewPhoto {
        path: clip.to_string_lossy().into_owned(),
        key: chash.clone(),
        name: "clip".into(),
        mtime,
        size: md.len() as i64,
        taken: 1_700_000_000.0,
        fmt: "MP4".into(),
        chash,
        kind: "video".into(),
        duration: Some(3.0),
        ..Default::default()
    };
    e.store.add(&[rec], &[vec![0.0, 0.0, 1.0]]).unwrap();
    save(&e.photos, "p.png", [200, 10, 10], 32);
    let st = e.idx.run_blocking();
    assert_eq!((st.removed, st.done, st.failed), (0, 1, 0), "{st:?}"); // doar poza nouă; clipul nu se atinge
    assert_eq!(e.store.ntotal(), 2);
    // dacă fișierul chiar dispare, intrarea se șterge normal
    std::fs::remove_file(&clip).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!(st.removed, 1, "{st:?}");
}

#[test]
fn video_index_survives_missing_ffmpeg() {
    // când ffmpeg lipsește, intrările video rămân (nu se confundă „nesuportat” cu „dispărut”)
    assert!(pfh::indexer::is_unsupported_video("clip.mp4", false, true));
    assert!(!pfh::indexer::is_unsupported_video("clip.mp4", true, true)); // ffmpeg există: se tratează normal
    assert!(!pfh::indexer::is_unsupported_video("clip.mp4", false, false)); // fișierul chiar lipsește
    assert!(!pfh::indexer::is_unsupported_video("poza.png", false, true)); // doar videoclipurile
}

#[test]
fn new_video_is_indexed_with_metadata_thumbnail_and_search() {
    if !pfh::video::available() {
        eprintln!("SKIP: ffmpeg indisponibil");
        return;
    }
    let e = env();
    save(&e.photos, "rosu.png", [250, 5, 5], 64);
    std::fs::create_dir_all(e.photos.join("Vacanta")).unwrap();
    std::fs::copy(sample("clip.mp4"), e.photos.join("Vacanta/clip.mp4")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.error.clone(), st.done, st.failed), (None, 2, 0), "{st:?}");
    let (_, cards) = e.store.list_photos(0, 10, "title", &Filters { kind: Some("video".into()), ..Default::default() }).unwrap();
    assert_eq!(cards.len(), 1);
    let c = &cards[0];
    assert_eq!((c.name.as_str(), c.kind.as_str()), ("clip", "video"));
    assert!((c.duration.unwrap() - 3.0).abs() < 0.1);
    assert!(c.tags.contains(&"vacanta".to_string()) && c.tags.contains(&"2023".to_string()), "{:?}", c.tags); // anul din metadate
    assert!(e.store.thumb_path(c.chash.as_ref().unwrap()).is_file(), "miniatura clipului (cadrul de la ~10%)");
    // detalii: durata, GPS din metadate
    let d = e.store.detail(c.id).unwrap().unwrap();
    assert_eq!((d["w"].as_i64(), d["h"].as_i64(), d["kind"].as_str()), (Some(320), Some(240), Some("video")));
    assert_eq!(d["gps"]["lat"].as_f64(), Some(44.4268));
    assert!(d["exif"].as_array().unwrap().iter().any(|r| r[0] == "Durată"));
    // căutarea cu video=0 (implicit) îl ascunde; cu kind=video îl găsește
    let img_only = search_text(&e.store, &Fake, "blue", 5, "similarity", true, Filters { kind: Some("image".into()), ..Default::default() }).unwrap();
    assert!(img_only.results.iter().all(|r| r.kind == "image"));
    let vids = search_text(&e.store, &Fake, "blue", 5, "similarity", true, Filters { kind: Some("video".into()), ..Default::default() }).unwrap();
    assert_eq!(vids.results.len(), 1);
    // a doua scanare nu mai face nimic
    let st = e.idx.run_blocking();
    assert_eq!((st.total, st.removed), (0, 0), "{st:?}");
}

#[test]
fn heic_photo_is_indexed_like_any_other() {
    let e = env();
    std::fs::copy(sample("sample.heic"), e.photos.join("iphone.heic")).unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.error.clone(), st.done, st.failed), (None, 1, 0), "{st:?}");
    let (_, cards) = e.store.list_photos(0, 5, "title", &Filters::default()).unwrap();
    let c = &cards[0];
    assert!(e.store.thumb_path(c.chash.as_ref().unwrap()).is_file());
    let d = e.store.detail(c.id).unwrap().unwrap();
    assert_eq!((d["w"].as_i64(), d["h"].as_i64(), d["fmt"].as_str()), (Some(160), Some(96), Some("HEIF"))); // fără rotire din EXIF, ca pillow-heif
    // data din EXIF (2024-05-06 07:08:09, ora locală) și rândurile „Cameră și setări”
    assert_eq!(d["date"], "2024-05-06");
    let rows = d["exif"].as_array().unwrap();
    assert!(rows.iter().any(|r| r[0] == "Dispozitiv" && r[1] == "TestCam Model X"), "{rows:?}");
    assert!(rows[0][1].as_str().unwrap().starts_with("2024-05-06 07:08:09"));
    // miniatura reflectă conținutul: stânga roșu, dreapta albastru
    let t = image::open(e.store.thumb_path(c.chash.as_ref().unwrap())).unwrap().to_rgb8();
    let (l, r) = (t.get_pixel(5, t.height() / 2), t.get_pixel(t.width() - 5, t.height() / 2));
    assert!(l[0] > 180 && l[2] < 80, "stânga trebuie să fie roșu: {l:?}");
    assert!(r[2] > 180 && r[0] < 80, "dreapta trebuie să fie albastru: {r:?}");
}

#[test]
fn unreadable_files_are_skipped_once() {
    let e = env();
    std::fs::write(e.photos.join("stricat.jpg"), b"nu e imagine").unwrap();
    save(&e.photos, "ok.png", [10, 200, 10], 32);
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.failed), (2, 1), "{st:?}");
    assert_eq!(e.store.ntotal(), 1);
    // a doua rulare nu mai încearcă fișierul stricat (e în lista „skipped”)
    let st = e.idx.run_blocking();
    assert_eq!((st.total, st.failed), (0, 0), "{st:?}");
    // lista îl arată cu un motiv; „reîncearcă” îl lasă în listă, dar următoarea scanare îl încearcă din nou (și, tot stricat, rămâne)
    let list = e.store.skipped_files().unwrap();
    assert!(list.len() == 1 && list[0].0.ends_with("stricat.jpg") && !list[0].1.is_empty(), "{list:?}");
    assert_eq!(e.store.retry_skipped().unwrap(), 1);
    assert_eq!(e.store.skipped_files().unwrap().len(), 1, "rămâne în listă până reușește");
    let st = e.idx.run_blocking();
    assert_eq!((st.total, st.failed), (1, 1), "{st:?}");
    assert_eq!(e.store.skipped_files().unwrap().len(), 1);
}

#[test]
fn excluded_content_is_not_reindexed() {
    let e = env();
    save(&e.photos, "x.png", [200, 10, 10], 32);
    e.idx.run_blocking();
    let (_, cards) = e.store.list_photos(0, 5, "title", &Filters::default()).unwrap();
    let id = cards[0].id;
    let chash = cards[0].chash.clone().unwrap();
    e.store.add_excluded(&e.photos.join("x.png").to_string_lossy(), Some(&chash)).unwrap();
    e.store.remove(&[id]).unwrap();
    std::fs::copy(e.photos.join("x.png"), e.photos.join("alt_nume.png")).unwrap(); // același conținut, altă cale
    let st = e.idx.run_blocking();
    assert_eq!(e.store.ntotal(), 0, "{st:?}");
    assert_eq!(st.excluded, 1);
}

#[test]
fn natural_language_period_filters_by_date() {
    let e = env();
    save(&e.photos, "p.png", [200, 10, 10], 32);
    e.idx.run_blocking();
    // fișierul are mtime de azi; perioada din 2019 nu trebuie să-l găsească, iar fără text nu apelează modelul
    let r = search_text(&e.store, &Fake, "vara 2019", 10, "similarity", true, Filters::default()).unwrap();
    assert!(r.results.is_empty());
    assert_eq!(r.parsed.as_ref().unwrap().label, "vara 2019");
    let r = search_text(&e.store, &Fake, "red vara 2019", 10, "similarity", true, Filters::default()).unwrap();
    assert!(r.results.is_empty());
    // dezactivat: „vara 2019” e text obișnuit
    let r = search_text(&e.store, &Fake, "red", 10, "similarity", false, Filters::default()).unwrap();
    assert_eq!(r.results.len(), 1);
}

// ---------------------------------------------------------------------------------------------- poze vizibile înainte de analiză

/// Embedder care așteaptă o poartă înainte să vectorizeze imagini și numără câte imagini a primit.
struct Gate {
    open: GateFlag,
    seen: Counter,
}

impl Embed for Gate {
    fn embed_text(&self, q: &str) -> Result<Vec<f32>> {
        Fake.embed_text(q)
    }
    fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        Fake.embed_video(frames)
    }
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        let (m, cv) = &*self.open;
        let mut g = m.lock().unwrap();
        while !*g {
            g = cv.wait(g).unwrap();
        }
        self.seen.fetch_add(imgs.len(), std::sync::atomic::Ordering::SeqCst);
        Fake.embed_images(imgs)
    }
}

type GateFlag = Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;
type Counter = Arc<std::sync::atomic::AtomicUsize>;

fn gated_env() -> (Env, Arc<Indexer>, GateFlag, Counter) {
    let e = env();
    let open = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cfg = Arc::new({
        let mut c = Config::from_env();
        c.data_dir = e._tmp.path().join("data");
        c.batch_size = 2;
        c.prep_workers = 2;
        c
    });
    let idx = Arc::new(Indexer::new(e.store.clone(), cfg, Arc::new(Gate { open: open.clone(), seen: seen.clone() })));
    (e, idx, open, seen)
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("nu s-a întâmplat la timp: {what}");
}

#[test]
fn photos_are_listed_before_the_model_analyses_them() {
    let (e, idx, open, seen) = gated_env();
    save(&e.photos, "a.png", [250, 5, 5], 64);
    save(&e.photos, "b.png", [5, 250, 5], 64);
    save(&e.photos, "c.png", [5, 5, 250], 64);
    std::fs::copy(e.photos.join("a.png"), e.photos.join("a_copie.png")).unwrap(); // același conținut: se vectorizează o singură dată
    assert!(idx.start());

    // modelul e blocat, dar pozele sunt deja în galerie, cu miniatură
    wait_until("pozele apar în galerie", || names(&e).len() == 4);
    assert_eq!(e.store.ntotal(), 0, "nicio poză nu are încă vector");
    assert_eq!(e.store.pending_embeddings().unwrap().len(), 4);
    let r = search_text(&e.store, &Gate { open: open.clone(), seen: seen.clone() }, "red", 5, "similarity", true, Filters::default()).unwrap();
    assert!(r.results.is_empty(), "poze neanalizate nu apar în căutare");
    let (_, cards) = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap();
    assert!(cards.iter().all(|c| e.store.thumb_path(c.chash.as_ref().unwrap()).is_file()), "miniaturile există deja");

    // se deschide poarta: analiza se termină, iar poza dublă a refolosit vectorul
    *open.0.lock().unwrap() = true;
    open.1.notify_all();
    wait_until("scanarea se termină", || !idx.snapshot().running);
    let st = idx.snapshot();
    assert_eq!((st.error.clone(), st.failed, st.embed_total, st.embed_done), (None, 0, 4, 4), "{st:?}");
    assert_eq!(e.store.ntotal(), 4);
    assert!(e.store.pending_embeddings().unwrap().is_empty());
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 3, "a_copie.png nu a mai trecut prin model");
    let r = search_text(&e.store, &Gate { open, seen }, "red", 4, "similarity", true, Filters::default()).unwrap();
    assert_eq!(r.results.len(), 4);
}

#[test]
fn photos_left_without_vectors_are_analysed_on_the_next_scan() {
    let e = env();
    save(&e.photos, "a.png", [250, 5, 5], 64);
    save(&e.photos, "b.png", [5, 250, 5], 64);
    assert_eq!(e.idx.run_blocking().error, None);
    let ids: Vec<i64> = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1.into_iter().map(|c| c.id).collect();
    // simulează o scanare căzută între faze: o poză a rămas fără vector
    e.store.db.open().unwrap().execute("DELETE FROM embeddings WHERE photo_id=?1", [ids[0]]).unwrap();
    e.store.reload_vectors().unwrap();
    assert_eq!((e.store.ntotal(), e.store.pending_embeddings().unwrap().len()), (1, 1));

    let st = e.idx.run_blocking();
    assert_eq!((st.error.clone(), st.total, st.removed, st.embed_total, st.embed_done), (None, 0, 0, 1, 1), "{st:?}"); // fără fișiere noi, fără reindexare
    assert_eq!(e.store.ntotal(), 2);
    let after: Vec<i64> = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1.into_iter().map(|c| c.id).collect();
    assert_eq!(after, ids, "aceleași rânduri: poza nu a fost recreată");
}

#[test]
fn embeddings_and_faces_are_separate_jobs() {
    let e = env();
    let set = |k: &str, v: &str| e.cfg.update_settings(serde_json::json!({ k: v }).as_object().unwrap().clone()).unwrap();
    save(&e.photos, "a.png", [250, 5, 5], 64);
    save(&e.photos, "b.png", [5, 250, 5], 64);

    // vectorii pe „manual”: pozele apar în galerie, dar nu sunt încă căutabile
    set("embed_when", "manual");
    let st = e.idx.run_blocking_job(Job::Scan, false);
    assert_eq!((st.error.clone(), st.job.as_str()), (None, "scan"), "{st:?}");
    assert_eq!((e.store.count_photos().unwrap(), e.store.ntotal(), e.idx.embed_backlog()), (2, 0, 2));

    // jobul „fețe” nu atinge vectorii
    let st = e.idx.run_blocking_job(Job::Faces, false);
    assert_eq!((st.error.clone(), st.job.as_str(), e.store.ntotal()), (None, "faces", 0), "{st:?}");

    // jobul „vectori” îi calculează
    let st = e.idx.run_blocking_job(Job::Embed, false);
    assert_eq!((st.error.clone(), st.job.as_str(), e.store.ntotal(), e.idx.embed_backlog()), (None, "embed", 2, 0), "{st:?}");

    // pe „auto” (implicit) o scanare obișnuită îi calculează singură
    set("embed_when", "auto");
    save(&e.photos, "c.png", [5, 5, 250], 64);
    e.idx.run_blocking_job(Job::Scan, false);
    assert_eq!((e.store.ntotal(), e.idx.embed_backlog()), (3, 0));
}

#[test]
fn raw_photo_is_indexed_from_its_embedded_jpeg() {
    let e = env();
    // „RAW” sintetic: antet TIFF + zgomot + JPEG-ul încorporat (stânga roșu, dreapta albastru)
    let mut img = image::RgbImage::new(320, 240);
    for (x, _, p) in img.enumerate_pixels_mut() {
        *p = if x < 160 { image::Rgb([220, 20, 20]) } else { image::Rgb([20, 20, 220]) };
    }
    let mut raw = b"II*\0\x08\0\0\0 senzor ".to_vec();
    raw.extend(pfh::media::encode_jpeg(&img, 85).unwrap());
    std::fs::write(e.photos.join("aparat.nef"), &raw).unwrap();
    std::fs::write(e.photos.join("fara_jpeg.cr2"), b"II*\0 nimic de afisat").unwrap();
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.failed, e.store.ntotal()), (2, 1, 1), "{st:?}"); // al doilea RAW nu are previzualizare: ilizibil, nu blochează restul
    let (_, cards) = e.store.list_photos(0, 5, "title", &Filters::default()).unwrap();
    assert_eq!(cards.len(), 1);
    let d = e.store.detail(cards[0].id).unwrap().unwrap();
    assert_eq!((d["w"].as_i64(), d["h"].as_i64(), d["fmt"].as_str()), (Some(320), Some(240), Some("RAW")));
    let t = image::open(e.store.thumb_path(cards[0].chash.as_ref().unwrap())).unwrap().to_rgb8();
    let (l, r) = (t.get_pixel(5, t.height() / 2), t.get_pixel(t.width() - 5, t.height() / 2));
    assert!(l[0] > 150 && l[2] < 80 && r[2] > 150 && r[0] < 80, "stânga roșu, dreapta albastru: {l:?} {r:?}");
    // aceeași cale ca pentru miniaturi la cerere / vizualizator
    let full = pfh::media::load_oriented(&e.photos.join("aparat.nef")).unwrap();
    assert_eq!((full.width(), full.height()), (320, 240));
}

/// Varianta portabilă: tot folderul cu poze se mută în alt loc (alt disc, alt calculator). Pozele se recunosc după conținut,
/// iar id-urile, etichetele, favoritele și vectorii rămân; nu se reindexează nimic.
#[test]
fn library_survives_relocation_to_a_new_root() {
    let e = env();
    save(&e.photos, "a.png", [250, 5, 5], 64);
    save(&e.photos, "Vacanta/c.png", [5, 5, 250], 64);
    let st = e.idx.run_blocking();
    assert_eq!((st.done, st.failed), (2, 0), "{st:?}");

    let before = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1;
    let c = before.iter().find(|c| c.name == "c").unwrap();
    let (id_c, chash_c) = (c.id, c.chash.clone().unwrap());
    e.store.add_user_tags(&chash_c, &["munte".to_string()]).unwrap();
    e.store.set_favorite(&[id_c], true).unwrap();

    // „discul” vechi dispare; același conținut apare într-un loc nou, care devine singurul folder
    let new_root = e._tmp.path().join("alt-disc").join("Amintiri");
    std::fs::create_dir_all(new_root.parent().unwrap()).unwrap();
    std::fs::rename(&e.photos, &new_root).unwrap();
    e.cfg.set_folders(&[new_root.to_string_lossy().into_owned()]).unwrap();

    let st = e.idx.run_blocking();
    assert_eq!((st.moved, st.removed, st.done, st.failed), (2, 0, 0, 0), "{st:?}");
    assert_eq!(e.store.ntotal(), 2);
    let after = e.store.list_photos(0, 10, "title", &Filters::default()).unwrap().1;
    let c2 = after.iter().find(|c| c.name == "c").expect("poza c după mutare");
    assert_eq!(c2.id, id_c, "același id");
    assert!(c2.tags.contains(&"munte".to_string()), "eticheta manuală rămâne: {:?}", c2.tags);
    assert!(c2.fav, "favoritul rămâne");
    assert!(e.store.thumb_path(&chash_c).is_file(), "miniatura rămâne");
    // vectorul rămas: căutarea după culoare tot găsește poza albastră
    let r = search_text(&e.store, &Fake, "blue", 1, "similarity", true, Filters::default()).unwrap();
    assert_eq!(r.results[0].name, "c");
}
