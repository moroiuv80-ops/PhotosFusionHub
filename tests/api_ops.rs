//! API-ul etapei 7: coș, duplicate, export/zip, import (inclusiv upload din browser) și benchmark.

mod common;

use chrono::TimeZone;
use common::*;
use image::{Rgb, RgbImage};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

async fn wait_for(e: &Env, uri: &str, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..300 {
        let v = get(e, uri).await.json();
        if pred(&v) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    panic!("timeout așteptând {what} ({uri})");
}

async fn wait_scan(e: &Env) {
    wait_for(e, "/api/status", "sfârșitul scanării", |s| !s["scan"]["running"].as_bool().unwrap()).await;
}

fn set_mtime(p: &Path, y: i32, m: u32, d: u32) {
    let t = chrono::Local.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap().timestamp() as u64;
    std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(t)).unwrap();
}

fn png(p: &Path, c: [u8; 3]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    RgbImage::from_pixel(48, 32, Rgb(c)).save(p).unwrap();
}

// ------------------------------------------------------------------------------------------------ coș
#[tokio::test]
async fn delete_goes_to_trash_and_restore_brings_it_back() {
    let e = env();
    index_all(&e);
    let red = id_of(&e, "red").await;
    let orig = e.root.join("rosu.png");

    assert_eq!(delete(&e, "/api/photo/9999").await.status, 404);
    let r = delete(&e, &format!("/api/photo/{red}")).await;
    assert_eq!((r.json()["mode"].as_str(), r.json()["moved"].as_i64()), (Some("trash"), Some(1)));
    assert!(!orig.exists(), "fișierul trebuie să plece din folder");
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 2);
    assert_eq!(get(&e, "/api/status").await.json()["trash"]["count"], 1);

    // lista coșului
    let t = get(&e, "/api/trash").await.json();
    assert_eq!((t["total"].as_i64(), t["days"].as_i64()), (Some(1), Some(30)));
    let it = &t["items"][0];
    assert_eq!((it["name"].as_str(), it["rel"].as_str(), it["kind"].as_str(), it["reason"].as_str()), (Some("rosu.png"), Some("rosu.png"), Some("image"), Some("galerie")));
    assert_eq!(it["days_left"], 30);
    let tid = it["id"].as_i64().unwrap();
    // miniatura și imaginea din coș
    let th = get(&e, &format!("/api/trash/{tid}/thumb")).await;
    assert_eq!((th.status, &th.body[..2]), (200, &[0xFF, 0xD8][..]));
    assert_eq!(get(&e, &format!("/api/trash/{tid}/image")).await.headers["content-type"], "image/png");
    assert_eq!(get(&e, "/api/trash/9999/thumb").await.status, 404);
    assert_eq!(get(&e, &format!("/api/trash/{tid}/video")).await.status, 404);

    // restaurare: fișierul revine, scanarea îl readuce în galerie
    assert_eq!(post(&e, "/api/trash/restore", Some(json!({"ids": []}))).await.status, 400);
    // restaurare: poza revine IMEDIAT în galerie (fără scanare, fără model), cu același vector și aceeași miniatură
    let r = post(&e, "/api/trash/restore", Some(json!({"ids": [tid]}))).await.json();
    assert_eq!((r["restored"].as_i64(), r["needs_scan"].as_i64(), r["scan_started"].as_bool()), (Some(1), Some(0), Some(false)), "{r}");
    assert!(orig.exists());
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 3, "fără să aștepte vreo scanare");
    assert_eq!(get(&e, "/api/trash").await.json()["total"], 0);
    assert!(!get(&e, "/api/status").await.json()["scan"]["running"].as_bool().unwrap());
    let back = id_of(&e, "red").await;
    assert_eq!(get(&e, &format!("/api/photo/{back}")).await.json()["rel"], "rosu.png");
    assert_eq!(get(&e, &format!("/api/thumb/{back}")).await.status, 200);
    // o scanare ulterioară nu are nimic de făcut pentru ea (semnătura fișierului se potrivește)
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.total, st.done, st.removed, st.moved), (0, 0, 0, 0), "{st:?}");
}

