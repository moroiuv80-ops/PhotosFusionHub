//! API end-to-end (fără rețea reală): routerul axum cu un embedder fals + securitatea (Host, CSRF, LAN, roluri, login).

mod common;

use axum::{body::Body, extract::ConnectInfo, http::Request};
use common::*;
use image::{Rgb, RgbImage};
use pfh::server::security;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

#[tokio::test]
async fn ui_status_and_defaults() {
    let e = env();
    let r = get(&e, "/").await;
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains("<html"));
    assert_eq!(r.headers["cache-control"], "no-cache");
    assert!(r.headers["content-security-policy"].to_str().unwrap().contains("frame-ancestors 'none'"));
    assert_eq!(r.headers["x-frame-options"], "DENY");
    let logo = get(&e, "/static/logo.png").await;
    assert_eq!((logo.status, logo.headers["cache-control"].to_str().unwrap()), (200, "max-age=86400"));
    assert_eq!(get(&e, "/manifest.webmanifest").await.headers["content-type"], "application/manifest+json");
    assert_eq!(get(&e, "/favicon.ico").await.status, 200);
    assert_eq!(get(&e, "/nu-exista").await.status, 404);

    assert_eq!(get(&e, "/api/whoami").await.json(), json!({"remote": false, "role": "admin"}));
    let s = get(&e, "/api/status").await.json();
    for k in ["model_ready", "indexed", "folders", "scan", "settings", "trash", "library", "kinds", "video_ok"] {
        assert!(s.get(k).is_some(), "lipsește {k} din /api/status");
    }
    assert_eq!(s["indexed"], 0);
    assert!(s["rss_mb"].as_u64().is_some_and(|m| m > 0), "memoria procesului trebuie măsurată: {}", s["rss_mb"]);
    assert!(s["dim"].as_u64().is_some_and(|d| d > 0) && s["model_name"].is_string() && s["soft_tokens"].is_number());
    assert_eq!(get(&e, "/api/settings").await.json()["trash_days"], 30);
}

#[tokio::test]
async fn gallery_search_similar_detail() {
    let e = env();
    index_all(&e);

    let r = get(&e, "/api/photos?limit=2&sort=title").await.json();
    assert_eq!((r["total"].as_i64(), r["items"].as_array().unwrap().len()), (Some(3), 2));
    assert!(r["items"][0].get("rotation").is_some());
    // dimensiunile pozei vin în card: interfața le folosește la rândurile „justificate" din galerie
    assert_eq!((r["items"][0]["w"].as_i64(), r["items"][0]["h"].as_i64()), (Some(64), Some(48)));
    assert!(r["items"][0].get("chash").is_none(), "amprenta rămâne internă");
    let first = r["items"][0]["name"].as_str().unwrap().to_string();
    assert_eq!(first, "albastru");

    // căutare: „red” -> poza roșie prima, cu scor
    let r = get(&e, "/api/search?q=red&k=2").await.json();
    assert_eq!(r["results"][0]["name"], "rosu");
    assert!(r["results"][0]["score"].as_f64().unwrap() > 0.99);
    assert_eq!((r["results"][0]["w"].as_i64(), r["results"][0]["h"].as_i64()), (Some(64), Some(48))); // și în rezultatele căutării
    assert_eq!(r["results"].as_array().unwrap().len(), 2);
    // perioadă în limbaj natural: nicio poză din 2019
    let r = get(&e, "/api/search?q=red%20vara%202019").await.json();
    assert_eq!(r["parsed"]["label"], "vara 2019");
    assert!(r["results"].as_array().unwrap().is_empty());

    // similare
    let id = get(&e, "/api/search?q=red&k=1").await.json()["results"][0]["id"].as_i64().unwrap();
    let r = get(&e, &format!("/api/similar/{id}?k=5")).await.json();
    assert_eq!(r["results"].as_array().unwrap().len(), 2); // fără poza însăși
    assert!(r["results"].as_array().unwrap().iter().all(|c| c["id"] != id));
    assert_eq!(get(&e, "/api/similar/9999").await.status, 404);

    // detaliu
    let d = get(&e, &format!("/api/photo/{id}")).await.json();
    assert_eq!(d["rel"], "rosu.png");
    assert!(d.get("path").is_none() && d.get("chash").is_none());
    assert_eq!(get(&e, "/api/photo/9999").await.status, 404);

    // navigare
    let t = get(&e, "/api/tree").await.json();
    assert_eq!(t["children"][0]["count"], 3);
    let t = get(&e, "/api/tree?key=0:").await.json();
    assert_eq!(t["children"][0]["name"], "sub");
    assert_eq!(get(&e, "/api/timeline").await.json()["years"].as_array().unwrap().len(), 1);
    // cronologia respectă filtrele galeriei (bara verticală își calculează pozițiile din ea)
    assert_eq!(get(&e, "/api/timeline?kind=video").await.json()["years"].as_array().unwrap().len(), 0);
    assert_eq!(get(&e, "/api/timeline?tag=sub").await.json()["years"][0]["count"], 1);
    assert_eq!(get(&e, "/api/timeline?kind=audio").await.status, 400);
    assert!(get(&e, "/api/tags?limit=10").await.json()["tags"].as_array().unwrap().iter().any(|t| t["tag"] == "sub"));

    // validări
    assert_eq!(get(&e, "/api/search?q=red&k=0").await.status, 422);
    assert_eq!(get(&e, "/api/search").await.status, 422);
    assert_eq!(get(&e, "/api/photos?df=31/12/2024").await.status, 400);
    assert_eq!(get(&e, "/api/photos?kind=audio").await.status, 400);
    assert_eq!(get(&e, "/api/photos?limit=500").await.status, 422);
}

#[tokio::test]
async fn images_thumbs_and_path_safety() {
    let e = env();
    index_all(&e);
    let id = get(&e, "/api/search?q=green&k=1").await.json()["results"][0]["id"].as_i64().unwrap();

    let t = get(&e, &format!("/api/thumb/{id}")).await;
    assert_eq!((t.status, t.headers["content-type"].to_str().unwrap()), (200, "image/jpeg"));
    assert!(t.headers["cache-control"].to_str().unwrap().contains("max-age"));
    assert_eq!(&t.body[..2], &[0xFF, 0xD8]);

    // miniatura lipsă se regenerează la cerere
    let key = e.state.store.get(id).unwrap().unwrap()["key"].as_str().unwrap().to_string();
    std::fs::remove_file(e.state.store.thumb_path(&key)).unwrap();
    assert_eq!(get(&e, &format!("/api/thumb/{id}")).await.status, 200);

    let i = get(&e, &format!("/api/image/{id}")).await;
    assert_eq!((i.status, i.headers["content-type"].to_str().unwrap()), (200, "image/png"));
    let d = get(&e, &format!("/api/image/{id}?dl=1")).await;
    assert!(d.headers["content-disposition"].to_str().unwrap().contains("verde.png"));
    assert_eq!(get(&e, "/api/thumb/9999").await.status, 404);

    // o intrare cu cale în afara folderelor scanate NU se servește
    let outside = e.root.parent().unwrap().join("secret.png");
    RgbImage::from_pixel(8, 8, Rgb([1, 2, 3])).save(&outside).unwrap();
    let rec = pfh::store::NewPhoto {
        path: outside.to_string_lossy().into_owned(),
        key: "zz".into(),
        name: "secret".into(),
        chash: "zz".into(),
        taken: 1.7e9,
        kind: "image".into(),
        ..Default::default()
    };
    let ids = e.state.store.add(&[rec], &[vec![0.0, 0.0, 1.0]]).unwrap();
    assert_eq!(get(&e, &format!("/api/image/{}", ids[0])).await.status, 403);
    assert_eq!(get(&e, &format!("/api/thumb/{}", ids[0])).await.status, 403);
}

#[tokio::test]
async fn thumbnails_are_cheap_to_revalidate_and_safe_to_generate_concurrently() {
    let e = env();
    index_all(&e);
    let id = get(&e, "/api/search?q=green&k=1").await.json()["results"][0]["id"].as_i64().unwrap();
    let row = e.state.store.get(id).unwrap().unwrap();
    let key = row["key"].as_str().unwrap().to_string();

    // ETag = cheia de conținut; cache privat; revalidarea dă 304 fără corp
    let t = get(&e, &format!("/api/thumb/{id}")).await;
    assert_eq!(t.headers["etag"].to_str().unwrap(), format!("\"{key}\""));
    assert!(t.headers["cache-control"].to_str().unwrap().starts_with("private"));
    let uri = format!("/api/thumb/{id}");
    let r = call(&e.app, "GET", &uri, LOCAL, &[("if-none-match", &format!("\"{key}\""))], None).await;
    assert_eq!((r.status, r.body.len()), (304, 0));
    let r = call(&e.app, "GET", &uri, LOCAL, &[("if-none-match", "\"altceva\"")], None).await;
    assert_eq!(r.status, 200);

    // miniatura din cache se servește fără să atingă originalul (disc extern nemontat): înainte dădea 404
    let original = row["path"].as_str().unwrap().to_string();
    let hidden = format!("{original}.hidden");
    std::fs::rename(&original, &hidden).unwrap();
    assert_eq!(get(&e, &uri).await.status, 200);
    std::fs::rename(&hidden, &original).unwrap();

    // 8 cereri deodată pentru o miniatură lipsă: toate primesc un JPEG întreg, iar pe disc nu rămâne niciun .tmp
    std::fs::remove_file(e.state.store.thumb_path(&key)).unwrap();
    let rs = futures_join8(&e, &uri).await;
    for r in &rs {
        assert_eq!(r.status, 200);
        assert_eq!(&r.body[..2], &[0xFF, 0xD8]);
        assert_eq!(&r.body[r.body.len() - 2..], &[0xFF, 0xD9], "JPEG întreg, nu trunchiat");
    }
    let dir = e.state.store.thumb_path(&key).parent().unwrap().to_path_buf();
    assert!(std::fs::read_dir(dir).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().ends_with(".tmp")));
}

