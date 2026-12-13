//! Rutele bibliotecii utilizatorului (etapa 5): etichete, favorite, rotiri, albume, căutări salvate, evenimente,
//! raport de spațiu, export/import de bibliotecă și conturi.

use axum::{
    body::Bytes,
    extract::{ConnectInfo, Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;

use super::routes::{blocking, P};
use super::security;
use super::{cap_ids, gone, ApiError, AppState, HttpError, IdsBody};
use crate::logbus::log;

type ApiResult<T> = Result<T, ApiError>;

/// Detaliile pozei + numele locului din GPS (offline). Folosit de toate rutele care întorc detaliile.
pub fn detail_with_place(st: &AppState, id: i64) -> anyhow::Result<Option<Value>> {
    let Some(mut d) = st.store.detail(id)? else { return Ok(None) };
    if let (Some(lat), Some(lon)) = (d["gps"]["lat"].as_f64(), d["gps"]["lon"].as_f64()) {
        let p = st.geo.nearest(lat, lon);
        d["gps"]["place"] = json!(p.as_ref().map(|p| format!("{}, {}", p.city, p.country)));
        d["gps"]["loc"] = json!(p.as_ref().map(|p| json!({"key": p.key(), "city": p.city, "cc": p.cc, "country": p.country, "km": p.km})));
    }
    Ok(Some(d))
}

// ------------------------------------------------------------------------------------------------ etichete / favorite
#[derive(Deserialize)]
pub struct TagBody {
    tag: String,
}

pub async fn add_tag(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<TagBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        if !st.store.add_tag(id, &b.tag)? {
            return Err(HttpError::err(StatusCode::BAD_REQUEST, "Etichetă invalidă sau poză inexistentă"));
        }
        Ok(Json(detail_with_place(&st, id)?.unwrap_or(Value::Null)))
    })
    .await
}

pub async fn remove_tag(State(st): State<AppState>, Path((id, tag)): Path<(i64, String)>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.remove_tag(id, &tag)?;
        Ok(Json(detail_with_place(&st, id)?.unwrap_or(Value::Null)))
    })
    .await
}

pub async fn photo_favorite(State(st): State<AppState>, Path(id): Path<i64>, body: Bytes) -> ApiResult<Json<Value>> {
    let value = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["value"].as_bool()).unwrap_or(true);
    blocking(move || {
        if st.store.set_favorite(&[id], value)? == 0 {
            return Err(gone("Poză inexistentă"));
        }
        Ok(Json(detail_with_place(&st, id)?.unwrap_or(Value::Null)))
    })
    .await
}

#[derive(Deserialize)]
pub struct FavBody {
    ids: Vec<i64>,
    #[serde(default = "yes")]
    value: bool,
}

fn yes() -> bool {
    true
}

pub async fn bulk_archive(State(st): State<AppState>, Json(b): Json<FavBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"changed": st.store.set_archived(&b.ids, b.value)?})))).await
}

pub async fn bulk_favorite(State(st): State<AppState>, Json(b): Json<FavBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"changed": st.store.set_favorite(&b.ids, b.value)?})))).await
}

#[derive(Deserialize)]
pub struct BulkTagBody {
    ids: Vec<i64>,
    tag: String,
    #[serde(default = "add")]
    action: String,
}

fn add() -> String {
    "add".into()
}

pub async fn bulk_tags(State(st): State<AppState>, Json(b): Json<BulkTagBody>) -> ApiResult<Json<Value>> {
    if b.action != "add" && b.action != "remove" {
        return Err(ApiError::bad("Acțiune invalidă"));
    }
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"changed": st.store.bulk_tag(&b.ids, &b.tag, b.action == "add")?})))).await
}

// ------------------------------------------------------------------------------------------------ rotiri
#[derive(Deserialize)]
pub struct RotationBody {
    degrees: i64,
}

async fn chash_of(st: &AppState, id: i64) -> ApiResult<Option<String>> {
    let s = st.clone();
    blocking(move || {
        let Some(p) = s.store.get(id)? else { return Err(gone("Poză inexistentă")) };
        Ok(p["chash"].as_str().map(String::from))
    })
    .await
}

pub async fn get_rotation(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let ch = chash_of(&st, id).await?;
    blocking(move || Ok(Json(json!({"degrees": match ch { Some(c) => st.store.get_rotation(&c)?, None => 0 }})))).await
}

