//! Pregătirea imaginilor pentru modelul de vision — replică `Gemma4ImageProcessor`:
//! resize păstrând raportul (bicubic, antialias) la multiplu de 48 px, rescale /255, patch-uri 16×16×3,
//! poziții (x, y) și padding cu -1 până la `soft_tokens * 9` patch-uri.

use image::{imageops::FilterType, DynamicImage, RgbImage};

pub const PATCH: u32 = 16;
pub const POOL: u32 = 3;
pub const PATCH_DIM: usize = (PATCH * PATCH * 3) as usize; // 768
pub const MAX_EMBED_SIDE: u32 = 1024;

/// Intrările grafului vision pentru o imagine.
#[derive(Debug, Clone)]
pub struct ImageInput {
    /// (max_patches, 768) rând-major
    pub pixel_values: Vec<f32>,
    /// (max_patches, 2) rând-major, padding = -1
    pub positions: Vec<i64>,
    pub max_patches: usize,
    /// câte soft tokens reale produce imaginea
    pub n_soft: usize,
}

/// Dimensiunea țintă (înălțime, lățime): cea mai mare care încape în `max_patches` patch-uri
/// și e multiplu de `POOL * PATCH`. Identic cu `get_aspect_ratio_preserving_size`.
pub fn target_size(height: u32, width: u32, max_patches: u32) -> Option<(u32, u32)> {
    let side_mult = POOL * PATCH;
    let target_px = (max_patches * PATCH * PATCH) as f64;
    let factor = (target_px / (height as f64 * width as f64)).sqrt();
    let mut th = ((factor * height as f64 / side_mult as f64).floor() as u32) * side_mult;
    let mut tw = ((factor * width as f64 / side_mult as f64).floor() as u32) * side_mult;
    if th == 0 && tw == 0 {
        return None;
    }
    let max_side = (max_patches / (POOL * POOL)) * side_mult;
    if th == 0 {
        th = side_mult;
        tw = ((width / height) * side_mult).min(max_side);
    } else if tw == 0 {
        tw = side_mult;
        th = ((height / width) * side_mult).min(max_side);
    }
    if (th as u64) * (tw as u64) > target_px as u64 {
        return None;
    }
    Some((th, tw))
}

/// Deschide o imagine ca în `indexer.prepare`: decodare, orientare EXIF, RGB, încadrare în 1024 px.
pub fn load_for_embedding(path: &std::path::Path) -> anyhow::Result<RgbImage> {
    use image::{ImageDecoder, ImageReader};
    let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let (w, h) = decoder.dimensions();
    crate::media::check_pixels(w, h)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(fit_embed_side(&img))
}

/// Ca `load_for_embedding`, dar dintr-un buffer din memorie (poză încărcată pentru căutare). Acceptă și HEIC.
pub fn load_from_bytes(data: &[u8]) -> anyhow::Result<RgbImage> {
    load_from_bytes_max(data, MAX_EMBED_SIDE)
}

/// Ca `load_from_bytes_max`, dar dintr-un fișier: RAW se recunoaște după extensie (octeții unui NEF/ARW/DNG sunt TIFF, iar `image` ar decoda
/// miniatura mică din IFD0 în loc de previzualizare).
pub fn load_file_max(path: &std::path::Path, max: u32) -> anyhow::Result<RgbImage> {
    let data = std::fs::read(path)?;
    if crate::raw::is_raw(path) {
        let (img, _) = crate::raw::decode(&data).ok_or_else(|| anyhow::anyhow!("RAW fără previzualizare JPEG"))?;
        return Ok(fit_rgb_max(img, max));
    }
    load_from_bytes_max(&data, max)
}

/// Ca `load_from_bytes`, cu altă latură maximă (fețele se caută pe o imagine mai mare decât cea de la căutarea semantică).
pub fn load_from_bytes_max(data: &[u8], max: u32) -> anyhow::Result<RgbImage> {
    use image::{ImageDecoder, ImageReader};
    if image::guess_format(data).is_err() {
        // HEIC nu e recunoscut de `image`
        let rgb = crate::media::decode_heic(data).ok_or_else(|| anyhow::anyhow!("Format de imagine nesuportat sau fișier corupt."))?;
        return Ok(fit_rgb_max(rgb, max));
    }
    let mut decoder = ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?.into_decoder()?;
    let (w, h) = decoder.dimensions();
    crate::media::check_pixels(w, h)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(fit_rgb_max(img.to_rgb8(), max))
}

