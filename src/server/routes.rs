//! Rutele API din etapa 4: galerie, căutare, imagini, setări, foldere, scanare.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;

use super::{static_response, static_response_for, ApiError, AppState, HttpError};
use crate::config::{self, normpath};
use crate::indexer::Job;
use crate::logbus;
use crate::media;
use crate::search;
use crate::store::{Card, Filters, Store};

type ApiResult<T> = Result<T, ApiError>;
/// `private`: pozele și videoclipurile familiei nu au ce căuta într-un cache comun (proxy) care le-ar servi fără autentificare.
pub(super) const CACHE: &str = "private, max-age=86400";

/// Rulează cod blocant (SQLite, model, disc) fără să blocheze runtime-ul.
pub(super) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("thread: {e}")))?
        .map_err(ApiError::from)
}

// ------------------------------------------------------------------------------------------------ parametri
pub(super) struct P(pub HashMap<String, String>);

impl P {
    pub(super) fn s(&self, k: &str) -> Option<&str> {
        self.0.get(k).map(|v| v.as_str()).filter(|v| !v.is_empty())
    }
    pub(super) fn int(&self, k: &str) -> ApiResult<Option<i64>> {
        match self.s(k) {
            None => Ok(None),
            Some(v) => v.trim().parse().map(Some).map_err(|_| ApiError::unprocessable(format!("Parametrul „{k}” trebuie să fie un număr întreg."))),
        }
    }
    pub(super) fn range(&self, k: &str, default: i64, min: i64, max: i64) -> ApiResult<i64> {
        let v = self.int(k)?.unwrap_or(default);
        if v < min || v > max {
            return Err(ApiError::unprocessable(format!("Parametrul „{k}” trebuie să fie între {min} și {max}.")));
        }
        Ok(v)
    }
    pub(super) fn float(&self, k: &str) -> ApiResult<Option<f64>> {
        match self.s(k) {
            None => Ok(None),
            Some(v) => v.trim().parse().map(Some).map_err(|_| ApiError::unprocessable(format!("Parametrul „{k}” trebuie să fie un număr."))),
        }
    }
    /// Filtre comune pentru galerie / căutare / similare, validate (400 la valori greșite).
    fn filters(&self, store: &Store) -> ApiResult<Filters> {
        let f = Filters {
            tag: self.s("tag").map(String::from),
            kind: self.s("kind").map(String::from),
            album: self.int("album")?,
            fav: self.int("fav")?.unwrap_or(0) != 0,
            archive: self.int("archive")?.unwrap_or(0) != 0,
            folder: self.s("folder").map(String::from),
            df: self.s("df").map(String::from),
            dt: self.s("dt").map(String::from),
            t0: self.float("t0")?,
            t1: self.float("t1")?,
            lat: self.float("lat")?,
            lon: self.float("lon")?,
            radius_km: self.float("radius_km")?,
            place: self.s("place").map(String::from),
            country: self.s("country").map(String::from),
            person: self.int("person")?,
            by_name: false,
            stack: self.int("stack")?,
        };
        store.check_filters(&f).map_err(|e| ApiError::bad(e.to_string()))?;
        Ok(f)
    }
}

/// Căutarea caută IMPLICIT doar în imagini; `video=1` include și videoclipurile. Un `kind` explicit are prioritate.
fn search_filters(mut f: Filters, video: bool) -> Filters {
    if !video && f.kind.is_none() {
        f.kind = Some("image".into());
    }
    f
}

fn with_rotations(store: &Store, mut cards: Vec<Card>) -> anyhow::Result<Vec<Card>> {
    let hashes: Vec<String> = cards.iter().filter_map(|c| c.chash.clone()).collect();
    if !hashes.is_empty() {
        let rot = store.get_rotations_batch(&hashes)?;
        for c in &mut cards {
            c.rotation = c.chash.as_ref().and_then(|h| rot.get(h)).copied().unwrap_or(0);
        }
    }
    Ok(cards)
}