async fn futures_join8(e: &common::Env, uri: &str) -> Vec<common::Resp> {
    let (a, b, c, d, f, g, h, i) = tokio::join!(get(e, uri), get(e, uri), get(e, uri), get(e, uri), get(e, uri), get(e, uri), get(e, uri), get(e, uri));
    vec![a, b, c, d, f, g, h, i]
}

#[tokio::test]
async fn csrf_host_and_defence_headers() {
    let e = env();
    // Host străin (DNS rebinding)
    let r = call(&e.app, "GET", "/api/status", LOCAL, &[("host", "evil.example.com")], None).await;
    assert!(r.status == 403 || r.status == 200); // (a doua valoare de Host e ignorată de builder; verificat mai jos)
    let mut req = Request::builder().uri("/api/status").header("host", "evil.example.com").body(Body::empty()).unwrap();
    req.extensions_mut().insert(ConnectInfo::<SocketAddr>(LOCAL.parse().unwrap()));
    let r = e.app.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    assert!(r.headers().contains_key("content-security-policy"));

    // POST fără X-PFH
    let r = call(&e.app, "POST", "/api/scan", LOCAL, &[], None).await;
    assert_eq!(r.status, 403);
    assert!(r.detail().contains("X-PFH"));
    // Origin străin
    let r = call(&e.app, "POST", "/api/scan", LOCAL, &[("x-pfh", "1"), ("origin", "http://evil.com")], None).await;
    assert_eq!(r.status, 403);
    // Sec-Fetch-Site: cross-site pe un GET /api
    let r = call(&e.app, "GET", "/api/status", LOCAL, &[("sec-fetch-site", "cross-site")], None).await;
    assert_eq!(r.status, 403);
    // corect
    assert_eq!(post(&e, "/api/scan/stop", None).await.json(), json!({"ok": true}));
    // rută necunoscută: 404, nu date false
    assert_eq!(get(&e, "/api/nu-exista").await.status, 404);
    // ștergerea unei poze inexistente: 404 clar
    assert_eq!(call(&e.app, "DELETE", "/api/photo/1", LOCAL, &[("x-pfh", "1")], None).await.status, 404);
}

#[tokio::test]
async fn settings_and_folders() {
    let e = env();
    let r = post(&e, "/api/settings", Some(json!({"trash_days": 7, "schedule": "03:30"}))).await;
    assert_eq!((r.status, r.json()["trash_days"].as_i64(), r.json()["schedule"].as_str().map(String::from)), (200, Some(7), Some("03:30".into())));
    assert_eq!(post(&e, "/api/settings", Some(json!({"schedule": "25:99"}))).await.status, 400);
    assert_eq!(post(&e, "/api/settings", Some(json!({"delete_mode": "zbor"}))).await.status, 400);
    assert_eq!(post(&e, "/api/settings", Some(json!({"trash_days": 99999}))).await.status, 400);
    // indexarea vectorilor: mod + fereastră de noapte (validate), fără modificare la cereri invalide
    let r = post(&e, "/api/settings", Some(json!({"embed_when": "night", "embed_from": "22:00", "embed_until": "06:30"}))).await.json();
    assert_eq!((r["embed_when"].as_str(), r["embed_from"].as_str(), r["embed_until"].as_str()), (Some("night"), Some("22:00"), Some("06:30")));
    assert_eq!(post(&e, "/api/settings", Some(json!({"embed_until": ""}))).await.status, 200, "sfârșit gol = până termină");
    for bad in [json!({"embed_when": "mereu"}), json!({"embed_from": ""}), json!({"embed_from": "7:00"}), json!({"embed_until": "24:00"})] {
        assert_eq!(post(&e, "/api/settings", Some(bad)).await.status, 400);
    }
    assert_eq!(get(&e, "/api/settings").await.json()["embed_when"], "night");
    // jobul pornit din API: necunoscut -> 400; fețele fără funcția activată -> 400; vectorii pornesc
    assert_eq!(post(&e, "/api/scan", Some(json!({"job": "zbor"}))).await.status, 400);
    assert_eq!(post(&e, "/api/scan", Some(json!({"job": "faces"}))).await.status, 400);
    assert_eq!(post(&e, "/api/scan", Some(json!({"job": "embed"}))).await.json(), json!({"started": true, "job": "embed"}));
    // urmărirea folderelor se pornește/oprește din setări
    assert_eq!(get(&e, "/api/settings").await.json()["watching"], false);
    assert_eq!(post(&e, "/api/settings", Some(json!({"watch": true}))).await.json()["watching"], true);
    assert_eq!(post(&e, "/api/settings", Some(json!({"watch": false}))).await.json()["watching"], false);

    let other = e.root.parent().unwrap().join("alt");
    std::fs::create_dir_all(&other).unwrap();
    let r = post(&e, "/api/folders", Some(json!({"path": other.to_string_lossy()}))).await;
    assert_eq!(r.json()["folders"].as_array().unwrap().len(), 2);
    assert_eq!(post(&e, "/api/folders", Some(json!({"path": "Z:\\nu\\exista"}))).await.status, 400);
    let r = call(&e.app, "DELETE", &format!("/api/folders?path={}", other.to_string_lossy().replace('\\', "%5C")), LOCAL, &[("x-pfh", "1")], None).await;
    assert_eq!(r.json()["folders"].as_array().unwrap().len(), 1);
    // ultimul folder nu se poate elimina
    let r = call(&e.app, "DELETE", &format!("/api/folders?path={}", e.root.to_string_lossy().replace('\\', "%5C")), LOCAL, &[("x-pfh", "1")], None).await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn scan_via_api_and_reset() {
    let e = env();
    assert_eq!(post(&e, "/api/scan", None).await.json(), json!({"started": true, "job": "scan"}));
    for _ in 0..100 {
        if !get(&e, "/api/status").await.json()["scan"]["running"].as_bool().unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let s = get(&e, "/api/status").await.json();
    assert_eq!((s["indexed"].as_i64(), s["scan"]["done"].as_i64(), s["scan"]["phase"].as_str()), (Some(3), Some(3), Some("done")));
    assert!(!get(&e, "/api/logs?after=0").await.json()["items"].as_array().unwrap().is_empty());
    let snaps = || std::fs::read_dir(e.state.cfg.data_dir.join("backups")).map(|d| d.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("index-auto-")).count()).unwrap_or(0);
    assert_eq!(snaps(), 1, "scanarea terminată a lăsat o copie a indexului");
    assert_eq!(post(&e, "/api/reset", None).await.status, 200);
    assert_eq!(snaps(), 2, "resetarea a păstrat încă o copie înainte să șteargă");
    assert_eq!(get(&e, "/api/status").await.json()["indexed"], 0);
}

#[tokio::test]
async fn skipped_files_are_listed_and_retried_through_the_api() {
    let e = env();
    std::fs::write(e.root.join("stricat.jpg"), b"nu e imagine").unwrap();
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.done, st.failed), (4, 1), "{st:?}");
    let r = get(&e, "/api/skipped").await.json();
    let (path, why) = (r["items"][0]["path"].as_str().unwrap_or(""), r["items"][0]["reason"].as_str().unwrap_or(""));
    assert!(r["total"] == 1 && path.ends_with("stricat.jpg") && !why.is_empty(), "{r}");
    let r = post(&e, "/api/skipped/retry", None).await.json();
    assert_eq!((r["retrying"].as_i64(), r["started"].as_bool()), (Some(1), Some(true)), "{r}");
    for _ in 0..100 {
        if !get(&e, "/api/status").await.json()["scan"]["running"].as_bool().unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(get(&e, "/api/skipped").await.json()["total"], 1, "fișierul a fost încercat din nou și a rămas stricat");
}

#[tokio::test]
async fn csp_admits_inline_scripts_by_hash_and_not_by_unsafe_inline() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = "parola-comuna-1".into(); // altfel `/login` nu se servește
    });
    let pages = [("/", get(&e, "/").await), ("/login", call(&e.app, "GET", "/login", LAN, &[], None).await), ("/static/offline.html", get(&e, "/static/offline.html").await)];
    for (name, r) in pages {
        assert_eq!(r.status, 200, "{name}");
        let csp = r.headers["content-security-policy"].to_str().unwrap().to_string();
        let script_src = csp.split("; ").find(|d| d.starts_with("script-src")).unwrap();
        assert!(!script_src.contains("'unsafe-inline'"), "{name}: {script_src}");
        assert!(csp.contains("style-src 'self' 'unsafe-inline'"), "stilurile inline rămân permise");
        // fiecare script inline din textul TRIMIS (index.html trece prin `?v=`) trebuie să fie în antet
        let hashes = pfh::server::inline_script_hashes(&String::from_utf8_lossy(&r.body));
        assert!(!hashes.is_empty(), "{name} are scripturi inline");
        for h in hashes {
            assert!(script_src.contains(&h), "{name}: {h} lipsește din {script_src}");
        }
    }
}

