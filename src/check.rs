//! `pfh check`: verificarea instalării. Fiecare linie e [OK], [!!] avertisment sau [X ] problemă;
//! codul de ieșire e 1 dacă există probleme. Cu `--full` încarcă modelul și măsoară viteza pe câteva poze reale.

use anyhow::Result;
use std::path::Path;
use std::sync::Arc;

use crate::config::Config;
use crate::db::Db;
use crate::embed::{self, Embedder};
use crate::video;

#[derive(Default)]
pub struct Report {
    pub problems: usize,
    pub warnings: usize,
}

impl Report {
    fn ok(&self, m: impl AsRef<str>) {
        println!("  [OK] {}", m.as_ref());
    }
    fn warn(&mut self, m: impl AsRef<str>) {
        self.warnings += 1;
        println!("  [!!] {}", m.as_ref());
    }
    fn bad(&mut self, m: impl AsRef<str>) {
        self.problems += 1;
        println!("  [X ] {}", m.as_ref());
    }
}

fn section(t: &str) {
    println!("\n{t}");
}

fn size_mb(p: &Path) -> String {
    let data = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    // grafurile mari au greutățile într-un fișier `.data` alăturat
    let ext = std::fs::metadata(format!("{}.data", p.display())).map(|m| m.len()).unwrap_or(0);
    format!("{} MB", (data + ext) / 1048576)
}