pub async fn set_rotation(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<RotationBody>) -> ApiResult<Json<Value>> {
    if ![0, 90, 180, 270].contains(&b.degrees) {
        return Err(ApiError::bad("Rotation must be 0, 90, 180, or 270"));
    }
    let ch = chash_of(&st, id).await?;
    blocking(move || {
        if let Some(c) = ch {
            st.store.set_rotation(&c, b.degrees)?;
        }
        Ok(Json(json!({"degrees": b.degrees})))
    })
    .await
}

pub async fn reset_rotation(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let ch = chash_of(&st, id).await?;
    blocking(move || {
        if let Some(c) = ch {
            st.store.set_rotation(&c, 0)?;
        }
        Ok(Json(json!({"degrees": 0})))
    })
    .await
}

// ------------------------------------------------------------------------------------------------ albume
#[derive(Deserialize)]
pub struct AlbumBody {
    name: String,
}

// ---- stive: poze aproape identice strânse sub o copertă (vezi `Store::create_stack`)
#[derive(Deserialize)]
pub struct StackBody {
    ids: Vec<i64>,
    cover: Option<i64>,
    #[serde(default = "manual")]
    kind: String,
}
fn manual() -> String {
    "manual".into()
}
#[derive(Deserialize)]
pub struct CoverBody {
    photo_id: i64,
}

pub async fn stack_create(State(st): State<AppState>, Json(b): Json<StackBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"id": st.store.create_stack(&b.ids, &b.kind, b.cover)?})))).await
}

/// Stiva din care face parte poza (`null` dacă nu e în niciuna): `{id, kind, cover, members: [carduri]}`.
pub async fn photo_stack(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.stack_info(id)?.unwrap_or(Value::Null)))).await
}

pub async fn photo_unstack(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"changed": st.store.remove_from_stack(id)?})))).await
}

pub async fn stack_delete(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || if st.store.unstack(id)? { Ok(Json(json!({"ok": true}))) } else { Err(gone("Stivă inexistentă")) }).await
}

pub async fn stack_cover(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<CoverBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.set_stack_cover(id, b.photo_id)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

// ---- sugestii de stive (vezi `stacks.rs`): propune, utilizatorul acceptă sau ignoră
fn suggest_threshold(q: &HashMap<String, String>) -> anyhow::Result<f64> {
    let thr = match q.get("thr") {
        None => crate::stacks::DEFAULT_THRESHOLD,
        Some(v) => v.trim().parse::<f64>().map_err(|_| HttpError::err(StatusCode::BAD_REQUEST, "Pragul trebuie să fie un număr."))?,
    };
    if !(0.5..=0.999).contains(&thr) {
        return Err(HttpError::err(StatusCode::BAD_REQUEST, "Pragul trebuie să fie între 0,5 și 0,999."));
    }
    Ok(thr)
}

/// `GET /api/stacks/suggest?thr=&offset=&limit=`: `{total, groups: [{key, kind, ids, members}]}`; prima poză din `ids` e coperta propusă.
pub async fn stack_suggest(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let thr = suggest_threshold(&q)?;
        let num = |k: &str, d: usize| q.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(d);
        let (offset, limit) = (num("offset", 0), num("limit", 40).clamp(1, 100));
        let all = st.store.stack_suggestions(thr)?;
        let mut groups = vec![];
        for s in all.iter().skip(offset).take(limit) {
            let mut members = st.store.dup_members(&s.ids)?;
            members.sort_by_key(|m| s.ids.iter().position(|i| Some(*i) == m["id"].as_i64()).unwrap_or(usize::MAX)); // coperta propusă prima
            groups.push(json!({"key": s.key, "kind": s.kind, "ids": s.ids, "members": members}));
        }
        Ok(Json(json!({"total": all.len(), "groups": groups, "threshold": thr})))
    })
    .await
}

#[derive(Deserialize)]
pub struct ApplyGroup {
    ids: Vec<i64>,
    #[serde(default = "manual")]
    kind: String,
}
#[derive(Deserialize)]
pub struct ApplyBody {
    #[serde(default)]
    groups: Vec<ApplyGroup>,
    /// acceptă TOATE sugestiile curente (recalculate cu `thr`), nu doar `groups`
    #[serde(default)]
    all: bool,
    thr: Option<f64>,
}