// ------------------------------------------------------------------------------------------------ pagini statice
pub async fn index_page(headers: axum::http::HeaderMap) -> Response {
    static_response_for(&headers, "index.html", Some("no-cache")).unwrap_or_else(|| ApiError::not_found("index.html lipsește").into_response())
}

pub async fn static_file(headers: axum::http::HeaderMap, Path(path): Path<String>, axum::extract::RawQuery(query): axum::extract::RawQuery) -> Response {
    // css/js cu `?v=<build>` (îl pune index.html): URL-ul se schimbă la fiecare build, deci se ține un an; fără `v`, revalidare la fiecare încărcare
    let versioned = query.is_some_and(|q| q.split('&').any(|p| p.starts_with("v=")));
    let cache = if path.ends_with(".js") || path.ends_with(".css") {
        Some(if versioned { "public, max-age=31536000, immutable" } else { "no-cache" })
    } else {
        path.ends_with(".png").then_some("max-age=86400") // sigle și iconițe
    };
    static_response_for(&headers, &path, cache).unwrap_or_else(|| ApiError::not_found("Not Found").into_response())
}

pub async fn service_worker(headers: axum::http::HeaderMap) -> Response {
    static_response_for(&headers, "sw.js", Some("no-cache")).unwrap_or_else(|| ApiError::not_found("Not Found").into_response())
}

pub async fn manifest() -> Response {
    static_response("manifest.webmanifest", None).unwrap_or_else(|| ApiError::not_found("Not Found").into_response())
}

pub async fn favicon() -> Response {
    static_response("icons/icon-96x96.png", None).unwrap_or_else(|| ApiError::not_found("Not Found").into_response())
}

pub async fn fallback() -> Response {
    ApiError::not_found("Not Found").into_response()
}

// ------------------------------------------------------------------------------------------------ stare / setări
fn settings_view(st: &AppState) -> Value {
    let mut v = serde_json::to_value(st.cfg.get_settings()).unwrap_or(json!({}));
    if let Some(o) = v.as_object_mut() {
        o.insert("watch_available".into(), st.watcher.available().into());
        o.insert("watching".into(), st.watcher.watching().into());
        o.insert("watch_pending".into(), st.watcher.pending().into());
        o.insert("faces_models".into(), crate::faces::available(&st.cfg).into());
    }
    v
}

pub async fn get_settings(State(st): State<AppState>) -> Json<Value> {
    Json(settings_view(&st))
}

#[derive(Deserialize, Default)]
pub struct SettingsBody {
    watch: Option<bool>,
    schedule: Option<String>,
    delete_mode: Option<String>,
    trash_days: Option<i64>,
    faces: Option<bool>,
    embed_when: Option<String>,
    embed_from: Option<String>,
    embed_until: Option<String>,
}

/// "HH:MM" (00:00–23:59); `allow_empty` pentru câmpurile opționale.
pub fn valid_hhmm(s: &str, allow_empty: bool) -> bool {
    (allow_empty && s.is_empty())
        || (s.len() == 5 && s.as_bytes()[2] == b':' && s[..2].parse::<u32>().is_ok_and(|h| h < 24) && s[3..].parse::<u32>().is_ok_and(|m| m < 60))
}

