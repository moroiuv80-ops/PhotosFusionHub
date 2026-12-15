//! Serverul web (axum): interfața încorporată, API-ul `/api/*` și protecțiile din `security`.

pub mod library;
pub mod ops;
pub mod people;
pub mod routes;
pub mod security;

use anyhow::Result;
use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use rust_embed::RustEmbed;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::config::Config;
use crate::embed::{Embed, EmbedError, LazyEmbedder};
use crate::op_error::OpError;
use crate::indexer::Indexer;
use crate::logbus::log;
use crate::store::Store;
use security::Security;

#[derive(RustEmbed)]
#[folder = "web/"]
struct Assets;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub store: Arc<Store>,
    pub indexer: Arc<Indexer>,
    pub embedder: Arc<dyn Embed>,
    pub sec: Arc<Security>,
    pub geo: Arc<crate::geo::Geo>,
    pub trash: Arc<crate::trash::TrashService>,
    pub importer: Arc<crate::importer::ImportJob>,
    pub exporter: Arc<crate::exporter::ExportJob>,
    pub dups: Arc<crate::duplicates::DupJob>,
    pub bench: Arc<crate::bench::BenchJob>,
    pub watcher: Arc<crate::watcher::AutoScan>,
}

impl AppState {
    pub fn new(cfg: Arc<Config>, store: Arc<Store>, embedder: Arc<dyn Embed>) -> Self {
        let indexer = Arc::new(Indexer::new(store.clone(), cfg.clone(), embedder.clone()));
        let sec = Arc::new(Security::default());
        sec.users_changed(&store, None, None, false);
        let trash = Arc::new(crate::trash::TrashService::new(store.clone(), cfg.clone()));
        let importer = crate::importer::ImportJob::new(store.clone(), cfg.clone(), indexer.clone());
        let watcher = crate::watcher::AutoScan::new(cfg.clone(), indexer.clone(), importer.clone(), Some(trash.clone()), store.clone());
        AppState {
            exporter: crate::exporter::ExportJob::new(store.clone()),
            dups: crate::duplicates::DupJob::new(store.clone()),
            bench: crate::bench::BenchJob::new(embedder.clone(), cfg.clone(), indexer.clone()),
            geo: crate::geo::Geo::shared(),
            cfg,
            store,
            indexer,
            embedder,
            sec,
            trash,
            importer,
            watcher,
        }
    }
}

/// Eroare de API: `{"detail": "..."}` cu codul HTTP potrivit (ca FastAPI).
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn bad(msg: impl Into<String>) -> Self {
        ApiError(StatusCode::BAD_REQUEST, msg.into())
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        ApiError(StatusCode::NOT_FOUND, msg.into())
    }
    pub fn unprocessable(msg: impl Into<String>) -> Self {
        ApiError(StatusCode::UNPROCESSABLE_ENTITY, msg.into())
    }
}

/// Eroare cu cod HTTP, transportată prin `anyhow` din codul blocant.
#[derive(Debug)]
pub struct HttpError(pub StatusCode, pub String);

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for HttpError {}

/// Eroare 404 pentru rutele care lucrează prin `blocking` (anyhow).
pub(crate) fn gone(msg: &str) -> anyhow::Error {
    HttpError::err(StatusCode::NOT_FOUND, msg)
}

/// Corp JSON `{"ids": [...]}` pentru acțiunile pe mai multe poze.
#[derive(serde::Deserialize)]
pub struct IdsBody {
    pub(crate) ids: Vec<i64>,
}

/// Plafon larg, doar împotriva cererilor scăpate de sub control: interfața trimite toate pozele selectate într-o singură cerere.
/// Fără el, un corp de 2 MB poartă ~150.000 de id-uri, iar fiecare rută le prelucrează unul câte unul.
pub(crate) const MAX_BULK_IDS: usize = 20_000;

pub(crate) fn cap_ids(n: usize) -> Result<(), ApiError> {
    if n > MAX_BULK_IDS {
        return Err(ApiError::bad(format!("Prea multe poze într-o singură cerere (maximum {MAX_BULK_IDS}).")));
    }
    Ok(())
}

