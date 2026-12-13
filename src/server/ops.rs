//! Rutele etapei 7: ștergere prin coș, export de album (folder / zip), duplicate, benchmark, coș și import.

use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

use super::routes::{blocking, serve_file, serve_ranged, CACHE, P};
use super::{cap_ids, gone, ApiError, AppState, HttpError, IdsBody};
use crate::config;
use crate::logbus::log;
use crate::{media, video};

type ApiResult<T> = Result<T, ApiError>;

// ------------------------------------------------------------------------------------------------ ștergere (prin coș)
const MAX_DUP_GROUP: usize = 500;

/// Mod „trash”: fișierul se mută în coș. Mod „library”: doar se scoate din bibliotecă.
pub async fn remove_photo(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || {
        if st.store.get(id)?.is_none() {
            return Err(gone("Poză inexistentă"));
        }
        Ok(Json(st.trash.remove_photos(&[id], "galerie", true)?))
    })
    .await
}

pub async fn bulk_delete(State(st): State<AppState>, Json(b): Json<IdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(st.trash.remove_photos(&b.ids, "galerie", true)?))).await
}

// ------------------------------------------------------------------------------------------------ dată / locație în EXIF
#[derive(Deserialize)]
pub struct MetaBody {
    ids: Vec<i64>,
    /// ora locală "AAAA-LL-ZZTHH:MM[:SS]"; absentă = neschimbată
    taken: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
}

/// Scrie data și/sau coordonatele în fișierele originale (nu doar în baza de date). Eșecul unei poze nu le oprește pe celelalte.
pub async fn bulk_meta(State(st): State<AppState>, Json(b): Json<MetaBody>) -> ApiResult<Json<Value>> {
    let taken = match b.taken.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => {
            let dt = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M"))
                .map_err(|_| ApiError::bad("Dată invalidă"))?;
            if !crate::exif_write::YEARS.contains(&chrono::Datelike::year(&dt)) {
                return Err(ApiError::bad(format!("Dată invalidă: anul trebuie să fie între {} și {}", crate::exif_write::YEARS.start(), crate::exif_write::YEARS.end())));
            }
            let ts = chrono::TimeZone::from_local_datetime(&chrono::Local, &dt).earliest().ok_or_else(|| ApiError::bad("Dată invalidă"))?;
            Some(ts.timestamp() as f64)
        }
    };
    let gps = match (b.lat, b.lon) {
        (Some(a), Some(o)) => Some((a, o)),
        (None, None) => None,
        _ => return Err(ApiError::bad("Latitudinea și longitudinea se dau împreună")),
    };
    if taken.is_none() && gps.is_none() {
        return Err(ApiError::bad("Nimic de modificat"));
    }
    if b.ids.is_empty() || b.ids.len() > 5000 {
        return Err(ApiError::bad("Selecție invalidă"));
    }
    blocking(move || {
        let (mut ok, mut failed) = (0, vec![]);
        for id in b.ids {
            let r = (|| -> Result<(), String> {
                let d = st.store.get(id).map_err(|e| e.to_string())?.ok_or("poză inexistentă")?;
                let path = PathBuf::from(d["path"].as_str().unwrap_or_default());
                crate::exif_write::set(&path, taken, gps)?;
                let chash = crate::hash::hash_file(&path).map_err(|e| e.to_string())?;
                let m = std::fs::metadata(&path).map_err(|e| e.to_string())?;
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
                st.store.set_taken_gps(id, taken, gps, &chash, mtime, m.len() as i64).map_err(|e| e.to_string())
            })();
            match r {
                Ok(()) => ok += 1,
                Err(why) => failed.push(json!({"id": id, "reason": why})),
            }
        }
        super::security::audit(&st.cfg, &format!("Dată/locație scrise în EXIF: {ok} poze, {} eșecuri", failed.len()));
        Ok(Json(json!({"ok": ok, "failed": failed})))
    })
    .await
}

// ------------------------------------------------------------------------------------------------ export album
#[derive(Deserialize)]
pub struct ExportBody {
    folder: String,
}

pub async fn album_export(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<ExportBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.exporter.start(id, b.folder.trim().trim_matches('"'))?;
        Ok(Json(serde_json::to_value(st.exporter.snapshot())?))
    })
    .await
}

pub async fn export_status(State(st): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(st.exporter.snapshot()).unwrap_or(json!({})))
}

