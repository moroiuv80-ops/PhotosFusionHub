//! API-ul bibliotecii utilizatorului (etapa 5): etichete, favorite, rotiri, albume, căutări salvate, evenimente, spațiu,
//! export/import (multipart), conturi și permisiunile pe roluri.

mod common;

use common::*;
use pfh::server::security;
use serde_json::{json, Value};

#[tokio::test]
async fn tags_favorites_rotation_via_api() {
    let e = env();
    index_all(&e);
    let red = id_of(&e, "red").await;

    // etichete: adaugă (cu normalizare), detaliul se întoarce actualizat
    let d = post(&e, &format!("/api/photo/{red}/tags"), Some(json!({"tag": "  #Familie "}))).await;
    assert_eq!(d.status, 200);
    assert!(d.json()["tags"].as_array().unwrap().iter().any(|t| t == "familie"));
    assert_eq!(post(&e, &format!("/api/photo/{red}/tags"), Some(json!({"tag": "   "}))).await.status, 400);
    assert_eq!(post(&e, "/api/photo/9999/tags", Some(json!({"tag": "x"}))).await.status, 400);
    // filtrul pe etichetă și lista de etichete
    assert_eq!(get(&e, "/api/photos?tag=familie").await.json()["total"], 1);
    assert!(get(&e, "/api/tags").await.json()["tags"].as_array().unwrap().iter().any(|t| t["tag"] == "familie"));
    // eticheta automată de folder se poate ascunde
    let blue = id_of(&e, "blue").await;
    let auto = get(&e, &format!("/api/photo/{blue}")).await.json();
    assert!(auto["auto"].as_array().unwrap().iter().any(|t| t == "sub"));
    let r = delete(&e, &format!("/api/photo/{blue}/tags/sub")).await;
    assert!(!r.json()["tags"].as_array().unwrap().iter().any(|t| t == "sub"));
    let r = delete(&e, &format!("/api/photo/{red}/tags/familie")).await;
    assert!(!r.json()["tags"].as_array().unwrap().iter().any(|t| t == "familie"));

    // favorite
    let r = post(&e, &format!("/api/photo/{red}/favorite"), None).await; // fără corp = true
    assert_eq!(r.json()["fav"], true);
    assert_eq!(get(&e, "/api/photos?fav=1").await.json()["total"], 1);
    let r = post(&e, &format!("/api/photo/{red}/favorite"), Some(json!({"value": false}))).await;
    assert_eq!(r.json()["fav"], false);
    assert_eq!(post(&e, "/api/photo/9999/favorite", None).await.status, 404);
    let all: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(post(&e, "/api/bulk/favorite", Some(json!({"ids": all}))).await.json()["changed"], 3);
    assert_eq!(post(&e, "/api/bulk/tags", Some(json!({"ids": all, "tag": "lot"}))).await.json()["changed"], 3);
    assert_eq!(post(&e, "/api/bulk/tags", Some(json!({"ids": all, "tag": "lot", "action": "zbor"}))).await.status, 400);
    assert_eq!(get(&e, "/api/photos?tag=lot").await.json()["total"], 3);

    // rotații: apar în liste
    assert_eq!(get(&e, &format!("/api/photo/{red}/rotation")).await.json()["degrees"], 0);
    assert_eq!(post(&e, &format!("/api/photo/{red}/rotation"), Some(json!({"degrees": 90}))).await.json()["degrees"], 90);
    assert_eq!(post(&e, &format!("/api/photo/{red}/rotation"), Some(json!({"degrees": 45}))).await.status, 400);
    let rot: Vec<i64> = get(&e, "/api/photos").await.json()["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["id"] == red)
        .map(|i| i["rotation"].as_i64().unwrap())
        .collect();
    assert_eq!(rot, vec![90]);
    assert_eq!(delete(&e, &format!("/api/photo/{red}/rotation")).await.json()["degrees"], 0);
    assert_eq!(get(&e, "/api/photo/9999/rotation").await.status, 404);
}

#[tokio::test]
async fn albums_and_saved_searches_via_api() {
    let e = env();
    index_all(&e);
    let ids: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();

    let a = post(&e, "/api/albums", Some(json!({"name": " Vara  2024 "}))).await.json()["id"].as_i64().unwrap();
    assert_eq!(post(&e, "/api/albums", Some(json!({"name": "  "}))).await.status, 400);
    assert_eq!(post(&e, &format!("/api/albums/{a}/items"), Some(json!({"ids": ids}))).await.json()["added"], 3);
    assert_eq!(post(&e, "/api/albums/9999/items", Some(json!({"ids": ids}))).await.status, 404);
    let l = get(&e, "/api/albums").await.json();
    assert_eq!((l["albums"][0]["name"].as_str(), l["albums"][0]["count"].as_i64()), (Some("Vara 2024"), Some(3)));
    assert_eq!(get(&e, &format!("/api/photos?album={a}")).await.json()["total"], 3);
    assert_eq!(get(&e, &format!("/api/photo/{}", ids[0])).await.json()["albums"][0]["name"], "Vara 2024");
    assert_eq!(post(&e, &format!("/api/albums/{a}/items/remove"), Some(json!({"ids": [ids[0]]}))).await.json()["removed"], 1);
    post(&e, "/api/albums", Some(json!({"name": "Altul"}))).await;
    assert_eq!(patch(&e, &format!("/api/albums/{a}"), json!({"name": "altul"})).await.status, 400); // nume deja folosit
    assert_eq!(patch(&e, &format!("/api/albums/{a}"), json!({"name": "Concediu"})).await.json()["ok"], true);

    // căutări salvate: album rezolvat după nume, număr pentru cele fără text
    let s = post(&e, "/api/saved", Some(json!({"name": "Doar albumul", "album_id": a, "sort": "date-desc"}))).await;
    assert_eq!(s.status, 200);
    let list = get(&e, "/api/saved").await.json();
    assert_eq!((list["items"][0]["count"].as_i64(), list["items"][0]["broken"].as_bool()), (Some(2), Some(false)));
    assert_eq!(list["items"][0]["spec"]["album"], "Concediu");
    let sid = s.json()["id"].as_i64().unwrap();
    assert_eq!(post(&e, "/api/saved", Some(json!({"name": "x", "df": "azi"}))).await.status, 400);
    assert_eq!(patch(&e, &format!("/api/saved/{sid}"), json!({"name": "Redenumită"})).await.status, 200);
    assert_eq!(delete(&e, &format!("/api/albums/{a}")).await.status, 200);
    assert_eq!(get(&e, "/api/saved").await.json()["items"][0]["broken"], true); // albumul a dispărut
    assert_eq!(delete(&e, &format!("/api/saved/{sid}")).await.status, 200);
    assert!(get(&e, "/api/saved").await.json()["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn events_space_report_and_geo_place() {
    let e = env();
    index_all(&e);
    // cele 3 poze au aceeași dată (mtime) -> un eveniment cu min=2
    let r = get(&e, "/api/events?min=2").await.json();
    assert_eq!((r["total"].as_i64(), r["items"][0]["n"].as_i64(), r["geo"].as_bool()), (Some(1), Some(3), Some(true)));
    assert_eq!(get(&e, "/api/events?min=1").await.status, 422);
    assert_eq!(get(&e, "/api/events?gap=0").await.status, 422);
    let t0 = r["items"][0]["t0"].as_f64().unwrap();
    let al = post(&e, "/api/events/album", Some(json!({"name": "Eveniment", "t0": t0 - 1.0, "t1": t0 + 1.0}))).await.json();
    assert_eq!(al["added"], 3);
    let r = get(&e, "/api/events?min=2").await.json(); // sugestia care are deja album dispare din listă
    assert_eq!((r["total"].as_i64(), r["hidden"].as_i64(), r["items"].as_array().unwrap().len()), (Some(0), Some(1), 0));
    delete(&e, &format!("/api/albums/{}", al["id"])).await;
    assert_eq!(get(&e, "/api/events?min=2").await.json()["total"], 1, "fără album, sugestia revine");
    let al = post(&e, "/api/events/album", Some(json!({"name": "Eveniment", "t0": t0 - 1.0, "t1": t0 + 1.0}))).await.json();
    assert_eq!(al["added"], 3);

    let sp = get(&e, "/api/reports/space").await.json();
    assert_eq!(sp["photos"], 3);
    assert!(sp["largest"].as_array().unwrap().len() == 3 && sp["data"]["thumbs"].as_u64().unwrap() > 0);

    // poză cu GPS la București: numele locului vine din setul offline
    let rec = pfh::store::NewPhoto {
        path: e.root.join("cu_gps.png").to_string_lossy().into_owned(),
        key: "g1".into(),
        name: "gps".into(),
        chash: "g1".into(),
        taken: 1.7e9,
        kind: "image".into(),
        lat: Some(44.4268),
        lon: Some(26.1025),
        gps: 1,
        ..Default::default()
    };
    let id = e.state.store.add(&[rec], &[vec![0.0, 0.0, 1.0]]).unwrap()[0];
    let d = get(&e, &format!("/api/photo/{id}")).await.json();
    assert_eq!(d["gps"]["place"], "Bucharest, Romania");
    let ev = get(&e, "/api/events?min=2&km=0").await.json();
    assert_eq!(ev["items"].as_array().unwrap().len() as i64 + ev["hidden"].as_i64().unwrap(), 1, "grupul fie apare, fie e ascuns pentru că are album");
}

#[tokio::test]
async fn library_export_import_via_multipart() {
    let e = env();
    index_all(&e);
    let red = id_of(&e, "red").await;
    post(&e, &format!("/api/photo/{red}/tags"), Some(json!({"tag": "important"}))).await;
    post(&e, &format!("/api/photo/{red}/favorite"), None).await;
    // arhivă, rotație și stivă intră și ele în export
    let (green, blue) = (id_of(&e, "green").await, id_of(&e, "blue").await);
    assert_eq!(post(&e, "/api/bulk/archive", Some(json!({"ids": [blue], "value": true}))).await.status, 200);
    assert_eq!(post(&e, &format!("/api/photo/{red}/rotation"), Some(json!({"degrees": 90}))).await.status, 200);
    assert_eq!(post(&e, "/api/stacks", Some(json!({"ids": [red, green]}))).await.status, 200);
    let r = get(&e, "/api/library/export").await;
    assert_eq!(r.status, 200);
    assert!(r.headers["content-disposition"].to_str().unwrap().contains("photosfusionhub-biblioteca.json"));
    let exported = r.json();
    assert_eq!(exported["format"], "photofusionhub-library");
    assert_eq!(exported["user_tags"].as_array().unwrap().len(), 1);
    assert_eq!((exported["archived"].as_array().unwrap().len(), exported["rotations"].as_array().unwrap().len(), exported["stacks"].as_array().unwrap().len()), (1, 1, 1));
    assert_eq!(exported["stacks"][0]["items"].as_array().unwrap().len(), 2);

    // import în alt mediu, fișier trimis ca formular multipart (cum îl trimite browserul)
    let e2 = env();
    let boundary = "XBOUNDARYX";
    let part = |content: &[u8]| {
        let mut b = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"b.json\"\r\nContent-Type: application/json\r\n\r\n").into_bytes();
        b.extend(content);
        b.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
        b
    };
    let ct = format!("multipart/form-data; boundary={boundary}");
    let r = call_raw(&e2.app, "POST", "/api/library/import", &[("content-type", &ct)], part(&serde_json::to_vec(&exported).unwrap())).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(r.json()["imported"]["user_tags"], 1);
    assert_eq!(r.json()["imported"]["favorites"], 1);
    let imp = r.json()["imported"].clone();
    assert_eq!([&imp["archived"], &imp["rotations"], &imp["stacks"]], [&json!(1), &json!(1), &json!(1)]);
    // a doua importare nu dublează nimic
    let r = call_raw(&e2.app, "POST", "/api/library/import", &[("content-type", &ct)], part(&serde_json::to_vec(&exported).unwrap())).await;
    let imp = r.json()["imported"].clone();
    assert_eq!([&imp["archived"], &imp["rotations"], &imp["stacks"]], [&json!(0), &json!(0), &json!(0)]);
    // fișier invalid
    assert_eq!(call_raw(&e2.app, "POST", "/api/library/import", &[("content-type", &ct)], part(b"{\"format\":\"x\"}")).await.status, 400);
    assert_eq!(call_raw(&e2.app, "POST", "/api/library/import", &[("content-type", &ct)], part(b"nu e json")).await.status, 400);
}

#[tokio::test]
async fn users_management_via_api() {
    let e = env_with(|c| c.lan_access = true);
    let l = get(&e, "/api/users").await.json();
    assert_eq!((l["roles"].as_array().unwrap().len(), l["min_password"].as_i64(), l["lan_access"].as_bool()), (3, Some(10), Some(true)));
    assert_eq!(post(&e, "/api/users", Some(json!({"username": "ab", "password": "parola-lunga-1"}))).await.status, 400);
    assert_eq!(post(&e, "/api/users", Some(json!({"username": "maria", "password": "scurta"}))).await.status, 400);
    assert_eq!(post(&e, "/api/users", Some(json!({"username": "maria", "password": "parola-lunga-1", "role": "zeu"}))).await.status, 400);
    let r = post(&e, "/api/users", Some(json!({"username": "Maria", "password": "parola-lunga-1", "role": "editor"}))).await;
    assert_eq!(r.status, 200);
    let uid = r.json()["id"].as_i64().unwrap();
    assert_eq!(post(&e, "/api/users", Some(json!({"username": "maria", "password": "alta-parola-12"}))).await.status, 409);
    let users = get(&e, "/api/users").await.json();
    assert_eq!(users["users"][0]["username"], "maria");
    assert!(users["users"][0].get("pw_hash").is_none());

    let login = |pw: &'static str| {
        let app = e.app.clone();
        async move { call(&app, "POST", "/api/login", LAN, &[("x-pfh", "1")], Some(json!({"username": "maria", "password": pw}))).await }
    };
    let r = login("parola-lunga-1").await;
    assert_eq!(r.status, 200);
    let tok = r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let role = || {
        let (app, tok) = (e.app.clone(), tok.clone());
        async move { call(&app, "GET", "/api/whoami", LAN, &[("cookie", &tok)], None).await }
    };
    assert_eq!(role().await.json()["role"], "editor");
    // schimbarea rolului se aplică imediat; schimbarea parolei închide sesiunea
    assert_eq!(patch(&e, &format!("/api/users/{uid}"), json!({"role": "viewer"})).await.status, 200);
    assert_eq!(role().await.json()["role"], "viewer");
    assert_eq!(patch(&e, &format!("/api/users/{uid}"), json!({"password": "noua-parola-123"})).await.status, 200);
    assert_eq!(role().await.status, 401);
    assert_eq!(login("parola-lunga-1").await.status, 401);
    assert_eq!(login("noua-parola-123").await.status, 200);
    // dezactivare
    assert_eq!(patch(&e, &format!("/api/users/{uid}"), json!({"disabled": true})).await.status, 200);
    // fără niciun cont activ și fără parolă comună, accesul din rețea nu mai are nicio metodă de autentificare -> 403 (ca în Python)
    assert_eq!(login("noua-parola-123").await.status, 403);
    assert_eq!(patch(&e, "/api/users/9999", json!({"role": "viewer"})).await.status, 404);
    assert_eq!(patch(&e, &format!("/api/users/{uid}"), json!({"password": "scurta"})).await.status, 400);
    assert_eq!(delete(&e, &format!("/api/users/{uid}")).await.status, 200);
    assert_eq!(delete(&e, &format!("/api/users/{uid}")).await.status, 404);
    assert!(get(&e, "/api/users").await.json()["users"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn last_active_admin_cannot_be_removed_and_empty_password_means_unchanged() {
    let e = env_with(|c| c.lan_access = true);
    let a = post(&e, "/api/users", Some(json!({"username": "sef", "password": "parola-lunga-1", "role": "admin"}))).await.json()["id"].as_i64().unwrap();
    let url = format!("/api/users/{a}");
    assert_eq!(patch(&e, &url, json!({"role": "viewer"})).await.status, 409);
    assert_eq!(patch(&e, &url, json!({"disabled": true})).await.status, 409);
    assert_eq!(delete(&e, &url).await.status, 409);
    // parola goală nu e respinsă și nu o schimbă
    assert_eq!(patch(&e, &url, json!({"role": "admin", "password": ""})).await.status, 200);

    let b = post(&e, "/api/users", Some(json!({"username": "sef2", "password": "parola-lunga-2", "role": "admin"}))).await.json()["id"].as_i64().unwrap();
    assert_eq!(patch(&e, &url, json!({"role": "viewer"})).await.status, 200);
    assert_eq!(delete(&e, &format!("/api/users/{b}")).await.status, 409, "b a rămas singurul administrator activ");
    assert_eq!(delete(&e, &url).await.status, 200, "un utilizator care nu mai e administrator se poate șterge");
}

#[tokio::test]
async fn viewer_does_not_see_local_paths_in_status_and_tree() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = String::new();
    });
    index_all(&e);
    e.state
        .store
        .db
        .open()
        .unwrap()
        .execute(
            "INSERT INTO lib.users(username,pw_hash,role,disabled,created) VALUES('vizi',?1,'viewer',0,1.0)",
            rusqlite::params![security::hash_password("parola-lunga-1")],
        )
        .unwrap();
    e.state.sec.users_changed(&e.state.store, None, None, false);
    let r = call(&e.app, "POST", "/api/login", LAN, &[("x-pfh", "1")], Some(json!({"username": "vizi", "password": "parola-lunga-1"}))).await;
    let tok = r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let as_viewer = |u: &'static str| {
        let (app, tok) = (e.app.clone(), tok.clone());
        async move { call(&app, "GET", u, LAN, &[("cookie", &tok)], None).await.json() }
    };

    // gazda locală (administrator) vede căile complete
    let full_root = get(&e, "/api/tree").await.json()["children"][0]["name"].as_str().unwrap().to_string();
    assert!(full_root.contains(['\\', '/']), "{full_root}");
    assert!(!get(&e, "/api/status").await.json()["folders"].as_array().unwrap().is_empty());

    // viewerul vede doar numele folderului; navigarea (cheia) rămâne aceeași
    let v = as_viewer("/api/tree").await;
    let short = v["children"][0]["name"].as_str().unwrap();
    assert!(!short.contains(['\\', '/']) && full_root.ends_with(short), "{short}");
    assert_eq!(v["children"][0]["key"], get(&e, "/api/tree").await.json()["children"][0]["key"]);
    let s = as_viewer("/api/status").await;
    assert!(s["folders"].as_array().unwrap().is_empty());
    assert!(!s["model_id"].as_str().unwrap().contains(['\\', '/']), "{}", s["model_id"]);
}