pub async fn set_settings(State(st): State<AppState>, Json(b): Json<SettingsBody>) -> ApiResult<Json<Value>> {
    let mut upd = Map::new();
    if let Some(v) = b.faces {
        if v && !crate::faces::available(&st.cfg) {
            return Err(ApiError::bad(format!("Lipsesc modelele de fețe din {} (yunet.onnx, sface.onnx) — vezi MODEL.md.", st.cfg.faces_dir().display())));
        }
        upd.insert("faces".into(), v.into());
    }
    if let Some(s) = &b.schedule {
        if !valid_hhmm(s, true) {
            return Err(ApiError::bad("Ora trebuie să fie în formatul HH:MM (ex. 03:30)."));
        }
        upd.insert("schedule".into(), s.clone().into());
    }
    if let Some(w) = &b.embed_when {
        if !matches!(w.as_str(), "auto" | "night" | "manual") {
            return Err(ApiError::bad("Mod invalid pentru indexarea vectorilor (auto, night sau manual)."));
        }
        upd.insert("embed_when".into(), w.clone().into());
    }
    for (key, v, allow_empty) in [("embed_from", &b.embed_from, false), ("embed_until", &b.embed_until, true)] {
        if let Some(s) = v {
            if !valid_hhmm(s, allow_empty) {
                return Err(ApiError::bad("Ora trebuie să fie în formatul HH:MM (ex. 01:00)."));
            }
            upd.insert(key.into(), s.clone().into());
        }
    }
    if let Some(m) = &b.delete_mode {
        if m != "trash" && m != "library" {
            return Err(ApiError::bad("Mod de ștergere invalid."));
        }
        upd.insert("delete_mode".into(), m.clone().into());
    }
    if let Some(d) = b.trash_days {
        if !(0..=3650).contains(&d) {
            return Err(ApiError::bad("Numărul de zile trebuie să fie între 0 și 3650."));
        }
        upd.insert("trash_days".into(), d.into());
    }
    if let Some(w) = b.watch {
        upd.insert("watch".into(), w.into());
    }
    st.cfg.update_settings(upd.clone()).map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
    if upd.contains_key("watch") {
        st.watcher.refresh();
    }
    logbus::log(format!("Setări actualizate: {}", Value::Object(upd)));
    Ok(Json(settings_view(&st)))
}

/// Ultima componentă a unei căi: ce văd conturile care nu sunt administrator în loc de calea de pe disc.
fn base_name(p: &str) -> &str {
    p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().filter(|s| !s.is_empty()).unwrap_or(p)
}

pub async fn status(State(st): State<AppState>, axum::Extension(role): axum::Extension<super::security::Role>) -> ApiResult<Json<Value>> {
    let admin = role.0 == "admin";
    blocking(move || {
        let model_dir = st.cfg.model_dir.to_string_lossy().into_owned();
        let indexed = st.store.count_photos()?;
        Ok(Json(json!({
            "model_ready": st.embedder.ready(),
            "model_error": st.embedder.error(),
            "model_id": if admin { model_dir.as_str() } else { base_name(&model_dir) },
            "offline": st.cfg.offline,
            "model_name": "EmbeddingGemma 2",
            "soft_tokens": st.cfg.image_soft_tokens,
            "dim": if st.store.dim() > 0 { st.store.dim() } else { st.cfg.embed_dim }, // dimensiunea reală din index; din config doar cât timp e gol
            "indexed": indexed,                  // poze din bibliotecă (vizibile în galerie)
            "embedded": st.store.ntotal(),       // poze cu vector (căutabile)
            "pending_embed": (indexed - st.store.ntotal() as i64).max(0), // încă în analiză
            "rss_mb": memory_stats::memory_stats().map(|m| m.physical_mem as u64 / 1_048_576),
            "folders": if admin { st.cfg.get_folders() } else { vec![] },
            "scan": st.indexer.snapshot(),
            "settings": settings_view(&st),
            "trash": st.store.trash_stats()?,
            "library": st.store.library_stats()?,
            "kinds": st.store.kind_counts()?,
            "video_ok": crate::video::available(),
        })))
    })
    .await
}

pub async fn logs(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let after = P(q).range("after", 0, 0, i64::MAX)? as u64;
    Ok(Json(json!({"items": logbus::since(after)})))
}

/// Corp opțional: `{"job": "faces" | "embed"}` pornește doar acea etapă; fără corp = scanare obișnuită (etapele din setări).
#[derive(Deserialize, Default)]
pub struct ScanBody {
    job: Option<String>,
}