/// `POST /api/stacks/apply`: creează stivele acceptate; grupurile invalide (de ex. poze deja stivuite între timp) se numără la `skipped`.
pub async fn stack_apply(State(st): State<AppState>, Json(b): Json<ApplyBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.groups.iter().map(|g| g.ids.len()).sum())?;
    blocking(move || {
        let groups: Vec<(Vec<i64>, String)> = if b.all {
            let thr = suggest_threshold(&b.thr.map(|t| HashMap::from([("thr".to_string(), t.to_string())])).unwrap_or_default())?;
            crate::stacks::suggest(&st.store, thr)?.into_iter().map(|s| (s.ids, s.kind.to_string())).collect()
        } else {
            b.groups.into_iter().map(|g| (g.ids, g.kind)).collect()
        };
        let (mut created, mut skipped) = (0, 0);
        for (ids, kind) in groups {
            match ids.first().map(|c| st.store.create_stack(&ids, &kind, Some(*c))) {
                Some(Ok(_)) => created += 1,
                _ => skipped += 1,
            }
        }
        Ok(Json(json!({"created": created, "skipped": skipped})))
    })
    .await
}

/// `POST /api/stacks/ignore {ids}`: sugestia nu mai apare.
pub async fn stack_ignore(State(st): State<AppState>, Json(b): Json<IdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"key": st.store.ignore_stack_suggestion(&b.ids)?})))).await
}

pub async fn albums(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"albums": st.store.list_albums()?})))).await
}

pub async fn album_create(State(st): State<AppState>, Json(b): Json<AlbumBody>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"id": st.store.create_album(&b.name)?})))).await
}

pub async fn album_rename(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<AlbumBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.rename_album(id, &b.name)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

pub async fn album_delete(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.delete_album(id)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

pub async fn album_add(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<IdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || match st.store.album_add(id, &b.ids)? {
        Some(n) => Ok(Json(json!({"added": n}))),
        None => Err(gone("Album inexistent.")),
    })
    .await
}

pub async fn album_remove(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<IdsBody>) -> ApiResult<Json<Value>> {
    cap_ids(b.ids.len())?;
    blocking(move || Ok(Json(json!({"removed": st.store.album_remove(id, &b.ids)?})))).await
}

// ------------------------------------------------------------------------------------------------ căutări salvate
#[derive(Deserialize)]
pub struct SavedBody {
    name: String,
    #[serde(default)]
    q: String,
    tag: Option<String>,
    album_id: Option<i64>,
    #[serde(default)]
    fav: bool,
    folder_key: Option<String>,
    #[serde(default)]
    folder_label: String,
    df: Option<String>,
    dt: Option<String>,
    #[serde(default = "similarity")]
    sort: String,
    #[serde(default = "sixty")]
    k: i64,
    #[serde(default = "one")]
    nl: i64,
    #[serde(default)]
    video: bool,
}

fn similarity() -> String {
    "similarity".into()
}
fn sixty() -> i64 {
    60
}
fn one() -> i64 {
    1
}

pub async fn saved_list(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"items": st.store.saved_list()?})))).await
}

pub async fn saved_save(State(st): State<AppState>, Json(b): Json<SavedBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let album = match b.album_id.filter(|a| *a != 0) {
            Some(aid) => st.store.list_albums()?.into_iter().find(|a| a["id"].as_i64() == Some(aid)).and_then(|a| a["name"].as_str().map(String::from)).unwrap_or_default(),
            None => String::new(),
        };
        let folder = b
            .folder_key
            .as_deref()
            .filter(|k| !k.is_empty())
            .and_then(|k| st.store.folder_prefix(k))
            .map(|p| crate::config::normpath(&p))
            .unwrap_or_default();
        let spec = json!({"q": b.q, "tag": b.tag, "album": album, "fav": b.fav, "folder": folder, "folder_label": b.folder_label,
                          "df": b.df, "dt": b.dt, "sort": b.sort, "k": b.k, "nl": b.nl, "video": b.video});
        Ok(Json(json!({"id": st.store.saved_upsert(&b.name, &spec)?})))
    })
    .await
}