#[tokio::test]
async fn editor_and_viewer_permissions_on_library_routes() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = String::new();
    });
    index_all(&e);
    let con = e.state.store.db.open().unwrap();
    for (n, role) in [("edi", "editor"), ("vizi", "viewer")] {
        con.execute(
            "INSERT INTO lib.users(username,pw_hash,role,disabled,created) VALUES(?1,?2,?3,0,1.0)",
            rusqlite::params![n, security::hash_password("parola-lunga-1"), role],
        )
        .unwrap();
    }
    e.state.sec.users_changed(&e.state.store, None, None, false);
    let tok_of = |n: &'static str| {
        let app = e.app.clone();
        async move {
            let r = call(&app, "POST", "/api/login", LAN, &[("x-pfh", "1")], Some(json!({"username": n, "password": "parola-lunga-1"}))).await;
            r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
        }
    };
    let (edi, vizi) = (tok_of("edi").await, tok_of("vizi").await);
    let id = get(&e, "/api/photos").await.json()["items"][0]["id"].as_i64().unwrap();
    let as_ = |tok: &str, m: &'static str, u: String, b: Option<Value>| {
        let (app, tok) = (e.app.clone(), tok.to_string());
        async move { call(&app, m, &u, LAN, &[("cookie", &tok), ("x-pfh", "1")], b).await.status }
    };
    // editor: etichete / favorite / albume / căutări salvate DA; setări, utilizatori, rotiri, import NU
    assert_eq!(as_(&edi, "POST", format!("/api/photo/{id}/tags"), Some(json!({"tag": "ok"}))).await, 200);
    assert_eq!(as_(&edi, "POST", format!("/api/photo/{id}/favorite"), None).await, 200);
    assert_eq!(as_(&edi, "POST", "/api/albums".into(), Some(json!({"name": "A"}))).await, 200);
    assert_eq!(as_(&edi, "POST", "/api/saved".into(), Some(json!({"name": "S"}))).await, 200);
    let id2 = get(&e, "/api/photos").await.json()["items"][1]["id"].as_i64().unwrap();
    assert_eq!(as_(&edi, "POST", "/api/stacks".into(), Some(json!({"ids": [id, id2]}))).await, 200); // editorul poate stivui
    assert_eq!(as_(&edi, "POST", format!("/api/photo/{id}/unstack"), None).await, 200);
    assert_eq!(as_(&edi, "POST", "/api/settings".into(), Some(json!({"trash_days": 3}))).await, 403);
    assert_eq!(as_(&edi, "GET", "/api/users".into(), None).await, 403);
    assert_eq!(as_(&edi, "POST", format!("/api/photo/{id}/rotation"), Some(json!({"degrees": 90}))).await, 403);
    assert_eq!(as_(&edi, "POST", "/api/library/import".into(), None).await, 403);
    // viewer: doar citire
    assert_eq!(as_(&vizi, "GET", "/api/albums".into(), None).await, 200);
    assert_eq!(as_(&vizi, "GET", "/api/saved".into(), None).await, 200);
    assert_eq!(as_(&vizi, "GET", "/api/events".into(), None).await, 200);
    assert_eq!(as_(&vizi, "POST", format!("/api/photo/{id}/tags"), Some(json!({"tag": "no"}))).await, 403);
    assert_eq!(as_(&vizi, "POST", "/api/albums".into(), Some(json!({"name": "B"}))).await, 403);
    assert_eq!(as_(&vizi, "GET", format!("/api/photo/{id}/stack"), None).await, 200); // viewerul vede stivele, nu le schimbă
    assert_eq!(as_(&vizi, "POST", "/api/stacks".into(), Some(json!({"ids": [id, id2]}))).await, 403);
    assert_eq!(as_(&vizi, "POST", format!("/api/photo/{id}/unstack"), None).await, 403);
    assert_eq!(as_(&vizi, "DELETE", "/api/stacks/1".into(), None).await, 403);
    assert_eq!(as_(&vizi, "GET", "/api/stacks/suggest".into(), None).await, 403); // calculul e costisitor și viewerul nu poate aplica nimic
    assert_eq!(as_(&vizi, "POST", "/api/stacks/apply".into(), Some(json!({"groups": []}))).await, 403);
    assert_eq!(as_(&edi, "GET", "/api/stacks/suggest".into(), None).await, 200);
    assert_eq!(as_(&edi, "POST", "/api/stacks/apply".into(), Some(json!({"groups": []}))).await, 200);
    assert_eq!(as_(&vizi, "GET", "/api/library/export".into(), None).await, 403); // exportul cere admin
    assert_eq!(as_(&vizi, "GET", "/api/reports/space".into(), None).await, 403);
}

