//! Modelul de embeddings (embeddinggemma-2) rulat prin ONNX Runtime.
//! Grafurile ONNX (fp32) sunt artefacte fixe în `models/onnx` (vezi MODEL.md).

pub mod preprocess;

use image::RgbImage;
use ort::{environment::Environment, session::Session, value::Tensor};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokenizers::Tokenizer;

/// Caută `onnxruntime.dll`: ORT_DYLIB_PATH, lângă executabil, în folderul curent, apoi în `runtime/` din proiect.
pub fn find_ort_dll() -> Result<std::path::PathBuf> {
    let mut cands: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
        cands.push(p.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            cands.push(d.join("onnxruntime.dll"));
            cands.push(d.join("..").join("..").join("onnxruntime.dll")); // target/debug/deps -> rădăcina proiectului
        }
    }
    cands.push("onnxruntime.dll".into());
    cands.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime").join("onnxruntime.dll"));
    cands
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| EmbedError::Load("nu găsesc onnxruntime.dll — pune-l lângă pfh.exe sau setează ORT_DYLIB_PATH".into()))
}

/// ONNX Runtime permite un singur Environment per proces.
pub(crate) fn environment() -> Result<Environment> {
    static ENV: OnceLock<Environment> = OnceLock::new();
    if let Some(e) = ENV.get() {
        return Ok(e.clone());
    }
    let dll = find_ort_dll()?;
    let env = ort::init_from(&dll)
        .map_err(|e| EmbedError::Load(format!("încărcare {}: {e}", dll.display())))?
        .with_name("pfh")
        .build()?;
    Ok(ENV.get_or_init(|| env).clone())
}

use crate::config::Config;
use preprocess::ImageInput;

const BOS: i64 = 2;
const EOS: i64 = 1;
const BOI: i64 = 255_999;
const EOI: i64 = 258_882;
const IMAGE_TOKEN: i64 = 258_880;
const PAD: i64 = 0;
const FEAT_DIM: usize = 512;
/// Prompt-ul de interogare din `config_sentence_transformers.json` (`SearchQuery`).
const QUERY_PROMPT: &str = "task: search result | query: ";

/// Un graf de imagini (buget de soft tokens). Sesiunea lui (~670 MB) se creează la prima folosire și se eliberează după un repaus:
/// căutarea are nevoie doar de LM, iar graful pentru video e folosit doar de videoclipuri.
struct Vision {
    tokens: usize,
    path: PathBuf,
    slot: Mutex<Slot>,
}

struct Slot {
    session: Option<Session>,
    last_used: Instant,
}

/// După cât timp fără folosire se eliberează grafurile vision, și cât de des se verifică. shortcut: valori fixe; de făcut configurabile dacă cineva le cere.
const VISION_IDLE: Duration = Duration::from_secs(300);
const VISION_IDLE_CHECK: Duration = Duration::from_secs(60);

pub struct Embedder {
    lm: Mutex<Session>,
    /// graful pentru imagini (primul, ex. 140 de tokens) și, dacă există fișierul, cel pentru cadre de video (ex. 70)
    vision: Vec<Vision>,
    env: Environment,
    threads: usize,
    tok: Tokenizer,
    pub embed_dim: usize,
    pub soft_tokens: usize,
    pub video_soft_tokens: usize,
    pub batch_size: usize,
}

/// Ce are nevoie restul aplicației de la model (permite un embedder fals în teste).
pub trait Embed: Send + Sync {
    fn embed_text(&self, query: &str) -> Result<Vec<f32>>;
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>>;
    /// Ca `embed_images`, dar cu alt buget de soft tokens (benchmark: 140 vs 70). Implicit ignoră bugetul.
    fn embed_images_tokens(&self, imgs: &[RgbImage], _tokens: usize) -> Result<Vec<Vec<f32>>> {
        self.embed_images(imgs)
    }
    /// Vectorul unui videoclip = media normalizată a vectorilor cadrelor sale (calitate redusă pe cadru).
    fn embed_video(&self, _frames: &[RgbImage]) -> Result<Vec<f32>> {
        Err(EmbedError::Unsupported("acest embedder nu suportă videoclipuri"))
    }
    /// Bugetul de soft tokens pentru imagini, dacă embedderul acceptă intrări pregătite din timp (`embed_prepared`).
    /// Permite indexerului să facă resize + patchify pe thread-urile de pregătire, în paralel cu inferența.
    fn prepared_budget(&self) -> Option<usize> {
        None
    }
    /// Vectori pentru intrări create cu `preprocess::prepare(img, prepared_budget())`.
    fn embed_prepared(&self, _inputs: &[ImageInput]) -> Result<Vec<Vec<f32>>> {
        Err(EmbedError::Unsupported("acest embedder nu acceptă intrări pregătite"))
    }
    /// Modelul e încărcat și gata de lucru.
    fn ready(&self) -> bool {
        true
    }
    /// Eroarea de încărcare, dacă a eșuat.
    fn error(&self) -> Option<String> {
        None
    }
    /// Blochează până când modelul e încărcat (Err dacă încărcarea a eșuat).
    fn wait_ready(&self) -> Result<()> {
        Ok(())
    }
    /// Încarcă acum grafurile de imagini (și pe cel de video dacă `video`); altfel se încarcă la prima folosire. Indexerul îl cheamă înaintea primei poze:
    /// o încărcare eșuată oprește rularea, în loc să facă fiecare poză „ilizibilă”.
    fn warm_up(&self, _video: bool) -> Result<()> {
        Ok(())
    }
}