#[tokio::test]
async fn http2_authority_is_used_when_host_header_is_missing() {
    // HTTP/2: fără antet Host, gazda vine din :authority (URI absolut); aceeași verificare ca la HTTP/1
    let e = env();
    let status = |uri: &'static str| {
        let app = e.app.clone();
        async move {
            let mut req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            req.extensions_mut().insert(ConnectInfo::<SocketAddr>(LOCAL.parse().unwrap()));
            app.oneshot(req).await.unwrap().status().as_u16()
        }
    };
    assert_eq!(status("https://127.0.0.1:8000/api/status").await, 200);
    assert_eq!(status("https://evil.example.com/api/status").await, 403);
}

#[tokio::test]
async fn lan_disabled_refuses_remote_clients() {
    let e = env(); // LAN_ACCESS=0
    // chiar și cu Host acceptat, un peer non-local e refuzat
    let mut req = Request::builder().uri("/api/photos").header("host", "127.0.0.1:8000").body(Body::empty()).unwrap();
    req.extensions_mut().insert(ConnectInfo::<SocketAddr>(LAN.parse().unwrap()));
    let r = e.app.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    // un proxy local nu trece drept local
    let r = call(&e.app, "GET", "/api/photos", LOCAL, &[("x-forwarded-for", "8.8.8.8")], None).await;
    assert_eq!(r.status, 403);
}

/// nginx pe aceeași mașină (`proxy_pass http://127.0.0.1:8000`) trimite `Host: 127.0.0.1:8000` și niciun `X-Forwarded-*`:
/// pentru aplicație e o conexiune locală. Cu `LOCAL_AUTO_ADMIN=0` trebuie să se autentifice ca oricine.
#[tokio::test]
async fn local_auto_admin_off_makes_loopback_clients_log_in() {
    // implicit: loopback = admin fără login (comportamentul desktop, neschimbat)
    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = "parola-comuna-1".into();
    });
    assert_eq!(get(&e, "/api/photos").await.status, 200);
    assert_eq!(get(&e, "/api/whoami").await.json()["role"], "admin");

    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = "parola-comuna-1".into();
        c.lan_readonly = true;
        c.local_auto_admin = false;
    });
    assert_eq!(get(&e, "/api/photos").await.status, 401);
    assert_eq!(get(&e, "/api/whoami").await.status, 401);
    assert_eq!(post(&e, "/api/scan", None).await.status, 401, "nici scrierile nu mai sunt deschise");
    let r = call(&e.app, "POST", "/api/login", LOCAL, &[("x-pfh", "1")], Some(json!({"password": "parola-comuna-1"}))).await;
    assert_eq!(r.status, 200);
    let tok = r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let r = call(&e.app, "GET", "/api/whoami", LOCAL, &[("cookie", &tok)], None).await;
    assert_eq!(r.json()["role"], "viewer", "după login, doar rolul real al sesiunii, nu admin");

    // fără acces din rețea și fără auto-admin nu se poate autentifica nimeni: refuz explicit, nu admin
    let e = env_with(|c| c.local_auto_admin = false);
    let r = get(&e, "/api/photos").await;
    assert_eq!(r.status, 403);
    assert!(r.detail().contains("LAN_ACCESS=1"), "{}", r.detail());
}

#[tokio::test]
async fn lan_login_roles_and_lockout() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.access_password = "parola-comuna-1".into();
        c.lan_readonly = true;
    });
    index_all(&e);
    let remote = |m: &'static str, u: &'static str, h: Vec<(&'static str, String)>, b: Option<Value>| {
        let app = e.app.clone();
        async move {
            let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(&app, m, u, LAN, &hs, b).await
        }
    };

    // neautentificat
    assert_eq!(remote("GET", "/api/photos", vec![], None).await.status, 401);
    assert_eq!(remote("GET", "/api/whoami", vec![], None).await.status, 401);
    let page = remote("GET", "/", vec![], None).await;
    assert_eq!((page.status, page.headers["location"].to_str().unwrap()), (302, "/login"));
    assert_eq!(remote("GET", "/login", vec![], None).await.status, 200);
    assert_eq!(remote("GET", "/static/logo.png", vec![], None).await.status, 200); // resursele statice sunt deschise

    // parolă greșită
    let r = remote("POST", "/api/login", vec![("x-pfh", "1".into())], Some(json!({"password": "gresita"}))).await;
    assert_eq!(r.status, 401);
    assert_eq!(r.detail(), "Utilizator sau parolă greșită."); // mesaj generic, fără motiv

    // parola corectă -> sesiune viewer (LAN_READONLY=1)
    let r = remote("POST", "/api/login", vec![("x-pfh", "1".into())], Some(json!({"password": "parola-comuna-1"}))).await;
    assert_eq!(r.status, 200);
    let cookie = r.headers["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let tok = cookie.split(';').next().unwrap().to_string();

    let auth = |extra: Vec<(&'static str, String)>| {
        let mut v = vec![("cookie", tok.clone())];
        v.extend(extra);
        v
    };
    let who = remote("GET", "/api/whoami", auth(vec![]), None).await.json();
    assert_eq!((who["role"].as_str(), who["readonly"].as_bool(), who["remote"].as_bool()), (Some("viewer"), Some(true), Some(true)));
    assert_eq!(remote("GET", "/api/photos", auth(vec![]), None).await.status, 200);
    assert_eq!(remote("GET", "/api/search?q=red", auth(vec![]), None).await.status, 200);
    // doar citire: nu poate modifica, nu vede jurnalul / folderele
    let r = remote("POST", "/api/scan", auth(vec![("x-pfh", "1".into())]), None).await;
    assert_eq!(r.status, 403);
    assert!(r.detail().contains("viewer"));
    assert_eq!(remote("GET", "/api/logs", auth(vec![]), None).await.status, 403);
    assert_eq!(remote("GET", "/api/folders", auth(vec![]), None).await.status, 403);
    assert_eq!(remote("POST", "/api/photo/1/tags", auth(vec![("x-pfh", "1".into())]), Some(json!({"tag": "x"}))).await.status, 403);

    // logout invalidează sesiunea
    assert_eq!(remote("POST", "/api/logout", auth(vec![("x-pfh", "1".into())]), None).await.status, 200);
    assert_eq!(remote("GET", "/api/photos", auth(vec![]), None).await.status, 401);

    // 5 eșecuri -> blocare (429), chiar și cu parola corectă
    for _ in 0..5 {
        remote("POST", "/api/login", vec![("x-pfh", "1".into())], Some(json!({"password": "x"}))).await;
    }
    let r = remote("POST", "/api/login", vec![("x-pfh", "1".into())], Some(json!({"password": "parola-comuna-1"}))).await;
    assert_eq!(r.status, 429);
    assert!(r.detail().contains("Prea multe încercări"));
}

#[tokio::test]
async fn lan_personal_accounts_with_python_compatible_hash() {
    let e = env_with(|c| {
        c.lan_access = true;
    });
    // cont creat: hash scrypt$salt$hash în library.db
    let con = e.state.store.db.open().unwrap();
    con.execute(
        "INSERT INTO lib.users(username,pw_hash,role,disabled,created) VALUES('maria',?1,'editor',0,1.0)",
        [security::hash_password("parola-maria-12")],
    )
    .unwrap();
    e.state.sec.users_changed(&e.state.store, None, None, false);

    let login = |u: &'static str, p: &'static str| {
        let app = e.app.clone();
        async move { call(&app, "POST", "/api/login", LAN, &[("x-pfh", "1")], Some(json!({"username": u, "password": p}))).await }
    };
    assert_eq!(login("maria", "gresita-123456").await.status, 401);
    assert_eq!(login("nimeni", "parola-maria-12").await.status, 401); // utilizator inexistent: același mesaj
    let r = login("Maria", "parola-maria-12").await; // nume insensibil la majuscule
    assert_eq!(r.status, 200);
    let tok = r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let who = call(&e.app, "GET", "/api/whoami", LAN, &[("cookie", &tok)], None).await.json();
    assert_eq!((who["role"].as_str(), who["username"].as_str()), (Some("editor"), Some("maria")));
    // editorul poate pune etichete (aici poza nu există -> 400 din rută, nu 403 din controlul de acces), nu poate scana
    let r = call(&e.app, "POST", "/api/photo/1/tags", LAN, &[("cookie", &tok), ("x-pfh", "1")], Some(json!({"tag": "x"}))).await;
    assert_eq!(r.status, 400);
    assert_eq!(call(&e.app, "POST", "/api/scan", LAN, &[("cookie", &tok), ("x-pfh", "1")], None).await.status, 403);
}

fn add_user(e: &Env, name: &str, pw: &str, role: &str) {
    e.state
        .store
        .db
        .open()
        .unwrap()
        .execute("INSERT INTO lib.users(username,pw_hash,role,disabled,created) VALUES(?1,?2,?3,0,1.0)", [name, &security::hash_password(pw), role])
        .unwrap();
    e.state.sec.users_changed(&e.state.store, None, None, false);
}

async fn login_as(e: &Env, peer: &str, user: &str, pw: &str) -> Resp {
    call(&e.app, "POST", "/api/login", peer, &[("x-pfh", "1")], Some(json!({"username": user, "password": pw}))).await
}