#[tokio::test]
async fn stacks_via_api() {
    let e = env();
    index_all(&e);
    let mut ids: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    ids.sort();
    // validări
    assert_eq!(post(&e, "/api/stacks", Some(json!({"ids": [ids[0]]}))).await.status, 400);
    assert_eq!(post(&e, "/api/stacks", Some(json!({"ids": [ids[0], ids[1]], "kind": "altceva"}))).await.status, 400);
    assert_eq!(post(&e, "/api/stacks", Some(json!({"ids": [ids[0], ids[1]], "cover": ids[2]}))).await.status, 400);
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 3);
    // creare: membrii se ascund, coperta primește numărul
    let r = post(&e, "/api/stacks", Some(json!({"ids": [ids[0], ids[1]], "cover": ids[1]}))).await;
    assert_eq!(r.status, 200);
    let sid = r.json()["id"].as_i64().unwrap();
    let list = get(&e, "/api/photos").await.json();
    assert_eq!(list["total"], 2);
    let cover = list["items"].as_array().unwrap().iter().find(|i| i["id"] == ids[1]).unwrap().clone();
    assert_eq!(cover["stack"], 2);
    assert!(list["items"].as_array().unwrap().iter().all(|i| i["id"] != ids[0]), "membrul nu apare în galerie");
    assert_eq!(get(&e, &format!("/api/photos?stack={sid}")).await.json()["total"], 2);
    let info = get(&e, &format!("/api/photo/{}/stack", ids[0])).await.json();
    assert_eq!((info["id"].as_i64(), info["cover"].as_i64(), info["members"].as_array().unwrap().len()), (Some(sid), Some(ids[1]), 2));
    assert!(get(&e, &format!("/api/photo/{}/stack", ids[2])).await.json().is_null());
    // schimbarea coperții: doar către un membru
    assert_eq!(post(&e, &format!("/api/stacks/{sid}/cover"), Some(json!({"photo_id": ids[2]}))).await.status, 400);
    assert_eq!(post(&e, &format!("/api/stacks/{sid}/cover"), Some(json!({"photo_id": ids[0]}))).await.status, 200);
    let list = get(&e, "/api/photos").await.json();
    assert!(list["items"].as_array().unwrap().iter().any(|i| i["id"] == ids[0] && i["stack"] == 2));
    // scoaterea ultimului „extra” desface stiva; desfacerea unei stive inexistente e 404
    assert_eq!(post(&e, &format!("/api/photo/{}/unstack", ids[1]), None).await.json()["changed"], true);
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 3);
    assert_eq!(delete(&e, &format!("/api/stacks/{sid}")).await.status, 404);
    let sid = post(&e, "/api/stacks", Some(json!({"ids": ids}))).await.json()["id"].as_i64().unwrap();
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 1);
    assert_eq!(delete(&e, &format!("/api/stacks/{sid}")).await.status, 200);
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 3);
}