/// Descarcă albumul ca .zip (în flux, fără fișier temporar; fișierele originale nu se modifică).
pub async fn album_zip(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let (name, files) = blocking(move || Ok(st.store.album_files(id)?)).await?;
    let name = name.ok_or_else(|| ApiError::not_found("Album inexistent"))?;
    static BAD_NAME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let safe: String = BAD_NAME.get_or_init(|| regex::Regex::new(r#"[\\/:*?"<>|]+"#).unwrap()).replace_all(&name, "_").into_owned();
    let fname = format!("{}.zip", if safe.is_empty() { "album" } else { &safe });
    let enc: String = fname.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(stream) = crate::exporter::zip_stream(files) else {
        return Err(HttpError::err(StatusCode::TOO_MANY_REQUESTS, "Sunt deja prea multe arhive în curs de descărcare. Reîncearcă în câteva clipe.").into());
    };
    let mut r = Response::new(Body::from_stream(stream));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    r.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{enc}")).unwrap());
    Ok(r)
}

// ------------------------------------------------------------------------------------------------ duplicate
#[derive(Deserialize)]
pub struct DupScanBody {
    #[serde(default = "p95")]
    threshold: f64,
}
fn p95() -> f64 {
    0.95
}

pub async fn dup_scan(State(st): State<AppState>, Json(b): Json<DupScanBody>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"started": st.dups.start(b.threshold)?})))).await
}

pub async fn dup_cancel(State(st): State<AppState>) -> Json<Value> {
    st.dups.cancel();
    Json(json!({"ok": true}))
}

pub async fn dup_status(State(st): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(st.dups.snapshot()).unwrap_or(json!({})))
}

pub async fn dup_groups(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let kind = p.s("kind").unwrap_or("exact").to_string();
    if kind != "exact" && kind != "near" {
        return Err(ApiError::bad("Tip invalid"));
    }
    let offset = p.range("offset", 0, 0, i64::MAX)? as usize;
    let limit = p.range("limit", 10, 1, 50)? as usize;
    blocking(move || {
        let (total, groups) = st.dups.page(&kind, offset, limit)?;
        Ok(Json(json!({"total": total, "groups": groups})))
    })
    .await
}

/// Distribuția scorurilor „celui mai apropiat vecin” + perechi-exemplu: ajută la alegerea pragului.
pub async fn dup_calibration(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(crate::duplicates::calibrate(&st.store, 1500)?))).await
}

#[derive(Deserialize)]
pub struct ResolveBody {
    keep: i64,
    others: Vec<i64>,
}

/// Păstrează o poză; celelalte se mută în coș (sau doar se exclud din bibliotecă, după setare).
pub async fn dup_resolve(State(st): State<AppState>, Json(b): Json<ResolveBody>) -> ApiResult<Json<Value>> {
    if b.others.len() > MAX_DUP_GROUP {
        return Err(ApiError::bad(format!("Un grup de duplicate are cel mult {MAX_DUP_GROUP} de copii.")));
    }
    blocking(move || {
        let Some(keep) = st.store.get(b.keep)? else { return Err(gone("Poza păstrată nu există")) };
        let keep_path = keep["path"].as_str().unwrap_or("");
        if st.cfg.get_settings().delete_mode == "trash" && !std::path::Path::new(keep_path).is_file() {
            return Err(HttpError::err(
                StatusCode::BAD_REQUEST,
                "Poza păstrată nu mai există pe disc: nu mut copiile, ca să nu rămâi fără nicio variantă.",
            ));
        }
        st.store.merge_metadata(b.keep, &b.others)?;
        let (mut mode, mut moved, mut excluded, mut missing) = (Value::Null, 0i64, 0i64, 0i64);
        let (mut failed, mut tids): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
        for o in &b.others {
            let Some(row) = st.store.get(*o)? else { continue };
            if *o == b.keep {
                continue;
            }
            let same = row["chash"].as_str().is_some_and(|h| !h.is_empty() && Some(h) == keep["chash"].as_str());
            // copie identică: fără excludere pe conținut (poza păstrată are același conținut)
            let r = st.trash.remove_photos(&[*o], "duplicat", !same)?;
            mode = r["mode"].clone();
            moved += r["moved"].as_i64().unwrap_or(0);
            excluded += r["excluded"].as_i64().unwrap_or(0);
            missing += r["missing"].as_i64().unwrap_or(0);
            failed.extend(r["failed"].as_array().cloned().unwrap_or_default());
            tids.extend(r["trash_ids"].as_array().cloned().unwrap_or_default());
        }
        Ok(Json(json!({"mode": mode, "moved": moved, "excluded": excluded, "missing": missing, "failed": failed, "trash_ids": tids})))
    })
    .await
}