fn cookie(r: &Resp) -> String {
    r.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn one_session_per_account_idle_timeout_and_admin_control() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.session_idle_minutes = 0.1; // 6 s (scrypt în debug e lent: o valoare mică ar expira sesiunea între pași)
    });
    add_user(&e, "maria", "parola-maria-12", "viewer");
    let first = login_as(&e, "192.168.1.9:50000", "maria", "parola-maria-12").await;
    assert_eq!(first.status, 200);
    let tok = cookie(&first);

    // al doilea dispozitiv e refuzat și află de unde e conectat
    let r = login_as(&e, "192.168.1.77:50000", "maria", "parola-maria-12").await;
    assert_eq!(r.status, 409);
    assert!(r.detail().contains("192.168.1.9"), "{}", r.detail());

    // adminul (local) vede sesiunea și o poate închide; un viewer din rețea nu are acces
    let l = get(&e, "/api/sessions").await.json();
    assert_eq!((l["sessions"][0]["username"].as_str(), l["sessions"][0]["ip"].as_str()), (Some("maria"), Some("192.168.1.9")));
    assert_eq!(call(&e.app, "GET", "/api/sessions", LAN, &[("cookie", &tok)], None).await.status, 403);
    let uid = e.state.store.get_user_by_name("maria").unwrap().unwrap().id;
    assert_eq!(post(&e, &format!("/api/sessions/{uid}/revoke"), None).await.json()["revoked"], 1);
    assert_eq!(call(&e.app, "GET", "/api/photos", LAN, &[("cookie", &tok)], None).await.status, 401);

    // după revocare (sau logout) se poate loga din nou; apoi inactivitatea închide sesiunea
    let again = login_as(&e, "192.168.1.77:50000", "maria", "parola-maria-12").await;
    assert_eq!(again.status, 200);
    let tok2 = cookie(&again);
    assert_eq!(call(&e.app, "POST", "/api/logout", LAN, &[("cookie", &tok2), ("x-pfh", "1")], None).await.status, 200);
    let third = login_as(&e, "192.168.1.9:50000", "maria", "parola-maria-12").await;
    assert_eq!(third.status, 200);
    let tok3 = cookie(&third);
    tokio::time::sleep(std::time::Duration::from_millis(6500)).await;
    assert_eq!(call(&e.app, "GET", "/api/photos", LAN, &[("cookie", &tok3)], None).await.status, 401, "sesiune inactivă");
    assert!(std::fs::read_to_string(e.state.cfg.data_dir.join("access.log")).unwrap().contains("Login refuzat"));
}

#[tokio::test]
async fn several_users_work_at_the_same_time() {
    let e = env_with(|c| {
        c.lan_access = true;
        c.lan_readonly = false;
    });
    index_all(&e);
    for u in ["ana", "dan", "eva"] {
        add_user(&e, u, "parola-lunga-123", "viewer");
    }
    let mut toks = vec![];
    for u in ["ana", "dan", "eva"] {
        toks.push(cookie(&login_as(&e, LAN, u, "parola-lunga-123").await));
    }
    let upload = |batch: &'static str, color: [u8; 3]| {
        let e = &e;
        async move {
            let b = "XUPLOADX";
            let mut img = Vec::new();
            RgbImage::from_pixel(40, 30, Rgb(color)).write_to(&mut std::io::Cursor::new(&mut img), image::ImageFormat::Png).unwrap();
            let mut body = format!("--{b}\r\nContent-Disposition: form-data; name=\"batch\"\r\n\r\n{batch}\r\n--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"p.png\"\r\nContent-Type: image/png\r\n\r\n").into_bytes();
            body.extend(&img);
            body.extend(format!("\r\n--{b}--\r\n").into_bytes());
            call_raw(&e.app, "POST", "/api/import/upload", &[("content-type", &format!("multipart/form-data; boundary={b}"))], body).await
        }
    };
    let reads = |tok: &String| {
        let (app, tok) = (e.app.clone(), tok.clone());
        async move {
            let mut ok = true;
            for _ in 0..10 {
                for url in ["/api/search?q=red", "/api/photos", "/api/status"] {
                    let r = call(&app, "GET", url, LAN, &[("cookie", &tok)], None).await;
                    ok &= r.status == 200;
                }
            }
            ok
        }
    };
    let all = async { tokio::join!(reads(&toks[0]), reads(&toks[1]), reads(&toks[2]), upload("00000000000000a1", [9, 9, 9]), upload("00000000000000b2", [90, 9, 9])) };
    let (a, b, c, u1, u2) = tokio::time::timeout(std::time::Duration::from_secs(60), all).await.expect("blocaj la utilizatori simultani");
    assert!(a && b && c, "căutări/listări simultane fără erori");
    assert_eq!((u1.status, u2.status), (200, 200));
    assert!(e.state.cfg.data_dir.join("staging/00000000000000a1/p.png").is_file() && e.state.cfg.data_dir.join("staging/00000000000000b2/p.png").is_file());
}

#[tokio::test]
async fn geo_filter_via_api_search() {
    let e = env();
    index_all(&e);
    // filtrul geografic prin API: nicio poză de test nu are GPS
    let r = get(&e, "/api/search?q=red&lat=44.4&lon=26.1&radius_km=10").await.json();
    assert!(r["results"].as_array().unwrap().is_empty());
    assert_eq!(get(&e, "/api/search?q=red&lat=44.4").await.status, 400);
}

#[tokio::test]
async fn every_static_asset_referenced_by_the_ui_is_served() {
    let e = env();
    let html = String::from_utf8_lossy(&get(&e, "/").await.body).into_owned();
    let mut n = 0;
    for part in html.split(['"', '\'']).filter(|p| p.starts_with("/static/")) {
        let r = get(&e, part).await;
        assert_eq!(r.status, 200, "{part}");
        let ct = r.headers["content-type"].to_str().unwrap().to_string();
        let (file, query) = part.split_once('?').unwrap_or((part, ""));
        if file.ends_with(".js") || file.ends_with(".css") {
            // index.html pune `?v=<build>` pe fiecare css/js: cu `v` se ține un an, fără `v` se revalidează
            assert!(query.starts_with("v="), "{part}: fără ?v=");
            assert_eq!(r.headers["cache-control"], "public, max-age=31536000, immutable", "{part}");
            assert_eq!(get(&e, file).await.headers["cache-control"], "no-cache", "{file}");
        }
        if file.ends_with(".js") {
            assert!(ct.contains("javascript"), "{part}: {ct}");
        }
        if file.ends_with(".css") {
            assert!(ct.contains("text/css"), "{part}: {ct}");
        }
        n += 1;
    }
    let id = html.split("?v=").nth(1).unwrap().split('"').next().unwrap();
    assert!(html.split("?v=").skip(1).all(|p| p.starts_with(id)), "toate URL-urile au același ?v");
    // dicționarul en nu e în lista de scripturi statice (se încarcă doar pentru engleză, din scriptul din <head>)
    assert_eq!(html.matches("i18n-en.js").count(), 1, "i18n-en.js apare o singură dată, în scriptul din <head> (nu ca <script defer> fix)");
    assert!(html.contains("<\\/script>"), "încărcarea condiționată trebuie să scape </script> în șirul JS");
    assert_eq!(get(&e, &format!("/static/js/i18n-en.js?v={id}")).await.status, 200);
    assert!(n >= 10, "doar {n} resurse statice găsite"); // css + 7 scripturi + iconițe + logo
}

#[tokio::test]
async fn service_worker_and_maskable_icons_are_served() {
    let e = env();
    let sw = get(&e, "/sw.js").await;
    assert_eq!(sw.status, 200);
    assert!(sw.headers["content-type"].to_str().unwrap().contains("javascript"));
    assert_eq!(sw.headers["cache-control"], "no-cache");
    // pagina arătată când serverul e oprit: precache-uită de sw.js, servită și ea de server
    let sw_src = String::from_utf8_lossy(&sw.body).into_owned();
    assert!(sw_src.contains("/static/offline.html") && sw_src.contains("'skip'") && !sw_src.contains("skipWaiting())"), "sw.js: offline + actualizare cu acord");
    let off = get(&e, "/static/offline.html").await;
    assert_eq!(off.status, 200);
    assert!(off.headers["content-type"].to_str().unwrap().starts_with("text/html"));
    let m = get(&e, "/manifest.webmanifest").await.json();
    assert_eq!(m["id"], "/");
    assert!(m["categories"].is_array() && m["orientation"] == "any");
    let maskable: Vec<&str> = m["icons"].as_array().unwrap().iter().filter(|i| i["purpose"] == "maskable").map(|i| i["src"].as_str().unwrap()).collect();
    assert_eq!(maskable.len(), 2);
    for src in maskable {
        assert_eq!(get(&e, src).await.status, 200, "{src}");
    }
}

/// Dicționarul ro→en (web/js/i18n-en.js): perechi cheie/valoare complete, iar valorile nu cer mai multe fragmente decât prinde cheia.
#[test]
fn english_dictionary_is_well_formed() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/js/i18n-en.js")).unwrap();
    let body = &src[src.find('{').unwrap()..];
    let (mut toks, mut cur, mut in_str, mut esc) = (vec![], String::new(), false, false);
    for line in body.lines().skip(1) {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if in_str {
                if esc { cur.push(c); esc = false } else if c == '\\' { esc = true; cur.push(c) } else if c == '\'' { toks.push(std::mem::take(&mut cur)); in_str = false } else { cur.push(c) }
            } else if c == '\'' {
                in_str = true;
            } else if c == '/' && chars.peek() == Some(&'/') {
                break; // comentariu
            }
        }
        assert!(!in_str, "șir neînchis pe linia: {line}");
    }
    assert!(toks.len() % 2 == 0 && toks.len() > 400, "{} șiruri", toks.len());
    let mut seen = std::collections::HashSet::new();
    for kv in toks.chunks(2) {
        let (k, v) = (&kv[0], &kv[1]);
        let slots = k.matches("{}").count();
        let used = (1..=9).filter(|i| v.contains(&format!("{{{i}}}"))).count();
        assert_eq!(slots, used, "{k:?} -> {v:?}: {slots} fragmente în cheie, {used} în valoare");
        assert!(!v.trim().is_empty(), "{k:?}: traducere goală");
        seen.insert(k.clone());
    }
    assert!(seen.len() > 400);
}

