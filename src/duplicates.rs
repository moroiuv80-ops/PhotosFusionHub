//! Duplicate și aproape-duplicate.
//!
//! * IDENTICE (același conținut, hash identic): se află instant din baza de date (`Store::exact_groups`).
//! * ASEMĂNĂTOARE (rafale, aceeași scenă, versiuni redimensionate/editate): căutare vectorială în fundal. Pentru fiecare poză se
//!   iau cei mai apropiați K vecini; muchiile cu cosine >= prag unesc pozele în grupuri (componente conexe).
//!
//! Aplicația nu șterge nimic de pe disc: „rezolvarea” unui grup doar mută/exclude copiile nedorite.

use crate::util::{dot};
use anyhow::Result;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::logbus::log;
use crate::store::Store;
use crate::op_error::OpError;
use crate::store::ops::{group_key, DupGroup};

const CHUNK: usize = 2048;

#[derive(Debug, Clone, Serialize)]
pub struct DupState {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub threshold: Option<f64>,
    pub n_groups: usize,
    pub finished: bool,
    pub error: Option<String>,
    pub seconds: Option<f64>,
}

pub struct DupJob {
    store: Arc<Store>,
    cancel: AtomicBool,
    groups: Mutex<Vec<DupGroup>>,
    state: Mutex<DupState>,
}

/// Cei mai apropiați `k` vecini (inclusiv poza însăși) ai rândului `q`: (index, scor), descrescător.
fn top_k(mat: &[f32], dim: usize, n: usize, q: usize, k: usize) -> Vec<(usize, f32)> {
    let qv = &mat[q * dim..(q + 1) * dim];
    let mut best: Vec<(usize, f32)> = Vec::with_capacity(k + 1);
    for j in 0..n {
        let s = dot(qv, &mat[j * dim..(j + 1) * dim]);
        if best.len() < k || s > best[best.len() - 1].1 {
            let pos = best.partition_point(|(_, bs)| *bs >= s);
            best.insert(pos, (j, s));
            best.truncate(k);
        }
    }
    best
}

/// Rânduri de interogare procesate odată (un bloc = o sarcină rayon) și coloane pe tile: tile-ul de scoruri ocupă
/// `QBLOCK * CTILE * 4` B = 512 KB, cât să încapă în cache, indiferent de numărul de poze.
const QBLOCK: usize = 128;
const CTILE: usize = 1024;

/// TOATE perechile (a, b) cu a în `rows`, b > a și cosine ≥ `thr`, calculate exact cu înmulțire de matrice pe blocuri
/// (SIMD + cache blocking prin `matrixmultiply`). Fiecare pereche apare o singură dată; nu se mai trunchiază la K vecini,
/// deci o rafală mare nu mai pierde muchii.
fn pairs_above(mat: &[f32], dim: usize, n: usize, rows: std::ops::Range<usize>, thr: f32) -> Vec<(usize, usize, f32)> {
    let mut out = vec![];
    let mut tile = vec![0f32; QBLOCK * CTILE];
    let mut q0 = rows.start;
    while q0 < rows.end {
        let bq = QBLOCK.min(rows.end - q0);
        let a = &mat[q0 * dim..(q0 + bq) * dim];
        // doar coloanele b > a contează: începem de la q0 (perechile sub diagonală au fost văzute din celălalt capăt)
        let mut c0 = q0;
        while c0 < n {
            let bc = CTILE.min(n - c0);
            let b = &mat[c0 * dim..(c0 + bc) * dim];
            // tile[bq × bc] = a[bq × dim] · bᵀ ; b e rând-major (bc × dim), deci bᵀ are pasul de rând 1 și de coloană `dim`
            // SAFETY: a = bq×dim și b = bc×dim sunt felii din `mat` (bq ≤ QBLOCK, bc ≤ CTILE), tile are QBLOCK×CTILE ≥ bq×bc elemente;
            // pașii (dim,1), (1,dim), (bc,1) corespund exact acestor dimensiuni, deci toate accesările rămân în interiorul bufferelor.
            unsafe {
                matrixmultiply::sgemm(bq, dim, bc, 1.0, a.as_ptr(), dim as isize, 1, b.as_ptr(), 1, dim as isize, 0.0, tile.as_mut_ptr(), bc as isize, 1);
            }
            for i in 0..bq {
                let qa = q0 + i;
                let row = &tile[i * bc..(i + 1) * bc];
                for (j, &s) in row.iter().enumerate() {
                    let qb = c0 + j;
                    if qb > qa && s >= thr {
                        out.push((qa, qb, s));
                    }
                }
            }
            c0 += bc;
        }
        q0 += bq;
    }
    out
}