fn tool_version(exe: &Path) -> String {
    let mut c = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.arg("-version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.to_string()))
        .unwrap_or_else(|| "versiune necunoscută".into())
}

/// `reference` / `save`: vezi `bench::run_with` (comparare „fără pierderi” a vectorilor între configurații).
pub fn run(cfg: &Arc<Config>, full: bool, reference: Option<&Path>, save: Option<&Path>) -> Result<i32> {
    let mut r = Report::default();
    println!("Verificare instalare — PhotosFusionHub (Rust) {}", env!("CARGO_PKG_VERSION"));

    section("Sistem");
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    r.ok(format!("{} · {} thread-uri CPU", std::env::consts::OS, cpus));

    section("Model (ONNX)");
    let tok = embed::tokenizer_path(cfg);
    if tok.is_file() {
        r.ok(format!("tokenizer: {}", tok.display()));
    } else {
        r.bad(format!("lipsește tokenizer.json ({}) — setează MODEL_DIR sau copiază-l lângă grafurile ONNX (vezi MODEL.md)", tok.display()));
    }
    let graphs = [
        ("lm.onnx".to_string(), true),
        (format!("vision_{}.onnx", cfg.image_soft_tokens), true),
        (format!("vision_{}.onnx", cfg.video_soft_tokens), false),
    ];
    for (g, required) in graphs {
        let p = cfg.onnx_dir.join(&g);
        if p.is_file() {
            r.ok(format!("{g}: {}", size_mb(&p)));
        } else if required {
            r.bad(format!("lipsește {} — vezi MODEL.md", p.display()));
        } else {
            r.warn(format!("lipsește {g}: videoclipurile nu se pot indexa (imaginile merg). Vezi MODEL.md"));
        }
    }
    if crate::faces::available(cfg) {
        r.ok(format!("persoane: yunet.onnx + sface.onnx în {}", cfg.faces_dir().display()));
    } else {
        r.warn(format!("persoane: lipsesc yunet.onnx / sface.onnx din {} (opțional; vezi MODEL.md)", cfg.faces_dir().display()));
    }
    match embed::find_ort_dll() {
        Ok(p) => r.ok(format!("onnxruntime.dll: {}", p.display())),
        Err(e) => r.bad(e.to_string()),
    }

    section("Unelte media");
    match video::tools() {
        Some(t) => {
            r.ok(format!("ffmpeg: {} ({})", t.ffmpeg.display(), tool_version(&t.ffmpeg)));
            r.ok(format!("ffprobe: {}", t.ffprobe.display()));
        }
        None if std::env::var("VIDEO").as_deref() == Ok("0") => r.warn("videoclipuri dezactivate (VIDEO=0)"),
        None => r.warn("ffmpeg/ffprobe nu sunt în PATH: videoclipurile sunt ignorate (setează FFMPEG_PATH / FFPROBE_PATH sau pune-le lângă pfh.exe)"),
    }
    r.ok("HEIC/HEIF: decodor încorporat");

    section("Foldere și disc");
    for f in cfg.get_folders() {
        if Path::new(&f).is_dir() {
            r.ok(format!("folder scanat: {f}"));
        } else {
            r.warn(format!("folderul scanat nu există: {f} (setează PHOTOS_DIR sau adaugă un folder din interfață)"));
        }
    }
    match cfg.ensure_dirs().and_then(|_| {
        let probe = cfg.data_dir.join(".scriere-test");
        std::fs::write(&probe, b"x")?;
        std::fs::remove_file(&probe)
    }) {
        Ok(()) => {
            let free = fs2::available_space(&cfg.data_dir).map(|b| b as f64 / 1e9).unwrap_or(0.0);
            let msg = format!("folderul de date {}: scriere OK, {free:.0} GB liberi", cfg.data_dir.display());
            if free > 5.0 { r.ok(msg) } else { r.warn(msg) }
        }
        Err(e) => r.bad(format!("nu pot scrie în {}: {e}", cfg.data_dir.display())),
    }

    section("Bibliotecă și index");
    let mut active_accounts = 0;
    match Db::init(&cfg.data_dir).and_then(|db| {
        let con = db.open()?;
        let n = |sql: &str| -> i64 { con.query_row(sql, [], |r| r.get(0)).unwrap_or(-1) };
        let (photos, videos) = (n("SELECT COUNT(*) FROM photos WHERE COALESCE(kind,'image')='image'"), n("SELECT COUNT(*) FROM photos WHERE kind='video'"));
        let sig = db.signature_ok(&cfg.index_signature())?;
        Ok((photos, videos, n("SELECT COUNT(*) FROM lib.favorites"), n("SELECT COUNT(*) FROM lib.albums"), n("SELECT COUNT(*) FROM lib.users"), n("SELECT COUNT(*) FROM lib.trash"), sig, n("SELECT COUNT(*) FROM lib.users WHERE disabled=0")))
    }) {
        Ok((p, v, f, a, u, t, sig, active)) => {
            active_accounts = active;
            r.ok(format!("{p} poze, {v} videoclipuri indexate · {f} favorite · {a} albume · {u} utilizatori · {t} în coș"));
            if sig {
                r.ok(format!("semnătura indexului se potrivește ({})", cfg.index_signature()));
            } else {
                r.bad(format!("semnătura diferă de cea a indexului existent ({}): EMBED_DIM / IMAGE_SOFT_TOKENS schimbate — revino la setările vechi sau resetează indexul", cfg.index_signature()));
            }
        }
        Err(e) => r.bad(format!("bazele de date nu se pot deschide: {e}")),
    }

    section("Securitate și rețea");
    r.ok(format!("antetul X-PFH (anti-CSRF): {}", if cfg.strict_local { "cerut" } else { "DEZACTIVAT (STRICT_LOCAL=0)" }));
    if !cfg.strict_local {
        r.warn("STRICT_LOCAL=0 slăbește protecția împotriva CSRF; folosește-l doar pentru scripturi proprii");
    }
    if cfg.lan_access {
        if cfg.access_password.is_empty() && active_accounts <= 0 {
            r.warn("LAN_ACCESS=1 fără ACCESS_PASSWORD și fără conturi active: clienții din rețea sunt refuzați până creezi un cont sau setezi parola");
        } else {
            r.ok(format!("acces din rețea PORNIT ({})", if cfg.lan_readonly { "doar citire" } else { "cu modificări" }));
        }
    } else {
        r.ok("acces din rețea oprit (doar acest calculator)");
    }
    if cfg.local_auto_admin {
        r.ok("conexiunile de pe această mașină sunt administrator fără login (LOCAL_AUTO_ADMIN=0 le oprește; obligatoriu în spatele unui proxy local)");
    } else if !cfg.lan_access {
        r.warn("LOCAL_AUTO_ADMIN=0 fără LAN_ACCESS=1: nu te poți autentifica de nicăieri");
    } else {
        r.ok("LOCAL_AUTO_ADMIN=0: și conexiunile locale se autentifică");
    }
    match std::net::TcpListener::bind((cfg.host.as_str(), cfg.port)) {
        Ok(_) => r.ok(format!("portul {} e liber pe {}", cfg.port, cfg.host)),
        Err(e) => r.warn(format!("portul {} nu e liber ({e}): rulează deja aplicația? Schimbă PORT", cfg.port)),
    }

    if full {
        section("Test model (--full)");
        let t0 = std::time::Instant::now();
        match Embedder::load(cfg) {
            Err(e) => r.bad(format!("modelul nu se încarcă: {e:#}")),
            Ok(emb) => {
                r.ok(format!("model încărcat în {:.1} s", t0.elapsed().as_secs_f64()));
                let tv = std::time::Instant::now();
                match emb.warm_up(true) {
                    Ok(()) => r.ok(format!("grafurile de imagini se încarcă ({:.1} s)", tv.elapsed().as_secs_f64())),
                    Err(e) => r.bad(format!("grafurile de imagini nu se încarcă: {e:#}")),
                }
                let t = std::time::Instant::now();
                match emb.embed_text("test de verificare") {
                    Ok(v) => {
                        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                        if v.len() == cfg.embed_dim && (n - 1.0).abs() < 1e-3 {
                            r.ok(format!("vector text: {} dimensiuni, normă {n:.4}, {:.0} ms", v.len(), t.elapsed().as_secs_f64() * 1000.0));
                        } else {
                            r.bad(format!("vector text neașteptat: {} dimensiuni, normă {n}", v.len()));
                        }
                    }
                    Err(e) => r.bad(format!("embedding text a eșuat: {e:#}")),
                }
                let folders: Vec<String> = cfg.get_folders().into_iter().filter(|f| Path::new(f).is_dir()).collect();
                let paths = crate::bench::sample_paths(&folders, 8, 200);
                if paths.is_empty() {
                    r.warn("nu am găsit poze în folderele scanate pentru testul de viteză");
                } else {
                    let refv = match reference.map(crate::bench::load_vectors).transpose() {
                        Ok(v) => v,
                        Err(e) => {
                            r.bad(format!("referința nu se poate citi: {e:#}"));
                            None
                        }
                    };
                    match crate::bench::run_with(&emb, cfg, &paths, refv.as_deref(), save) {
                        Ok(b) => {
                            r.ok(format!("decodare: {} ms/poză · {} thread-uri · lot {}", b["decode_ms"], b["workers"], b["batch"]));
                            for run in b["runs"].as_array().into_iter().flatten() {
                                r.ok(format!(
                                    "tokens={}{}: {} ms/poză · {} poze/s · 10.000 poze ≈ {}",
                                    run["tokens"],
                                    if run["current"] == true { " (curent)" } else { "" },
                                    run["embed_ms"],
                                    run["imgs_per_s"],
                                    run["eta"]["10000"].as_str().unwrap_or("?")
                                ));
                                if let Some(f) = run["vs_ref"].as_object() {
                                    println!("         față de referință: similaritate medie {}, minimă {}, vecini identici {}", f["cos_mean"], f["cos_min"], f["overlap"]);
                                }
                                if let Some(f) = run["fid"].as_object() {
                                    println!("         față de tokens={}: similaritate medie {}, minimă {}", run["ref_tokens"], f["cos_mean"], f["cos_min"]);
                                }
                            }
                        }
                        Err(e) => r.bad(format!("testul de viteză a eșuat: {e:#}")),
                    }
                }
            }
        }
    } else {
        println!("\n(Pentru încărcarea modelului și testul de viteză: pfh check --full)");
    }

    println!("\nRezultat: {} probleme, {} avertismente.", r.problems, r.warnings);
    Ok(if r.problems > 0 { 1 } else { 0 })
}