impl HttpError {
    pub fn err(code: StatusCode, msg: &str) -> anyhow::Error {
        anyhow::Error::new(HttpError(code, msg.to_string()))
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        if let Some(h) = e.downcast_ref::<HttpError>() {
            return ApiError(h.0, h.1.clone());
        }
        match e.downcast_ref() {
            Some(OpError::Busy(m)) => return ApiError(StatusCode::CONFLICT, m.clone()),
            Some(OpError::Invalid(m)) => return ApiError(StatusCode::BAD_REQUEST, m.clone()),
            None => {}
        }
        if let Some(crate::store::StoreError::Invalid(m)) = e.downcast_ref() {
            return ApiError(StatusCode::BAD_REQUEST, m.clone());
        }
        if let Some(EmbedError::NotReady(m)) = e.downcast_ref() {
            return ApiError(StatusCode::SERVICE_UNAVAILABLE, m.clone());
        }
        log(format!("Eroare internă: {e:#}"));
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Eroare internă (vezi jurnalul).".into())
    }
}

impl From<crate::store::StoreError> for ApiError {
    fn from(e: crate::store::StoreError) -> Self {
        match e {
            crate::store::StoreError::Invalid(m) => ApiError(StatusCode::BAD_REQUEST, m),
            crate::store::StoreError::Other(e) => e.into(),
            e => anyhow::Error::new(e).into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}

/// Un fișier din `web/` (None dacă nu există). `cache`: antetul Cache-Control.
pub fn static_response(path: &str, cache: Option<&'static str>) -> Option<Response> {
    static_response_for(&axum::http::HeaderMap::new(), path, cache)
}

/// Identificator al build-ului: hash peste toate fișierele din `web/`. Intră în `?v=` din URL-urile css/js ale lui index.html
/// și în ETag-ul lui, deci orice schimbare de fișier schimbă URL-urile și pagina nu rămâne cu cod vechi din cache.
fn build_id() -> String {
    use sha2::{Digest, Sha256};
    let mut names: Vec<_> = Assets::iter().collect();
    names.sort();
    let mut h = Sha256::new();
    for n in names {
        if let Some(f) = Assets::get(&n) {
            h.update(n.as_bytes());
            h.update(f.metadata.sha256_hash());
        }
    }
    h.finalize().iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// `/static/…js|css"` → `/static/…js|css?v=<id>"`.
fn version_urls(html: &str, id: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(/static/[^"?]+\.(?:js|css))""#).unwrap());
    RE.replace_all(html, format!("${{1}}?v={id}\"")).into_owned()
}

/// base64 standard (cu `=`) al unui digest: `'sha256-…'` din CSP. shortcut: encoder propriu de ~8 linii în loc de o dependență; pentru 32 de octeți.
fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// Sursa CSP `'sha256-…'` a unui script inline. Browserul face hash pe textul elementului după parsarea HTML, care transformă CRLF și CR în LF.
pub fn script_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    format!("'sha256-{}'", b64(&Sha256::digest(text.as_bytes())))
}

/// Hash-urile scripturilor inline (cele fără `src`) dintr-o pagină HTML, în ordinea din pagină.
pub fn inline_script_hashes(html: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)<script([^>]*)>(.*?)</script>").unwrap());
    RE.captures_iter(html).filter(|c| !c[1].contains("src=")).map(|c| script_hash(&c[2])).collect()
}

/// CSP-ul tuturor răspunsurilor. `script-src` nu are 'unsafe-inline': scripturile inline ale paginilor se admit după hash, calculat o dată, la prima
/// cerere, pe textul pe care îl trimitem (index.html după `version_urls`: scriptul de limbă conține un URL /static/…js care primește `?v=`).
/// Editarea unui script îi schimbă hash-ul de la sine; un script injectat nu se potrivește cu niciunul. `style-src` păstrează 'unsafe-inline'
/// (atribute `style=` în pagină). shortcut: valoarea se calculează o dată pe proces; în debug (web/ citit de pe disc) un script inline editat
/// e blocat până repornești serverul (cade în siguranță), iar în release fișierele sunt încorporate și nu se schimbă.
pub fn csp() -> &'static str {
    static CSP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CSP.get_or_init(|| {
        let mut hashes: Vec<String> = vec![];
        for page in ["index.html", "login.html", "offline.html"] {
            let Some(f) = Assets::get(page) else { continue };
            let html = String::from_utf8_lossy(&f.data).into_owned();
            let html = if page == "index.html" { version_urls(&html, &build_id()) } else { html };
            for h in inline_script_hashes(&html) {
                if !hashes.contains(&h) {
                    hashes.push(h);
                }
            }
        }
        format!(
            "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' {}; \
connect-src 'self'; font-src 'self'; media-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
            hashes.join(" ")
        )
    })
}

/// Ca `static_response`, plus `ETag` (hash-ul din `rust-embed`: se schimbă doar la un build nou), 304 la `If-None-Match`
/// și gzip pentru text când clientul îl acceptă (pe LAN/VPN, 400 KB de JS/CSS devin ~100 KB).
pub fn static_response_for(req: &axum::http::HeaderMap, path: &str, cache: Option<&'static str>) -> Option<Response> {
    use std::io::Write;
    let f = Assets::get(path)?;
    let mime = if path.ends_with(".webmanifest") { "application/manifest+json".to_string() } else { mime_guess::from_path(path).first_or_octet_stream().to_string() };
    let text = mime.starts_with("text/") || mime.contains("json") || mime.contains("javascript") || mime.contains("svg");
    let gzip = text && req.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"));
    let versioned = path == "index.html"; // singura pagină care referă css/js; link-urile ei primesc `?v=`
    let build = versioned.then(build_id);
    let hash: String = build.clone().unwrap_or_else(|| f.metadata.sha256_hash().iter().take(12).map(|b| format!("{b:02x}")).collect());
    let etag = format!("\"{hash}{}\"", if gzip { "-gz" } else { "" });
    let mut r = if req.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains(&etag)) {
        let mut r = Response::new(axum::body::Body::empty());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r
    } else {
        let raw = match &build {
            Some(id) => version_urls(&String::from_utf8_lossy(&f.data), id).into_bytes(),
            None => f.data.into_owned(),
        };
        let body = if gzip {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
            enc.write_all(&raw).ok()?;
            enc.finish().ok()?
        } else {
            raw
        };
        let mut r = Response::new(axum::body::Body::from(body));
        r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).ok()?);
        r
    };
    let h = r.headers_mut();
    h.insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    if text {
        h.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
    if gzip {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    if let Some(c) = cache {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static(c));
    }
    Some(r)
}