#[tokio::test]
async fn stack_suggestions_pairs_bursts_apply_and_ignore() {
    let e = env();
    // o pereche după nume (rosu.png + rosu.jpg) și o rafală (trei verzi făcute la câteva secunde distanță, în același folder)
    image::RgbImage::from_pixel(64, 48, image::Rgb([240, 20, 20])).save(e.root.join("rosu.jpg")).unwrap();
    for (n, c) in [("verde1.png", [10, 250, 5]), ("verde2.png", [5, 250, 12])] {
        image::RgbImage::from_pixel(64, 48, image::Rgb(c)).save(e.root.join(n)).unwrap();
    }
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.error.clone(), st.done), (None, 6), "{st:?}");
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 6);

    assert_eq!(get(&e, "/api/stacks/suggest?thr=2").await.status, 400);
    assert_eq!(get(&e, "/api/stacks/suggest?thr=abc").await.status, 400);
    let s = get(&e, "/api/stacks/suggest").await.json();
    assert_eq!(s["total"], 2, "{s}");
    let groups = s["groups"].as_array().unwrap();
    let pair = groups.iter().find(|g| g["kind"] == "pair").unwrap();
    let burst = groups.iter().find(|g| g["kind"] == "burst").unwrap();
    assert_eq!((pair["ids"].as_array().unwrap().len(), burst["ids"].as_array().unwrap().len()), (2, 3));
    assert_eq!(pair["members"][0]["id"], pair["ids"][0], "coperta propusă e prima");
    assert!(burst["key"].as_str().unwrap().starts_with("stk:"));

    // „Ignoră” scoate sugestia (și doar pe ea), iar lista de duplicate nu e atinsă
    assert_eq!(post(&e, "/api/stacks/ignore", Some(json!({"ids": pair["ids"]}))).await.status, 200);
    assert_eq!(get(&e, "/api/stacks/suggest").await.json()["total"], 1);
    assert_eq!(get(&e, "/api/stacks/suggest?thr=0.9999999").await.status, 400, "pragul maxim e 0,999");

    // „Acceptă”: stiva apare, membrii se ascund, sugestia dispare; un grup invalid se numără ca sărit
    let r = post(&e, "/api/stacks/apply", Some(json!({"groups": [{"ids": burst["ids"], "kind": "burst"}, {"ids": [burst["ids"][0]], "kind": "burst"}]}))).await;
    assert_eq!((r.json()["created"].as_i64(), r.json()["skipped"].as_i64()), (Some(1), Some(1)), "{}", r.detail());
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 4);
    assert_eq!(get(&e, "/api/stacks/suggest").await.json()["total"], 0);

    // „Acceptă toate”: după desfacerea stivei, rafala revine, perechea ignorată nu
    let sid = get(&e, &format!("/api/photo/{}/stack", burst["ids"][0].as_i64().unwrap())).await.json()["id"].as_i64().unwrap();
    assert_eq!(delete(&e, &format!("/api/stacks/{sid}")).await.status, 200);
    assert_eq!(post(&e, "/api/stacks/apply", Some(json!({"all": true}))).await.json()["created"], 1);
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 4);
}