pub async fn dup_ignore(State(st): State<AppState>, Json(b): Json<IdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"key": st.store.ignore_group(&b.ids)?})))).await
}

// ------------------------------------------------------------------------------------------------ benchmark
#[derive(Deserialize)]
pub struct BenchBody {
    #[serde(default = "sixteen")]
    n: i64,
}
fn sixteen() -> i64 {
    16
}

pub async fn benchmark_start(State(st): State<AppState>, Json(b): Json<BenchBody>) -> ApiResult<Json<Value>> {
    st.bench.start(b.n)?;
    Ok(Json(serde_json::to_value(st.bench.snapshot()).unwrap_or(json!({}))))
}

pub async fn benchmark_status(State(st): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(st.bench.snapshot()).unwrap_or(json!({})))
}

// ------------------------------------------------------------------------------------------------ coș
pub async fn trash_list(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let offset = p.range("offset", 0, 0, i64::MAX)? as usize;
    let limit = p.range("limit", 60, 1, 200)? as usize;
    blocking(move || {
        let days = st.cfg.get_settings().trash_days as f64;
        let (total, size, rows) = st.store.trash_list(offset, limit)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64();
        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let is_vid = video::is_video(&r.name) || video::is_video(&r.trash_path);
                json!({
                    "id": r.id, "name": r.name, "rel": st.store.rel(&r.orig_path), "size": r.size, "reason": r.reason, "deleted": r.deleted,
                    "date": crate::store::fmt_date(Some(r.deleted), false),
                    "kind": if is_vid { "video" } else { "image" },
                    "days_left": if days > 0.0 { json!((((r.deleted + days * 86400.0 - now) / 86400.0).floor() as i64 + 1).max(0)) } else { Value::Null },
                })
            })
            .collect();
        Ok(Json(json!({"total": total, "bytes": size, "days": days as i64, "items": items})))
    })
    .await
}

async fn trash_row(st: &AppState, id: i64) -> ApiResult<crate::store::ops::TrashRow> {
    let s = st.clone();
    blocking(move || {
        let rows = s.store.trash_get(Some(&[id]))?;
        match rows.into_iter().next() {
            Some(r) if std::path::Path::new(&r.trash_path).is_file() => Ok(r),
            _ => Err(gone("Element inexistent")),
        }
    })
    .await
}

pub async fn trash_thumb(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let r = trash_row(&st, id).await?;
    let bytes = blocking(move || {
        let path = PathBuf::from(&r.trash_path);
        let img = if video::is_video(&r.trash_path) {
            video::grab(&path, &[0.10], 520)?.into_iter().next().ok_or_else(|| anyhow::anyhow!("fără cadru"))?
        } else {
            media::load_oriented(&path)?.to_rgb8()
        };
        media::encode_jpeg(&media::fit_rgb(&img, 260), 78)
    })
    .await
    .map_err(|_| ApiError::unprocessable("Nu pot afișa fișierul"))?;
    let mut resp = Response::new(Body::from(bytes));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    Ok(resp)
}

/// Videoclipul din coș, pentru lightbox (același mecanism ca la `/api/video/`).
pub async fn trash_video(State(st): State<AppState>, Path(id): Path<i64>, headers: HeaderMap) -> ApiResult<Response> {
    let r = trash_row(&st, id).await?;
    if !video::is_video(&r.trash_path) {
        return Err(ApiError::not_found("Element inexistent"));
    }
    let ext = std::path::Path::new(&r.trash_path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let mime = config::VIDEO_MIME.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m).unwrap_or("application/octet-stream");
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(String::from);
    serve_ranged(PathBuf::from(r.trash_path), mime, range.as_deref(), None).await
}

