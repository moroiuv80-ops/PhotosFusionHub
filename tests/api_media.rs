//! API media (etapa 6): video cu Range, miniaturi de video, HEIC convertit pentru browser, EXIF în detalii.

mod common;

use common::*;
use std::path::Path;

fn sample(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn with_media() -> Option<Env> {
    if !pfh::video::available() {
        eprintln!("SKIP: ffmpeg indisponibil");
        return None;
    }
    let e = env();
    std::fs::copy(sample("clip.mp4"), e.root.join("clip.mp4")).unwrap();
    std::fs::copy(sample("sample.heic"), e.root.join("iphone.heic")).unwrap();
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.error.clone(), st.done, st.failed), (None, 5, 0), "{st:?}");
    Some(e)
}

async fn id_by_name(e: &Env, name: &str) -> i64 {
    let items = get(e, "/api/photos?limit=50&video=1").await.json()["items"].as_array().unwrap().clone();
    items.iter().find(|i| i["name"] == name).unwrap_or_else(|| panic!("nu găsesc {name}"))["id"].as_i64().unwrap()
}

#[tokio::test]
async fn video_served_with_range_requests() {
    let Some(e) = with_media() else { return };
    let id = id_by_name(&e, "clip").await;
    let file = std::fs::read(e.root.join("clip.mp4")).unwrap();

    let r = get(&e, &format!("/api/video/{id}")).await;
    assert_eq!((r.status, r.headers["content-type"].to_str().unwrap()), (200, "video/mp4"));
    assert_eq!(r.headers["accept-ranges"], "bytes");
    assert_eq!(r.body, file);

    // interval închis (cum cere browserul la derulare)
    let r = call(&e.app, "GET", &format!("/api/video/{id}"), LOCAL, &[("range", "bytes=0-99")], None).await;
    assert_eq!(r.status, 206);
    assert_eq!(r.headers["content-range"].to_str().unwrap(), format!("bytes 0-99/{}", file.len()));
    assert_eq!(r.body, &file[..100]);
    // interval deschis + sufix
    let start = file.len() - 1000;
    let r = call(&e.app, "GET", &format!("/api/video/{id}"), LOCAL, &[("range", &format!("bytes={start}-"))], None).await;
    assert_eq!((r.status, r.body.len()), (206, 1000));
    assert_eq!(r.body, &file[start..]);
    let r = call(&e.app, "GET", &format!("/api/video/{id}"), LOCAL, &[("range", "bytes=-50")], None).await;
    assert_eq!(r.body, &file[file.len() - 50..]);
    // în afara fișierului -> 416
    let r = call(&e.app, "GET", &format!("/api/video/{id}"), LOCAL, &[("range", &format!("bytes={}-", file.len() + 10))], None).await;
    assert_eq!(r.status, 416);
    assert_eq!(r.headers["content-range"].to_str().unwrap(), format!("bytes */{}", file.len()));
    // descărcare
    assert!(get(&e, &format!("/api/video/{id}?dl=1")).await.headers["content-disposition"].to_str().unwrap().contains("clip.mp4"));

    // un videoclip nu se servește ca imagine și invers
    assert_eq!(get(&e, &format!("/api/image/{id}")).await.status, 404);
    let img = id_by_name(&e, "rosu").await;
    assert_eq!(get(&e, &format!("/api/video/{img}")).await.status, 404);
    assert_eq!(get(&e, "/api/video/9999").await.status, 404);
}

#[tokio::test]
async fn video_thumbnail_regenerated_and_detail_has_media_rows() {
    let Some(e) = with_media() else { return };
    let id = id_by_name(&e, "clip").await;
    let key = e.state.store.get(id).unwrap().unwrap()["key"].as_str().unwrap().to_string();
    let t = get(&e, &format!("/api/thumb/{id}")).await;
    assert_eq!((t.status, &t.body[..2]), (200, &[0xFF, 0xD8][..]));
    // miniatura lipsă se regenerează din videoclip (ffmpeg)
    std::fs::remove_file(e.state.store.thumb_path(&key)).unwrap();
    let t = get(&e, &format!("/api/thumb/{id}")).await;
    assert_eq!((t.status, t.headers["content-type"].to_str().unwrap()), (200, "image/jpeg"));
    assert!(e.state.store.thumb_path(&key).is_file());

    let d = get(&e, &format!("/api/photo/{id}")).await.json();
    let rows: Vec<(String, String)> = d["exif"].as_array().unwrap().iter().map(|r| (r[0].as_str().unwrap().into(), r[1].as_str().unwrap().into())).collect();
    let find = |k: &str| rows.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()).unwrap_or_default();
    assert_eq!(find("Durată"), "0:03");
    assert_eq!(find("Rezoluție video"), "320 × 240 · 10 fps");
    assert_eq!(find("Codec"), "Video h264 · audio aac");
    assert!(find("Data și ora").ends_with("· din metadate"));
    assert_eq!(d["gps"]["place"], "Bucharest, Romania"); // GPS din metadatele clipului

    let s = get(&e, "/api/status").await.json();
    assert_eq!((s["video_ok"].clone(), s["kinds"]["video"].clone()), (serde_json::json!(true), serde_json::json!(1)));
}

#[tokio::test]
async fn heic_is_converted_for_the_browser() {
    let Some(e) = with_media() else { return };
    let id = id_by_name(&e, "iphone").await;
    // originalul HEIC nu se poate afișa în browser: /api/image îl dă ca JPEG (cache în data/full)
    let r = get(&e, &format!("/api/image/{id}")).await;
    assert_eq!((r.status, r.headers["content-type"].to_str().unwrap()), (200, "image/jpeg"));
    let img = image::load_from_memory(&r.body).unwrap().to_rgb8();
    assert_eq!(img.dimensions(), (160, 96));
    assert!(img.get_pixel(10, 48)[0] > 180 && img.get_pixel(150, 48)[2] > 180); // stânga roșu, dreapta albastru
    let key = e.state.store.get(id).unwrap().unwrap()["key"].as_str().unwrap().to_string();
    assert!(e.state.cfg.data_dir.join("full").join(format!("{key}.jpg")).is_file());
    // descărcarea poartă numele cu extensia .jpg
    assert!(get(&e, &format!("/api/image/{id}?dl=1")).await.headers["content-disposition"].to_str().unwrap().contains("iphone.jpg"));
    // miniatura lipsă se regenerează din HEIC
    std::fs::remove_file(e.state.store.thumb_path(&key)).unwrap();
    assert_eq!(get(&e, &format!("/api/thumb/{id}")).await.status, 200);
    // „Cameră și setări” din EXIF-ul HEIC
    let d = get(&e, &format!("/api/photo/{id}")).await.json();
    assert!(d["exif"].as_array().unwrap().iter().any(|r| r[0] == "Dispozitiv" && r[1] == "TestCam Model X"));
    assert_eq!(get(&e, "/api/settings").await.json()["heic"], true);
}
