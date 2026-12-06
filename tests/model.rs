//! Verificări pe modelul real (lent): vectori normalizați, deterministi, iar spațiul text<->imagine are sens.
//! Se ignoră singur dacă lipsesc modelul sau grafurile ONNX.

use image::{Rgb, RgbImage};
use pfh::config::Config;
use pfh::embed::Embedder;

fn cos(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (*x as f64) * (*y as f64)).sum()
}

fn setup() -> Option<Embedder> {
    let mut cfg = Config::from_env();
    cfg.onnx_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("models/onnx");
    cfg.model_dir = cfg.onnx_dir.clone(); // tokenizer.json stă lângă grafuri
    if !cfg.onnx_dir.join("lm.onnx").is_file() || !cfg.model_dir.join("tokenizer.json").is_file() {
        eprintln!("SKIP: lipsesc modelul / grafurile ONNX");
        return None;
    }
    Some(Embedder::load(&cfg).expect("încărcare model"))
}

#[test]
fn text_vectors_are_unit_norm_and_deterministic() {
    let Some(emb) = setup() else { return };
    let a = emb.embed_text("pisică pe canapea").unwrap();
    assert!((cos(&a, &a) - 1.0).abs() < 1e-3, "vectorul trebuie normalizat");
    assert!(cos(&a, &emb.embed_text("pisică pe canapea").unwrap()) > 0.9999);
}

#[test]
fn related_text_is_closer_than_unrelated() {
    let Some(emb) = setup() else { return };
    let q = emb.embed_text("pisică pe canapea").unwrap();
    let near = emb.embed_text("a cat sitting on a sofa").unwrap();
    let far = emb.embed_text("mașină de curse pe circuit").unwrap();
    assert!(cos(&q, &near) > cos(&q, &far));
}

#[test]
fn image_vectors_are_unit_norm_and_distinguish_images() {
    let Some(emb) = setup() else { return };
    let red = RgbImage::from_fn(224, 224, |_, _| Rgb([220, 20, 20]));
    let blue = RgbImage::from_fn(224, 224, |x, _| Rgb([20, 20, if x % 2 == 0 { 220 } else { 100 }]));
    let v = emb.embed_images(&[red.clone(), blue]).unwrap();
    assert!((cos(&v[0], &v[0]) - 1.0).abs() < 1e-3);
    assert!(cos(&v[0], &v[1]) < 0.99);
    assert!(cos(&v[0], &emb.embed_images(&[red]).unwrap()[0]) > 0.999);
}