/// Imaginea întreagă dintr-un element al coșului (pentru lightbox); TIFF/BMP/HEIC se convertesc în JPEG.
pub async fn trash_image(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let r = trash_row(&st, id).await?;
    let ext = std::path::Path::new(&r.trash_path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    if config::BROWSER_EXTS.contains(&ext.as_str()) {
        let mime = mime_guess::from_path(&r.trash_path).first_or_octet_stream().to_string();
        return serve_file(PathBuf::from(r.trash_path), &mime, None).await;
    }
    let bytes = blocking(move || media::encode_jpeg(&media::load_oriented(std::path::Path::new(&r.trash_path))?.to_rgb8(), 92))
        .await
        .map_err(|_| ApiError::unprocessable("Nu pot afișa fișierul"))?;
    let mut resp = Response::new(Body::from(bytes));
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    Ok(resp)
}

#[derive(Deserialize)]
pub struct TrashIdsBody {
    ids: Option<Vec<i64>>, // None = tot coșul (doar la golire)
}

pub async fn trash_restore(State(st): State<AppState>, Json(b): Json<TrashIdsBody>) -> ApiResult<Json<Value>> {
    let ids = b.ids.filter(|i| !i.is_empty()).ok_or_else(|| ApiError::bad("Nu ai ales nimic."))?;
    cap_ids(ids.len())?;
    blocking(move || {
        let mut res = st.trash.restore(&ids)?;
        // pozele cu date păstrate revin imediat în galerie; scanarea pornește doar pentru cele care trebuie reindexate
        res["scan_started"] = json!(if res["needs_scan"].as_i64().unwrap_or(0) > 0 { st.indexer.start() } else { false });
        Ok(Json(res))
    })
    .await
}

/// Șterge DEFINITIV din coș (`ids: null` -> tot coșul).
pub async fn trash_purge(State(st): State<AppState>, Json(b): Json<TrashIdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.as_ref().map_or(0, Vec::len))?;
    blocking(move || Ok(Json(json!({"purged": st.trash.purge(b.ids.as_deref())?})))).await
}

// ------------------------------------------------------------------------------------------------ import
/// Încărcare din browser într-un loc temporar (staging). Câmpurile `batch` și `mtimes` trebuie să preceadă fișierele
/// (cum le trimite interfața).
pub async fn import_upload(State(st): State<AppState>, mut mp: Multipart) -> ApiResult<Json<Value>> {
    let (mut dest, mut stamps): (Option<PathBuf>, Vec<f64>) = (None, vec![]);
    let (mut saved, mut index) = (0usize, 0usize);
    let mut total = 0u64; // octeți scriși în această cerere (pentru verificarea spațiului liber)
    let limit = st.cfg.max_upload_mb * 1048576;
    let bad = |e: axum::extract::multipart::MultipartError| ApiError::bad(format!("Încărcare eșuată: {e}"));
    while let Some(mut field) = mp.next_field().await.map_err(bad)? {
        match field.name().unwrap_or("").to_string().as_str() {
            "batch" => {
                let b = field.text().await.map_err(bad)?;
                static BATCH_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
                if !BATCH_RE.get_or_init(|| regex::Regex::new(r"^[0-9a-f]{8,32}$").expect("regex static")).is_match(&b) {
                    return Err(ApiError::bad("Lot invalid"));
                }
                let d = st.importer.staging_dir(&b);
                std::fs::create_dir_all(&d).map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
                dest = Some(d);
            }
            "mtimes" => {
                stamps = serde_json::from_str::<Vec<f64>>(&field.text().await.map_err(bad)?).unwrap_or_default();
            }
            "files" => {
                let Some(dir) = dest.clone() else { return Err(ApiError::bad("Lot invalid")) };
                let raw = field.file_name().unwrap_or("poza").to_string();
                let i = index;
                index += 1;
                if index > MAX_UPLOAD_FILES {
                    return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, format!("Prea multe fișiere într-o singură încărcare (maxim {MAX_UPLOAD_FILES}).")));
                }
                let name = safe_upload_name(&raw);
                if !crate::indexer::is_media(std::path::Path::new(&name)) {
                    continue;
                }
                // spațiu liber pe disc, cu o rezervă: nu umplem discul cu un lot prea mare
                let free = fs2::available_space(&dir).unwrap_or(u64::MAX).saturating_sub(DISK_RESERVE);
                let mut target = dir.join(&name);
                if target.exists() {
                    let (stem, ext) = (target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "poza".into()), target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
                    let suffix: String = (0..3).map(|_| format!("{:02x}", rand_byte())).collect();
                    target = dir.join(format!("{stem}-{suffix}{ext}"));
                }
                let mut out = tokio::fs::File::create(&target).await.map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
                let mut written = 0u64;
                use tokio::io::AsyncWriteExt;
                while let Some(chunk) = field.chunk().await.map_err(bad)? {
                    written += chunk.len() as u64;
                    if written > limit {
                        drop(out);
                        let _ = tokio::fs::remove_file(&target).await;
                        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, format!("Fișierul „{name}” depășește limita de {} MB (MAX_UPLOAD_MB).", st.cfg.max_upload_mb)));
                    }
                    if total + written > free {
                        drop(out);
                        let _ = tokio::fs::remove_file(&target).await;
                        return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, "Nu e destul spațiu liber pe disc pentru această încărcare.".into()));
                    }
                    out.write_all(&chunk).await.map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
                }
                out.flush().await.ok();
                drop(out);
                total += written;
                // data modificării originale a fișierului (File.lastModified din browser, în ms)
                if let Some(ms) = stamps.get(i).copied().filter(|m| *m > 0.0) {
                    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&target) {
                        let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(ms / 1000.0));
                    }
                }
                saved += 1;
            }
            _ => {}
        }
    }
    if dest.is_none() {
        return Err(ApiError::bad("Lot invalid"));
    }
    Ok(Json(json!({"saved": saved})))
}

