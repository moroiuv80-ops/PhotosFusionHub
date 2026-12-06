//! Persoane: detecția (YuNet) și vectorul (SFace) fețelor, 100% offline, cu ONNX Runtime-ul existent.
//! Modele fp32 din OpenCV Zoo, în `models/faces/` (vezi MODEL.md). Opționale: fără ele funcția rămâne oprită.

use anyhow::{anyhow, Result};
use image::{imageops::FilterType, RgbImage};
use ort::{session::Session, value::Tensor};
use std::sync::Mutex;

use crate::config::Config;
use crate::util::dot;

/// YuNet are intrarea fixă 640×640 (BGR, 0–255); imaginea se pune în colțul din stânga-sus, restul rămâne 0.
const DET: usize = 640;
const SCORE_MIN: f32 = 0.7;
/// Se schimbă când se schimbă detecția: pozele deja analizate se reiau (persoanele cu nume rămân).
pub const VERSION: &str = "2";
/// Imaginea pentru fețe se decodează la cel mult atât (latura mare); căutarea folosește 1024, prea puțin pentru fețele mici din grupuri.
pub const MAX_SIDE: u32 = 2048;
/// Pasul dintre dale (latura e `DET`): rămân 160 px de suprapunere, cât să nu fie tăiate fețele mai mici de atât.
const STEP: u32 = 480;
const NMS_IOU: f32 = 0.3;
/// Fețele mai mici de atât (pixeli, pe imaginea analizată de cel mult 1024 px) se ignoră: vectorul lor nu e de încredere.
pub const MIN_FACE: f32 = 40.0;
/// Cosinusul minim ca o față nouă să intre într-un grup existent. OpenCV recomandă 0,363 pentru „aceeași persoană” pe perechi, dar la
/// grupare (față față de media grupului) pe 1.212 poze reale amesteca persoane (mai ales în fotografii vechi scanate); la 0,45 grupurile
/// moderne ies curate. O unire greșită nu se poate desface, un grup dublat se poate uni din interfață: de aceea pragul e strict.
pub const MATCH: f32 = 0.45;
const FACE: usize = 112;
/// Pozițiile ochilor, nasului și colțurilor gurii în fața aliniată de 112×112 (șablonul ArcFace folosit de SFace).
const TEMPLATE: [(f32, f32); 5] = [(38.2946, 51.6963), (73.5318, 51.5014), (56.0252, 71.7366), (41.5493, 92.3655), (70.7299, 92.2041)];

#[derive(Debug, Clone)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    /// ochiul drept al persoanei (stânga în imagine), ochiul stâng, nas, colțul drept și stâng al gurii
    pub lm: [(f32, f32); 5],
}

pub struct FaceModels {
    det: Mutex<Session>,
    rec: Mutex<Session>,
}

fn open(env: &ort::environment::Environment, p: &std::path::Path, threads: usize) -> Result<Session> {
    let mut b = Session::builder(env).map_err(|e| anyhow!("{e}"))?.with_intra_threads(threads).map_err(|e| anyhow!("{e}"))?;
    b.commit_from_file(p).map_err(|e| anyhow!("încărcare {}: {e}", p.display()))
}

/// Modelele există în `models/faces/`?
pub fn available(cfg: &Config) -> bool {
    let d = cfg.faces_dir();
    d.join("yunet.onnx").is_file() && d.join("sface.onnx").is_file()
}

impl FaceModels {
    pub fn load(cfg: &Config) -> Result<Self> {
        if !available(cfg) {
            return Err(anyhow!("lipsesc modelele de fețe din {} (yunet.onnx, sface.onnx) — vezi MODEL.md", cfg.faces_dir().display()));
        }
        let threads = match cfg.ort_threads {
            0 => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
            n => n,
        };
        let env = crate::embed::environment().map_err(|e| anyhow!("{e}"))?;
        let d = cfg.faces_dir();
        Ok(Self { det: Mutex::new(open(&env, &d.join("yunet.onnx"), threads)?), rec: Mutex::new(open(&env, &d.join("sface.onnx"), threads)?) })
    }