#[tokio::test]
async fn restore_without_saved_index_data_still_works_via_scan() {
    // element pus în coș fără date păstrate (ex. de aplicația Python): comportamentul vechi, cu scanare
    let e = env();
    index_all(&e);
    let red = id_of(&e, "red").await;
    delete(&e, &format!("/api/photo/{red}")).await;
    e.state.store.db.open().unwrap().execute("DELETE FROM trash_stash", []).unwrap();
    let tid = get(&e, "/api/trash").await.json()["items"][0]["id"].as_i64().unwrap();
    let r = post(&e, "/api/trash/restore", Some(json!({"ids": [tid]}))).await.json();
    assert_eq!((r["restored"].as_i64(), r["needs_scan"].as_i64(), r["scan_started"].as_bool()), (Some(1), Some(1), Some(true)));
    wait_scan(&e).await;
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 3);
}

#[tokio::test]
async fn purge_bulk_delete_and_library_mode() {
    let e = env();
    index_all(&e);
    let ids: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    let r = post(&e, "/api/bulk/delete", Some(json!({"ids": [ids[0], ids[1]]}))).await.json();
    assert_eq!(r["moved"], 2);
    assert_eq!(get(&e, "/api/trash").await.json()["total"], 2);
    // golire definitivă a unuia, apoi a restului
    let t = get(&e, "/api/trash").await.json();
    let first = t["items"][0]["id"].as_i64().unwrap();
    assert_eq!(post(&e, "/api/trash/purge", Some(json!({"ids": [first]}))).await.json()["purged"], 1);
    assert_eq!(post(&e, "/api/trash/purge", Some(json!({"ids": null}))).await.json()["purged"], 1);
    assert_eq!(get(&e, "/api/trash").await.json()["total"], 0);
    let remaining = std::fs::read_dir(&e.root).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "png")).count();
    assert_eq!(remaining + std::fs::read_dir(e.root.join("sub")).unwrap().count(), 1, "două fișiere șterse definitiv, unul rămas");

    // modul „library”: doar se scoate din bibliotecă, fișierul rămâne
    post(&e, "/api/settings", Some(json!({"delete_mode": "library"}))).await;
    let last = get(&e, "/api/photos").await.json()["items"][0]["id"].as_i64().unwrap();
    let r = post(&e, "/api/bulk/delete", Some(json!({"ids": [last]}))).await.json();
    assert_eq!((r["mode"].as_str(), r["excluded"].as_i64()), (Some("library"), Some(1)));
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 0);
    assert!(std::fs::read_dir(&e.root).unwrap().flatten().count() >= 1);
}