/// Erorile embedderului. `NotReady` = modelul încă se încarcă (API: 503); `Input` = imagine/clip de neutilizat.
#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("{0}")]
    NotReady(String),
    #[error("{0}")]
    Load(String),
    #[error("{0}")]
    Input(String),
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("model: {0}")]
    Ort(#[from] ort::Error),
    #[error("tokenizare: {0}")]
    Tokenizer(String),
    #[error("lock otrăvit")]
    Poisoned,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type Result<T, E = EmbedError> = std::result::Result<T, E>;

/// Încarcă modelul într-un thread de fundal (serverul pornește instant, căutarea devine disponibilă după încărcare).
pub struct LazyEmbedder {
    model: OnceLock<Embedder>,
    state: Mutex<(bool, Option<String>)>, // (terminat, eroare)
    cv: std::sync::Condvar,
}

impl LazyEmbedder {
    pub fn spawn(cfg: std::sync::Arc<Config>) -> std::sync::Arc<Self> {
        let me = std::sync::Arc::new(LazyEmbedder { model: OnceLock::new(), state: Mutex::new((false, None)), cv: std::sync::Condvar::new() });
        let m = me.clone();
        std::thread::spawn(move || {
            crate::logbus::log(format!("Încarc modelul: {}", cfg.model_dir.display()));
            let res = Embedder::load(&cfg);
            let mut st = m.state.lock().unwrap_or_else(|e| e.into_inner());
            match res {
                Ok(e) => {
                    let _ = m.model.set(e);
                    crate::logbus::log("Model încărcat.");
                }
                Err(e) => {
                    crate::logbus::log(format!("Model: EROARE la încărcare: {e}"));
                    st.1 = Some(e.to_string());
                }
            }
            st.0 = true;
            m.cv.notify_all();
            drop(st);
            // grafurile vision (~670 MB fiecare) se eliberează după un repaus; LM rămâne, ca să nu aștepte nicio căutare
            if let Some(model) = m.model.get() {
                loop {
                    std::thread::sleep(VISION_IDLE_CHECK);
                    model.release_idle_vision(VISION_IDLE);
                }
            }
        });
        me
    }

    fn not_ready(&self) -> EmbedError {
        match self.error() {
            Some(e) => EmbedError::NotReady(e),
            None => EmbedError::NotReady("Modelul se încarcă, încearcă din nou în câteva secunde.".into()),
        }
    }
}

impl Embed for LazyEmbedder {
    fn embed_text(&self, query: &str) -> Result<Vec<f32>> {
        match self.model.get() {
            Some(m) => m.embed_text(query),
            None => Err(self.not_ready()),
        }
    }
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        match self.model.get() {
            Some(m) => m.embed_images(imgs),
            None => Err(self.not_ready()),
        }
    }
    fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        match self.model.get() {
            Some(m) => m.embed_video(frames),
            None => Err(self.not_ready()),
        }
    }
    fn embed_images_tokens(&self, imgs: &[RgbImage], tokens: usize) -> Result<Vec<Vec<f32>>> {
        match self.model.get() {
            Some(m) => m.embed_with_budget(imgs, tokens),
            None => Err(self.not_ready()),
        }
    }
    fn prepared_budget(&self) -> Option<usize> {
        self.model.get().map(|m| m.soft_tokens)
    }
    fn embed_prepared(&self, inputs: &[ImageInput]) -> Result<Vec<Vec<f32>>> {
        match self.model.get() {
            Some(m) => m.embed_inputs(inputs),
            None => Err(self.not_ready()),
        }
    }
    fn warm_up(&self, video: bool) -> Result<()> {
        match self.model.get() {
            Some(m) => m.warm_up(video),
            None => Err(self.not_ready()),
        }
    }
    fn ready(&self) -> bool {
        self.model.get().is_some()
    }
    fn error(&self) -> Option<String> {
        self.state.lock().ok().and_then(|s| s.1.clone())
    }
    fn wait_ready(&self) -> Result<()> {
        let mut st = self.state.lock().map_err(|_| EmbedError::Poisoned)?;
        while !st.0 {
            st = self.cv.wait(st).map_err(|_| EmbedError::Poisoned)?;
        }
        match &st.1 {
            Some(e) => Err(EmbedError::Load(format!("Modelul nu s-a putut încărca: {e}"))),
            None => Ok(()),
        }
    }
}