    /// Fețele dintr-o imagine (coordonate în pixelii imaginii), cele mici sau nesigure excluse.
    /// Trecere pe imaginea întreagă (coborâtă la 640) + una pe dale de 640×640 la scară nativă: o față mică dintr-o poză de grup
    /// ajungea la 1/3–1/2 din mărime la coborâre și se pierdea.
    pub fn detect(&self, img: &RgbImage) -> Result<Vec<Face>> {
        self.detect_with(img, SCORE_MIN, true)
    }

    pub fn detect_with(&self, img: &RgbImage, score_min: f32, tiles: bool) -> Result<Vec<Face>> {
        let (w, h) = img.dimensions();
        let d = DET as u32;
        let mut all = self.pass(img, score_min)?;
        if tiles && w.max(h) * 4 > d * 5 {
            let starts = |len: u32| -> Vec<u32> {
                let mut v: Vec<u32> = (0..).map(|i| i * STEP).take_while(|s| s + d < len).collect();
                v.push(len.saturating_sub(d));
                v
            };
            let (tw, th) = (d.min(w), d.min(h));
            for &ty in &starts(h) {
                for &tx in &starts(w) {
                    let tile = image::imageops::crop_imm(img, tx, ty, tw, th).to_image();
                    for mut f in self.pass(&tile, score_min)? {
                        // față lipită de o margine interioară a dalei = tăiată: o prinde dala vecină sau trecerea globală
                        let cut = (f.x < 3.0 && tx > 0) || (f.y < 3.0 && ty > 0) || (f.x + f.w > tw as f32 - 3.0 && tx + tw < w) || (f.y + f.h > th as f32 - 3.0 && ty + th < h);
                        if !cut {
                            (f.x, f.y) = (f.x + tx as f32, f.y + ty as f32);
                            f.lm.iter_mut().for_each(|p| *p = (p.0 + tx as f32, p.1 + ty as f32));
                            all.push(f);
                        }
                    }
                }
            }
        }
        let mut faces = nms(all);
        faces.retain(|f| f.w.min(f.h) >= MIN_FACE && f.x + f.w > 0.0 && f.y + f.h > 0.0 && f.x < w as f32 && f.y < h as f32);
        Ok(faces)
    }

    /// O trecere YuNet pe o imagine (coborâtă la cel mult 640); casete în pixelii ei, fără filtrul de mărime.
    fn pass(&self, img: &RgbImage, score_min: f32) -> Result<Vec<Face>> {
        let (w, h) = img.dimensions();
        let s = DET as f32 / w.max(h) as f32;
        let (nw, nh) = (((w as f32 * s).round() as u32).clamp(1, DET as u32), ((h as f32 * s).round() as u32).clamp(1, DET as u32));
        let small = image::imageops::resize(img, nw, nh, FilterType::Triangle);
        let plane = DET * DET;
        let mut data = vec![0f32; 3 * plane];
        for (x, y, p) in small.enumerate_pixels() {
            let i = y as usize * DET + x as usize;
            (data[i], data[plane + i], data[2 * plane + i]) = (p[2] as f32, p[1] as f32, p[0] as f32); // BGR
        }
        let mut sess = self.det.lock().map_err(|_| anyhow!("lock otrăvit"))?;
        let out = sess.run(ort::inputs!["input" => Tensor::from_array(([1usize, 3, DET, DET], data))?])?;
        let mut found = vec![];
        for stride in [8usize, 16, 32] {
            let get = |k: &str| -> Result<Vec<f32>> { Ok(out[format!("{k}_{stride}").as_str()].try_extract_tensor::<f32>()?.1.to_vec()) };
            found.extend(decode_stride(&get("cls")?, &get("obj")?, &get("bbox")?, &get("kps")?, stride, score_min));
        }
        let mut faces = nms(found);
        for f in &mut faces {
            (f.x, f.y, f.w, f.h) = (f.x / s, f.y / s, f.w / s, f.h / s);
            f.lm.iter_mut().for_each(|p| *p = (p.0 / s, p.1 / s));
        }
        Ok(faces)
    }