pub async fn saved_rename(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<AlbumBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.saved_rename(id, &b.name)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

pub async fn saved_delete(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.saved_delete(id)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

// ------------------------------------------------------------------------------------------------ evenimente / spațiu
fn float_in(p: &P, k: &str, default: f64, min: f64, max: f64) -> ApiResult<f64> {
    let v = p.float(k)?.unwrap_or(default);
    if v < min || v > max {
        return Err(ApiError::unprocessable(format!("Parametrul „{k}” trebuie să fie între {min} și {max}.")));
    }
    Ok(v)
}

pub async fn events(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = P(q);
    let gap = float_in(&p, "gap", 12.0, 0.25, 720.0)?;
    let min = p.range("min", 5, 2, 1000)? as usize;
    let offset = p.range("offset", 0, 0, i64::MAX)? as usize;
    let limit = p.range("limit", 40, 1, 200)? as usize;
    let km = float_in(&p, "km", 50.0, 0.0, 5000.0)?;
    let trip = float_in(&p, "trip", 0.0, 0.0, 30.0)?;
    let video = p.int("video")?.unwrap_or(1) != 0;
    blocking(move || {
        let (total, hidden, mut items) = st.store.events(gap, min, offset, limit, km, trip, video)?;
        for it in &mut items {
            if let (Some(lat), Some(lon)) = (it["place"]["lat"].as_f64(), it["place"]["lon"].as_f64()) {
                it["place"]["name"] = json!(st.geo.label(lat, lon));
            }
        }
        Ok(Json(json!({"total": total, "hidden": hidden, "items": items, "gps_pending": st.store.gps_pending()?, "geo": st.geo.available()})))
    })
    .await
}

#[derive(Deserialize)]
pub struct EventAlbumBody {
    name: String,
    t0: f64,
    t1: f64,
    #[serde(default = "yes")]
    video: bool,
}

pub async fn event_album(State(st): State<AppState>, Json(b): Json<EventAlbumBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let (id, added) = st.store.album_from_range(&b.name, b.t0, b.t1, b.video)?;
        Ok(Json(json!({"id": id, "added": added})))
    })
    .await
}

pub async fn report_space(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.space_report(40)?))).await
}

// ------------------------------------------------------------------------------------------------ export / import bibliotecă
pub async fn library_export(State(st): State<AppState>) -> ApiResult<Response> {
    let data = blocking(move || Ok(st.store.export_library()?)).await?;
    let body = serde_json::to_string_pretty(&data).map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
    let mut r = Response::new(axum::body::Body::from(body));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"photosfusionhub-biblioteca.json\""),
    );
    Ok(r)
}

pub async fn library_import(State(st): State<AppState>, mut mp: Multipart) -> ApiResult<Json<Value>> {
    let mut data: Option<Bytes> = None;
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::bad(format!("Import eșuat: {e}")))? {
        if field.name() == Some("file") {
            data = Some(field.bytes().await.map_err(|e| ApiError::bad(format!("Import eșuat: {e}")))?);
        }
    }
    let data = data.ok_or_else(|| ApiError::unprocessable("Lipsește fișierul („file”)."))?;
    let parsed: Value = serde_json::from_slice(&data).map_err(|e| ApiError::bad(format!("Import eșuat: {e}")))?;
    let n = blocking(move || Ok(st.store.import_library(&parsed)?)).await?;
    log(format!("Bibliotecă importată: {n}"));
    Ok(Json(json!({"imported": n})))
}

// ------------------------------------------------------------------------------------------------ conturi
#[derive(Deserialize)]
pub struct UserBody {
    username: String,
    password: String,
    #[serde(default = "viewer")]
    role: String,
}

fn viewer() -> String {
    "viewer".into()
}

#[derive(Deserialize)]
pub struct UserUpdateBody {
    role: Option<String>,
    password: Option<String>,
    disabled: Option<bool>,
}

pub async fn list_users(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || {
        Ok(Json(json!({"users": st.store.list_users()?, "roles": security::ROLES, "min_password": security::MIN_PASSWORD, "lan_access": st.cfg.lan_access})))
    })
    .await
}

