//! Joburi de fundal: import (validări, confirmarea mutării), scanare automată și erorile modelului.

mod common;

use common::env;
use image::{Rgb, RgbImage};
use pfh::embed::{Embed, EmbedError, LazyEmbedder};
use pfh::op_error::OpError;
use std::sync::Arc;
use std::time::Duration;

fn is_invalid(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref::<OpError>(), Some(OpError::Invalid(_)))
}

fn wait_phase(e: &common::Env, want: &[&str]) -> String {
    for _ in 0..300 {
        let p = e.state.importer.snapshot()["phase"].as_str().unwrap_or("").to_string();
        if want.contains(&p.as_str()) {
            return p;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("faza așteptată {want:?} nu a apărut");
}

#[test]
fn import_rejects_bad_requests() {
    let e = env();
    let j = &e.state.importer;
    assert!(is_invalid(&j.start_plan(None, Some("nu-e-hex!"), "", "", "copy", "file").unwrap_err()), "lot invalid");
    assert!(is_invalid(&j.start_plan(Some(r"Z:\nu\exista"), None, "", "", "copy", "file").unwrap_err()), "sursă inexistentă");
    let src = e._tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    assert!(is_invalid(&j.start_plan(src.to_str(), None, "", "", "zbor", "file").unwrap_err()), "mod invalid");
    assert!(is_invalid(&j.start_plan(src.to_str(), None, "", "", "copy", "nu").unwrap_err()), "nodate invalid");
    assert!(is_invalid(&j.run(true).unwrap_err()), "fără plan gata");
}

#[test]
fn move_import_needs_confirmation_and_removes_original_only_after_copy() {
    let e = env();
    let src = e._tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let orig = src.join("x.png");
    RgbImage::from_pixel(32, 32, Rgb([1, 2, 3])).save(&orig).unwrap();
    e.state.importer.start_plan(src.to_str(), None, "", "", "move", "folder").unwrap();
    assert_eq!(wait_phase(&e, &["ready", "error"]), "ready");
    assert!(is_invalid(&e.state.importer.run(false).unwrap_err()), "mutarea cere confirmare");
    assert!(orig.is_file(), "fără confirmare, originalul rămâne");
    e.state.importer.run(true).unwrap();
    assert_eq!(wait_phase(&e, &["done", "error"]), "done");
    assert!(!orig.exists(), "originalul se șterge după copia verificată");
    let found = walk(&e.state.cfg.import_root());
    assert_eq!(found, 1, "poza ajunge în folderul Importate");
}

fn walk(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map(|r| r.flatten().map(|d| if d.path().is_dir() { walk(&d.path()) } else { 1 }).sum()).unwrap_or(0)
}

#[test]
fn a_panicking_import_phase_does_not_leave_the_importer_busy() {
    let e = env();
    std::panic::set_hook(Box::new(|_| {})); // panica de mai jos e intenționată
    let imp = e.state.importer.clone();
    imp.clone().guarded(|_| panic!("simulat"));
    let _ = std::panic::take_hook();
    assert!(!imp.busy());
    assert_eq!(imp.snapshot()["phase"], "error");
    assert!(imp.snapshot()["error"].as_str().unwrap().contains("căzut"));
}

#[test]
fn autoscan_mark_sets_pending() {
    let e = env();
    assert!(!e.state.watcher.pending());
    e.state.watcher.mark();
    assert!(e.state.watcher.pending());
}

#[test]
fn model_load_failure_is_reported_and_not_ready() {
    let mut cfg = pfh::config::Config::from_env();
    let tmp = tempfile::tempdir().unwrap();
    cfg.onnx_dir = tmp.path().join("fara-onnx");
    cfg.model_dir = tmp.path().join("fara-model");
    let lazy = LazyEmbedder::spawn(Arc::new(cfg));
    let err = lazy.wait_ready().unwrap_err();
    assert!(matches!(err, EmbedError::Load(_)), "{err:?}");
    assert!(lazy.error().is_some());
    assert!(!lazy.ready());
    assert!(matches!(lazy.embed_text("x"), Err(EmbedError::NotReady(_))));
}