#[tokio::test]
async fn places_endpoint_and_filter_validation() {
    let e = env();
    common::index_all(&e);
    let p = get(&e, "/api/places").await;
    assert_eq!(p.status, 200);
    assert_eq!(p.json()["countries"], json!([]));
    assert_eq!(p.json()["fara_loc"], 3); // pozele de test nu au GPS
    assert_eq!(get(&e, "/api/photos?country=ro%25").await.status, 400);
    assert_eq!(get(&e, "/api/photos?country=RO").await.json()["total"], 0);
    assert_eq!(get(&e, "/api/photos?place=RO%7CBucharest").await.json()["total"], 0);
}

#[tokio::test]
async fn profile_name_and_password_for_any_role() {
    let e = env_with(|c| c.lan_access = true);
    add_user(&e, "maria", "parola-maria-12", "viewer");
    let tok = cookie(&login_as(&e, LAN, "maria", "parola-maria-12").await);
    let h = |extra: Vec<(&'static str, &'static str)>| {
        let mut v = vec![("cookie", tok.as_str()), ("x-pfh", "1")];
        v.extend(extra);
        v
    };

    // local = fără cont; clientul din rețea cu cont personal = profil
    assert_eq!(get(&e, "/api/me").await.json()["local"], true);
    let me = call(&e.app, "GET", "/api/me", LAN, &h(vec![]), None).await.json();
    assert_eq!((me["username"].as_str(), me["role"].as_str(), me["first_name"].as_str()), (Some("maria"), Some("viewer"), Some("")));

    // un viewer își poate edita numele (dar tot nu poate modifica biblioteca)
    let r = call(&e.app, "PATCH", "/api/me", LAN, &h(vec![]), Some(json!({"first_name": " Maria ", "last_name": "Pop"}))).await;
    assert_eq!((r.status, r.json()["first_name"].as_str()), (200, Some("Maria")));
    assert_eq!(call(&e.app, "GET", "/api/me", LAN, &h(vec![]), None).await.json()["last_name"], "Pop");
    assert_eq!(call(&e.app, "PATCH", "/api/me", LAN, &h(vec![]), Some(json!({"first_name": "x".repeat(41), "last_name": ""}))).await.status, 400);
    assert_eq!(call(&e.app, "POST", "/api/scan", LAN, &h(vec![]), None).await.status, 403);
    assert_eq!(call(&e.app, "GET", "/api/skipped", LAN, &h(vec![]), None).await.status, 403, "lista fișierelor sărite e doar pentru administrator");
    assert_eq!(call(&e.app, "POST", "/api/skipped/retry", LAN, &h(vec![]), None).await.status, 403);
    assert_eq!(patch(&e, "/api/me", json!({"first_name": "a", "last_name": "b"})).await.status, 400); // gazda nu are profil
    assert_eq!(get(&e, "/api/users").await.json()["users"][0]["first_name"], "Maria"); // adminul vede numele

    // parola: curentă greșită, nouă prea scurtă, apoi corectă
    let pw = |cur: &str, new: &str| {
        let (app, hs, body) = (e.app.clone(), h(vec![]), json!({"current": cur, "new": new}));
        async move { call(&app, "POST", "/api/me/password", LAN, &hs, Some(body)).await }
    };
    assert_eq!(pw("gresita-123456", "parola-noua-123").await.status, 403);
    assert_eq!(pw("parola-maria-12", "scurta").await.status, 400);
    assert_eq!(pw("parola-maria-12", "parola-noua-123").await.status, 200);
    assert_eq!(call(&e.app, "GET", "/api/me", LAN, &h(vec![]), None).await.status, 200, "sesiunea curentă rămâne");
    assert_eq!(call(&e.app, "POST", "/api/logout", LAN, &h(vec![]), None).await.status, 200);
    assert_eq!(login_as(&e, LAN, "maria", "parola-maria-12").await.status, 401, "parola veche nu mai merge");
    assert_eq!(login_as(&e, LAN, "maria", "parola-noua-123").await.status, 200);
}

#[tokio::test]
async fn wrong_current_password_is_rate_limited() {
    let e = env_with(|c| c.lan_access = true);
    add_user(&e, "dan", "parola-dan-1234", "editor");
    let tok = cookie(&login_as(&e, LAN, "dan", "parola-dan-1234").await);
    let mut last = 0;
    for _ in 0..6 {
        last = call(&e.app, "POST", "/api/me/password", LAN, &[("cookie", &tok), ("x-pfh", "1")], Some(json!({"current": "gresita", "new": "parola-noua-123"}))).await.status;
    }
    assert_eq!(last, 429);
}

#[tokio::test]
async fn profile_block_and_theme_live_in_the_navigation_panel() {
    let e = env();
    let html = String::from_utf8_lossy(&get(&e, "/").await.body).into_owned();
    assert!(html.contains("id=\"navUser\"") && html.contains("id=\"prof\"") && html.contains("/static/js/profile.js"));
    assert!(!html.contains("btnTheme"), "tema s-a mutat în profil");
}

#[tokio::test]
async fn viewer_preloads_neighbours_and_original_is_served_with_length() {
    let e = env();
    index_all(&e);
    let js = String::from_utf8_lossy(&get(&e, "/static/js/viewer.js").await.body).into_owned();
    assert!(js.contains("function lbWarm") && js.contains("lbAhead()"), "preîncărcarea vecinilor lipsește");
    let id = get(&e, "/api/photos").await.json()["items"][0]["id"].as_i64().unwrap();
    let r = get(&e, &format!("/api/image/{id}")).await;
    assert_eq!(r.status, 200);
    assert!(!r.body.is_empty());
}

#[tokio::test]
async fn manual_tags_and_romanian_words_are_part_of_the_search() {
    let e = env();
    index_all(&e);
    let ids: std::collections::HashMap<String, i64> =
        get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|c| (c["name"].as_str().unwrap().to_string(), c["id"].as_i64().unwrap())).collect();
    let (red, blue) = (ids["rosu"], ids["albastru"]);
    let first = |j: Value| j["results"][0]["name"].as_str().map(String::from);
    // fără etichetă: „cal” e un cuvânt oarecare pentru embedderul de test (axa albastră)
    assert_eq!(first(get(&e, "/api/search?q=cal").await.json()), Some("albastru".into()));
    // etichetă manuală „cal” pe poza roșie → apare prima, deși vectorial nu are legătură
    assert_eq!(post(&e, &format!("/api/photo/{red}/tags"), Some(json!({"tag": "Cal"}))).await.status, 200);
    let r = get(&e, "/api/search?q=cal").await.json();
    assert_eq!(first(r.clone()), Some("rosu".into()));
    assert!(r["results"][0].get("score").is_none(), "o potrivire pe etichetă nu are scor de similaritate");
    assert_eq!(r["results"].as_array().unwrap().len(), 3, "restul vin din căutarea vectorială, fără duplicate");
    // același rezultat cu majuscule și în frază (cuvânt întreg)
    for q in ["CAL", "un cal frumos", "cal pe câmp"] {
        assert_eq!(first(get(&e, &format!("/api/search?q={}", q.replace(' ', "%20"))).await.json()), Some("rosu".into()), "{q}");
    }
    // diacritice: eticheta „pisică” se găsește și cu „pisica”
    assert_eq!(post(&e, &format!("/api/photo/{blue}/tags"), Some(json!({"tag": "pisică"}))).await.status, 200);
    assert_eq!(first(get(&e, "/api/search?q=pisica").await.json()), Some("albastru".into()));
    // filtrele se respectă: cu `kind=video` poza (imagine) etichetată nu mai e întoarsă
    let r = get(&e, "/api/search?q=cal&kind=video").await.json();
    assert!(r["results"].as_array().unwrap().iter().all(|c| c["name"] != "rosu"), "{r}");
    // o etichetă care nu e în interogare nu influențează
    assert_ne!(first(get(&e, "/api/search?q=green").await.json()), Some("rosu".into()));
}

#[tokio::test]
async fn image_search_route_is_gone() {
    let e = env();
    let html = String::from_utf8_lossy(&get(&e, "/").await.body).into_owned();
    assert!(!html.contains("btnImgSearch") && !html.contains("imgFile"));
    let r = call_raw(&e.app, "POST", "/api/search/image", &[("content-type", "multipart/form-data; boundary=X")], b"--X--\r\n".to_vec()).await;
    assert!(matches!(r.status, 404 | 405 | 501), "ruta nu mai există: {}", r.status);
}