pub async fn scan(State(st): State<AppState>, body: Option<Json<ScanBody>>) -> ApiResult<Json<Value>> {
    let job = match body.and_then(|b| b.0.job) {
        None => Job::Scan,
        Some(j) => Job::parse(&j).ok_or_else(|| ApiError::bad("Job necunoscut (scan, faces sau embed)."))?,
    };
    if job == Job::Faces {
        if !st.cfg.get_settings().faces {
            return Err(ApiError::bad("Recunoașterea persoanelor e oprită (activeaz-o în Setări)."));
        }
        if !crate::faces::available(&st.cfg) {
            return Err(ApiError::bad(format!("Lipsesc modelele de fețe din {} — vezi MODEL.md.", st.cfg.faces_dir().display())));
        }
    }
    Ok(Json(json!({"started": st.indexer.start_job(job), "job": job.name()})))
}

pub async fn scan_stop(State(st): State<AppState>) -> Json<Value> {
    st.indexer.stop();
    Json(json!({"ok": true}))
}

/// Fișierele pe care indexarea nu le-a putut citi (cale + motiv), cel mult 200. Ruta nu e în `RO_GET_PREFIXES`: o vede doar administratorul.
pub async fn skipped(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let all = st.store.skipped_files()?;
        let items: Vec<Value> = all.iter().take(200).map(|(path, reason)| json!({"path": path, "reason": reason})).collect();
        Ok(Json(json!({"total": all.len(), "items": items})))
    })
    .await
}

/// Pornește o scanare care încearcă din nou fișierele sărite (rămân în listă până reușesc). Refuzată cât rulează deja una, ca să nu pară reluate fără să fie.
pub async fn skipped_retry(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    if st.indexer.snapshot().running {
        return Err(ApiError(StatusCode::CONFLICT, "O scanare rulează acum; reîncearcă după ce se termină.".into()));
    }
    blocking(move || {
        let retrying = st.store.retry_skipped()?;
        logbus::log(format!("Reîncerc {retrying} fișiere sărite la indexare."));
        Ok(Json(json!({"retrying": retrying, "started": st.indexer.start_job(Job::Scan)})))
    })
    .await
}

pub async fn reset(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    if st.indexer.snapshot().running {
        return Err(ApiError(StatusCode::CONFLICT, "Oprește scanarea înainte de resetare.".into()));
    }
    blocking(move || {
        // vectorii pot însemna zile de calcul: înainte de ștergere se păstrează o copie în data/backups, ca o resetare greșită să se poată anula
        match st.store.backup_index(true) {
            Ok(Some(p)) => logbus::log(format!("Copie index înainte de resetare: {}", p.display())),
            Err(e) => logbus::log(format!("Copie index înainte de resetare: EROARE: {e}")),
            Ok(None) => {}
        }
        st.store.reset()?;
        logbus::log("Index resetat. Etichetele tale și excluderile (library.db) au rămas; pozele de pe disc nu au fost modificate.");
        Ok(Json(json!({"ok": true})))
    })
    .await
}

// ------------------------------------------------------------------------------------------------ foldere
pub async fn folders(State(st): State<AppState>) -> Json<Value> {
    let list: Vec<Value> = st.cfg.get_folders().into_iter().map(|f| json!({"exists": std::path::Path::new(&f).is_dir(), "path": f})).collect();
    Json(json!({"folders": list}))
}

#[derive(Deserialize)]
pub struct FolderBody {
    path: String,
}

pub async fn add_folder(State(st): State<AppState>, Json(b): Json<FolderBody>) -> ApiResult<Json<Value>> {
    let p = normpath(b.path.trim().trim_matches('"'));
    if !std::path::Path::new(&p).is_dir() {
        return Err(ApiError::bad(format!("Folderul nu există: {p}")));
    }
    let mut cur = st.cfg.get_folders();
    if !cur.iter().any(|f| f.to_lowercase() == p.to_lowercase()) {
        cur.push(p.clone());
        st.cfg.set_folders(&cur).map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
        st.watcher.refresh();
        logbus::log(format!("Folder adăugat: {p}"));
    }
    Ok(Json(json!({"folders": st.cfg.get_folders()})))
}

