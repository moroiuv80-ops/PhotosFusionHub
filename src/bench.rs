//! Test de viteză pe calculatorul tău, cu modelul real.
//!
//! Ia câteva poze reprezentative din folderele scanate (fără să scrie nimic în index), măsoară decodarea și embedding-ul și
//! estimează cât ar dura indexarea a 1.000 / 10.000 / 50.000 de poze. Rulează aceeași măsurătoare și cu un buget mai mic de
//! „soft tokens” (70), ca să vezi câștigul de viteză înainte să te angajezi la o indexare de ore.

use anyhow::{anyhow, Result};
use image::RgbImage;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::config::{self, Config};
use crate::duplicates::Rng;
use crate::embed::{preprocess, Embed};
use crate::op_error::OpError;
use crate::indexer::Indexer;
use crate::logbus::log;
use crate::media;

const SIZES: [u64; 3] = [1000, 10000, 50000];

pub fn fmt_duration(sec: f64) -> String {
    let s = sec as u64;
    if s < 90 {
        format!("{s} s")
    } else if s < 5400 {
        format!("{} min", s / 60)
    } else {
        let h = sec / 3600.0;
        if h < 48.0 { format!("{h:.1} ore") } else { format!("{:.1} zile", h / 24.0) }
    }
}

pub fn sample_paths(folders: &[String], n: usize, pool: usize) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    'roots: for root in folders {
        let walker = walkdir::WalkDir::new(root).into_iter().filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let n = e.file_name().to_string_lossy().to_lowercase();
            !config::SKIP_DIRS.contains(&n.as_str()) && !n.starts_with('.')
        });
        for e in walker.flatten() {
            if e.file_type().is_file() {
                let ext = e.path().extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase())).unwrap_or_default();
                if config::IMAGE_EXTS.contains(&ext.as_str()) {
                    found.push(e.path().to_string_lossy().into_owned());
                }
            }
            if found.len() >= pool {
                break 'roots;
            }
        }
    }
    let idx = Rng(0x2545_F491_4F6C_DD1D).choose(found.len(), n);
    idx.into_iter().map(|i| found[i].clone()).collect()
}

/// Debit efectiv: decodarea (în paralel pe `workers` thread-uri) se suprapune cu modelul.
fn estimate(embed_s: f64, decode_s: f64, workers: usize) -> Value {
    let per = embed_s.max(decode_s / workers.max(1) as f64);
    let eta: serde_json::Map<String, Value> = SIZES.iter().map(|n| (n.to_string(), json!(fmt_duration(*n as f64 * per)))).collect();
    json!({"imgs_per_s": if per > 0.0 { ((1.0 / per) * 100.0).round() / 100.0 } else { 0.0 }, "eta": eta})
}

fn cos(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (*x as f64) * (*y as f64)).sum()
}

/// Cât din cei k vecini cei mai apropiați ai fiecărei poze (în eșantion) sunt aceiași în ambele variante (0–1).
fn neighbor_overlap(a: &[Vec<f32>], b: &[Vec<f32>], k: usize) -> Option<f64> {
    let n = a.len();
    if n < k + 2 {
        return None;
    }
    let top = |m: &[Vec<f32>], i: usize| -> Vec<usize> {
        let mut s: Vec<(usize, f64)> = (0..n).filter(|j| *j != i).map(|j| (j, cos(&m[i], &m[j]))).collect();
        s.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal));
        s.into_iter().take(k).map(|x| x.0).collect()
    };
    let total: f64 = (0..n).map(|i| {
        let (ta, tb) = (top(a, i), top(b, i));
        ta.iter().filter(|x| tb.contains(x)).count() as f64 / k as f64
    }).sum();
    Some(total / n as f64)
}

pub(crate) fn fidelity(v: &[Vec<f32>], r: &[Vec<f32>]) -> Value {
    let c: Vec<f64> = v.iter().zip(r).map(|(a, b)| cos(a, b)).collect();
    let mean = c.iter().sum::<f64>() / c.len() as f64;
    let min = c.iter().cloned().fold(f64::INFINITY, f64::min);
    let ov = neighbor_overlap(v, r, 3);
    json!({"cos_mean": (mean * 1e4).round() / 1e4, "cos_min": (min * 1e4).round() / 1e4, "overlap": ov.map(|o| (o * 1e3).round() / 1e3)})
}

fn decode(path: &str) -> Result<RgbImage> {
    let img = media::load_oriented(Path::new(path))?;
    Ok(preprocess::fit_embed_side(&img))
}

fn time_embed(emb: &dyn Embed, imgs: &[RgbImage], tokens: usize, batch: usize) -> Result<(f64, Vec<Vec<f32>>)> {
    let t = Instant::now();
    let mut out = vec![];
    for c in imgs.chunks(batch.max(1)) {
        out.extend(emb.embed_images_tokens(c, tokens)?);
    }
    Ok((t.elapsed().as_secs_f64() / imgs.len() as f64, out))
}