impl Embed for Embedder {
    fn embed_text(&self, query: &str) -> Result<Vec<f32>> {
        Embedder::embed_text(self, query)
    }
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        Embedder::embed_images(self, imgs)
    }
    fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        Embedder::embed_video(self, frames)
    }
    fn embed_images_tokens(&self, imgs: &[RgbImage], tokens: usize) -> Result<Vec<Vec<f32>>> {
        self.embed_with_budget(imgs, tokens)
    }
    fn prepared_budget(&self) -> Option<usize> {
        Some(self.soft_tokens)
    }
    fn embed_prepared(&self, inputs: &[ImageInput]) -> Result<Vec<Vec<f32>>> {
        self.embed_inputs(inputs)
    }
    fn warm_up(&self, video: bool) -> Result<()> {
        Embedder::warm_up(self, video)
    }
}

/// `tokenizer.json`: lângă grafurile ONNX (instalare portabilă), altfel în folderul modelului original.
pub fn tokenizer_path(cfg: &Config) -> std::path::PathBuf {
    let near_onnx = cfg.onnx_dir.join("tokenizer.json");
    if near_onnx.is_file() { near_onnx } else { cfg.model_dir.join("tokenizer.json") }
}

/// Media vectorilor, renormalizată L2 (vectorul unui videoclip din vectorii cadrelor).
pub fn mean_normalized(vecs: &[Vec<f32>]) -> Vec<f32> {
    let d = vecs.first().map_or(0, |v| v.len());
    let mut m = vec![0f32; d];
    for v in vecs {
        for (a, b) in m.iter_mut().zip(v) {
            *a += b;
        }
    }
    let n = (m.iter().map(|x| x * x).sum::<f32>().sqrt()).max(1e-12);
    m.iter_mut().for_each(|x| *x /= n);
    m
}

