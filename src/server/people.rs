//! Persoane (recunoaștere facială): lista, numele, unirea și decupajele fețelor. Date biometrice: vezi `security::is_people`.

use axum::{
    extract::{Path, State},
    http::{header, HeaderValue},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::routes::{blocking, serve_file};
use super::{ApiError, AppState};
use crate::logbus::log;
use crate::store::genealogy::Profile;

type ApiResult<T> = Result<T, ApiError>;

pub async fn people(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let (faces, scanned, pending) = st.store.face_stats()?;
        Ok(Json(json!({
            "enabled": st.cfg.get_settings().faces,
            "models": crate::faces::available(&st.cfg),
            "faces": faces, "scanned": scanned, "pending": pending,
            "people": st.store.people()?,
        })))
    })
    .await
}

/// Fișa persoanei (nume, date, locul nașterii, notițe). Se poate trimite doar `name` (redenumirea rapidă) sau oricare dintre câmpuri.
pub async fn rename(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<Profile>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let warnings = st.store.update_person(id, &b)?;
        Ok(Json(json!({"ok": true, "warnings": warnings})))
    })
    .await
}

/// Persoană nouă fără fețe (de ex. un strămoș din arbore).
pub async fn create(State(st): State<AppState>, Json(b): Json<Profile>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let (id, warnings) = st.store.create_person(&b)?;
        Ok(Json(json!({"id": id, "warnings": warnings})))
    })
    .await
}

pub async fn delete(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.delete_person(id)?;
        log(format!("Persoana {id} a fost ștearsă (cu relațiile ei)."));
        Ok(Json(json!({"ok": true})))
    })
    .await
}

/// Toate persoanele de arătat cu fișele și relațiile lor: arborele se aranjează în interfață.
pub async fn graph(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(serde_json::to_value(st.store.graph()?)?))).await
}

#[derive(Deserialize)]
pub struct RelBody {
    /// `parent`: `other` e părintele lui `{id}`; `child`: `other` e copilul lui `{id}`; `partner`
    #[serde(rename = "type")]
    kind: String,
    other: i64,
    /// `bio`/`adoptive` pentru părinte/copil; `married`/`partner` pentru parteneri (implicit primul din fiecare)
    #[serde(default)]
    how: Option<String>,
    #[serde(default)]
    start: String,
    #[serde(default)]
    end: String,
}

pub async fn relate(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<RelBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let how = b.how.as_deref();
        let warnings = match b.kind.as_str() {
            "parent" => st.store.add_parent(b.other, id, how.unwrap_or("bio"))?,
            "child" => st.store.add_parent(id, b.other, how.unwrap_or("bio"))?,
            "partner" => {
                st.store.set_partner(id, b.other, how.unwrap_or("married"), &b.start, &b.end)?;
                vec![]
            }
            _ => return Err(crate::store::StoreError::Invalid("Tipul relației trebuie să fie „parent”, „child” sau „partner”.".into()).into()),
        };
        Ok(Json(json!({"ok": true, "warnings": warnings})))
    })
    .await
}

pub async fn unrelate(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<RelBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        match b.kind.as_str() {
            "parent" => st.store.remove_parent(b.other, id)?,
            "child" => st.store.remove_parent(id, b.other)?,
            "partner" => st.store.remove_partner(id, b.other)?,
            _ => return Err(crate::store::StoreError::Invalid("Tipul relației trebuie să fie „parent”, „child” sau „partner”.".into()).into()),
        }
        Ok(Json(json!({"ok": true})))
    })
    .await
}

#[derive(Deserialize)]
pub struct AssignBody {
    /// persoana căreia îi aparține fața; fără valoare = o persoană nouă (separarea unui grup greșit)
    #[serde(default)]
    person: Option<i64>,
}

pub async fn assign_face(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<AssignBody>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"person": st.store.assign_face(id, b.person)?})))).await
}

#[derive(Deserialize)]
pub struct MergeBody {
    from: i64,
    into: i64,
}

pub async fn merge(State(st): State<AppState>, Json(b): Json<MergeBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.merge_people(b.from, b.into)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}

/// Decupajul unei fețe. Nu se păstrează în cache partajat: după o resetare id-urile pot reveni.
pub async fn face_image(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let mut r = serve_file(st.store.face_file(id), "image/jpeg", None).await?;
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    Ok(r)
}

pub async fn clear(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    if st.indexer.snapshot().running {
        return Err(ApiError(axum::http::StatusCode::CONFLICT, "Oprește scanarea înainte de a șterge datele faciale.".into()));
    }
    blocking(move || {
        st.store.clear_faces()?;
        log("Datele faciale au fost șterse (fețe, vectori, persoane, decupaje).");
        Ok(Json(json!({"ok": true})))
    })
    .await
}

/// Chenarele fețelor unei poze (fracții din imagine) cu numele persoanelor, pentru vizualizare.
pub async fn photo_faces(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(json!({"faces": st.store.faces_of(id)?})))).await
}

/// Exportul GEDCOM: conține și persoane în viață (nume, date de naștere, locuri); fișierul se păstrează cu grijă.
pub async fn gedcom_export(State(st): State<AppState>) -> ApiResult<Response> {
    let text = blocking(move || Ok(crate::gedcom::export(&st.store.graph()?))).await?;
    let mut r = Response::new(axum::body::Body::from(text));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    r.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"arbore.ged\""));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    Ok(r)
}

/// Importul GEDCOM (corpul cererii = fișierul): doar administratorul; creează persoane noi.
pub async fn gedcom_import(State(st): State<AppState>, body: axum::body::Bytes) -> ApiResult<Json<Value>> {
    blocking(move || {
        let r = crate::gedcom::import(&st.store, &body)?;
        log(format!("GEDCOM: {} persoane, {} relații importate, {} omise.", r.people, r.relations, r.skipped.len()));
        Ok(Json(json!({"people": r.people, "relations": r.relations, "skipped": r.skipped})))
    })
    .await
}

/// Locațiile în care apare o persoană (din localitatea pozelor ei), pentru fișa persoanei.
pub async fn person_places(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.person_places(id)?))).await
}

/// Fețele unei persoane, pentru alegerea fotografiei de profil.
pub async fn person_faces(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    blocking(move || Ok(Json(st.store.person_faces(id)?))).await
}

#[derive(Deserialize)]
pub struct AvatarBody {
    /// fața aleasă; fără valoare = alegerea automată (cea mai mare și sigură)
    #[serde(default)]
    face: Option<i64>,
}

pub async fn set_avatar(State(st): State<AppState>, Path(id): Path<i64>, Json(b): Json<AvatarBody>) -> ApiResult<Json<Value>> {
    blocking(move || {
        st.store.set_avatar(id, b.face)?;
        Ok(Json(json!({"ok": true})))
    })
    .await
}