pub async fn remove_folder(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let path = P(q).s("path").map(String::from).ok_or_else(|| ApiError::unprocessable("path obligatoriu"))?;
    let target = normpath(&path).to_lowercase();
    let left: Vec<String> = st.cfg.get_folders().into_iter().filter(|f| f.to_lowercase() != target).collect();
    if left.is_empty() {
        return Err(ApiError::bad("Trebuie să rămână cel puțin un folder."));
    }
    st.cfg.set_folders(&left).map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
    st.watcher.refresh();
    logbus::log(format!("Folder eliminat: {path} (rulează o scanare pentru a scoate pozele din index)"));
    Ok(Json(json!({"folders": left})))
}

// ------------------------------------------------------------------------------------------------ galerie / căutare
pub async fn photos(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let offset = p.range("offset", 0, 0, i64::MAX)? as usize;
    let limit = p.range("limit", 60, 1, 200)? as usize;
    let sort = p.s("sort").unwrap_or("date-desc").to_string();
    let f = p.filters(&st.store)?;
    blocking(move || {
        let (total, items) = st.store.list_photos(offset, limit, &sort, &f)?;
        Ok(Json(json!({"total": total, "items": with_rotations(&st.store, items)?})))
    })
    .await
}

pub async fn search(State(st): State<AppState>, axum::Extension(role): axum::Extension<super::security::Role>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let text = p.s("q").ok_or_else(|| ApiError::unprocessable("Parametrul „q” e obligatoriu."))?.to_string();
    if text.chars().count() > 500 {
        return Err(ApiError::unprocessable("Parametrul „q” are cel mult 500 de caractere."));
    }
    let k = p.range("k", 60, 1, 1000)? as usize;
    let sort = p.s("sort").unwrap_or("similarity").to_string();
    let nl = p.int("nl")?.unwrap_or(1) != 0;
    let video = p.int("video")?.unwrap_or(0) != 0;
    let mut f = search_filters(p.filters(&st.store)?, video);
    f.by_name = role.0 != "viewer"; // numele persoanelor nu ies către vizitatori
    blocking(move || {
        let mut r = search::search_text(&st.store, st.embedder.as_ref(), &text, k, &sort, nl, f)?;
        r.results = with_rotations(&st.store, std::mem::take(&mut r.results))?;
        Ok(Json(serde_json::to_value(r)?))
    })
    .await
}

pub async fn similar(State(st): State<AppState>, Path(id): Path<i64>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let k = p.range("k", 60, 1, 1000)? as usize;
    let sort = p.s("sort").unwrap_or("similarity").to_string();
    let video = p.int("video")?.unwrap_or(0) != 0;
    let text = p.s("q").map(String::from);
    let f = search_filters(p.filters(&st.store)?, video);
    blocking(move || {
        if st.store.emb_of_id(id)?.is_none() {
            return Err(HttpError::err(StatusCode::NOT_FOUND, "Poză inexistentă"));
        }
        let t0 = std::time::Instant::now();
        let results = with_rotations(&st.store, search::similar(&st.store, st.embedder.as_ref(), id, text.as_deref(), k, &sort, &f)?)?;
        Ok(Json(json!({"query": text.unwrap_or_default(), "ms": t0.elapsed().as_millis(), "results": results})))
    })
    .await
}

pub async fn tree(State(st): State<AppState>, axum::Extension(role): axum::Extension<super::security::Role>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let key = q.get("key").cloned().unwrap_or_default();
    let admin = role.0 == "admin";
    blocking(move || {
        let mut kids = st.store.tree_children(&key)?;
        if !admin && key.is_empty() {
            // rădăcinile vin cu calea completă; cheile sunt doar indici, deci navigarea merge și fără ea
            for k in &mut kids {
                if let Some(n) = k["name"].as_str().map(|n| base_name(n).to_string()) {
                    k["name"] = n.into();
                }
            }
        }
        Ok(Json(json!({"children": kids})))
    })
    .await
}