// ------------------------------------------------------------------------------------------------ duplicate
#[tokio::test]
async fn exact_and_near_duplicates_and_resolution() {
    let e = env();
    std::fs::copy(e.root.join("rosu.png"), e.root.join("rosu_copie.png")).unwrap(); // identic
    png(&e.root.join("rosu_aproape.png"), [240, 12, 8]); // aproape: vector ≈ roșu
    let st = e.state.indexer.run_blocking();
    assert_eq!(st.error, None, "{st:?}");

    assert_eq!(get(&e, "/api/duplicates/groups?kind=zbor").await.status, 400);
    assert_eq!(get(&e, "/api/duplicates/groups?limit=99").await.status, 422);
    let g = get(&e, "/api/duplicates/groups?kind=exact").await.json();
    assert_eq!(g["total"], 1);
    let grp = &g["groups"][0];
    assert_eq!((grp["kind"].as_str(), grp["members"].as_array().unwrap().len()), (Some("exact"), 2));
    let keep = grp["keep"].as_i64().unwrap();
    let other = grp["ids"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).find(|i| *i != keep).unwrap();

    // aproape-duplicate: un job în fundal cu progres
    assert_eq!(post(&e, "/api/duplicates/scan", Some(json!({"threshold": 0.2}))).await.status, 400);
    assert_eq!(post(&e, "/api/duplicates/scan", Some(json!({"threshold": 0.95}))).await.json()["started"], true);
    let s = wait_for(&e, "/api/duplicates/status", "căutarea de duplicate", |s| s["finished"] == true).await;
    assert_eq!((s["error"].is_null(), s["total"].as_i64()), (true, Some(5))); // 3 poze + copia identică + cea apropiată
    let near = get(&e, "/api/duplicates/groups?kind=near").await.json();
    assert_eq!(near["total"], 1, "{near}");
    assert!(near["groups"][0]["ids"].as_array().unwrap().len() >= 2);
    assert!(near["groups"][0]["score"].as_f64().unwrap() > 0.95);

    // calibrare
    let c = get(&e, "/api/duplicates/calibration").await.json();
    assert_eq!(c["n"], 5);
    assert_eq!(c["hist"].as_array().unwrap().len(), 25);

    // rezolvare: copia identică merge în coș, FĂRĂ excludere pe conținut (poza păstrată are același conținut)
    assert_eq!(post(&e, "/api/duplicates/resolve", Some(json!({"keep": 9999, "others": [other]}))).await.status, 404);
    let r = post(&e, "/api/duplicates/resolve", Some(json!({"keep": keep, "others": [other]}))).await.json();
    assert_eq!((r["mode"].as_str(), r["moved"].as_i64(), r["excluded"].as_i64()), (Some("trash"), Some(1), Some(0)));
    assert_eq!(get(&e, "/api/duplicates/groups?kind=exact").await.json()["total"], 0);
    let t = get(&e, "/api/trash").await.json();
    assert_eq!((t["total"].as_i64(), t["items"][0]["reason"].as_str()), (Some(1), Some("duplicat")));
    let excluded_hashes: i64 = e.state.store.db.open().unwrap().query_row("SELECT COUNT(*) FROM lib.excluded WHERE chash IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(excluded_hashes, 0);

    // ignorarea unui grup „aproape”
    let ids: Vec<i64> = near["groups"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect();
    assert!(post(&e, "/api/duplicates/ignore", Some(json!({"ids": ids}))).await.json()["key"].as_str().unwrap().len() == 24);
    post(&e, "/api/duplicates/scan", Some(json!({"threshold": 0.95}))).await;
    wait_for(&e, "/api/duplicates/status", "a doua căutare", |s| s["running"] == false && s["finished"] == true).await;
    assert_eq!(get(&e, "/api/duplicates/groups?kind=near").await.json()["total"], 0);
    assert_eq!(post(&e, "/api/duplicates/cancel", None).await.json()["ok"], true);
}

// ------------------------------------------------------------------------------------------------ export
#[tokio::test]
async fn album_export_to_folder_and_zip_download() {
    let e = env();
    index_all(&e);
    let ids: Vec<i64> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    let a = post(&e, "/api/albums", Some(json!({"name": "Vara: 2024"}))).await.json()["id"].as_i64().unwrap();
    post(&e, &format!("/api/albums/{a}/items"), Some(json!({"ids": ids}))).await;

    let out = e.root.parent().unwrap().join("export");
    std::fs::create_dir_all(&out).unwrap();
    assert_eq!(post(&e, "/api/albums/9999/export", Some(json!({"folder": out.to_string_lossy()}))).await.status, 400);
    assert_eq!(post(&e, &format!("/api/albums/{a}/export"), Some(json!({"folder": "Z:\\nu\\exista"}))).await.status, 400);
    let r = post(&e, &format!("/api/albums/{a}/export"), Some(json!({"folder": out.to_string_lossy()}))).await;
    assert_eq!(r.status, 200);
    let s = wait_for(&e, "/api/export/status", "exportul", |s| s["running"] == false).await;
    assert_eq!((s["finished"].as_bool(), s["copied"].as_i64(), s["missing"].as_i64()), (Some(true), Some(3), Some(0)));
    assert_eq!(std::fs::read_dir(out.join("Vara 2024")).unwrap().count(), 3);

    // zip în flux
    let z = get(&e, &format!("/api/albums/{a}/zip")).await;
    assert_eq!((z.status, z.headers["content-type"].to_str().unwrap()), (200, "application/zip"));
    assert!(z.headers["content-disposition"].to_str().unwrap().contains("Vara_%202024.zip") || z.headers["content-disposition"].to_str().unwrap().contains(".zip"));
    let mut arc = zip::ZipArchive::new(std::io::Cursor::new(z.body)).unwrap();
    assert_eq!(arc.len(), 3);
    let mut names: Vec<String> = (0..3).map(|i| arc.by_index(i).unwrap().name().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["albastru.png", "rosu.png", "verde.png"]);
    assert_eq!(get(&e, "/api/albums/9999/zip").await.status, 404);
}

// ------------------------------------------------------------------------------------------------ import
#[tokio::test]
async fn structured_import_plan_copy_and_reimport() {
    let e = env();
    index_all(&e);
    let src = e.root.parent().unwrap().join("incoming");
    png(&src.join("vacanta/nou1.png"), [200, 100, 10]);
    set_mtime(&src.join("vacanta/nou1.png"), 2021, 3, 4);
    png(&src.join("nou2.png"), [10, 100, 200]);
    set_mtime(&src.join("nou2.png"), 2021, 3, 20);
    std::fs::copy(src.join("nou2.png"), src.join("nou2_copie.png")).unwrap(); // dublură în sursă
    std::fs::copy(e.root.join("rosu.png"), src.join("deja_in_biblioteca.png")).unwrap(); // există în bibliotecă
    std::fs::write(src.join("stricat.jpg"), b"nu e imagine").unwrap();
    // două fișiere diferite cu același nume -> sufix „ (2)”
    png(&src.join("a/foto.png"), [1, 2, 3]);
    png(&src.join("b/foto.png"), [3, 2, 1]);
    set_mtime(&src.join("a/foto.png"), 2021, 3, 5);
    set_mtime(&src.join("b/foto.png"), 2021, 3, 6);

    // validări
    assert_eq!(post(&e, "/api/import/plan", Some(json!({"source": "Z:\\nu\\exista"}))).await.status, 400);
    assert_eq!(post(&e, "/api/import/plan", Some(json!({"source": src.to_string_lossy(), "mode": "zbor"}))).await.status, 400);
    assert_eq!(post(&e, "/api/import/plan", Some(json!({"source": e.root.to_string_lossy()}))).await.status, 200); // sursa = folderul scanat: permis
    wait_for(&e, "/api/import/status", "planul", |s| s["phase"] == "ready" || s["phase"] == "error").await;
    post(&e, "/api/import/cancel", None).await;

    let r = post(&e, "/api/import/plan", Some(json!({"source": src.to_string_lossy(), "event": "Excursie: Brașov?", "tags": "Munte, #vara, munte", "mode": "copy"}))).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let s = wait_for(&e, "/api/import/status", "planul", |s| s["phase"] == "ready" || s["phase"] == "error").await;
    assert_eq!(s["phase"], "ready", "{s}");
    assert_eq!(s["event"], "Excursie Brașov");
    assert_eq!(s["tags"], json!(["munte", "vara"]));
    let sum = &s["summary"];
    assert_eq!((sum["found"].as_i64(), sum["to_import"].as_i64()), (Some(7), Some(4)), "{sum}");
    assert_eq!(sum["skip"]["library"], 1);
    assert_eq!(sum["skip"]["source"], 1);
    assert_eq!(sum["skip"]["unreadable"], 1);
    assert_eq!(sum["dates"]["file"], 4);
    assert_eq!(sum["folders"][0][0], "2021/2021-03 Excursie Brașov");
    assert_eq!(sum["n_folders"], 1);

    // execuție (copiere): sursa rămâne neatinsă
    assert_eq!(post(&e, "/api/import/run", Some(json!({}))).await.status, 200);
    let s = wait_for(&e, "/api/import/status", "copierea", |s| s["phase"] == "done" || s["phase"] == "error").await;
    assert_eq!(s["phase"], "done", "{s}");
    assert_eq!((s["result"]["copied"].as_i64(), s["result"]["failed"].as_array().map(|a| a.len()), s["result"]["scan_started"].as_bool()), (Some(4), Some(0), Some(true)));
    let dest = e.root.join("Importate/2021/2021-03 Excursie Brașov");
    let mut names: Vec<String> = std::fs::read_dir(&dest).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["foto (2).png", "foto.png", "nou1.png", "nou2.png"]);
    assert!(src.join("nou1.png").exists() || src.join("vacanta/nou1.png").exists(), "copierea nu șterge sursa");
    assert!(Path::new(s["result"]["manifest"].as_str().unwrap()).is_file(), "jurnalul importului");
    // data modificării se păstrează (shutil.copy2)
    let want = chrono::Local.with_ymd_and_hms(2021, 3, 4, 12, 0, 0).unwrap().timestamp();
    let got = std::fs::metadata(dest.join("nou1.png")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((got - want).abs() <= 1);

    // după import: scanarea le adaugă, cu etichetele alese
    wait_scan(&e).await;
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 7);
    assert_eq!(get(&e, "/api/photos?tag=munte").await.json()["total"], 4);
    assert_eq!(get(&e, "/api/photos?tag=vara").await.json()["total"], 4);

    // reimport al aceleiași surse: totul e „deja” sau în bibliotecă -> nimic de făcut
    post(&e, "/api/import/plan", Some(json!({"source": src.to_string_lossy(), "mode": "copy"}))).await;
    let s = wait_for(&e, "/api/import/status", "al doilea plan", |s| s["phase"] == "ready").await;
    assert_eq!(s["summary"]["to_import"], 0);
    // 4 importate acum + dublura din sursă (același conținut ca nou2) + „deja_in_biblioteca”; fișierul stricat rămâne ilizibil
    assert_eq!(s["summary"]["skip"]["library"], 6);
    assert_eq!(s["summary"]["skip"]["unreadable"], 1);
    assert_eq!(post(&e, "/api/import/run", Some(json!({}))).await.status, 400); // „Nimic de importat”
}

#[tokio::test]
async fn move_import_requires_confirmation_and_removes_sources_after_verification() {
    let e = env();
    index_all(&e);
    let src = e.root.parent().unwrap().join("mutare");
    png(&src.join("m1.png"), [9, 99, 199]);
    set_mtime(&src.join("m1.png"), 2020, 6, 1);
    post(&e, "/api/import/plan", Some(json!({"source": src.to_string_lossy(), "mode": "move"}))).await;
    wait_for(&e, "/api/import/status", "planul", |s| s["phase"] == "ready").await;
    let r = post(&e, "/api/import/run", Some(json!({}))).await;
    assert_eq!(r.status, 400);
    assert!(r.detail().contains("confirmarea"));
    assert_eq!(post(&e, "/api/import/run", Some(json!({"confirm_move": true}))).await.status, 200);
    let s = wait_for(&e, "/api/import/status", "mutarea", |s| s["phase"] == "done" || s["phase"] == "error").await;
    assert_eq!((s["result"]["copied"].as_i64(), s["result"]["removed_sources"].as_i64()), (Some(1), Some(1)), "{s}");
    assert!(!src.join("m1.png").exists(), "originalul se șterge doar după verificarea copiei");
    assert!(e.root.join("Importate/2020/2020-06/m1.png").exists());
    wait_scan(&e).await;
}

#[tokio::test]
async fn browser_upload_goes_through_staging_and_is_cleaned_up() {
    let e = env();
    index_all(&e);
    let batch = "0123456789abcdef";
    let mut img = Vec::new();
    RgbImage::from_pixel(40, 30, Rgb([77, 88, 99])).write_to(&mut std::io::Cursor::new(&mut img), image::ImageFormat::Png).unwrap();
    let b = "XUPLOADX";
    let mut body: Vec<u8> = vec![];
    let ms = 1_600_000_000_000u64; // 2020-09-13
    let field = |name: &str, val: &str| format!("--{b}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n");
    body.extend(field("batch", batch).into_bytes());
    body.extend(field("mtimes", &format!("[{ms}, 1]")).into_bytes());
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"din browser.png\"\r\nContent-Type: image/png\r\n\r\n").into_bytes());
    body.extend(&img);
    body.extend(b"\r\n");
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"notite.txt\"\r\nContent-Type: text/plain\r\n\r\nignorat\r\n--{b}--\r\n").into_bytes());
    let ct = format!("multipart/form-data; boundary={b}");
    let r = call_raw(&e.app, "POST", "/api/import/upload", &[("content-type", &ct)], body).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(r.json()["saved"], 1); // .txt nu e media
    let staged = e.state.cfg.data_dir.join("staging").join(batch);
    assert!(staged.join("din browser.png").is_file());

    // lot invalid
    let bad = format!("--{b}\r\nContent-Disposition: form-data; name=\"batch\"\r\n\r\n../../x\r\n--{b}--\r\n").into_bytes();
    assert_eq!(call_raw(&e.app, "POST", "/api/import/upload", &[("content-type", &ct)], bad).await.status, 400);

    // planul pe lot = mutare (fără confirmare, e un loc temporar); data vine din lastModified
    post(&e, "/api/import/plan", Some(json!({"batch": batch}))).await;
    let s = wait_for(&e, "/api/import/status", "planul", |s| s["phase"] == "ready").await;
    assert_eq!((s["mode"].as_str(), s["staging"].as_bool(), s["summary"]["to_import"].as_i64()), (Some("move"), Some(true), Some(1)));
    assert_eq!(post(&e, "/api/import/run", Some(json!({}))).await.status, 200);
    wait_for(&e, "/api/import/status", "importul", |s| s["phase"] == "done").await;
    assert!(e.root.join("Importate/2020/2020-09/din browser.png").exists());
    assert!(!staged.exists(), "locul temporar se curăță după import");
    wait_scan(&e).await;
    assert_eq!(get(&e, "/api/photos").await.json()["total"], 4);
}

