//! `pfh model verify`: verifică fișierele modelului (existență, dimensiune, SHA-256) față de `models.sha256`.

use crate::config::Config;
use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// Lista de referință, încorporată în executabil (format `sha256sum`: `<hex> *<fișier>`).
const MANIFEST: &str = include_str!("../models.sha256");

/// Scris de `tools/export`: hash-urile unui export propriu (exportul PyTorch nu e reproductibil bit cu bit).
const LOCAL_MANIFEST: &str = "models.local.sha256";

/// Hash-urile locale le înlocuiesc pe cele din manifestul încorporat, după nume.
fn merge_local(base: &mut [(String, String)], local: Vec<(String, String)>) {
    for (name, hash) in local {
        if let Some(e) = base.iter_mut().find(|e| e.0 == name) {
            e.1 = hash;
        }
    }
}

/// Fișierele opționale: fără ele aplicația merge (doar videoclipurile nu se pot indexa).
const OPTIONAL_PREFIX: &str = "vision_70";

pub fn parse_manifest(text: &str) -> Result<Vec<(String, String)>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (hash, name) = l.split_once(char::is_whitespace).ok_or_else(|| anyhow!("linie invalidă în models.sha256: {l}"))?;
            let name = name.trim().trim_start_matches('*');
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(anyhow!("hash invalid pentru {name}"));
            }
            Ok((name.to_string(), hash.to_ascii_lowercase()))
        })
        .collect()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).with_context(|| format!("deschidere {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Întoarce codul de ieșire: 0 = totul în regulă, 1 = fișiere obligatorii lipsă sau modificate.
pub fn run(cfg: &Config) -> Result<i32> {
    let dir = &cfg.onnx_dir;
    println!("Verificare model în {}", dir.display());
    let mut manifest = parse_manifest(MANIFEST)?;
    if let Ok(local) = std::fs::read_to_string(dir.join(LOCAL_MANIFEST)) {
        println!("  (hash-uri din {LOCAL_MANIFEST}: export propriu, nu cel din manifestul livrat)");
        merge_local(&mut manifest, parse_manifest(&local)?);
    }
    let mut bad = 0;
    for (name, want) in manifest {
        let p = dir.join(&name);
        let faces = name.starts_with("../faces/");
        let optional = name.starts_with(OPTIONAL_PREFIX) || faces;
        if !p.is_file() {
            if optional {
                println!("  [!!] {name}: lipsește (opțional: {})", if faces { "doar pentru persoane" } else { "doar pentru videoclipuri" });
            } else {
                println!("  [X ] {name}: lipsește");
                bad += 1;
            }
            continue;
        }
        let got = sha256_file(&p)?;
        if got == want {
            println!("  [OK] {name}");
        } else {
            println!("  [X ] {name}: hash diferit (găsit {}…, așteptat {}…)", &got[..12], &want[..12]);
            bad += 1;
        }
    }
    println!("{}", if bad == 0 { "Rezultat: modelul e intact." } else { "Rezultat: probleme la model — vezi MODEL.md." });
    Ok(if bad == 0 { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_is_valid_and_complete() {
        let m = parse_manifest(MANIFEST).unwrap();
        let names: Vec<&str> = m.iter().map(|(n, _)| n.as_str()).collect();
        for need in ["lm.onnx", "lm.onnx.data", "vision_140.onnx", "vision_140.onnx.data", "tokenizer.json"] {
            assert!(names.contains(&need), "lipsește {need}");
        }
    }

    #[test]
    fn local_manifest_overrides_by_name() {
        let mut base = vec![("a".to_string(), "1".to_string()), ("b".to_string(), "2".to_string())];
        merge_local(&mut base, vec![("b".to_string(), "9".to_string()), ("zzz".to_string(), "7".to_string())]);
        assert_eq!(base, vec![("a".to_string(), "1".to_string()), ("b".to_string(), "9".to_string())]);
    }

    #[test]
    fn rejects_bad_lines() {
        assert!(parse_manifest("xyz *a.onnx").is_err());
        assert!(parse_manifest("nospace").is_err());
    }

    #[test]
    fn sha256_known_vector() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("abc.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