pub async fn timeline(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let f = P(q).filters(&st.store)?;
    blocking(move || Ok(Json(st.store.timeline(&f)?))).await
}

pub async fn map_points(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.map_points()?))).await
}

/// Etichetele de orașe ale hărții: cele mai populate localități din dreptunghiul `s,w,n,e` (grade), cel mult `limit` (≤ 600).
pub async fn map_cities(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let num = |k: &str, d: f64| q.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
    let limit = q.get("limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(300).min(600);
    let (s, w, n, e) = (num("s", -90.0), num("w", -180.0), num("n", 90.0), num("e", 180.0));
    let rows = blocking(move || Ok(crate::geo::Geo::shared().top_in(s, w, n, e, limit).into_iter().map(|(name, cc, la, lo, pop)| serde_json::json!([name, cc, la, lo, pop])).collect::<Vec<_>>())).await?;
    Ok(Json(Value::Array(rows)))
}

pub async fn memories(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.memories()?))).await
}

/// Locurile pozelor (țări -> localități, cu numărul de poze), pentru navigarea după loc.
pub async fn places(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.places()?))).await
}

pub async fn tags(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let limit = P(q).range("limit", 40, 1, 200)? as usize;
    blocking(move || {
        let t: Vec<Value> = st.store.top_tags(limit)?.into_iter().map(|(tag, count)| json!({"tag": tag, "count": count})).collect();
        Ok(Json(json!({"tags": t})))
    })
    .await
}

pub async fn photo_detail(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let d = blocking(move || super::library::detail_with_place(&st, id)).await?;
    d.map(Json).ok_or_else(|| ApiError::not_found("Poză inexistentă"))
}

// ------------------------------------------------------------------------------------------------ fișiere imagine
/// Servim DOAR fișiere din baza de date și aflate sub folderele configurate.
async fn row_for(st: &AppState, id: i64) -> ApiResult<Value> {
    let s = st.clone();
    blocking(move || {
        let Some(r) = s.store.get(id)? else { return Err(HttpError::err(StatusCode::NOT_FOUND, "Imagine inexistentă")) };
        let path = r["path"].as_str().unwrap_or("").to_string();
        if !std::path::Path::new(&path).is_file() {
            return Err(HttpError::err(StatusCode::NOT_FOUND, "Imagine inexistentă"));
        }
        if !media::under_roots(&path, &s.cfg.get_folders()) {
            return Err(HttpError::err(StatusCode::FORBIDDEN, "Cale nepermisă"));
        }
        Ok(r)
    })
    .await
}

fn disposition(name: &str) -> String {
    let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("attachment; filename*=UTF-8''{enc}")
}