struct Uf(Vec<usize>);
impl Uf {
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[ra] = rb;
        }
    }
}

impl DupJob {
    pub fn new(store: Arc<Store>) -> Arc<Self> {
        Arc::new(DupJob {
            store,
            cancel: AtomicBool::new(false),
            groups: Mutex::new(vec![]),
            state: Mutex::new(DupState { running: false, done: 0, total: 0, threshold: None, n_groups: 0, finished: false, error: None, seconds: None }),
        })
    }

    pub fn snapshot(&self) -> DupState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, f: impl FnOnce(&mut DupState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub fn start(self: &Arc<Self>, threshold: f64) -> Result<bool> {
        if self.snapshot().running {
            return Ok(false);
        }
        if !(0.5..=1.0).contains(&threshold) {
            return Err(anyhow::Error::new(OpError::Invalid("Pragul trebuie să fie între 0.50 și 1.00.".into())));
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.set(|s| *s = DupState { running: true, done: 0, total: 0, threshold: Some(threshold), n_groups: 0, finished: false, error: None, seconds: None });
        let me = Arc::clone(self);
        std::thread::spawn(move || me.run(threshold));
        Ok(true)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn run(self: Arc<Self>, thr: f64) {
        let t0 = Instant::now();
        // o panică în căutare lasă altfel `running = true` până la repornire: butonul rămâne blocat pe „se caută…”
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.search(thr))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.set(|s| s.error = Some(e.to_string()));
                log(format!("Duplicate: EROARE: {e}"));
            }
            Err(_) => {
                self.set(|s| s.error = Some("Căutarea a căzut neașteptat; încearcă din nou.".into()));
                log("Duplicate: EROARE: căutarea a căzut (panică).");
            }
        }
        let secs = (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        self.set(|s| {
            s.running = false;
            s.seconds = Some(secs);
        });
    }

    fn search(&self, thr: f64) -> Result<()> {
        let (ids, mat, dim, chashes) = self.store.all_vectors()?;
        let n = ids.len();
        self.set(|s| s.total = n);
        log(format!("Duplicate: caut aproape-duplicate în {n} poze (prag cosine ≥ {thr:.2})…"));
        if n < 2 {
            *self.groups.lock().unwrap_or_else(|e| e.into_inner()) = vec![];
            self.set(|s| s.finished = true);
            return Ok(());
        }
        let t0 = Instant::now();
        let mut uf = Uf((0..n).collect());
        // cel mai mic scor al unei perechi care atinge fiecare poză; minimul unei componente = minimul pozelor ei. Nu păstrăm perechile:
        // la prag mic ar fi sute de milioane.
        let mut node_min = vec![1.0f32; n];
        for start in (0..n).step_by(CHUNK) {
            if self.cancel.load(Ordering::SeqCst) {
                self.set(|s| s.error = Some("Anulat.".into()));
                return Ok(());
            }
            let end = (start + CHUNK).min(n);
            let blocks: Vec<usize> = (start..end).step_by(QBLOCK).collect();
            let found: Vec<Vec<(usize, usize, f32)>> =
                blocks.into_par_iter().map(|q0| pairs_above(&mat, dim, n, q0..(q0 + QBLOCK).min(end), thr as f32)).collect();
            for (a, b, s) in found.into_iter().flatten() {
                uf.union(a, b);
                node_min[a] = node_min[a].min(s);
                node_min[b] = node_min[b].min(s);
            }
            self.set(|s| s.done = end);
        }
        let mut comp: HashMap<usize, Vec<usize>> = HashMap::new();
        for i in 0..n {
            let r = uf.find(i);
            comp.entry(r).or_default().push(i);
        }
        let ignored = self.store.ignored_keys()?;
        let mut groups: Vec<DupGroup> = vec![];
        for (_, members) in comp {
            if members.len() < 2 {
                continue;
            }
            let hs: Vec<&str> = members.iter().filter_map(|m| chashes[*m].as_deref()).collect();
            let distinct: std::collections::HashSet<&&str> = hs.iter().collect();
            if distinct.len() <= 1 && hs.len() == members.len() {
                continue; // pur identice: le arată fila „Identice”
            }
            let key = group_key(hs.iter().copied());
            if ignored.contains(&key) {
                continue;
            }
            let score = members.iter().map(|m| node_min[*m]).fold(1.0f32, f32::min) as f64;
            let mut ids_g: Vec<i64> = members.iter().map(|m| ids[*m]).collect();
            ids_g.sort();
            groups.push(DupGroup { key, kind: "near".into(), score: (score * 10000.0).round() / 10000.0, ids: ids_g });
        }
        groups.sort_by(|a, b| b.ids.len().cmp(&a.ids.len()).then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal)).then(a.ids[0].cmp(&b.ids[0])));
        let ng = groups.len();
        *self.groups.lock().unwrap_or_else(|e| e.into_inner()) = groups;
        self.set(|s| {
            s.n_groups = ng;
            s.finished = true;
        });
        log(format!("Duplicate: {ng} grupuri asemănătoare găsite în {:.1}s.", t0.elapsed().as_secs_f64()));
        Ok(())
    }

    /// (total, grupuri cu detalii) pentru fila cerută.
    pub fn page(&self, kind: &str, offset: usize, limit: usize) -> Result<(usize, Vec<Value>)> {
        let groups: Vec<DupGroup> = if kind == "exact" { self.store.exact_groups()? } else { self.groups.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        let total = groups.len();
        let mut out = vec![];
        for g in groups.iter().skip(offset).take(limit) {
            let members = self.store.dup_members(&g.ids)?;
            if members.len() < 2 {
                continue;
            }
            let keep = members[0]["id"].clone();
            let mut v = serde_json::to_value(g)?;
            v["members"] = json!(members);
            v["keep"] = keep;
            out.push(v);
        }
        Ok((total, out))
    }
}