#[tokio::test]
async fn every_bulk_route_refuses_an_absurdly_long_id_list() {
    let e = env();
    index_all(&e);
    let red = id_of(&e, "red").await;
    let album = post(&e, "/api/albums", Some(json!({"name": "A"}))).await.json()["id"].as_i64().unwrap();
    let many: Vec<i64> = (1..=20_001).collect();
    let items = format!("/api/albums/{album}/items");
    let remove = format!("{items}/remove");
    for (uri, body) in [
        ("/api/bulk/favorite", json!({"ids": many})),
        ("/api/bulk/archive", json!({"ids": many})),
        ("/api/bulk/tags", json!({"ids": many, "tag": "x"})),
        ("/api/bulk/delete", json!({"ids": many})),
        ("/api/stacks", json!({"ids": many})),
        ("/api/stacks/ignore", json!({"ids": many})),
        ("/api/duplicates/ignore", json!({"ids": many})),
        ("/api/trash/restore", json!({"ids": many})),
        ("/api/trash/purge", json!({"ids": many})),
        (items.as_str(), json!({"ids": many})),
        (remove.as_str(), json!({"ids": many})),
    ] {
        let r = post(&e, uri, Some(body)).await;
        assert_eq!(r.status, 400, "{uri}: {}", r.detail());
        assert!(r.detail().contains("Prea multe"), "{uri}: {}", r.detail());
    }
    // o cerere normală merge
    assert_eq!(post(&e, "/api/bulk/favorite", Some(json!({"ids": [red]}))).await.status, 200);
}