pub fn build_router(state: AppState) -> Router {
    use routes::*;
    Router::new()
        .route("/", get(index_page))
        .route("/static/{*path}", get(static_file))
        .route("/manifest.webmanifest", get(manifest))
        .route("/sw.js", get(service_worker))
        .route("/favicon.ico", get(favicon))
        .route("/api/status", get(status))
        .route("/api/logs", get(logs))
        .route("/api/settings", get(get_settings).post(set_settings))
        .route("/api/scan", post(scan))
        .route("/api/scan/stop", post(scan_stop))
        .route("/api/skipped", get(skipped))
        .route("/api/skipped/retry", post(skipped_retry))
        .route("/api/reset", post(reset))
        .route("/api/folders", get(folders).post(add_folder).delete(remove_folder))
        .route("/api/photos", get(photos))
        .route("/api/search", get(search))
        .route("/api/similar/{id}", get(similar))
        .route("/api/tree", get(tree))
        .route("/api/timeline", get(timeline))
        .route("/api/memories", get(memories))
        .route("/api/map", get(map_points))
        .route("/api/map/cities", get(map_cities))
        .route("/api/places", get(places))
        .route("/api/tags", get(tags))
        .route("/api/photo/{id}", get(photo_detail).delete(ops::remove_photo)) // ștergerea trece prin coș
        .route("/api/bulk/delete", post(ops::bulk_delete))
        .route("/api/bulk/meta", post(ops::bulk_meta))
        .route("/api/albums/{id}/export", post(ops::album_export))
        .route("/api/albums/{id}/zip", get(ops::album_zip))
        .route("/api/export/status", get(ops::export_status))
        .route("/api/duplicates/scan", post(ops::dup_scan))
        .route("/api/duplicates/cancel", post(ops::dup_cancel))
        .route("/api/duplicates/status", get(ops::dup_status))
        .route("/api/duplicates/groups", get(ops::dup_groups))
        .route("/api/duplicates/calibration", get(ops::dup_calibration))
        .route("/api/duplicates/resolve", post(ops::dup_resolve))
        .route("/api/duplicates/ignore", post(ops::dup_ignore))
        .route("/api/benchmark", post(ops::benchmark_start))
        .route("/api/benchmark/status", get(ops::benchmark_status))
        .route("/api/trash", get(ops::trash_list))
        .route("/api/trash/{id}/thumb", get(ops::trash_thumb))
        .route("/api/trash/{id}/video", get(ops::trash_video))
        .route("/api/trash/{id}/image", get(ops::trash_image))
        .route("/api/trash/restore", post(ops::trash_restore))
        .route("/api/trash/purge", post(ops::trash_purge))
        .route("/api/import/upload", post(ops::import_upload).layer(DefaultBodyLimit::disable()))
        .route("/api/import/plan", post(ops::import_plan))
        .route("/api/import/status", get(ops::import_status))
        .route("/api/import/run", post(ops::import_run))
        .route("/api/import/cancel", post(ops::import_cancel))
        .route("/api/thumb/{id}", get(thumb))
        .route("/api/image/{id}", get(image))
        .route("/api/video/{id}", get(video_file))
        // ---- biblioteca utilizatorului (etapa 5)
        .route("/api/photo/{id}/tags", post(library::add_tag))
        .route("/api/photo/{id}/tags/{tag}", delete(library::remove_tag))
        .route("/api/photo/{id}/favorite", post(library::photo_favorite))
        .route("/api/photo/{id}/rotation", get(library::get_rotation).post(library::set_rotation).delete(library::reset_rotation))
        .route("/api/photo/{id}/stack", get(library::photo_stack))
        .route("/api/photo/{id}/unstack", post(library::photo_unstack))
        .route("/api/stacks", post(library::stack_create))
        .route("/api/stacks/suggest", get(library::stack_suggest))
        .route("/api/stacks/apply", post(library::stack_apply))
        .route("/api/stacks/ignore", post(library::stack_ignore))
        .route("/api/stacks/{id}", delete(library::stack_delete))
        .route("/api/stacks/{id}/cover", post(library::stack_cover))
        .route("/api/bulk/favorite", post(library::bulk_favorite))
        .route("/api/bulk/archive", post(library::bulk_archive))
        .route("/api/bulk/tags", post(library::bulk_tags))
        .route("/api/albums", get(library::albums).post(library::album_create))
        .route("/api/albums/{id}", patch(library::album_rename).delete(library::album_delete))
        .route("/api/albums/{id}/items", post(library::album_add))
        .route("/api/albums/{id}/items/remove", post(library::album_remove))
        .route("/api/saved", get(library::saved_list).post(library::saved_save))
        .route("/api/saved/{id}", patch(library::saved_rename).delete(library::saved_delete))
        .route("/api/events", get(library::events))
        .route("/api/events/album", post(library::event_album))
        .route("/api/reports/space", get(library::report_space))
        .route("/api/library/export", get(library::library_export))
        .route("/api/library/import", post(library::library_import).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/users", get(library::list_users).post(library::create_user))
        .route("/api/users/{uid}", patch(library::update_user).delete(library::delete_user))
        .route("/api/me", get(library::me).patch(library::update_me))
        .route("/api/me/password", post(library::change_password))
        .route("/api/me/prefs", patch(library::update_prefs))
        .route("/api/sessions", get(library::list_sessions))
        .route("/api/sessions/{uid}/revoke", post(library::revoke_sessions))
        .route("/api/people", get(people::people).post(people::create))
        .route("/api/people/graph", get(people::graph))
        .route("/api/people/gedcom", get(people::gedcom_export).post(people::gedcom_import).layer(DefaultBodyLimit::max(crate::gedcom::MAX_BYTES + 1024)))
        .route("/api/people/merge", post(people::merge))
        .route("/api/people/{id}", patch(people::rename).delete(people::delete))
        .route("/api/people/{id}/places", get(people::person_places))
        .route("/api/people/{id}/faces", get(people::person_faces))
        .route("/api/people/{id}/avatar", post(people::set_avatar))
        .route("/api/people/{id}/relations", post(people::relate))
        .route("/api/people/{id}/relations/remove", post(people::unrelate))
        .route("/api/faces/{id}/assign", post(people::assign_face))
        .route("/api/photo/{id}/faces", get(people::photo_faces))
        .route("/api/face/{id}", get(people::face_image))
        .route("/api/faces/clear", post(people::clear))
        .fallback(fallback)
        .layer(axum::middleware::from_fn_with_state(state.clone(), security::guard))
        .with_state(state)
}

/// Pornește serverul și rulează până la Ctrl+C.
pub async fn run(cfg: Arc<Config>) -> Result<()> {
    let store = Arc::new(Store::open(cfg.clone())?);
    let embedder = LazyEmbedder::spawn(cfg.clone());
    let state = AppState::new(cfg.clone(), store.clone(), embedder);
    log(format!("Index încărcat: {} vectori", store.ntotal()));
    if let Ok(Some(p)) = store.backup_library(false) {
        log(format!("Backup bibliotecă: {}", p.display()));
    }

    if cfg.tls_cert.is_some() != cfg.tls_key.is_some() {
        anyhow::bail!("HTTPS: setează ȘI TLS_CERT, ȘI TLS_KEY (certificat și cheie privată PEM), sau niciuna.");
    }
    if cfg.tls_auto {
        match crate::tls::ensure_self_signed(&cfg) {
            Ok(true) => log("HTTPS: am generat un certificat auto-semnat în data/tls/. La prima deschidere browserul cere o excepție (e normal pentru un certificat propriu)."),
            Ok(false) => log("HTTPS: certificat auto-semnat din data/tls/."),
            Err(e) => anyhow::bail!("HTTPS: nu pot genera certificatul auto-semnat ({e:#}). Pune TLS_CERT și TLS_KEY sau TLS_AUTO=0."),
        }
    }
    let addr = format!("{}:{}", cfg.host, cfg.port);
    // înainte de a porni watcher-ul: o eroare de configurare (port ocupat, certificat greșit) nu lasă thread-uri în fundal
    enum Listener {
        Plain(tokio::net::TcpListener),
        Tls(SocketAddr, axum_server::tls_rustls::RustlsConfig),
    }
    let listener = if let (Some(cert), Some(key)) = (&cfg.tls_cert, &cfg.tls_key) {
        // furnizorul criptografic se instalează explicit (rustls fără `aws-lc`: nu cere CMake/NASM la compilare)
        // shortcut: `ring` e depreciat în rustls 0.23.48 (fără criptografie post-cuantică); alternativa `aws-lc-rs` cere CMake/NASM; de reconsiderat la rustls 0.24
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rc = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key)
            .await
            .map_err(|e| anyhow::anyhow!("HTTPS: nu pot citi certificatul/cheia ({} / {}): {e}", cert.display(), key.display()))?;
        let sock = tokio::net::lookup_host(&addr).await?.next().ok_or_else(|| anyhow::anyhow!("adresă invalidă: {addr}"))?;
        // verificăm din timp că portul e liber (axum-server leagă abia la `serve`)
        drop(std::net::TcpListener::bind(sock).map_err(|e| anyhow::anyhow!("nu pot asculta pe {addr}: {e}"))?);
        Listener::Tls(sock, rc)
    } else {
        Listener::Plain(tokio::net::TcpListener::bind(&addr).await.map_err(|e| anyhow::anyhow!("nu pot asculta pe {addr}: {e}"))?)
    };
    log(format!("Server pornit: {}", cfg.public_url()));
    if cfg.lan_access {
        log("Acces din rețea PORNIT (vezi ACCESS_PASSWORD / conturi).");
        if !cfg.tls() {
            log("Atenție: TLS_AUTO=0 și fără TLS_CERT/TLS_KEY: parola circulă necriptat în rețea. Folosește HTTPS, un VPN sau un proxy HTTPS.");
        }
    }
    if !cfg.local_auto_admin {
        log("LOCAL_AUTO_ADMIN=0: nici conexiunile de pe această mașină nu primesc drepturi de administrator fără autentificare.");
        if !cfg.lan_access {
            log("Atenție: fără LAN_ACCESS=1 și ACCESS_PASSWORD (sau conturi) nu te poți autentifica de nicăieri.");
        }
    } else if cfg.lan_access {
        log("Dacă în fața aplicației rulează un proxy invers pe aceeași mașină (nginx etc.), setează LOCAL_AUTO_ADMIN=0: altfel toți clienții lui sunt tratați ca administrator local.");
    }
    state.watcher.start(); // urmărire foldere, scanare programată, golirea automată a coșului
    let watcher = state.watcher.clone();
    let app = build_router(state).into_make_service_with_connect_info::<SocketAddr>();
    match listener {
        Listener::Plain(l) => {
            axum::serve(l, app)
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                    log("Oprire…");
                })
                .await?;
        }
        Listener::Tls(sock, rc) => {
            let handle = axum_server::Handle::new();
            let h = handle.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                log("Oprire…");
                h.graceful_shutdown(Some(std::time::Duration::from_secs(5)));
            });
            axum_server::bind_rustls(sock, rc).handle(handle).serve(app).await?;
        }
    }
    watcher.stop();
    Ok(())
}