/// Trunchiere Matryoshka (dacă `dim` < dimensiunea modelului) + renormalizare L2.
pub fn fit(mut v: Vec<f32>, dim: usize) -> Vec<f32> {
    if v.len() > dim {
        v.truncate(dim);
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

/// Sesiune ONNX dintr-un fișier. Erorile `Error<SessionBuilder>` nu sunt Send/Sync: le convertim în text.
fn open_session(env: &Environment, threads: usize, p: &Path) -> Result<Session> {
    let mut b = Session::builder(env).map_err(|e| EmbedError::Load(e.to_string()))?;
    b = b.with_intra_threads(threads).map_err(|e| EmbedError::Load(e.to_string()))?;
    b.commit_from_file(p).map_err(|e| EmbedError::Load(e.to_string()))
}

impl Embedder {
    pub fn load(cfg: &Config) -> Result<Self> {
        let lm_path = cfg.onnx_dir.join("lm.onnx");
        let vis_path = cfg.onnx_dir.join(format!("vision_{}.onnx", cfg.image_soft_tokens));
        let tok_path = tokenizer_path(cfg);
        for p in [&lm_path, &vis_path, &tok_path] {
            if !p.is_file() {
                return Err(EmbedError::Load(format!("lipsește {} — vezi MODEL.md (grafuri ONNX) și verifică ONNX_DIR/MODEL_DIR", p.display())));
            }
        }
        let threads = match cfg.ort_threads {
            0 => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
            n => n,
        };
        let env = environment()?;
        let new_vision = |tokens: usize, path: PathBuf| Vision { tokens, path, slot: Mutex::new(Slot { session: None, last_used: Instant::now() }) };
        let mut vision = vec![new_vision(cfg.image_soft_tokens as usize, vis_path)];
        // graful pentru cadrele de video e opțional: fără el, videoclipurile nu se pot indexa (imaginile merg normal)
        let vid_path = cfg.onnx_dir.join(format!("vision_{}.onnx", cfg.video_soft_tokens));
        if cfg.video_soft_tokens != cfg.image_soft_tokens && vid_path.is_file() {
            vision.push(new_vision(cfg.video_soft_tokens as usize, vid_path));
        }
        Ok(Self {
            lm: Mutex::new(open_session(&env, threads, &lm_path).map_err(|e| EmbedError::Load(format!("încărcare lm.onnx: {e}")))?),
            vision,
            env,
            threads,
            tok: Tokenizer::from_file(&tok_path).map_err(|e| EmbedError::Tokenizer(e.to_string()))?,
            embed_dim: cfg.embed_dim,
            soft_tokens: cfg.image_soft_tokens as usize,
            video_soft_tokens: cfg.video_soft_tokens as usize,
            batch_size: cfg.batch_size.max(1),
        })
    }

    /// Creează sesiunea grafului dacă nu există încă (se cheamă cu lock-ul sloturii luat).
    fn ensure<'a>(&self, v: &Vision, slot: &'a mut Slot) -> Result<&'a mut Session> {
        if slot.session.is_none() {
            let t = Instant::now();
            let s = open_session(&self.env, self.threads, &v.path).map_err(|e| EmbedError::Load(format!("încărcare {}: {e}", v.path.display())))?;
            crate::logbus::log(format!("Încărcat {} în {:.1} s", v.path.file_name().map_or_else(|| "graf".into(), |n| n.to_string_lossy()), t.elapsed().as_secs_f64()));
            slot.session = Some(s);
        }
        slot.session.as_mut().ok_or(EmbedError::Poisoned)
    }

    /// Încarcă acum grafurile de imagini (și pe cel de video dacă `video`), ca o eroare de încărcare să apară înainte de prima poză.
    pub fn warm_up(&self, video: bool) -> Result<()> {
        for (i, v) in self.vision.iter().enumerate() {
            if i == 0 || video {
                let mut slot = v.slot.lock().map_err(|_| EmbedError::Poisoned)?;
                self.ensure(v, &mut slot)?;
                slot.last_used = Instant::now();
            }
        }
        Ok(())
    }

    /// Eliberează grafurile vision nefolosite de cel puțin `idle`; se recreează singure la nevoie. Cele aflate în lucru (lock ocupat) se sar.
    /// Întoarce câte s-au eliberat.
    pub fn release_idle_vision(&self, idle: Duration) -> usize {
        let mut freed = 0;
        for v in &self.vision {
            if let Ok(mut slot) = v.slot.try_lock() {
                if slot.session.is_some() && slot.last_used.elapsed() >= idle {
                    slot.session = None;
                    freed += 1;
                }
            }
        }
        if freed > 0 {
            crate::logbus::log(format!("Am eliberat {freed} graf(uri) vision din memorie (repaus); se reîncarcă la nevoie."));
        }
        freed
    }

    /// Câte grafuri vision sunt acum în memorie (teste și diagnostic).
    pub fn vision_loaded(&self) -> usize {
        self.vision.iter().filter(|v| v.slot.lock().is_ok_and(|s| s.session.is_some())).count()
    }

    /// Rulează LM pe un lot de secvențe (padding la dreapta). `feats[b]` = soft tokens inserate începând de la poziția 2.
    fn run_lm(&self, seqs: &[Vec<i64>], feats: &[Option<Vec<f32>>]) -> Result<Vec<Vec<f32>>> {
        let b = seqs.len();
        let l = seqs.iter().map(|s| s.len()).max().unwrap_or(0);
        let mut ids = vec![PAD; b * l];
        let mut mask = vec![0i64; b * l];
        let mut img_feats = vec![0f32; b * l * FEAT_DIM];
        let mut img_mask = vec![false; b * l];
        for (i, s) in seqs.iter().enumerate() {
            ids[i * l..i * l + s.len()].copy_from_slice(s);
            mask[i * l..i * l + s.len()].iter_mut().for_each(|m| *m = 1);
            for (j, t) in s.iter().enumerate() {
                img_mask[i * l + j] = *t == IMAGE_TOKEN;
            }
            if let Some(f) = &feats[i] {
                let start = s.iter().position(|t| *t == IMAGE_TOKEN).unwrap_or(0);
                img_feats[(i * l + start) * FEAT_DIM..(i * l + start) * FEAT_DIM + f.len()].copy_from_slice(f);
            }
        }
        let mut sess = self.lm.lock().map_err(|_| EmbedError::Poisoned)?;
        let out = sess.run(ort::inputs![
            "input_ids" => Tensor::from_array(([b, l], ids))?,
            "attention_mask" => Tensor::from_array(([b, l], mask))?,
            "image_feats" => Tensor::from_array(([b, l, FEAT_DIM], img_feats))?,
            "image_mask" => Tensor::from_array(([b, l], img_mask))?,
        ])?;
        let (shape, data) = out[0].try_extract_tensor::<f32>()?;
        let d = *shape.last().ok_or_else(|| EmbedError::Load("ieșire LM goală".into()))? as usize;
        Ok(data.chunks(d).map(|c| fit(c.to_vec(), self.embed_dim)).collect())
    }

    /// Vector normalizat pentru o interogare text -> (embed_dim)
    pub fn embed_text(&self, query: &str) -> Result<Vec<f32>> {
        let enc = self
            .tok
            .encode(format!("{QUERY_PROMPT}{query}"), true)
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let ids: Vec<i64> = enc.get_ids().iter().map(|&i| i as i64).collect();
        Ok(self.run_lm(&[ids], &[None])?.remove(0))
    }

    /// Vectori pentru imagini deja pregătite (vezi `preprocess::prepare`).
    pub fn embed_inputs(&self, inputs: &[ImageInput]) -> Result<Vec<Vec<f32>>> {
        let mut result = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(self.batch_size) {
            let b = chunk.len();
            let mp = chunk[0].max_patches;
            let budget = mp / (preprocess::POOL * preprocess::POOL) as usize;
            let vis = self
                .vision
                .iter()
                .find(|v| v.tokens == budget)
                .ok_or_else(|| EmbedError::Load(format!("lipsește graful vision_{budget}.onnx (vezi MODEL.md)")))?;
            let pv: Vec<f32> = chunk.iter().flat_map(|c| c.pixel_values.iter().copied()).collect();
            let pos: Vec<i64> = chunk.iter().flat_map(|c| c.positions.iter().copied()).collect();
            let (t, soft): (usize, Vec<f32>) = {
                let mut slot = vis.slot.lock().map_err(|_| EmbedError::Poisoned)?;
                let res = {
                    let session = self.ensure(vis, &mut slot)?;
                    let out = session.run(ort::inputs![
                        "pixel_values" => Tensor::from_array(([b, mp, preprocess::PATCH_DIM], pv))?,
                        "position_ids" => Tensor::from_array(([b, mp, 2usize], pos))?,
                    ])?;
                    let (shape, data) = out[0].try_extract_tensor::<f32>()?;
                    (shape[1] as usize, data.to_vec())
                };
                slot.last_used = Instant::now();
                res
            };
            let mut seqs = Vec::with_capacity(b);
            let mut feats = Vec::with_capacity(b);
            for (i, c) in chunk.iter().enumerate() {
                let n = c.n_soft.min(t);
                let mut s = Vec::with_capacity(n + 4);
                s.push(BOS);
                s.push(BOI);
                s.extend(std::iter::repeat_n(IMAGE_TOKEN, n));
                s.push(EOI);
                s.push(EOS);
                seqs.push(s);
                feats.push(Some(soft[i * t * FEAT_DIM..(i * t + n) * FEAT_DIM].to_vec()));
            }
            result.extend(self.run_lm(&seqs, &feats)?);
        }
        Ok(result)
    }

    pub fn embed_with_budget(&self, imgs: &[RgbImage], tokens: usize) -> Result<Vec<Vec<f32>>> {
        let inputs: Vec<ImageInput> = imgs
            .iter()
            .map(|im| preprocess::prepare(im, tokens).ok_or_else(|| EmbedError::Input("imagine prea mică".into())))
            .collect::<Result<_>>()?;
        self.embed_inputs(&inputs)
    }

    /// Comoditate: pregătește (resize + patch-uri) și calculează vectorii.
    pub fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        self.embed_with_budget(imgs, self.soft_tokens)
    }

    /// Un videoclip = media normalizată a vectorilor cadrelor sale, cu bugetul redus de video (~2x mai rapid pe cadru).
    pub fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        if frames.is_empty() {
            return Err(EmbedError::Input("videoclip fără cadre".into()));
        }
        let vecs = self.embed_with_budget(frames, self.video_soft_tokens)?;
        Ok(mean_normalized(&vecs))
    }
}