#[tokio::test]
async fn language_and_theme_are_saved_per_account() {
    let e = env_with(|c| c.lan_access = true);
    add_user(&e, "maria", "parola-maria-12", "viewer");
    let tok = cookie(&login_as(&e, LAN, "maria", "parola-maria-12").await);
    let h = [("cookie", tok.as_str()), ("x-pfh", "1")];
    let me = call(&e.app, "GET", "/api/me", LAN, &h, None).await.json();
    assert_eq!(me["prefs"], json!({}));
    // un viewer își poate salva limba și tema; valorile se îmbină, nu se înlocuiesc
    assert_eq!(call(&e.app, "PATCH", "/api/me/prefs", LAN, &h, Some(json!({"lang": "en"}))).await.status, 200);
    let r = call(&e.app, "PATCH", "/api/me/prefs", LAN, &h, Some(json!({"theme": "light"}))).await.json();
    assert_eq!(r["prefs"], json!({"lang": "en", "theme": "light"}));
    assert_eq!(call(&e.app, "GET", "/api/me", LAN, &h, None).await.json()["prefs"], json!({"lang": "en", "theme": "light"}));
    // valori necunoscute respinse; gazda nu are cont
    assert_eq!(call(&e.app, "PATCH", "/api/me/prefs", LAN, &h, Some(json!({"lang": "fr"}))).await.status, 400);
    assert_eq!(call(&e.app, "PATCH", "/api/me/prefs", LAN, &h, Some(json!({"theme": "neon"}))).await.status, 400);
    assert_eq!(patch(&e, "/api/me/prefs", json!({"lang": "ro"})).await.status, 400);
    // preferințele rămân după delogare și relogare
    call(&e.app, "POST", "/api/logout", LAN, &h, None).await;
    let tok2 = cookie(&login_as(&e, LAN, "maria", "parola-maria-12").await);
    assert_eq!(call(&e.app, "GET", "/api/me", LAN, &[("cookie", tok2.as_str())], None).await.json()["prefs"]["lang"], "en");
    // interfața: limba nu mai e un buton în antet, ci în profil
    let html = String::from_utf8_lossy(&get(&e, "/").await.body).into_owned();
    assert!(!html.contains("btnLang") && html.contains("id=\"langSeg\""));
}

#[tokio::test]
async fn people_are_for_admin_and_editor_and_filter_the_gallery() {
    use pfh::store::faces::NewFace;
    let e = env_with(|c| c.lan_access = true);
    index_all(&e);
    let ids: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|c| c["id"].as_i64().unwrap()).collect();
    // trei fețe ale aceleiași persoane (pe prima poză, de trei ori nu: câte una în fiecare poză) + una a alteia
    let (mut a, mut b) = (vec![0.0f32; 128], vec![0.0f32; 128]);
    (a[0], b[1]) = (1.0, 1.0);
    let mut idx = e.state.store.load_people().unwrap();
    for (photo, v) in [(ids[0], &a), (ids[1], &a), (ids[2], &a), (ids[2], &b)] {
        e.state.store.add_faces(photo, &[NewFace { x: 0.1, y: 0.1, w: 0.3, h: 0.3, score: 0.9, vec: v.clone() }], &mut idx).unwrap();
    }
    add_user(&e, "edi", "parola-editor-12", "editor");
    add_user(&e, "vio", "parola-viewer-12", "viewer");
    let (ed, vi) = (cookie(&login_as(&e, "192.168.1.9:50000", "edi", "parola-editor-12").await), cookie(&login_as(&e, "192.168.1.10:50000", "vio", "parola-viewer-12").await));
    let lan = |tok: &str, m: &'static str, uri: String, body: Option<Value>| {
        let (app, tok) = (e.app.clone(), tok.to_string());
        async move { call(&app, m, &uri, LAN, &[("cookie", &tok), ("x-pfh", "1")], body).await }
    };

    // gazda (admin): lista cu numărul de poze; persoana cu o singură față și fără nume nu se arată
    let r = get(&e, "/api/people").await.json();
    assert_eq!((r["enabled"].as_bool(), r["faces"].as_i64(), r["people"].as_array().unwrap().len()), (Some(false), Some(4), 1));
    let pid = r["people"][0]["id"].as_i64().unwrap();
    assert_eq!(r["people"][0]["count"], 3);

    // vizitatorul poate CITI persoanele și arborele (lista, graful, locațiile, decupajul feței, filtrul), nu și restul
    assert_eq!(lan(&vi, "GET", "/api/people".into(), None).await.status, 200);
    assert_eq!(lan(&vi, "GET", "/api/people/graph".into(), None).await.status, 200);
    assert_eq!(lan(&vi, "GET", format!("/api/people/{pid}/places"), None).await.status, 200);
    assert_eq!(lan(&vi, "GET", format!("/api/photos?person={pid}"), None).await.status, 200);
    assert_ne!(lan(&vi, "GET", "/api/face/1".into(), None).await.status, 403);
    assert_eq!(lan(&vi, "GET", "/api/photos".into(), None).await.status, 200);
    // ...dar nu exportul GEDCOM, datele faciale, chenarele din poze, alegerea avatarului și nicio scriere
    assert_eq!(lan(&vi, "GET", "/api/people/gedcom".into(), None).await.status, 403);
    assert_eq!(lan(&vi, "POST", "/api/people/gedcom".into(), Some(json!({}))).await.status, 403);
    assert_eq!(lan(&vi, "GET", format!("/api/people/{pid}/faces"), None).await.status, 403);
    assert_eq!(lan(&vi, "GET", "/api/photo/1/faces".into(), None).await.status, 403);
    assert_eq!(lan(&vi, "POST", "/api/faces/clear".into(), None).await.status, 403);
    assert_eq!(lan(&vi, "PATCH", format!("/api/people/{pid}"), Some(json!({"name": "X"}))).await.status, 403);
    assert_eq!(lan(&vi, "DELETE", format!("/api/people/{pid}"), None).await.status, 403);
    assert_eq!(lan(&vi, "POST", format!("/api/people/{pid}/relations"), Some(json!({}))).await.status, 403);
    assert_eq!(lan(&vi, "POST", "/api/people".into(), Some(json!({"name": "X"}))).await.status, 403);

    // editorul vede și poate numi / uni, dar nu poate șterge datele sau porni funcția
    assert_eq!(lan(&ed, "GET", "/api/people".into(), None).await.status, 200);
    assert_eq!(lan(&ed, "PATCH", format!("/api/people/{pid}"), Some(json!({"name": "Ana"}))).await.status, 200);
    assert_eq!(lan(&ed, "POST", "/api/faces/clear".into(), None).await.status, 403);
    assert_eq!(lan(&ed, "POST", "/api/settings".into(), Some(json!({"faces": true}))).await.status, 403);
    assert_eq!(get(&e, "/api/people").await.json()["people"][0]["name"], "Ana");

    // căutarea după nume: editorul primește exact pozele persoanei (fără zgomot vectorial)
    let found = |j: Value| -> Vec<i64> { let mut v: Vec<i64> = j["results"].as_array().unwrap().iter().map(|c| c["id"].as_i64().unwrap()).collect(); v.sort(); v };
    let mut want = vec![ids[0], ids[1], ids[2]];
    want.sort();
    assert_eq!(found(lan(&ed, "GET", "/api/search?q=ana".into(), None).await.json()), want);

    // filtrul `person`: pozele în care apare, combinabil cu alte filtre
    let r = lan(&ed, "GET", format!("/api/photos?person={pid}"), None).await.json();
    assert_eq!(r["total"], 3);
    assert_eq!(get(&e, &format!("/api/photos?person={pid}&kind=video")).await.json()["total"], 0);
    assert_eq!(get(&e, "/api/photos?person=99999").await.json()["total"], 0);

    // decupajul: 404 cât timp fișierul nu există; apoi se servește, fără cache partajat
    assert_eq!(get(&e, "/api/face/1").await.status, 404);
    std::fs::create_dir_all(e.state.cfg.data_dir.join("faces")).unwrap();
    std::fs::write(e.state.store.face_file(1), b"\xff\xd8jpg").unwrap();
    let r = get(&e, "/api/face/1").await;
    assert_eq!((r.status, r.headers["cache-control"].to_str().unwrap()), (200, "private, no-cache"));

    // pornirea funcției fără modele e refuzată cu un mesaj; cu modele merge
    let r = post(&e, "/api/settings", Some(json!({"faces": true}))).await;
    assert_eq!(r.status, if pfh::faces::available(&e.state.cfg) { 200 } else { 400 });

    // unire și ștergere completă (doar admin)
    let other = idx.ids[1];
    assert_eq!(post(&e, "/api/people/merge", Some(json!({"from": other, "into": pid}))).await.status, 200);
    assert_eq!(post(&e, "/api/people/merge", Some(json!({"from": pid, "into": pid}))).await.status, 400);
    assert_eq!(post(&e, "/api/faces/clear", None).await.status, 200);
    let r = get(&e, "/api/people").await.json();
    // fețele dispar; persoana cu nume („Ana”) rămâne, fără decupaj și fără poze (fișa nu e dată facială)
    assert_eq!((r["faces"].as_i64(), r["people"].as_array().unwrap().len(), r["people"][0]["count"].as_i64(), r["people"][0]["face"].is_null()), (Some(0), 1, Some(0), true));
    assert_eq!(get(&e, "/api/face/1").await.status, 404, "decupajele se șterg odată cu datele");
}