/// Cel mult atâtea fișiere într-o cerere de încărcare.
const MAX_UPLOAD_FILES: usize = 50_000;
/// Spațiu liber lăsat pe disc la încărcare (1 GiB).
const DISK_RESERVE: u64 = 1 << 30;

/// Nume de fișier sigur pe Windows: fără separatori, fără `:` (fluxuri alternative `a.jpg:ads`), fără caractere interzise,
/// fără nume rezervate (CON, NUL, COM1…), fără punct/spațiu la capăt.
fn safe_upload_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name: String = base.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    name = name.trim_end_matches(['.', ' ']).to_string();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        name.insert(0, '_');
    }
    if name.is_empty() || name.chars().all(|c| c == '.') {
        "poza".into()
    } else {
        name
    }
}

fn rand_byte() -> u8 {
    let mut b = [0u8; 1];
    let _ = getrandom::fill(&mut b);
    b[0]
}

#[derive(Deserialize)]
pub struct PlanBody {
    source: Option<String>,
    batch: Option<String>,
    #[serde(default)]
    event: String,
    #[serde(default)]
    tags: String,
    #[serde(default = "copy")]
    mode: String,
    #[serde(default = "file")]
    nodate: String,
}
fn copy() -> String {
    "copy".into()
}
fn file() -> String {
    "file".into()
}

pub async fn import_plan(State(st): State<AppState>, Json(b): Json<PlanBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.importer.start_plan(b.source.as_deref(), b.batch.as_deref(), &b.event, &b.tags, &b.mode, &b.nodate)?;
        Ok(Json(st.importer.snapshot()))
    })
    .await
}

pub async fn import_status(State(st): State<AppState>) -> Json<Value> {
    Json(st.importer.snapshot())
}

#[derive(Deserialize, Default)]
pub struct RunBody {
    #[serde(default)]
    confirm_move: bool,
}

pub async fn import_run(State(st): State<AppState>, body: axum::body::Bytes) -> ApiResult<Json<Value>> {
    let b: RunBody = serde_json::from_slice(&body).unwrap_or_default();
    blocking(move || {
        st.importer.run(b.confirm_move)?;
        Ok(Json(st.importer.snapshot()))
    })
    .await
}

pub async fn import_cancel(State(st): State<AppState>) -> Json<Value> {
    if st.importer.cancel() {
        log("Import: anulare cerută.");
    }
    Json(st.importer.snapshot())
}

#[cfg(test)]
mod tests {
    use super::safe_upload_name;

    #[test]
    fn upload_names_are_safe_on_windows() {
        assert_eq!(safe_upload_name("IMG_1.jpg"), "IMG_1.jpg");
        assert_eq!(safe_upload_name("../../etc/a.jpg"), "a.jpg");
        assert_eq!(safe_upload_name(r"C:\x\y\a.jpg"), "a.jpg");
        assert_eq!(safe_upload_name("a.jpg:stream"), "a.jpg_stream"); // flux alternativ NTFS
        assert_eq!(safe_upload_name("NUL.jpg"), "_NUL.jpg");
        assert_eq!(safe_upload_name("com1.png"), "_com1.png");
        assert_eq!(safe_upload_name("COM10.png"), "COM10.png"); // doar COM1–COM9 sunt rezervate
        assert_eq!(safe_upload_name("a?b*.jpg."), "a_b_.jpg");
        assert_eq!(safe_upload_name(""), "poza");
        assert_eq!(safe_upload_name(".."), "poza");
    }
}