pub async fn create_user(State(st): State<AppState>, Json(b): Json<UserBody>) -> ApiResult<Json<Value>> {
    let (name, err) = security::validate_new_user(&b.username, Some(&b.password), Some(&b.role));
    if let Some(e) = err {
        return Err(ApiError::bad(e));
    }
    blocking(move || {
        let hash = security::hash_password(&b.password);
        let id = st.store.add_user(&name, &hash, &b.role).map_err(|e| match e {
            crate::store::StoreError::Invalid(m) => HttpError::err(StatusCode::CONFLICT, &m),
            e => e.into(),
        })?;
        st.sec.users_changed(&st.store, None, None, false);
        log(format!("Utilizator creat: {name} ({})", b.role));
        Ok(Json(json!({"ok": true, "id": id})))
    })
    .await
}

/// Ultimul administrator activ nu poate fi șters, dezactivat sau retrogradat (ai rămâne doar cu calculatorul gazdă).
fn guard_last_admin(st: &AppState, u: &crate::store::view::User) -> anyhow::Result<()> {
    if u.role == "admin" && !u.disabled && st.store.count_admins()? <= 1 {
        return Err(HttpError::err(StatusCode::CONFLICT, "Nu poți elimina ultimul administrator activ."));
    }
    Ok(())
}

pub async fn update_user(State(st): State<AppState>, Path(uid): Path<i64>, Json(b): Json<UserUpdateBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let Some(u) = st.store.get_user(uid)? else { return Err(gone("Utilizator inexistent.")) };
        let password = b.password.as_deref().filter(|p| !p.is_empty()); // parola goală = neschimbată
        let (_, err) = security::validate_new_user(&u.username, password, b.role.as_deref());
        if let Some(e) = err {
            return Err(HttpError::err(StatusCode::BAD_REQUEST, &e));
        }
        if b.role.as_deref().is_some_and(|r| r != "admin") || b.disabled == Some(true) {
            guard_last_admin(&st, &u)?;
        }
        let hash = password.map(security::hash_password);
        st.store.update_user(uid, b.role.as_deref(), hash.as_deref(), b.disabled)?;
        // schimbarea parolei sau dezactivarea închide sesiunile deschise; schimbarea rolului se aplică imediat
        let revoke = hash.is_some() || b.disabled == Some(true);
        st.sec.users_changed(&st.store, Some(uid), b.role.as_deref(), revoke);
        log(format!("Utilizator actualizat: {}", u.username));
        Ok(Json(json!({"ok": true})))
    })
    .await
}

pub async fn delete_user(State(st): State<AppState>, Path(uid): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let Some(u) = st.store.get_user(uid)? else { return Err(gone("Utilizator inexistent.")) };
        guard_last_admin(&st, &u)?;
        st.store.delete_user(uid)?;
        st.sec.users_changed(&st.store, Some(uid), None, true);
        log(format!("Utilizator șters: {}", u.username));
        Ok(Json(json!({"ok": true})))
    })
    .await
}

/// Sesiunile vii din rețea (utilizator, IP, de când, ultima acțiune). Doar administrator.
pub async fn list_sessions(State(st): State<AppState>) -> Json<Value> {
    Json(json!({"sessions": st.sec.list_sessions(&st.cfg), "idle_minutes": st.cfg.session_idle_minutes}))
}

/// Deconectează forțat un utilizator (de ex. a uitat un dispozitiv deschis).
pub async fn revoke_sessions(State(st): State<AppState>, Path(uid): Path<i64>) -> Json<Value> {
    let n = st.sec.revoke_user(uid);
    security::audit(&st.cfg, &format!("Sesiuni închise de administrator: utilizator #{uid} ({n})"));
    Json(json!({"ok": true, "revoked": n}))
}

// ------------------------------------------------------------------------------------------------ profilul propriu
/// Contul sesiunii curente (None = calculatorul gazdă sau parola comună: fără profil de editat).
fn account(uid: Option<i64>) -> anyhow::Result<i64> {
    uid.ok_or_else(|| HttpError::err(StatusCode::BAD_REQUEST, "Doar conturile personale au profil (nu calculatorul gazdă sau parola comună)."))
}

pub async fn me(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, axum::Extension(role): axum::Extension<security::Role>, axum::Extension(uid): axum::Extension<security::SessionUid>) -> ApiResult<Json<Value>> {
    if security::is_local_admin(&st.cfg, &peer, &headers) {
        return Ok(Json(json!({"local": true, "remote": false, "role": "admin", "username": null})));
    }
    blocking(move || {
        let Some(id) = uid.0 else { return Ok(Json(json!({"local": false, "remote": true, "role": role.0, "username": null}))) };
        let Some(u) = st.store.get_user(id)? else { return Err(gone("Cont inexistent.")) };
        Ok(Json(json!({"local": false, "remote": true, "role": u.role, "username": u.username, "first_name": u.first_name, "last_name": u.last_name, "prefs": st.store.prefs(id)?})))
    })
    .await
}