#[tokio::test]
async fn people_ui_and_clearing_on_reset() {
    let e = env();
    let html = String::from_utf8_lossy(&get(&e, "/").await.body).into_owned();
    // persoanele au un panou propriu (vizualizare în zona principală); în navigare nu mai e secțiune, doar butonul din „Bibliotecă”
    assert!(html.contains("id=\"peopleView\"") && !html.contains("navPeopleBox") && !html.contains("id=\"ppl\"") && html.contains("/static/js/people.js") && html.contains("id=\"setFaces\""));
    assert_eq!(get(&e, "/static/js/people.js").await.status, 200);
    // fișa persoanei și arborele genealogic: fereastra, scripturile și butoanele din „Persoane”
    assert!(html.contains("id=\"pprof\"") && html.contains("id=\"tree\"") && html.contains("/static/js/family.js") && html.contains("/static/js/tree.js"));
    assert_eq!((get(&e, "/static/js/family.js").await.status, get(&e, "/static/js/tree.js").await.status), (200, 200));
    // „Resetează indexul” șterge fețele (derivate din index), nu persoanele cu nume
    index_all(&e);
    let id = get(&e, "/api/photos").await.json()["items"][0]["id"].as_i64().unwrap();
    let mut idx = e.state.store.load_people().unwrap();
    let f = pfh::store::faces::NewFace { x: 0.0, y: 0.0, w: 0.5, h: 0.5, score: 0.9, vec: pfh::faces::unit(vec![1.0; 128]) };
    e.state.store.add_faces(id, &[f], &mut idx).unwrap();
    e.state.store.rename_person(idx.ids[0], "Ion").unwrap();
    assert_eq!(post(&e, "/api/reset", None).await.status, 200);
    let r = get(&e, "/api/people").await.json();
    assert_eq!((r["faces"].as_i64(), r["scanned"].as_i64()), (Some(0), Some(0)));
    assert_eq!(e.state.store.load_people().unwrap().ids.len(), 1, "persoana cu nume rămâne pentru reanalizare");
}

#[tokio::test]
async fn scan_runs_the_faces_phase_when_enabled_and_models_exist() {
    let e = env();
    if !pfh::faces::available(&e.state.cfg) {
        return; // modelele de fețe sunt opționale
    }
    if pfh::embed::find_ort_dll().is_err() {
        return; // binarul de test compilat dintr-o altă clonă nu vede runtime/: setează ORT_DYLIB_PATH ca testul să ruleze
    }
    assert_eq!(post(&e, "/api/settings", Some(json!({"faces": true}))).await.status, 200);
    assert_eq!(post(&e, "/api/scan", None).await.json(), json!({"started": true, "job": "scan"}));
    for _ in 0..600 {
        if !get(&e, "/api/status").await.json()["scan"]["running"].as_bool().unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let s = get(&e, "/api/status").await.json();
    assert_eq!((s["indexed"].as_i64(), s["scan"]["phase"].as_str(), s["scan"]["faces_total"].as_i64(), s["scan"]["faces_done"].as_i64()), (Some(3), Some("done"), Some(3), Some(3)));
    let r = get(&e, "/api/people").await.json();
    assert_eq!((r["scanned"].as_i64(), r["pending"].as_i64(), r["faces"].as_i64()), (Some(3), Some(0), Some(0)), "pozele de test (culori uniforme) n-au fețe");
}

#[tokio::test]
async fn photo_faces_carry_the_person_name_and_stay_hidden_from_viewers() {
    use pfh::store::faces::NewFace;
    let e = env_with(|c| c.lan_access = true);
    index_all(&e);
    let id = get(&e, "/api/photos").await.json()["items"][0]["id"].as_i64().unwrap();
    let mut idx = e.state.store.load_people().unwrap();
    e.state.store.add_faces(id, &[NewFace { x: 0.25, y: 0.5, w: 0.25, h: 0.125, score: 0.9, vec: pfh::faces::unit(vec![1.0; 128]) }], &mut idx).unwrap();
    e.state.store.rename_person(idx.ids[0], "Ana").unwrap();
    let f = get(&e, &format!("/api/photo/{id}/faces")).await.json();
    assert_eq!((f["faces"][0]["name"].as_str(), f["faces"][0]["x"].as_f64(), f["faces"][0]["person_id"].as_i64()), (Some("Ana"), Some(0.25), Some(idx.ids[0])));
    assert_eq!(get(&e, "/api/photo/9999/faces").await.json()["faces"].as_array().unwrap().len(), 0);
    add_user(&e, "vio", "parola-viewer-12", "viewer");
    let vi = cookie(&login_as(&e, "192.168.1.10:50000", "vio", "parola-viewer-12").await);
    let r = call(&e.app, "GET", &format!("/api/photo/{id}/faces"), LAN, &[("cookie", &vi)], None).await;
    assert_eq!(r.status, 403, "chenarele fețelor sunt date biometrice");
    assert_eq!(call(&e.app, "GET", &format!("/api/photo/{id}"), LAN, &[("cookie", &vi)], None).await.status, 200);
    let js = String::from_utf8_lossy(&get(&e, "/static/js/viewer.js").await.body).into_owned();
    assert!(js.contains("lbFacesLoad") && get(&e, "/").await.status == 200);
}

#[tokio::test]
async fn family_tree_api_roles_relations_and_errors() {
    let e = env_with(|c| c.lan_access = true);
    add_user(&e, "edi", "parola-editor-12", "editor");
    add_user(&e, "vio", "parola-viewer-12", "viewer");
    let (ed, vi) = (cookie(&login_as(&e, "192.168.1.9:50000", "edi", "parola-editor-12").await), cookie(&login_as(&e, "192.168.1.10:50000", "vio", "parola-viewer-12").await));
    let lan = |tok: &str, m: &'static str, uri: String, body: Option<Value>| {
        let (app, tok) = (e.app.clone(), tok.to_string());
        async move { call(&app, m, &uri, LAN, &[("cookie", &tok), ("x-pfh", "1")], body).await }
    };

    // vizitatorul poate doar citi arborele (graful, locațiile); nu schimbă nimic și nu exportă GEDCOM
    for (m, uri) in [("POST", "/api/people"), ("POST", "/api/people/1/relations"), ("POST", "/api/faces/1/assign"), ("DELETE", "/api/people/1"), ("GET", "/api/people/gedcom"), ("POST", "/api/people/gedcom")] {
        assert_eq!(lan(&vi, m, uri.into(), Some(json!({}))).await.status, 403, "{m} {uri}");
    }
    assert_eq!(lan(&vi, "GET", "/api/people/graph".into(), None).await.status, 200);
    assert_eq!(lan(&vi, "GET", "/api/people/1/places".into(), None).await.status, 200);
    assert_eq!(lan(&vi, "GET", "/api/people/gedcom".into(), None).await.status, 403);

    // editorul creează și leagă persoane; fișa se validează
    let mk = |name: &'static str, birth: &'static str| {
        let ed = ed.clone();
        let lan = &lan;
        async move { lan(&ed, "POST", "/api/people".into(), Some(json!({"first_name": name, "last_name": "Popescu", "birth": birth, "sex": "m"}))).await }
    };
    let (bunic, tata, eu) = (mk("Bunic", "1920").await, mk("Tata", "1950").await, mk("Eu", "1980").await);
    assert_eq!(bunic.status, 200);
    let id = |r: &Resp| r.json()["id"].as_i64().unwrap();
    let (b, t, u) = (id(&bunic), id(&tata), id(&eu));
    assert_eq!(lan(&ed, "POST", "/api/people".into(), Some(json!({"birth": "1950"}))).await.status, 400, "fără nume");
    assert_eq!(lan(&ed, "POST", "/api/people".into(), Some(json!({"name": "X", "birth": "1950-02-30"}))).await.status, 400, "dată falsă");

    let rel = |who: i64, kind: &'static str, other: i64| lan(&ed, "POST", format!("/api/people/{who}/relations"), Some(json!({"type": kind, "other": other})));
    assert_eq!(rel(t, "parent", b).await.status, 200);
    assert_eq!(rel(b, "child", t).await.status, 200, "aceeași relație văzută din cealaltă parte");
    assert_eq!(rel(u, "parent", t).await.status, 200);
    assert_eq!(rel(b, "parent", u).await.status, 400, "ciclu: nepotul nu poate fi părintele bunicului");
    assert_eq!(rel(u, "weird", t).await.status, 400);
    let r = lan(&ed, "POST", format!("/api/people/{t}/relations"), Some(json!({"type": "partner", "other": u, "how": "partner", "start": "2001-05"}))).await;
    assert_eq!(r.status, 200);

    let g = lan(&ed, "GET", "/api/people/graph".into(), None).await.json();
    assert_eq!((g["people"].as_array().unwrap().len(), g["parents"].as_array().unwrap().len(), g["partners"].as_array().unwrap().len()), (3, 2, 1));
    assert_eq!(g["people"][0]["name"], "Bunic Popescu");
    assert_eq!(g["people"][0]["face"], Value::Null);

    // fotografia de profil: editorul vede fețele persoanei și poate reveni la alegerea automată; o față străină e refuzată; viewerul nu are acces
    let pf = lan(&ed, "GET", format!("/api/people/{t}/faces"), None).await;
    assert_eq!((pf.status, pf.json()["faces"].as_array().map(|c| c.len()), pf.json()["current"].is_null()), (200, Some(0), true));
    assert_eq!(lan(&ed, "POST", format!("/api/people/{t}/avatar"), Some(json!({}))).await.status, 200);
    assert_eq!(lan(&ed, "POST", format!("/api/people/{t}/avatar"), Some(json!({"face": 12345}))).await.status, 400);
    assert_eq!(lan(&vi, "GET", format!("/api/people/{t}/faces"), None).await.status, 403);
    assert_eq!(lan(&vi, "POST", format!("/api/people/{t}/avatar"), Some(json!({}))).await.status, 403);

    // locațiile persoanei: editorul le citește (persoană creată manual: fără poze, deci gol), id inexistent = gol
    let pl = lan(&ed, "GET", format!("/api/people/{t}/places"), None).await;
    assert_eq!((pl.status, pl.json()["total"].as_i64(), pl.json()["countries"].as_array().map(|c| c.len())), (200, Some(0), Some(0)));
    assert_eq!(lan(&ed, "GET", "/api/people/99999/places".into(), None).await.json()["total"], 0);

    // avertismente la date contradictorii, fără blocare
    let w = lan(&ed, "PATCH", format!("/api/people/{b}"), Some(json!({"birth": "1990"}))).await.json();
    assert_eq!(w["ok"], true);
    let w = lan(&ed, "PATCH", format!("/api/people/{b}"), Some(json!({"death": "1980"}))).await.json();
    assert_eq!(w["warnings"].as_array().unwrap().len(), 1);

    // ștergerea persoanei și importul sunt doar pentru admin
    assert_eq!(lan(&ed, "DELETE", format!("/api/people/{u}"), None).await.status, 403);
    assert_eq!(lan(&ed, "POST", format!("/api/people/{t}/relations/remove"), Some(json!({"type": "parent", "other": b}))).await.status, 200);
    assert_eq!(lan(&ed, "POST", format!("/api/people/{t}/relations/remove"), Some(json!({"type": "parent", "other": b}))).await.status, 400, "relația nu mai există");
    assert_eq!(delete(&e, &format!("/api/people/{u}")).await.status, 200);
    let g = get(&e, "/api/people/graph").await.json();
    assert_eq!((g["people"].as_array().unwrap().len(), g["parents"].as_array().unwrap().len(), g["partners"].as_array().unwrap().len()), (2, 0, 0));
    assert_eq!(delete(&e, &format!("/api/people/{u}")).await.status, 400);

    assert_eq!(lan(&ed, "POST", "/api/faces/99999/assign".into(), Some(json!({}))).await.status, 400, "față inexistentă");
    // GEDCOM: editorul exportă, doar adminul importă (persoane noi, cu aceleași relații)
    let ged = lan(&ed, "GET", "/api/people/gedcom".into(), None).await;
    assert_eq!(ged.status, 200);
    let text = String::from_utf8(ged.body.clone()).unwrap();
    assert!(text.starts_with("0 HEAD") && text.contains("Bunic /Popescu/") && text.contains("Tata"));
    assert_eq!(lan(&ed, "POST", "/api/people/gedcom".into(), Some(json!({}))).await.status, 403);
    let r = call_raw(&e.app, "POST", "/api/people/gedcom", &[("content-type", "text/plain")], ged.body).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!((r.json()["people"].as_i64(), r.json()["relations"].as_i64()), (Some(2), Some(0)));
    assert_eq!(get(&e, "/api/people/graph").await.json()["people"].as_array().unwrap().len(), 4);
    assert_eq!(call_raw(&e.app, "POST", "/api/people/gedcom", &[], b"nu e gedcom".to_vec()).await.status, 400);
}