// ------------------------------------------------------------------------------------------------ benchmark
#[tokio::test]
async fn benchmark_measures_two_token_budgets() {
    let e = env();
    index_all(&e);
    let r = post(&e, "/api/benchmark", Some(json!({"n": 3}))).await;
    assert_eq!(r.status, 200);
    let s = wait_for(&e, "/api/benchmark/status", "benchmark-ul", |s| s["running"] == false && s["phase"] == "gata").await;
    assert!(s["error"].is_null(), "{s}");
    let res = &s["result"];
    assert_eq!(res["n"], 3);
    let runs = res["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0]["tokens"].as_i64(), runs[0]["current"].as_bool(), runs[1]["tokens"].as_i64()), (Some(140), Some(true), Some(70)));
    assert!(runs[0]["eta"]["50000"].is_string() && runs[0]["fid"].is_null() && runs[1]["fid"]["cos_mean"].is_number());
}

// ------------------------------------------------------------------------------------------------ automatizări
#[tokio::test]
async fn watcher_scans_new_files_automatically() {
    let e = env_with(|c| {
        c.watch_quiet = 0.3;
        c.watch_tick = 0.1;
    });
    index_all(&e);
    assert_eq!(post(&e, "/api/settings", Some(json!({"watch": true}))).await.json()["watching"], true);
    e.state.watcher.start();
    png(&e.root.join("aparut_acum.png"), [120, 40, 200]);
    let s = wait_for(&e, "/api/status", "scanarea automată", |s| s["indexed"] == 4 && !s["scan"]["running"].as_bool().unwrap()).await;
    assert_eq!(s["indexed"], 4);
    assert!(get(&e, "/api/logs?after=0").await.json()["items"].as_array().unwrap().iter().any(|l| l["msg"].as_str().unwrap_or("").contains("modificări detectate")));
    // ce se mută în coș nu declanșează scanări suplimentare
    let id = id_of(&e, "red").await;
    delete(&e, &format!("/api/photo/{id}")).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!get(&e, "/api/status").await.json()["scan"]["running"].as_bool().unwrap());
    e.state.watcher.stop();
}

