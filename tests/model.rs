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


#[test]
fn vision_graphs_load_on_demand_are_released_when_idle_and_come_back() {
    let Some(emb) = setup() else { return };
    assert_eq!(emb.vision_loaded(), 0, "după încărcare e în memorie doar LM");
    emb.embed_text("pisică pe canapea").unwrap();
    assert_eq!(emb.vision_loaded(), 0, "căutarea nu are nevoie de grafurile vision");
    let red = RgbImage::from_fn(224, 224, |_, _| Rgb([220, 20, 20]));
    let before = emb.embed_images(std::slice::from_ref(&red)).unwrap().remove(0);
    assert_eq!(emb.vision_loaded(), 1, "prima imagine încarcă graful de imagini");
    assert_eq!(emb.release_idle_vision(std::time::Duration::from_secs(3600)), 0, "încă nu a stat destul în repaus");
    assert_eq!(emb.release_idle_vision(std::time::Duration::ZERO), 1);
    assert_eq!(emb.vision_loaded(), 0);
    let after = emb.embed_images(&[red]).unwrap().remove(0);
    assert!(cos(&before, &after) > 0.9999, "după eliberare graful se reîncarcă singur, cu același rezultat");
    emb.release_idle_vision(std::time::Duration::ZERO);
    emb.warm_up(false).unwrap();
    assert_eq!(emb.vision_loaded(), 1, "fără video se încarcă doar graful de imagini");
    emb.warm_up(true).unwrap();
    assert!(emb.vision_loaded() >= 1, "cu video se încarcă și al doilea graf, dacă există");
}
