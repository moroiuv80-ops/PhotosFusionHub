//! Fișiere media servite de API: miniaturi la cerere, conversia TIFF/BMP -> JPEG pentru browser, verificarea căii.

use anyhow::Result;
use image::{imageops::FilterType, DynamicImage, ImageDecoder, ImageReader};
use std::path::{Path, PathBuf};

/// Decodare HEIC/HEIF (Rust pur). Orientarea vine din transformările containerului (`irot`/`imir`), aplicate de decodor;
/// eticheta EXIF de orientare se ignoră, conform specificației HEIF (la fel face și pillow-heif).
pub fn decode_heic(data: &[u8]) -> Option<image::RgbImage> {
    // dimensiunile din antet, înainte de orice alocare: un fișier ostil/corupt nu poate cere zeci de GB
    let info = heic::ImageInfo::from_bytes(data).ok()?;
    if check_pixels(info.width, info.height).is_err() {
        return None;
    }
    // decodorul e tânăr (0.1): o panică pe un fișier corupt devine „nedecodabil”, nu un thread mort
    let out = std::panic::catch_unwind(|| heic::DecoderConfig::new().decode(data, heic::PixelLayout::Rgb8)).ok()?.ok()?;
    image::RgbImage::from_raw(out.width, out.height, out.data)
}

/// Limita de pixeli la orice decodare (~200 MP ≈ 600 MB RGB; telefoanele au 12–50 MP). Un antet JPEG/PNG poate declara 65535×65535
/// (~12,8 GB): `image` alocă după antet, iar o alocare eșuată oprește procesul (nu e panică, `catch_unwind` n-o prinde).
pub const MAX_PIXELS: u64 = 200_000_000;

/// Respinge dimensiunile din antet înainte de orice alocare. Se apelează pe `decoder.dimensions()`, după `into_decoder()`.
pub fn check_pixels(w: u32, h: u32) -> Result<()> {
    if (w as u64).saturating_mul(h as u64) > MAX_PIXELS {
        anyhow::bail!("imagine prea mare: {w}×{h} px (maxim {} MP)", MAX_PIXELS / 1_000_000);
    }
    Ok(())
}

pub fn is_raw(path: &Path) -> bool {
    crate::raw::is_raw(path)
}

pub fn is_heic(path: &Path) -> bool {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    crate::config::HEIC_EXTS.contains(&ext.as_str())
}