    /// Vectorul normalizat (128) al unei fețe găsite de `detect` în aceeași imagine.
    pub fn embed(&self, img: &RgbImage, f: &Face) -> Result<Vec<f32>> {
        let data = align(img, &f.lm);
        let mut sess = self.rec.lock().map_err(|_| anyhow!("lock otrăvit"))?;
        let out = sess.run(ort::inputs!["data" => Tensor::from_array(([1usize, 3, FACE, FACE], data))?])?;
        let (_, v) = out[0].try_extract_tensor::<f32>()?;
        Ok(unit(v.to_vec()))
    }
}

/// Ieșirile YuNet pentru un pas (8/16/32): celulă `i` = rând·n + coloană, n = 640 / pas.
fn decode_stride(cls: &[f32], obj: &[f32], bbox: &[f32], kps: &[f32], stride: usize, score_min: f32) -> Vec<Face> {
    let (n, st) = (DET / stride, stride as f32);
    let mut v = vec![];
    for i in 0..cls.len().min(obj.len()) {
        let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
        if score < score_min {
            continue;
        }
        let (r, c) = ((i / n) as f32, (i % n) as f32);
        let b = &bbox[4 * i..4 * i + 4];
        let (cx, cy, bw, bh) = ((c + b[0]) * st, (r + b[1]) * st, b[2].exp() * st, b[3].exp() * st);
        let k = &kps[10 * i..10 * i + 10];
        let lm = std::array::from_fn(|j| ((c + k[2 * j]) * st, (r + k[2 * j + 1]) * st));
        v.push(Face { x: cx - bw / 2.0, y: cy - bh / 2.0, w: bw, h: bh, score, lm });
    }
    v
}

fn iou(a: &Face, b: &Face) -> f32 {
    let (iw, ih) = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x), (a.y + a.h).min(b.y + b.h) - a.y.max(b.y));
    if iw <= 0.0 || ih <= 0.0 {
        return 0.0;
    }
    let i = iw * ih;
    i / (a.w * a.h + b.w * b.h - i)
}

/// Cât din fața mai mică acoperă cealaltă: aceeași față văzută la două scări dă casete cu IoU mic, dar una stă în cealaltă.
fn inside(a: &Face, b: &Face) -> f32 {
    let (iw, ih) = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x), (a.y + a.h).min(b.y + b.h) - a.y.max(b.y));
    if iw <= 0.0 || ih <= 0.0 {
        return 0.0;
    }
    iw * ih / (a.w * a.h).min(b.w * b.h)
}

fn nms(mut v: Vec<Face>) -> Vec<Face> {
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Face> = vec![];
    for f in v {
        if keep.iter().all(|k| iou(k, &f) < NMS_IOU && inside(k, &f) < 0.7) {
            keep.push(f);
        }
    }
    keep
}

/// Transformarea de similaritate (rotație + scală + translație) care duce reperele în șablon: dst = [a −b; b a]·src + t.
fn similarity(src: &[(f32, f32); 5]) -> (f32, f32, f32, f32) {
    let mean = |p: &[(f32, f32); 5]| (p.iter().map(|q| q.0).sum::<f32>() / 5.0, p.iter().map(|q| q.1).sum::<f32>() / 5.0);
    let ((msx, msy), (mdx, mdy)) = (mean(src), mean(&TEMPLATE));
    let (mut na, mut nb, mut den) = (0f32, 0f32, 0f32);
    for (s, d) in src.iter().zip(&TEMPLATE) {
        let (xs, ys, xd, yd) = (s.0 - msx, s.1 - msy, d.0 - mdx, d.1 - mdy);
        na += xs * xd + ys * yd;
        nb += xs * yd - ys * xd;
        den += xs * xs + ys * ys;
    }
    let (a, b) = (na / den.max(1e-6), nb / den.max(1e-6));
    (a, b, mdx - (a * msx - b * msy), mdy - (b * msx + a * msy))
}