#[tokio::test]
async fn scheduled_scan_runs_once_per_day() {
    let e = env_with(|c| {
        c.watch_tick = 0.1;
    });
    index_all(&e);
    // „00:00” a trecut deja azi: scanarea programată pornește la prima ocazie
    assert_eq!(post(&e, "/api/settings", Some(json!({"schedule": "00:00"}))).await.status, 200);
    png(&e.root.join("programat.png"), [1, 200, 1]);
    e.state.watcher.start();
    wait_for(&e, "/api/status", "scanarea programată", |s| s["indexed"] == 4 && !s["scan"]["running"].as_bool().unwrap()).await;
    // a doua zi nu e încă: nu repornește la nesfârșit
    png(&e.root.join("al_doilea.png"), [2, 100, 2]);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(get(&e, "/api/status").await.json()["indexed"], 4);
    e.state.watcher.stop();
}

// ------------------------------------------------------------------------------------------------ dată / locație în EXIF
#[tokio::test]
async fn bulk_meta_writes_exif_and_keeps_library_links() {
    let e = env();
    RgbImage::from_pixel(64, 48, Rgb([120, 120, 20])).save(e.root.join("galben.jpg")).unwrap();
    assert_eq!(e.state.indexer.run_blocking().done, 4);
    let ids: Vec<(i64, String)> = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().map(|i| (i["id"].as_i64().unwrap(), i["name"].as_str().unwrap().to_string())).collect();
    let id_of_name = |n: &str| ids.iter().find(|(_, x)| x == n).unwrap().0;
    let (jpg, png) = (id_of_name("galben"), id_of_name("rosu"));
    post(&e, &format!("/api/photo/{jpg}/favorite"), None).await;

    assert_eq!(post(&e, "/api/bulk/meta", Some(json!({"ids": [jpg]}))).await.status, 400);
    assert_eq!(post(&e, "/api/bulk/meta", Some(json!({"ids": [jpg], "lat": 47.0}))).await.status, 400);
    // anii în afara 1900–2100 (inclusiv 5 cifre) se refuză înainte să se atingă vreun fișier
    for bad in ["12345-01-01T10:00", "1899-12-31T23:59", "2101-01-01T00:00"] {
        assert_eq!(post(&e, "/api/bulk/meta", Some(json!({"ids": [jpg], "taken": bad}))).await.status, 400, "{bad}");
    }
    let r = post(&e, "/api/bulk/meta", Some(json!({"ids": [jpg, png], "taken": "2020-05-17T14:30", "lat": 47.1585, "lon": 27.6014}))).await.json();
    assert_eq!(r["ok"], 1, "{r}");
    assert_eq!(r["failed"][0]["id"], png); // PNG nu primește EXIF

    // valorile sunt în fișier, nu doar în baza de date
    let m = pfh::exif_meta::read(&std::fs::read(e.root.join("galben.jpg")).unwrap());
    assert_eq!(m.taken, pfh::exif_meta::parse_exif_date("2020:05:17 14:30:00"));
    assert!((m.gps.unwrap().0 - 47.1585).abs() < 1e-5);
    let d = get(&e, &format!("/api/photo/{jpg}")).await.json();
    assert!((d["gps"]["lat"].as_f64().unwrap() - 47.1585).abs() < 1e-5, "{d}");

    // favoritul a urmat noua amprentă
    let fav: i64 = e.state.store.db.open().unwrap().query_row("SELECT COUNT(*) FROM lib.favorites f JOIN photos p ON p.chash=f.chash WHERE p.id=?1", [jpg], |r| r.get(0)).unwrap();
    assert_eq!(fav, 1);
}

#[tokio::test]
async fn bulk_meta_photo_stays_in_gallery_after_rescan() {
    let e = env();
    RgbImage::from_pixel(64, 48, Rgb([120, 120, 20])).save(e.root.join("galben.jpg")).unwrap();
    assert_eq!(e.state.indexer.run_blocking().done, 4);
    let n = |v: Value| v["items"].as_array().unwrap().len();
    let before = n(get(&e, "/api/photos").await.json());
    let id = get(&e, "/api/photos").await.json()["items"].as_array().unwrap().iter().find(|i| i["name"] == "galben").unwrap()["id"].as_i64().unwrap();
    let r = post(&e, "/api/bulk/meta", Some(json!({"ids": [id], "taken": "2020-05-17T14:30"}))).await.json();
    assert_eq!(r["ok"], 1, "{r}");
    assert_eq!(n(get(&e, "/api/photos").await.json()), before, "după scriere");
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.error.clone(), st.done, st.removed), (None, 0, 0), "rescan: {st:?}");
    assert_eq!(n(get(&e, "/api/photos").await.json()), before, "după rescan");
}