#[cfg(test)]
mod csp_tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc4648_vectors_and_a_known_sha256() {
        for (raw, want) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(b64(raw.as_bytes()), want);
        }
        // sha256("abc") = ba7816bf…15ad (FIPS 180-2) → base64 din exemplele CSP/SRI
        assert_eq!(script_hash("abc"), "'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='");
    }

    #[test]
    fn crlf_is_hashed_as_the_browser_sees_it_and_scripts_with_src_are_skipped() {
        let lf = "<script>\n  a();\n  b();\n</script><script src=\"/x.js\"></script><script defer src=\"/y.js\">ignorat</script>";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(inline_script_hashes(lf).len(), 1);
        assert_eq!(inline_script_hashes(lf), inline_script_hashes(&crlf));
    }
}

#[cfg(test)]
mod store_error_tests {
    use super::*;
    use crate::store::StoreError;

    #[test]
    fn typed_errors_map_to_status_codes() {
        assert_eq!(ApiError::from(StoreError::Invalid("x".into())).0, StatusCode::BAD_REQUEST);
        assert_eq!(ApiError::from(anyhow::Error::new(StoreError::Invalid("x".into()))).0, StatusCode::BAD_REQUEST);
        assert_eq!(ApiError::from(StoreError::Poisoned).0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(ApiError::from(anyhow::Error::new(OpError::Busy("x".into()))).0, StatusCode::CONFLICT);
        assert_eq!(ApiError::from(anyhow::Error::new(OpError::Invalid("x".into()))).0, StatusCode::BAD_REQUEST);
        assert_eq!(ApiError::from(anyhow::Error::new(EmbedError::NotReady("x".into()))).0, StatusCode::SERVICE_UNAVAILABLE);
    }
}