/// Fața aliniată 112×112, RGB 0–255, plan cu plan (NCHW) — intrarea SFace.
fn align(img: &RgbImage, lm: &[(f32, f32); 5]) -> Vec<f32> {
    let (a, b, tx, ty) = similarity(lm);
    let det = (a * a + b * b).max(1e-9);
    let (w, h) = (img.width() as i32, img.height() as i32);
    let plane = FACE * FACE;
    let mut out = vec![0f32; 3 * plane];
    for v in 0..FACE {
        for u in 0..FACE {
            let (dx, dy) = (u as f32 - tx, v as f32 - ty);
            let (sx, sy) = ((a * dx + b * dy) / det, (-b * dx + a * dy) / det);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let px = |x: i32, y: i32, c: usize| if x < 0 || y < 0 || x >= w || y >= h { 0.0 } else { img.get_pixel(x as u32, y as u32)[c] as f32 };
            for c in 0..3 {
                let (x, y) = (x0 as i32, y0 as i32);
                out[c * plane + v * FACE + u] = (px(x, y, c) * (1.0 - fx) + px(x + 1, y, c) * fx) * (1.0 - fy) + (px(x, y + 1, c) * (1.0 - fx) + px(x + 1, y + 1, c) * fx) * fy;
            }
        }
    }
    out
}

/// Decupaj pătrat în jurul feței (JPEG mic) pentru ecranul „Persoane”.
pub fn crop_jpeg(img: &RgbImage, f: &Face) -> Result<Vec<u8>> {
    let side = (f.w.max(f.h) * 1.6).min(img.width().min(img.height()) as f32).max(8.0);
    let x = (f.x + f.w / 2.0 - side / 2.0).clamp(0.0, img.width() as f32 - side);
    let y = (f.y + f.h / 2.0 - side / 2.0).clamp(0.0, img.height() as f32 - side);
    let c = image::imageops::crop_imm(img, x as u32, y as u32, side as u32, side as u32).to_image();
    let small = image::imageops::resize(&c, 96, 96, FilterType::Triangle);
    let mut buf = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80).encode_image(&small)?;
    Ok(buf)
}

pub fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= n);
    v
}

/// Persoanele cunoscute (id + suma vectorilor fețelor lor): o față nouă primește persoana cea mai apropiată sau una nouă.
#[derive(Default)]
pub struct PeopleIndex {
    pub ids: Vec<i64>,
    pub sums: Vec<Vec<f32>>,
}

impl PeopleIndex {
    /// (poziția, cosinusul) celei mai apropiate persoane, dacă trece de prag. `v` e normalizat.
    pub fn best(&self, v: &[f32]) -> Option<(usize, f32)> {
        self.best_at(v, MATCH)
    }