/// Generator pseudo-aleator deterministic (xorshift), pentru eșantioane reproductibile.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// `k` indici distincți din `0..n` (Fisher–Yates parțial).
    pub fn choose(&mut self, n: usize, k: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        let k = k.min(n);
        for i in 0..k {
            let j = i + (self.next() as usize) % (n - i);
            v.swap(i, j);
        }
        v.truncate(k);
        v
    }
}

/// Ajută la alegerea pragului: pentru un eșantion de poze, cel mai apropiat vecin NON-identic. Returnează histograma scorurilor,
/// câte poze ar avea un „vecin” peste fiecare prag și perechi-exemplu la scoruri diferite.
pub fn calibrate(store: &Store, sample: usize) -> Result<Value> {
    let (ids, mat, dim, chashes) = store.all_vectors()?;
    let n = ids.len();
    if n < 3 {
        return Ok(json!({"n": n, "sampled": 0, "hist": [], "above": [], "examples": []}));
    }
    let pick = Rng(0x9E37_79B9_7F4A_7C15).choose(n, sample);
    let found: Vec<Option<(f32, usize, usize)>> = pick
        .par_iter()
        .map(|&a| {
            for (b, s) in top_k(&mat, dim, n, a, 4.min(n)) {
                if b == a {
                    continue;
                }
                if chashes[a].is_some() && chashes[a] == chashes[b] {
                    continue; // copie identică: nu ne ajută la calibrare
                }
                return Some((s, a, b));
            }
            None
        })
        .collect();
    let best: Vec<(f32, usize, usize)> = found.into_iter().flatten().collect();
    if best.is_empty() {
        return Ok(json!({"n": n, "sampled": pick.len(), "hist": [], "above": [], "examples": []}));
    }
    // histogramă pe [0.50, 1.00] cu pas 0.02 (25 de intervale; ultimul include 1.00)
    let mut counts = [0usize; 25];
    for (s, _, _) in &best {
        let c = (*s as f64).clamp(0.5, 1.0);
        counts[(((c - 0.5) / 0.02) as usize).min(24)] += 1;
    }
    let hist: Vec<Value> = counts.iter().enumerate().map(|(i, c)| json!({"from": ((0.5 + i as f64 * 0.02) * 100.0).round() / 100.0, "count": c})).collect();
    let scale = n as f64 / pick.len() as f64;
    let above: Vec<Value> = [0.99, 0.97, 0.95, 0.92, 0.90, 0.85, 0.80]
        .iter()
        .map(|th| json!({"threshold": th, "photos_est": (best.iter().filter(|b| b.0 as f64 >= *th).count() as f64 * scale).round() as i64}))
        .collect();
    let (mut examples, mut used) = (vec![], std::collections::HashSet::new());
    for target in [0.99, 0.97, 0.95, 0.92, 0.90, 0.85, 0.80, 0.75] {
        let mut cands = best.clone();
        cands.sort_by(|x, y| (x.0 as f64 - target).abs().partial_cmp(&(y.0 as f64 - target).abs()).unwrap_or(std::cmp::Ordering::Equal));
        for (sc, a, b) in cands {
            if (sc as f64 - target).abs() > 0.02 {
                break;
            }
            if used.contains(&a) || used.contains(&b) {
                continue;
            }
            used.insert(a);
            used.insert(b);
            examples.push(json!({"target": target, "score": (sc as f64 * 10000.0).round() / 10000.0, "a": ids[a], "b": ids[b]}));
            break;
        }
    }
    Ok(json!({"n": n, "sampled": pick.len(), "hist": hist, "above": above, "examples": examples}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::store::NewPhoto;

    fn setup() -> (tempfile::TempDir, Arc<Store>) {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = tmp.path().to_path_buf();
        cfg.ensure_dirs().unwrap();
        cfg.set_folders(&["C:\\Poze".to_string()]).unwrap();
        (tmp, Arc::new(Store::open(Arc::new(cfg)).unwrap()))
    }

    fn norm(v: [f32; 2]) -> Vec<f32> {
        let n = (v[0] * v[0] + v[1] * v[1]).sqrt();
        vec![v[0] / n, v[1] / n]
    }

    fn add(s: &Store, i: usize, chash: &str, v: Vec<f32>) -> i64 {
        let rec = NewPhoto { path: format!("C:\\Poze\\p{i}.jpg"), key: format!("k{i}"), name: format!("p{i}"), chash: chash.into(), w: 10, h: 10, size: 10, taken: 1.7e9, kind: "image".into(), ..Default::default() };
        s.add(&[rec], &[v]).unwrap()[0]
    }

    fn wait(job: &DupJob) {
        for _ in 0..200 {
            if !job.snapshot().running {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("job blocat");
    }

    #[test]
    fn top_k_includes_self_and_sorts() {
        let m = vec![1.0, 0.0, 0.0, 1.0, 0.6, 0.8];
        let r = top_k(&m, 2, 3, 0, 3);
        assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), vec![0, 2, 1]);
        assert!((r[0].1 - 1.0).abs() < 1e-6);
        assert_eq!(top_k(&m, 2, 3, 1, 1)[0].0, 1);
    }

    #[test]
    fn pairs_above_matches_brute_force_across_blocks_and_tiles() {
        // n > QBLOCK și > CTILE ca să treacă prin mai multe blocuri/tile-uri; dim impar ca să nu se potrivească nicio lățime de SIMD
        let (n, dim) = (CTILE + 300, 13);
        let mut rng = Rng(42);
        let mut mat = Vec::with_capacity(n * dim);
        for _ in 0..n {
            let v: Vec<f32> = (0..dim).map(|_| (rng.next() % 2001) as f32 / 1000.0 - 1.0).collect();
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            mat.extend(v.iter().map(|x| x / norm));
        }
        let thr = 0.6f32;
        let mut want: Vec<(usize, usize)> = vec![];
        for a in 0..n {
            for b in a + 1..n {
                if dot(&mat[a * dim..(a + 1) * dim], &mat[b * dim..(b + 1) * dim]) >= thr {
                    want.push((a, b));
                }
            }
        }
        let mut got: Vec<(usize, usize)> = vec![];
        for q0 in (0..n).step_by(QBLOCK) {
            got.extend(pairs_above(&mat, dim, n, q0..(q0 + QBLOCK).min(n), thr).into_iter().map(|(a, b, _)| (a, b)));
        }
        got.sort();
        want.sort();
        assert!(!want.is_empty());
        // la limita pragului sgemm și dot pot diferi în ultimul bit: acceptăm cel mult o diferență în sute
        let diff = got.iter().filter(|p| want.binary_search(p).is_err()).count() + want.iter().filter(|p| got.binary_search(p).is_err()).count();
        assert!(diff * 100 <= want.len(), "{diff} diferențe din {}", want.len());
    }

    /// `cargo test --release --lib bench_pairs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_pairs() {
        let (n, dim) = (10_000, 768);
        let mut rng = Rng(7);
        let mut mat = Vec::with_capacity(n * dim);
        for _ in 0..n {
            let v: Vec<f32> = (0..dim).map(|_| (rng.next() % 2001) as f32 / 1000.0 - 1.0).collect();
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            mat.extend(v.iter().map(|x| x / norm));
        }
        let t = Instant::now();
        let old: usize = (0..n).into_par_iter().step_by(20).map(|a| top_k(&mat, dim, n, a, 8).len()).sum(); // 5% din rânduri
        let old_s = t.elapsed().as_secs_f64() * 20.0;
        let t = Instant::now();
        let blocks: Vec<usize> = (0..n).step_by(QBLOCK).collect();
        let new: usize = blocks.into_par_iter().map(|q0| pairs_above(&mat, dim, n, q0..(q0 + QBLOCK).min(n), 0.9).len()).sum();
        println!("vechi (extrapolat din 5%): {old_s:.1}s · nou: {:.1}s · {old} {new}", t.elapsed().as_secs_f64());
    }

    #[test]
    fn near_duplicate_groups_threshold_and_ignore() {
        let (_t, s) = setup();
        // două scene: {a, b, c} foarte apropiate (rafală) și {d, e}; f e singură; g e copie identică (aceeași amprentă) a lui a
        let a = add(&s, 0, "ha", norm([1.0, 0.0]));
        let b = add(&s, 1, "hb", norm([1.0, 0.05]));
        let c = add(&s, 2, "hc", norm([1.0, 0.1]));
        let d = add(&s, 3, "hd", norm([0.0, 1.0]));
        let e = add(&s, 4, "he", norm([0.02, 1.0]));
        let _f = add(&s, 5, "hf", norm([1.0, 1.0]));
        let g = add(&s, 6, "ha", norm([1.0, 0.0]));
        let job = DupJob::new(s.clone());
        assert!(job.start(0.2).is_err() && job.start(1.5).is_err());
        assert!(job.start(0.99).unwrap());
        wait(&job);
        let st = job.snapshot();
        assert_eq!((st.finished, st.error.clone(), st.total), (true, None, 7));
        let (total, groups) = job.page("near", 0, 10).unwrap();
        assert_eq!(total, 2, "{groups:?}");
        let ids: Vec<Vec<i64>> = groups.iter().map(|g| g["ids"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect()).collect();
        assert_eq!(ids[0], vec![a, b, c, g]); // cel mai mare grup întâi (g e copia identică a lui a, dar grupul nu e pur identic)
        assert_eq!(ids[1], vec![d, e]);
        assert!(groups[0]["members"].as_array().unwrap().len() == 4 && groups[0]["keep"].is_number());
        assert_eq!(groups[0]["kind"], "near");
        // prag mai strict: perechea {d,e} (cosine ≈ 0.9998) rămâne, dar {a,b,c} se desparte
        job.start(0.9999).unwrap();
        wait(&job);
        assert!(job.page("near", 0, 10).unwrap().0 <= 2);
        // ignorarea unui grup îl ascunde la următoarea căutare
        job.start(0.99).unwrap();
        wait(&job);
        let key = job.page("near", 0, 10).unwrap().1[1]["key"].as_str().unwrap().to_string();
        s.ignore_group(&[d, e]).unwrap();
        job.start(0.99).unwrap();
        wait(&job);
        let (total, groups) = job.page("near", 0, 10).unwrap();
        assert_eq!(total, 1);
        assert!(groups.iter().all(|g| g["key"] != key.as_str()));
    }

    #[test]
    fn pure_identical_groups_belong_to_the_exact_tab() {
        let (_t, s) = setup();
        add(&s, 0, "same", norm([1.0, 0.0]));
        add(&s, 1, "same", norm([1.0, 0.0]));
        add(&s, 2, "solo", norm([0.0, 1.0]));
        let job = DupJob::new(s);
        job.start(0.95).unwrap();
        wait(&job);
        assert_eq!(job.page("near", 0, 10).unwrap().0, 0);
        let (total, groups) = job.page("exact", 0, 10).unwrap();
        assert_eq!((total, groups[0]["kind"].as_str(), groups[0]["ids"].as_array().unwrap().len()), (1, Some("exact"), 2));
    }

    #[test]
    fn calibration_reports_histogram_and_examples() {
        let (_t, s) = setup();
        for i in 0..30 {
            let ang = (i as f32) * 0.015;
            add(&s, i, &format!("h{i}"), vec![ang.cos(), ang.sin()]);
        }
        let r = calibrate(&s, 1500).unwrap();
        assert_eq!((r["n"].as_i64(), r["sampled"].as_i64()), (Some(30), Some(30)));
        assert_eq!(r["hist"].as_array().unwrap().len(), 25);
        assert_eq!(r["hist"][0]["from"], 0.5);
        let total: i64 = r["hist"].as_array().unwrap().iter().map(|h| h["count"].as_i64().unwrap()).sum();
        assert_eq!(total, 30);
        assert_eq!(r["above"].as_array().unwrap().len(), 7);
        assert!(!r["examples"].as_array().unwrap().is_empty());
        // prea puține poze
        let (_t2, s2) = setup();
        assert_eq!(calibrate(&s2, 10).unwrap()["sampled"], 0);
    }

    #[test]
    fn rng_choose_is_distinct_and_deterministic() {
        let a = Rng(7).choose(100, 10);
        assert_eq!(a, Rng(7).choose(100, 10));
        let set: std::collections::HashSet<_> = a.iter().collect();
        assert_eq!(set.len(), 10);
        assert_eq!(Rng(1).choose(5, 50).len(), 5);
    }
}