pub(super) async fn serve_file(path: PathBuf, mime: &str, download_as: Option<String>) -> ApiResult<Response> {
    // în flux: primii octeți pleacă imediat, fără să citim tot fișierul în memorie
    let f = tokio::fs::File::open(&path).await.map_err(|_| ApiError::not_found("Imagine inexistentă"))?;
    let len = f.metadata().await.map(|m| m.len()).ok();
    let mut r = Response::new(axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(f)));
    let h = r.headers_mut();
    if let Some(n) = len {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(n));
    }
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    if let Some(n) = download_as {
        if let Ok(v) = HeaderValue::from_str(&disposition(&n)) {
            h.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    Ok(r)
}

/// Generări de miniaturi la cerere simultane: fiecare decodează o poză întreagă (zeci de MB în RAM), iar o pagină de galerie cere zeci deodată.
static THUMB_GEN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// Miniatura unei poze. Calea obișnuită (miniatura e deja pe disc) face un singur SELECT: nu mai atinge originalul (`is_file` + canonicalizarea
/// căii și a fiecărui folder), care pe un disc extern sau de rețea costa cel mai mult și făcea miniaturile să dispară când sursa nu e montată.
/// Fișierul e legat de conținut (`key`), deci ETag-ul e `key`; revalidarea ține de un 304 fără citirea fișierului.
/// `private`: o miniatură e o poză a familiei, nu are ce căuta într-un cache comun.
pub async fn thumb(State(st): State<AppState>, Path(id): Path<i64>, headers: axum::http::HeaderMap) -> ApiResult<Response> {
    let s = st.clone();
    let row = blocking(move || Ok(s.store.get(id)?)).await?.ok_or_else(|| ApiError::not_found("Imagine inexistentă"))?;
    let key = row["key"].as_str().unwrap_or("").to_string();
    let dst = st.store.thumb_path(&key);
    let etag = format!("\"{key}\"");
    if dst.is_file() {
        return serve_thumb(dst, &etag, &headers).await;
    }
    // miniatura nu a apucat să fie scrisă la indexare: acum originalul contează, deci doar din folderele configurate
    let r = row_for(&st, id).await?;
    let src = r["path"].as_str().unwrap_or("").to_string();
    let _slot = THUMB_GEN.acquire().await.ok();
    if !dst.is_file() {
        // (o altă cerere a putut-o genera cât am așteptat locul)
        let d = dst.clone();
        let is_vid = crate::video::is_video(&src);
        blocking(move || {
            if is_vid {
                media::make_video_thumb(std::path::Path::new(&src), &d, config::THUMB_SIZE, 80)
            } else {
                media::make_jpeg(std::path::Path::new(&src), &d, Some(config::THUMB_SIZE), 80)
            }
        })
        .await
        .map_err(|_| ApiError::unprocessable("Nu pot genera miniatura"))?;
    }
    serve_thumb(dst, &etag, &headers).await
}

async fn serve_thumb(dst: PathBuf, etag: &str, headers: &axum::http::HeaderMap) -> ApiResult<Response> {
    let fresh = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains(etag));
    let mut r = if fresh {
        let mut r = Response::new(axum::body::Body::empty());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r
    } else {
        serve_file(dst, "image/jpeg", None).await?
    };
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    Ok(r)
}

