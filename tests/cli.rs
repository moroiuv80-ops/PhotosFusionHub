//! Linia de comandă, fără model: comenzile care au nevoie de el trebuie să iasă cu eroare clară (nu panică), iar
//! `check` și `model verify` trebuie să raporteze ce lipsește.
use std::process::{Command, Output};

fn pfh(args: &[&str]) -> (Output, tempfile::TempDir) {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir(t.path().join("photos")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pfh"))
        .args(args)
        .current_dir(t.path())
        .env("DATA_DIR", t.path().join("data"))
        .env("PHOTOS_DIR", t.path().join("photos"))
        .env("ONNX_DIR", t.path().join("fara-model"))
        .env("MODEL_DIR", t.path().join("fara-model"))
        .env("LAN_ACCESS", "0")
        .output()
        .unwrap();
    (out, t)
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn version_and_help() {
    let (o, _t) = pfh(&["--version"]);
    assert!(o.status.success() && text(&o).starts_with("pfh "));
    let (o, _t) = pfh(&["--help"]);
    let s = text(&o);
    assert!(o.status.success() && ["serve", "scan", "search", "check"].iter().all(|c| s.contains(c)), "{s}");
}

#[test]
fn check_and_model_verify_report_missing_model() {
    for args in [&["check"][..], &["model", "verify"][..]] {
        let (o, _t) = pfh(args);
        let s = text(&o);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {s}");
        assert!(s.contains("lm.onnx") && s.contains("lipsește"), "{args:?}: {s}");
    }
}

#[test]
fn scan_and_search_fail_cleanly_without_model() {
    for args in [&["scan"][..], &["search", "plajă", "-k", "3"][..]] {
        let (o, _t) = pfh(args);
        let s = text(&o);
        assert_eq!(o.status.code(), Some(1), "eroare normală, nu panică (101): {args:?}: {s}");
        assert!(s.contains("lm.onnx") && !s.contains("panicked"), "{args:?}: {s}");
    }
}

#[test]
fn unknown_command_is_rejected() {
    let (o, _t) = pfh(&["nu-exista"]);
    assert_eq!(o.status.code(), Some(2));
}