/// Ca `ImageOps.thumbnail((1024, 1024))` din indexer: micșorează (nu mărește) până încape în pătrat.
pub fn fit_embed_side(img: &DynamicImage) -> RgbImage {
    fit_rgb(img.to_rgb8())
}

/// Ca `fit_embed_side`, dar preia imaginea RGB fără să o copieze (poze de 12 MP ≈ 36 MB).
pub fn fit_rgb(rgb: RgbImage) -> RgbImage {
    fit_rgb_max(rgb, MAX_EMBED_SIDE)
}

pub fn fit_rgb_max(rgb: RgbImage, max: u32) -> RgbImage {
    let (w, h) = rgb.dimensions();
    if w.max(h) <= max {
        return rgb;
    }
    let s = max as f64 / w.max(h) as f64;
    let nw = ((w as f64 * s).round() as u32).max(1);
    let nh = ((h as f64 * s).round() as u32).max(1);
    image::imageops::resize(&rgb, nw, nh, FilterType::CatmullRom)
}

pub fn prepare(img: &RgbImage, soft_tokens: usize) -> Option<ImageInput> {
    let max_patches = soft_tokens * (POOL * POOL) as usize;
    let (h, w) = (img.height(), img.width());
    let (th, tw) = target_size(h, w, max_patches as u32)?;
    let resized;
    let src: &RgbImage = if (th, tw) == (h, w) {
        img
    } else {
        resized = image::imageops::resize(img, tw, th, FilterType::CatmullRom);
        &resized
    };

    let (ph, pw) = ((th / PATCH) as usize, (tw / PATCH) as usize);
    let n_real = ph * pw;
    let mut pixel_values = vec![0f32; max_patches * PATCH_DIM];
    let mut positions = vec![-1i64; max_patches * 2];
    let raw = src.as_raw();
    let stride = tw as usize * 3;
    let p = PATCH as usize;
    for py in 0..ph {
        for px in 0..pw {
            let idx = py * pw + px;
            let out = &mut pixel_values[idx * PATCH_DIM..(idx + 1) * PATCH_DIM];
            for iy in 0..p {
                let row = (py * p + iy) * stride + px * p * 3;
                for k in 0..p * 3 {
                    out[iy * p * 3 + k] = raw[row + k] as f32 / 255.0; // (py, px, canal) = ordinea din convert_image_to_patches
                }
            }
            positions[idx * 2] = px as i64;
            positions[idx * 2 + 1] = py as i64;
        }
    }
    Some(ImageInput { pixel_values, positions, max_patches, n_soft: n_real / (POOL * POOL) as usize })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_size_matches_python() {
        // valori verificate în Python: get_aspect_ratio_preserving_size(h, w, 16, 1260, 3)
        // 1024x768 (h=1024,w=768) cu 140 soft tokens -> 130 soft tokens în golden (=1170 patch-uri = 26x45... vezi test paritate)
        let (h, w) = target_size(1024, 768, 1260).unwrap();
        assert_eq!((h % 48, w % 48), (0, 0));
        assert!((h / 16) * (w / 16) <= 1260);
        assert_eq!((h / 16) * (w / 16) / 9, 130);
    }

    #[test]
    fn prepare_layout() {
        let img = RgbImage::from_fn(96, 48, |x, _| image::Rgb([x as u8, 0, 255]));
        let inp = prepare(&img, 140).unwrap();
        assert_eq!(inp.max_patches, 1260);
        assert_eq!(inp.pixel_values.len(), 1260 * 768);
        // imaginea e mărită/redusă la dimensiunea țintă; primele poziții merg pe x
        assert_eq!(&inp.positions[..4], &[0, 0, 1, 0]);
        let n_real = inp.n_soft * 9;
        assert_eq!(inp.positions[n_real * 2], -1);
        assert!(inp.pixel_values[n_real * PATCH_DIM..].iter().all(|v| *v == 0.0));
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;

    #[test]
    fn garbage_bytes_are_rejected() {
        assert!(load_from_bytes(b"asta nu e o imagine").is_err());
    }

    #[test]
    fn target_size_is_aligned_and_within_budget() {
        let side = POOL * PATCH;
        for (h, w) in [(1, 1), (48, 64), (3000, 4000), (4000, 3000), (10, 5000), (5000, 10)] {
            let (th, tw) = target_size(h, w, 70 * POOL * POOL).expect("dimensiune");
            assert!(th % side == 0 && tw % side == 0 && th > 0 && tw > 0, "{h}x{w} -> {th}x{tw}");
            assert!((th / PATCH) * (tw / PATCH) <= 70 * POOL * POOL, "{h}x{w}: peste buget");
        }
    }
}