    pub fn best_at(&self, v: &[f32], min: f32) -> Option<(usize, f32)> {
        self.sums
            .iter()
            .enumerate()
            .map(|(i, s)| (i, dot(v, s) / dot(s, s).sqrt().max(1e-12)))
            .filter(|(_, c)| *c >= min)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    pub fn add_to(&mut self, i: usize, v: &[f32]) {
        self.sums[i].iter_mut().zip(v).for_each(|(a, b)| *a += b);
    }

    pub fn push(&mut self, id: i64, v: &[f32]) {
        self.ids.push(id);
        self.sums.push(v.to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn face(x: f32, y: f32, w: f32, h: f32, score: f32) -> Face {
        Face { x, y, w, h, score, lm: TEMPLATE }
    }

    #[test]
    fn overlap_measures() {
        let a = face(0.0, 0.0, 10.0, 10.0, 1.0);
        assert!((iou(&a, &a) - 1.0).abs() < 1e-6);
        assert_eq!(iou(&a, &face(20.0, 0.0, 10.0, 10.0, 1.0)), 0.0, "casete disjuncte");
        assert_eq!(iou(&a, &face(10.0, 0.0, 10.0, 10.0, 1.0)), 0.0, "doar muchie comună");
        // o față mică în interiorul uneia mari: IoU mic, dar `inside` = 1
        let small = face(2.0, 2.0, 4.0, 4.0, 1.0);
        assert!(iou(&a, &small) < 0.2 && (inside(&a, &small) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn nms_keeps_best_and_drops_duplicates() {
        let v = vec![face(0.0, 0.0, 10.0, 10.0, 0.6), face(1.0, 1.0, 10.0, 10.0, 0.9), face(2.0, 2.0, 4.0, 4.0, 0.7), face(50.0, 50.0, 10.0, 10.0, 0.5)];
        let k = nms(v);
        assert_eq!(k.iter().map(|f| f.score).collect::<Vec<_>>(), vec![0.9, 0.5], "rămân cea mai bună și fața separată");
        assert!(nms(vec![]).is_empty());
    }

    #[test]
    fn unit_normalizes_and_survives_zero() {
        let u = unit(vec![3.0, 4.0]);
        assert!((u[0] - 0.6).abs() < 1e-6 && (u[1] - 0.8).abs() < 1e-6);
        assert!(unit(vec![0.0; 4]).iter().all(|x| *x == 0.0), "vectorul nul nu produce NaN");
    }

    #[test]
    fn align_outputs_a_112_nchw_plane_even_when_landmarks_leave_the_image() {
        let img = RgbImage::from_pixel(40, 40, image::Rgb([200, 100, 50]));
        let out = align(&img, &TEMPLATE);
        assert_eq!(out.len(), 3 * FACE * FACE);
        assert!(out.iter().all(|v| v.is_finite() && (0.0..=255.0).contains(v)));
        let far: [(f32, f32); 5] = std::array::from_fn(|i| (TEMPLATE[i].0 + 5000.0, TEMPLATE[i].1 - 5000.0));
        assert!(align(&img, &far).iter().all(|v| v.is_finite()), "repere în afara pozei nu dau NaN sau panică");
    }

    #[test]
    fn template_maps_to_itself() {
        let (a, b, tx, ty) = similarity(&TEMPLATE);
        assert!((a - 1.0).abs() < 1e-4 && b.abs() < 1e-4 && tx.abs() < 1e-2 && ty.abs() < 1e-2, "{a} {b} {tx} {ty}");
    }

    #[test]
    fn similarity_undoes_scale_rotation_and_shift() {
        // reperele „fotografiate” de 2 ori mai mari, rotite 90° și mutate
        let src: [(f32, f32); 5] = std::array::from_fn(|i| (500.0 - 2.0 * TEMPLATE[i].1, 300.0 + 2.0 * TEMPLATE[i].0));
        let (a, b, tx, ty) = similarity(&src);
        for (s, d) in src.iter().zip(&TEMPLATE) {
            let (x, y) = (a * s.0 - b * s.1 + tx, b * s.0 + a * s.1 + ty);
            assert!((x - d.0).abs() < 1e-2 && (y - d.1).abs() < 1e-2, "{x},{y} vs {d:?}");
        }
    }

    #[test]
    fn decodes_one_cell_and_suppresses_overlaps() {
        let n = DET / 32;
        let mut cls = vec![0f32; n * n];
        let obj = vec![1f32; n * n];
        let mut bbox = vec![0f32; n * n * 4];
        let kps = vec![0f32; n * n * 10];
        cls[3 * n + 5] = 0.95; // rând 3, coloană 5
        bbox[4 * (3 * n + 5) + 2] = (64.0f32 / 32.0).ln(); // lățime 64
        bbox[4 * (3 * n + 5) + 3] = (64.0f32 / 32.0).ln();
        let v = decode_stride(&cls, &obj, &bbox, &kps, 32, SCORE_MIN);
        assert_eq!(v.len(), 1);
        assert!((v[0].x - (5.0 * 32.0 - 32.0)).abs() < 1e-3 && (v[0].w - 64.0).abs() < 1e-3);
        let mut twin = v[0].clone();
        twin.score = 0.9;
        twin.x += 4.0;
        assert_eq!(nms(vec![twin, v[0].clone()]).len(), 1, "două casete aproape identice rămân una");
    }

    #[test]
    fn people_index_matches_close_vectors_only() {
        let mut idx = PeopleIndex::default();
        let a = unit(vec![1.0; 128]);
        assert!(idx.best(&a).is_none());
        idx.push(7, &a);
        let mut close = vec![1.0; 128];
        close[0] = 3.0;
        assert_eq!(idx.best(&unit(close)).map(|x| x.0), Some(0));
        let mut far = vec![0.0; 128];
        far[5] = 1.0;
        assert!(idx.best(&far).is_none());
    }

    /// Măsurătoare pe poze reale: `cargo test --release --lib face_recall -- --ignored --nocapture` (PFH_DIR = folder, PFH_N = câte poze).
    #[test]
    #[ignore]
    fn face_recall() {
        let dir = std::env::var("PFH_DIR").unwrap_or("photos".into());
        let n: usize = std::env::var("PFH_N").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        let m = FaceModels::load(&Config::from_env()).unwrap();
        let mut files = vec![];
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { stack.push(p) } else if matches!(p.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref(), Some("jpg" | "jpeg" | "png")) { files.push(p) }
            }
        }
        files.sort();
        let step = (files.len() / n).max(1);
        let mut tot = [0usize; 4];
        let mut gained = 0;
        for p in files.iter().step_by(step).take(n) {
            let data = std::fs::read(p).unwrap();
            let (Ok(small), Ok(big)) = (crate::embed::preprocess::load_from_bytes_max(&data, 1024), crate::embed::preprocess::load_from_bytes_max(&data, MAX_SIDE)) else { continue };
            let c = [m.detect_with(&small, SCORE_MIN, false).unwrap().len(), m.detect_with(&big, SCORE_MIN, true).unwrap().len(), m.detect_with(&big, 0.7, true).unwrap().len(), m.detect_with(&big, 0.6, true).unwrap().len()];
            if c[1] != c[0] { println!("{} : {:?}", p.display(), c); gained += 1 }
            for i in 0..4 { tot[i] += c[i] }
        }
        println!("old(1024,global) | new(2048,tiles) | new+0.7 | new+0.6 = {tot:?}; photos that differ: {gained}");
    }

    /// Desenează casetele găsite pe o poză (PFH_FILE) în PFH_OUT, ca să se vadă cu ochiul.
    #[test]
    #[ignore]
    fn face_draw() {
        let (Ok(f), Ok(out)) = (std::env::var("PFH_FILE"), std::env::var("PFH_OUT")) else { return };
        let m = FaceModels::load(&Config::from_env()).unwrap();
        let mut img = crate::embed::preprocess::load_from_bytes_max(&std::fs::read(f).unwrap(), MAX_SIDE).unwrap();
        let min: f32 = std::env::var("PFH_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(SCORE_MIN);
        for f in m.detect_with(&img, min, true).unwrap() {
            println!("{:.0},{:.0} {:.0}x{:.0} score {:.2}", f.x, f.y, f.w, f.h, f.score);
            let (x0, y0, x1, y1) = (f.x.max(0.0) as u32, f.y.max(0.0) as u32, ((f.x + f.w) as u32).min(img.width() - 1), ((f.y + f.h) as u32).min(img.height() - 1));
            for t in 0..3 {
                for x in x0..=x1 { img.put_pixel(x, (y0 + t).min(y1), image::Rgb([255, 0, 0])); img.put_pixel(x, y1.saturating_sub(t), image::Rgb([255, 0, 0])) }
                for y in y0..=y1 { img.put_pixel((x0 + t).min(x1), y, image::Rgb([255, 0, 0])); img.put_pixel(x1.saturating_sub(t), y, image::Rgb([255, 0, 0])) }
            }
        }
        img.save(out).unwrap();
    }

    #[test]
    fn crop_stays_inside_the_image() {
        let img = RgbImage::from_pixel(200, 100, image::Rgb([9, 9, 9]));
        let f = Face { x: 180.0, y: 80.0, w: 40.0, h: 40.0, score: 1.0, lm: TEMPLATE };
        let jpg = crop_jpeg(&img, &f).unwrap();
        assert_eq!(&jpg[..2], &[0xff, 0xd8]);
    }
}