/// Vectori salvați ca referință pentru comparații „fără pierderi”: `u32` dimensiune, apoi vectorii `f32` (little-endian).
pub fn save_vectors(path: &Path, v: &[Vec<f32>]) -> Result<()> {
    let d = v.first().map_or(0, |x| x.len());
    let mut buf = Vec::with_capacity(4 + v.len() * d * 4);
    buf.extend((d as u32).to_le_bytes());
    v.iter().flatten().for_each(|x| buf.extend(x.to_le_bytes()));
    std::fs::write(path, buf)?;
    Ok(())
}

pub fn load_vectors(path: &Path) -> Result<Vec<Vec<f32>>> {
    let b = std::fs::read(path)?;
    let d = b.get(..4).map(|h| u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize).filter(|d| *d > 0).ok_or_else(|| anyhow!("fișier de vectori invalid"))?;
    let body = &b[4..];
    if body.len() % (d * 4) != 0 {
        return Err(anyhow!("fișier de vectori trunchiat"));
    }
    Ok(body.chunks(d * 4).map(|c| c.chunks(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect()).collect())
}

pub fn run(emb: &dyn Embed, cfg: &Config, paths: &[String]) -> Result<Value> {
    run_with(emb, cfg, paths, None, None)
}

/// `reference`: vectori salvați anterior (aceleași poze, aceeași ordine) față de care se măsoară fidelitatea bugetului curent.
/// `save`: unde se scriu vectorii bugetului curent.
pub fn run_with(emb: &dyn Embed, cfg: &Config, paths: &[String], reference: Option<&[Vec<f32>]>, save: Option<&Path>) -> Result<Value> {
    if paths.is_empty() {
        return Err(anyhow!("Nu am găsit poze în folderele scanate."));
    }
    let t0 = Instant::now();
    let imgs: Vec<RgbImage> = paths.iter().filter_map(|p| decode(p).ok()).collect();
    if imgs.is_empty() {
        return Err(anyhow!("Nicio poză nu a putut fi citită."));
    }
    let decode_s = t0.elapsed().as_secs_f64() / imgs.len() as f64;
    emb.wait_ready()?;
    emb.warm_up(true)?; // grafurile vision se încarcă la cerere: încărcarea lor nu are ce căuta în timpii măsurați (nici cea a bugetului 70)
    emb.embed_images_tokens(&imgs[..1], cfg.image_soft_tokens as usize)?; // încălzire (inițializări leneșe), nemăsurată
    let mut tokens: Vec<usize> = vec![cfg.image_soft_tokens as usize, 70];
    tokens.sort_by(|a, b| b.cmp(a));
    tokens.dedup();
    let (mut runs, mut vecs): (Vec<Value>, Vec<Vec<Vec<f32>>>) = (vec![], vec![]);
    for tk in &tokens {
        let (s, v) = time_embed(emb, &imgs, *tk, cfg.batch_size)?;
        let mut r = estimate(s, decode_s, cfg.prep_workers);
        r["tokens"] = json!(tk);
        r["current"] = json!(*tk == cfg.image_soft_tokens as usize);
        r["embed_ms"] = json!((s * 1e4).round() / 10.0);
        runs.push(r);
        vecs.push(v);
    }
    for (i, r) in runs.iter_mut().enumerate() {
        r["ref_tokens"] = json!(tokens[0]);
        r["fid"] = if i == 0 { Value::Null } else { fidelity(&vecs[i], &vecs[0]) };
    }
    let cur = tokens.iter().position(|tk| *tk == cfg.image_soft_tokens as usize).unwrap_or(0);
    if let Some(p) = save {
        save_vectors(p, &vecs[cur])?;
    }
    if let Some(r) = reference {
        if r.len() != vecs[cur].len() {
            return Err(anyhow!("referința are {} vectori, testul {}: alt eșantion de poze", r.len(), vecs[cur].len()));
        }
        runs[cur]["vs_ref"] = fidelity(&vecs[cur], r);
    }
    Ok(json!({"n": imgs.len(), "decode_ms": (decode_s * 1e4).round() / 10.0, "workers": cfg.prep_workers, "batch": cfg.batch_size,
              "device": "CPU · float32",
              "runs": runs, "threads": null, "quant": Value::Null}))
}

#[derive(Debug, Clone, Serialize)]
pub struct BenchState {
    pub running: bool,
    pub phase: String,
    pub result: Option<Value>,
    pub error: Option<String>,
}

pub struct BenchJob {
    emb: Arc<dyn Embed>,
    cfg: Arc<Config>,
    indexer: Arc<Indexer>,
    state: Mutex<BenchState>,
}

impl BenchJob {
    pub fn new(emb: Arc<dyn Embed>, cfg: Arc<Config>, indexer: Arc<Indexer>) -> Arc<Self> {
        Arc::new(BenchJob { emb, cfg, indexer, state: Mutex::new(BenchState { running: false, phase: "idle".into(), result: None, error: None }) })
    }

    pub fn snapshot(&self) -> BenchState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, f: impl FnOnce(&mut BenchState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub fn start(self: &Arc<Self>, n: i64) -> Result<()> {
        if self.snapshot().running {
            return Err(anyhow::Error::new(OpError::Busy("Un test de viteză rulează deja.".into())));
        }
        if self.indexer.snapshot().running {
            return Err(anyhow::Error::new(OpError::Busy("Oprește indexarea înainte de testul de viteză (altfel măsurătoarea e falsă).".into())));
        }
        self.set(|s| *s = BenchState { running: true, phase: "Pregătesc pozele…".into(), result: None, error: None });
        let me = Arc::clone(self);
        let n = n.clamp(2, 64) as usize;
        std::thread::spawn(move || me.work(n));
        Ok(())
    }

    fn work(self: Arc<Self>, n: usize) {
        let res = {
            let folders: Vec<String> = self.cfg.get_folders().into_iter().filter(|f| Path::new(f).is_dir()).collect();
            let paths = sample_paths(&folders, n, 600);
            self.set(|s| s.phase = "Încarc modelul și măsor (poate dura câteva minute pe CPU)…".into());
            run(self.emb.as_ref(), &self.cfg, &paths)
        };
        match res {
            Ok(r) => {
                log(format!("Test de viteză: {} poze/s pe {} poze.", r["runs"][0]["imgs_per_s"], r["n"]));
                self.set(|s| s.result = Some(r));
            }
            Err(e) => {
                log(format!("Test de viteză: EROARE: {e}"));
                self.set(|s| s.error = Some(e.to_string()));
            }
        }
        self.set(|s| {
            s.running = false;
            s.phase = "gata".into();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_vectors_roundtrip_and_reject_garbage() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("ref.bin");
        let v = vec![vec![0.5f32, -1.25, 3.0], vec![0.0, 1e-7, -2.5]];
        save_vectors(&p, &v).unwrap();
        assert_eq!(load_vectors(&p).unwrap(), v);
        let f = fidelity(&v, &v);
        assert!(!f["cos_min"].as_f64().unwrap().is_nan());
        std::fs::write(&p, [3u8, 0, 0, 0, 1, 2, 3]).unwrap();
        assert!(load_vectors(&p).is_err());
        std::fs::write(&p, [1u8]).unwrap();
        assert!(load_vectors(&p).is_err());
    }

    #[test]
    fn durations_like_python() {
        assert_eq!(fmt_duration(30.0), "30 s");
        assert_eq!(fmt_duration(89.0), "89 s");
        assert_eq!(fmt_duration(600.0), "10 min");
        assert_eq!(fmt_duration(5400.0), "1.5 ore");
        assert_eq!(fmt_duration(3.0 * 86400.0), "3.0 zile");
    }

    #[test]
    fn estimate_overlaps_decode_with_model() {
        // modelul e mai lent (0.5 s) decât decodarea pe 4 thread-uri (0.4/4): debitul îl dă modelul
        let e = estimate(0.5, 0.4, 4);
        assert_eq!(e["imgs_per_s"], 2.0);
        assert_eq!(e["eta"]["1000"], "8 min");
        // decodarea e blocajul
        assert_eq!(estimate(0.01, 0.4, 2)["imgs_per_s"], 5.0);
    }

    #[test]
    fn fidelity_of_identical_and_shuffled_vectors() {
        let a: Vec<Vec<f32>> = (0..8).map(|i| { let t = i as f32 * 0.4; vec![t.cos(), t.sin()] }).collect();
        let f = fidelity(&a, &a);
        assert_eq!((f["cos_mean"].as_f64(), f["cos_min"].as_f64(), f["overlap"].as_f64()), (Some(1.0), Some(1.0), Some(1.0)));
        assert!(neighbor_overlap(&a[..3], &a[..3], 3).is_none()); // prea puține poze
        let mut b = a.clone();
        b.reverse();
        assert!(fidelity(&a, &b)["cos_mean"].as_f64().unwrap() < 1.0);
    }

    #[test]
    fn sampling_is_deterministic_and_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..20 {
            image::RgbImage::new(4, 4).save(tmp.path().join(format!("p{i}.png"))).unwrap();
        }
        std::fs::write(tmp.path().join("nota.txt"), b"x").unwrap();
        let roots = vec![tmp.path().to_string_lossy().into_owned()];
        let a = sample_paths(&roots, 5, 600);
        assert_eq!((a.len(), a.clone()), (5, sample_paths(&roots, 5, 600)));
        assert!(a.iter().all(|p| p.ends_with(".png")));
        assert_eq!(sample_paths(&roots, 50, 600).len(), 20);
    }
}