/// Contrastul WCAG 2.2 al perechilor text/fundal din tokenii `web/css/app.css`, în ambele teme: ≥ 4,5:1 pentru text.
#[test]
fn theme_tokens_meet_wcag_text_contrast() {
    let css = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/css/app.css")).unwrap();
    let block = |start: &str| -> std::collections::HashMap<String, String> {
        let from = css.find(start).unwrap_or_else(|| panic!("lipsește {start}"));
        let body = &css[from..from + css[from..].find('}').unwrap()];
        let re = regex::Regex::new(r"--([a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\b").unwrap();
        re.captures_iter(body).map(|c| (c[1].to_string(), c[2].to_lowercase())).collect()
    };
    let dark = block(":root { color-scheme:dark;");
    let mut light = dark.clone();
    light.extend(block("[data-theme=light] {"));
    let lum = |hex: &str| -> f64 {
        let c = |i: usize| {
            let v = u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * c(1) + 0.7152 * c(3) + 0.0722 * c(5)
    };
    let ratio = |a: &str, b: &str| {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    };
    let pairs = [
        ("fg", "bg"), ("fg", "card"), ("mut", "card"), ("mut", "bg"), ("mut", "card2"), ("dim", "card"), ("dim", "card2"), ("dim", "bg"),
        ("acc2", "card"), ("acc2", "bg"), ("ok", "card"), ("warn", "card"), ("bad", "card"), ("ok", "bg"), ("warn", "bg"), ("bad", "bg"),
    ];
    let mut bad = vec![];
    for (name, t) in [("dark", &dark), ("light", &light)] {
        for (a, b) in pairs {
            let r = ratio(&t[a], &t[b]);
            if r < 4.5 {
                bad.push(format!("{name}: --{a} pe --{b} = {r:.2}"));
            }
        }
        let r = ratio("#ffffff", &t["acc-btn"]);
        if r < 4.5 {
            bad.push(format!("{name}: alb pe --acc-btn = {r:.2}"));
        }
        // WCAG 1.4.11: marginea câmpurilor (componente de interfață) ≥ 3:1 față de fundalul pe care stau
        for b in ["bg", "card", "card2"] {
            let r = ratio(&t["field-line"], &t[b]);
            if r < 3.0 {
                bad.push(format!("{name}: --field-line pe --{b} = {r:.2} (< 3:1)"));
            }
        }
    }
    assert!(bad.is_empty(), "contrast sub 4,5:1:\n{}", bad.join("\n"));
}

/// Fiecare placeholder de iconiță din `core.js` (`['icX1','x',20]`…) trebuie să existe în `index.html`: unul lipsă oprește tot scriptul la încărcare.
#[test]
fn every_icon_placeholder_in_core_js_exists_in_the_page() {
    let root = env!("CARGO_MANIFEST_DIR");
    let js = std::fs::read_to_string(format!("{root}/web/js/core.js")).unwrap();
    let html = std::fs::read_to_string(format!("{root}/web/index.html")).unwrap();
    let re = regex::Regex::new(r"\['(ic[A-Za-z0-9]+)',\s*'[a-zA-Z0-9]+'").unwrap();
    let ids: Vec<&str> = re.captures_iter(&js).map(|c| c.get(1).unwrap().as_str()).collect();
    assert!(ids.len() > 20, "{} iconițe găsite", ids.len());
    let missing: Vec<&&str> = ids.iter().filter(|i| !html.contains(&format!("id=\"{i}\""))).collect();
    assert!(missing.is_empty(), "lipsesc din index.html: {missing:?}");
}

#[tokio::test]
async fn static_files_have_etag_gzip_and_304() {
    use std::io::Read;
    let e = env();
    let plain = get(&e, "/static/js/core.js").await;
    assert_eq!(plain.status, 200);
    assert!(plain.headers.get("content-encoding").is_none());
    let etag = plain.headers["etag"].to_str().unwrap().to_string();

    let gz = call(&e.app, "GET", "/static/js/core.js", LOCAL, &[("accept-encoding", "gzip, br")], None).await;
    assert_eq!((gz.status, gz.headers["content-encoding"].to_str().unwrap()), (200, "gzip"));
    assert_eq!(gz.headers["vary"], "accept-encoding");
    assert!(gz.body.len() < plain.body.len());
    let mut back = Vec::new();
    flate2::read::GzDecoder::new(&gz.body[..]).read_to_end(&mut back).unwrap();
    assert_eq!(back, plain.body, "gzip se decodează la octeții originali");

    // același ETag => 304 fără corp; ETag-ul variantei gzip diferă de cel simplu
    let again = call(&e.app, "GET", "/static/js/core.js", LOCAL, &[("if-none-match", &etag)], None).await;
    assert_eq!((again.status, again.body.len()), (304, 0));
    assert_ne!(gz.headers["etag"].to_str().unwrap(), etag);
    let stale = call(&e.app, "GET", "/static/js/core.js", LOCAL, &[("if-none-match", "\"altceva\"")], None).await;
    assert_eq!(stale.status, 200);

    // imaginile nu se comprimă
    let png = call(&e.app, "GET", "/static/logo.png", LOCAL, &[("accept-encoding", "gzip")], None).await;
    assert!(png.headers.get("content-encoding").is_none());
}

#[tokio::test]
async fn historical_events_for_the_family_timeline_are_served_and_well_formed() {
    let e = env();
    let r = get(&e, "/static/data/events.json").await;
    assert_eq!(r.status, 200);
    let v: Value = serde_json::from_slice(&r.body).expect("events.json e JSON valid");
    let ev = v["events"].as_array().expect("events");
    assert!(ev.len() >= 50, "prea puține repere: {}", ev.len());
    let mut prev = 0;
    for x in ev {
        let y = x["y"].as_i64().expect("an");
        assert!((1800..=2100).contains(&y) && y >= prev, "an în afara intervalului sau nesortat: {x}");
        prev = y;
        assert!((1..=3).contains(&x["w"].as_i64().unwrap_or(0)), "importanță lipsă: {x}");
        assert!(x["m"].as_i64().is_none_or(|m| (1..=12).contains(&m)), "lună invalidă: {x}");
        assert!(x["end"].as_i64().is_none_or(|t| t >= y), "sfârșit înaintea începutului: {x}");
        for k in ["ro", "en"] {
            assert!(x[k].as_str().is_some_and(|s| !s.trim().is_empty()), "eticheta {k} lipsă: {x}");
        }
    }
    // repere românești de bază
    let en: Vec<&str> = ev.iter().filter_map(|x| x["en"].as_str()).collect();
    for need in ["Great Union of Romania", "World War II", "Romanian Revolution"] {
        assert!(en.iter().any(|s| s.contains(need)), "lipsește {need}");
    }
}