#[derive(Deserialize)]
pub struct ProfileBody {
    first_name: String,
    last_name: String,
}

/// Nume sau prenume: tăiat, cel mult 40 de caractere, fără caractere de control.
fn clean_name(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > 40 || s.chars().any(char::is_control) {
        return Err("Numele și prenumele: cel mult 40 de caractere, fără caractere speciale de control.".into());
    }
    Ok(s.to_string())
}

pub async fn update_me(State(st): State<AppState>, axum::Extension(uid): axum::Extension<security::SessionUid>, Json(b): Json<ProfileBody>) -> ApiResult<Json<Value>> {
    let (first, last) = (clean_name(&b.first_name).map_err(ApiError::bad)?, clean_name(&b.last_name).map_err(ApiError::bad)?);
    blocking(move || {
        let id = account(uid.0)?;
        st.store.set_profile(id, &first, &last)?;
        Ok(Json(json!({"ok": true, "first_name": first, "last_name": last})))
    })
    .await
}

#[derive(Deserialize)]
pub struct PasswordBody {
    current: String,
    new: String,
}

/// Schimbarea parolei proprii cere parola curentă; încercările greșite se numără ca la login (blocare pe IP).
pub async fn change_password(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, axum::Extension(uid): axum::Extension<security::SessionUid>, Json(b): Json<PasswordBody>) -> ApiResult<Json<Value>> {
    let ip = peer.ip().to_string();
    blocking(move || {
        let id = account(uid.0)?;
        let wait = st.sec.locked(&ip);
        if wait > 0 {
            return Err(HttpError::err(StatusCode::TOO_MANY_REQUESTS, &format!("Prea multe încercări. Reîncearcă peste {wait} s.")));
        }
        let Some(u) = st.store.get_user(id)? else { return Err(gone("Cont inexistent.")) };
        if !security::verify_password(&b.current.chars().take(500).collect::<String>(), &u.pw_hash) {
            st.sec.record_fail(&ip);
            security::audit(&st.cfg, &format!("Schimbare parolă refuzată de la {ip}: {:?} — parola curentă greșită", u.username));
            return Err(HttpError::err(StatusCode::FORBIDDEN, "Parola curentă este greșită."));
        }
        let (_, err) = security::validate_new_user(&u.username, Some(&b.new), None);
        if let Some(e) = err {
            return Err(HttpError::err(StatusCode::BAD_REQUEST, &e));
        }
        st.sec.clear_fails(&ip);
        st.store.update_user(id, None, Some(&security::hash_password(&b.new)), None)?; // sesiunea curentă rămâne (un cont = o sesiune)
        security::audit(&st.cfg, &format!("Parolă schimbată de utilizator: {:?} ({ip})", u.username));
        Ok(Json(json!({"ok": true})))
    })
    .await
}

#[derive(Deserialize)]
pub struct PrefsBody {
    lang: Option<String>,
    theme: Option<String>,
}

/// Limba și tema contului (ca să te urmărească pe orice dispozitiv). Valori fixe; doar conturile personale.
pub async fn update_prefs(State(st): State<AppState>, axum::Extension(uid): axum::Extension<security::SessionUid>, Json(b): Json<PrefsBody>) -> ApiResult<Json<Value>> {
    if b.lang.as_deref().is_some_and(|l| !["ro", "en"].contains(&l)) || b.theme.as_deref().is_some_and(|t| !["light", "dark", "system"].contains(&t)) {
        return Err(ApiError::bad("Valori acceptate: limba ro / en, tema light / dark / system."));
    }
    blocking(move || {
        let id = account(uid.0)?;
        let mut prefs = st.store.prefs(id)?;
        if let Some(l) = b.lang {
            prefs["lang"] = json!(l);
        }
        if let Some(t) = b.theme {
            prefs["theme"] = json!(t);
        }
        st.store.set_prefs(id, &prefs)?;
        Ok(Json(json!({"ok": true, "prefs": prefs})))
    })
    .await
}