/// Deschide o imagine cu orientarea aplicată (EXIF pentru formatele clasice, containerul pentru HEIC).
pub fn load_oriented(src: &Path) -> Result<DynamicImage> {
    if is_heic(src) {
        let data = std::fs::read(src)?;
        return decode_heic(&data).map(DynamicImage::ImageRgb8).ok_or_else(|| anyhow::anyhow!("HEIC nedecodabil"));
    }
    if is_raw(src) {
        let data = std::fs::read(src)?;
        return crate::raw::decode(&data).map(|(i, _)| DynamicImage::ImageRgb8(i)).ok_or_else(|| anyhow::anyhow!("RAW fără previzualizare JPEG"));
    }
    let mut decoder = ImageReader::open(src)?.with_guessed_format()?.into_decoder()?;
    let (w, h) = decoder.dimensions();
    check_pixels(w, h)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Fișier temporar propriu fiecărei scrieri: două cereri pentru aceeași miniatură nu se mai calcă pe un `.tmp` comun
/// (rezultatul era un 422 sau un JPEG trunchiat păstrat în cache).
pub fn unique_tmp(dst: &Path) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    dst.with_extension(format!("{}.{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
}

/// Scrie un JPEG (calitate `quality`), eventual micșorat să încapă în `max_side` px. Scriere atomică (fișier temporar + redenumire).
pub fn make_jpeg(src: &Path, dst: &Path, max_side: Option<u32>, quality: u8) -> Result<()> {
    let rgb = load_oriented(src)?.to_rgb8();
    let rgb = match max_side {
        Some(m) if rgb.width().max(rgb.height()) > m => {
            let s = m as f64 / rgb.width().max(rgb.height()) as f64;
            let (w, h) = (((rgb.width() as f64 * s).round() as u32).max(1), ((rgb.height() as f64 * s).round() as u32).max(1));
            image::imageops::resize(&rgb, w, h, FilterType::Lanczos3)
        }
        _ => rgb,
    };
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_jpeg_atomic(dst, quality, &DynamicImage::ImageRgb8(rgb))
}

/// Scriere atomică: fișier temporar unic + redenumire; la eroare temporarul se șterge.
pub fn write_jpeg_atomic(dst: &Path, quality: u8, img: &DynamicImage) -> Result<()> {
    let tmp = unique_tmp(dst);
    let res = (|| -> Result<()> {
        let f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(f, quality).encode_image(img)?;
        std::fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Micșorează (nu mărește) să încapă în pătratul `side`.
pub fn fit_rgb(img: &image::RgbImage, side: u32) -> image::RgbImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= side {
        return img.clone();
    }
    let s = side as f64 / w.max(h) as f64;
    image::imageops::resize(img, ((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1), FilterType::Lanczos3)
}

/// JPEG în memorie.
pub fn encode_jpeg(img: &image::RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(&DynamicImage::ImageRgb8(img.clone()))?;
    Ok(out)
}

/// Miniatura unui videoclip (cadrul de la ~10%), când nu s-a scris la indexare.
pub fn make_video_thumb(src: &Path, dst: &Path, max_side: u32, quality: u8) -> Result<()> {
    let frame = crate::video::grab(src, &[0.10], max_side)?.into_iter().next().ok_or_else(|| anyhow::anyhow!("fără cadru"))?;
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_jpeg_atomic(dst, quality, &DynamicImage::ImageRgb8(frame))
}

/// Adevărat dacă `path` (după rezolvarea legăturilor) se află sub unul dintre folderele configurate.
pub fn under_roots(path: &str, roots: &[String]) -> bool {
    let norm = |p: &Path| -> Option<PathBuf> { std::fs::canonicalize(p).ok().map(|c| PathBuf::from(c.to_string_lossy().to_lowercase())) };
    let Some(rp) = norm(Path::new(path)) else { return false };
    roots.iter().filter_map(|r| norm(Path::new(r))).any(|rr| rp.starts_with(&rr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_conversion_and_thumbnail_size() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.png");
        image::RgbImage::from_pixel(800, 400, image::Rgb([10, 20, 30])).save(&src).unwrap();
        let dst = tmp.path().join("t/x.jpg");
        make_jpeg(&src, &dst, Some(360), 80).unwrap();
        let out = image::open(&dst).unwrap();
        assert_eq!((out.width(), out.height()), (360, 180));
        make_jpeg(&src, &tmp.path().join("full.jpg"), None, 92).unwrap();
        assert_eq!(image::open(tmp.path().join("full.jpg")).unwrap().width(), 800);
    }

    /// JPEG valid de 8×8 cu antetul SOF0 rescris la 65535×65535: decodorul ar cere ~12,8 GB înainte să citească un singur pixel.
    fn hostile_jpeg() -> Vec<u8> {
        let mut buf = vec![];
        image::RgbImage::from_pixel(8, 8, image::Rgb([1, 2, 3])).write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Jpeg).unwrap();
        let i = buf.windows(2).position(|w| w == [0xFF, 0xC0]).expect("SOF0");
        buf[i + 5..i + 9].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]); // înălțime, lățime
        buf
    }

    #[test]
    fn oversized_header_is_rejected_before_any_allocation() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("ostil.jpg");
        std::fs::write(&p, hostile_jpeg()).unwrap();
        let e = load_oriented(&p).unwrap_err().to_string();
        assert!(e.contains("prea mare"), "{e}");
        assert!(crate::embed::preprocess::load_for_embedding(&p).is_err());
        assert!(crate::embed::preprocess::load_from_bytes_max(&hostile_jpeg(), 1024).is_err());
        assert!(make_jpeg(&p, &tmp.path().join("t.jpg"), Some(360), 80).is_err());
        // limita nu atinge pozele obișnuite
        assert!(check_pixels(12_000, 9_000).is_ok());
        assert!(check_pixels(20_000, 20_000).is_err());
    }

    #[test]
    fn roots_check_blocks_escapes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("poze");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.jpg"), b"x").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), b"x").unwrap();
        let roots = vec![root.to_string_lossy().into_owned()];
        assert!(under_roots(&root.join("sub/a.jpg").to_string_lossy(), &roots));
        assert!(!under_roots(&tmp.path().join("secret.txt").to_string_lossy(), &roots));
        // un folder „frate” cu prefix comun nu trebuie acceptat
        std::fs::create_dir_all(tmp.path().join("poze2")).unwrap();
        std::fs::write(tmp.path().join("poze2/b.jpg"), b"x").unwrap();
        assert!(!under_roots(&tmp.path().join("poze2/b.jpg").to_string_lossy(), &roots));
        // traversare prin ..
        assert!(!under_roots(&root.join("..\\secret.txt").to_string_lossy(), &roots));
        assert!(!under_roots("C:\\nu\\exista.jpg", &roots));
    }
}