pub async fn image(State(st): State<AppState>, Path(id): Path<i64>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Response> {
    let dl = P(q).int("dl")?.unwrap_or(0) != 0;
    let r = row_for(&st, id).await?;
    let path = r["path"].as_str().unwrap_or("").to_string();
    let ext = std::path::Path::new(&path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    if config::VIDEO_EXTS.contains(&ext.as_str()) {
        return Err(ApiError::not_found("Este un videoclip: folosește /api/video/"));
    }
    let fname = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned());
    if config::BROWSER_EXTS.contains(&ext.as_str()) {
        let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
        return serve_file(PathBuf::from(path), &mime, if dl { fname } else { None }).await;
    }
    if dl && media::is_raw(std::path::Path::new(&path)) {
        return serve_file(PathBuf::from(path), "application/octet-stream", fname).await; // descărcarea dă fișierul RAW, nu previzualizarea
    }
    // TIFF/BMP/... -> JPEG pentru browser, cu cache pe disc
    let key = r["key"].as_str().unwrap_or("").to_string();
    let dst = st.cfg.data_dir.join("full").join(format!("{key}.jpg"));
    if !dst.exists() {
        let d = dst.clone();
        blocking(move || media::make_jpeg(std::path::Path::new(&path), &d, None, 92)).await.map_err(|_| ApiError::unprocessable("Nu pot converti imaginea"))?;
    }
    let name = r["name"].as_str().map(|n| format!("{n}.jpg"));
    serve_file(dst, "image/jpeg", if dl { name } else { None }).await
}

/// (început, sfârșit inclusiv) dintr-un antet `Range: bytes=…` pentru un fișier de `len` octeți; `Err(())` = 416.
fn parse_range(h: &str, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return Ok(None) };
    let spec = spec.split(',').next().unwrap_or("").trim(); // doar primul interval
    let (a, b) = spec.split_once('-').ok_or(())?;
    if len == 0 {
        return Err(());
    }
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().map_err(|_| ())?; // „-N” = ultimii N octeți
        (len.saturating_sub(n), len - 1)
    } else {
        let s: u64 = a.parse().map_err(|_| ())?;
        let e: u64 = if b.is_empty() { len - 1 } else { b.parse::<u64>().map_err(|_| ())?.min(len - 1) };
        (s, e)
    };
    if start > end || start >= len {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// Fișier servit în flux, cu suport `Range` (derulare video în browser).
pub(super) async fn serve_ranged(path: PathBuf, mime: &str, range: Option<&str>, download_as: Option<String>) -> ApiResult<Response> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(&path).await.map_err(|_| ApiError::not_found("Videoclip inexistent"))?;
    let len = f.metadata().await.map_err(|_| ApiError::not_found("Videoclip inexistent"))?.len();
    let (status, start, end) = match range.map(|h| parse_range(h, len)) {
        None | Some(Ok(None)) => (StatusCode::OK, 0, len.saturating_sub(1)),
        Some(Ok(Some((s, e)))) => (StatusCode::PARTIAL_CONTENT, s, e),
        Some(Err(())) => {
            let mut r = Response::new(axum::body::Body::empty());
            *r.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            r.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes */{len}")).unwrap());
            return Ok(r);
        }
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    f.seek(std::io::SeekFrom::Start(start)).await.map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(f.take(n)));
    let mut r = Response::new(body);
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(n));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {start}-{end}/{len}")).unwrap());
    }
    if let Some(n) = download_as {
        if let Ok(v) = HeaderValue::from_str(&disposition(&n)) {
            h.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    Ok(r)
}

/// Videoclipul original, servit direct (cu Range: derulare în browser). Fără conversie: redarea depinde de codec-ul din fișier.
pub async fn video_file(State(st): State<AppState>, Path(id): Path<i64>, Query(q): Query<HashMap<String, String>>, headers: axum::http::HeaderMap) -> ApiResult<Response> {
    let dl = P(q).int("dl")?.unwrap_or(0) != 0;
    let r = row_for(&st, id).await?;
    let path = r["path"].as_str().unwrap_or("").to_string();
    if !crate::video::is_video(&path) {
        return Err(ApiError::not_found("Nu este un videoclip"));
    }
    let ext = std::path::Path::new(&path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let mime = config::VIDEO_MIME.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m).unwrap_or("application/octet-stream");
    let fname = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned());
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(String::from);
    serve_ranged(PathBuf::from(path), mime, range.as_deref(), if dl { fname } else { None }).await
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn range_header_parsing() {
        assert_eq!(parse_range("bytes=0-99", 1000), Ok(Some((0, 99))));
        assert_eq!(parse_range("bytes=500-", 1000), Ok(Some((500, 999))));
        assert_eq!(parse_range("bytes=-100", 1000), Ok(Some((900, 999))));
        assert_eq!(parse_range("bytes=900-5000", 1000), Ok(Some((900, 999)))); // capătul se limitează la fișier
        assert_eq!(parse_range("bytes=0-9,20-29", 1000), Ok(Some((0, 9)))); // doar primul interval
        assert_eq!(parse_range("bytes=1000-", 1000), Err(()));
        assert_eq!(parse_range("bytes=50-10", 1000), Err(()));
        assert_eq!(parse_range("bytes=x-y", 1000), Err(()));
        assert_eq!(parse_range("items=0-1", 1000), Ok(None)); // unitate necunoscută: se ignoră
        assert_eq!(parse_range("bytes=0-1", 0), Err(()));
    }
}
