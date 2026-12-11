//! Poze RAW (CR2, NEF, ARW, DNG, RAF, ORF, RW2, PEF, SRW, CR3…): nu se „developează” senzorul, ci se folosește JPEG-ul
//! încorporat de aparat (cel mai mare). Pentru galerie, căutare și fețe e suficient; originalul rămâne neatins pe disc.
//!
//! shortcut: JPEG-ul se găsește prin scanarea fișierului după antete JPEG valide (baseline/progresiv, nu „lossless” SOF3 al
//! senzorului), nu prin parcurgerea IFD-urilor fiecărui producător; de înlocuit cu un parser pe format dacă apar fișiere la
//! care alege greșit (ex. un aparat cu previzualizare mai mică decât miniatura).

use crate::exif_meta::{self, ExifMeta};
use image::RgbImage;
use std::path::Path;

/// Un JPEG găsit în fișier: octeții (de la SOI până la sfârșitul fișierului; decodorul se oprește la EOI) și dimensiunile din antet.
pub struct Preview<'a> {
    pub jpeg: &'a [u8],
    pub w: u32,
    pub h: u32,
}

pub fn is_raw(path: &Path) -> bool {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    crate::config::RAW_EXTS.contains(&ext.as_str())
}

/// (lățime, înălțime) dintr-un JPEG care începe la `d[0]`, dacă e baseline/extins/progresiv (SOF0–2); altfel `None`.
fn jpeg_size(d: &[u8]) -> Option<(u32, u32)> {
    let mut p = 2;
    for _ in 0..64 {
        while d.get(p) == Some(&0xFF) && d.get(p + 1) == Some(&0xFF) {
            p += 1; // octeți de umplere
        }
        if *d.get(p)? != 0xFF {
            return None;
        }
        let m = *d.get(p + 1)?;
        match m {
            0xC0..=0xC2 => {
                let (h, w) = (u16::from_be_bytes([*d.get(p + 5)?, *d.get(p + 6)?]), u16::from_be_bytes([*d.get(p + 7)?, *d.get(p + 8)?]));
                return (w > 0 && h > 0).then_some((w as u32, h as u32));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None, // lossless / aritmetic: datele senzorului, nu o imagine de afișat
            0xD8 | 0xD9 | 0xDA | 0x00 | 0x01 | 0xD0..=0xD7 => return None, // SOS/EOI/RST înainte de SOF: nu e un antet valid
            _ => {
                let len = u16::from_be_bytes([*d.get(p + 2)?, *d.get(p + 3)?]) as usize;
                if len < 2 {
                    return None;
                }
                p += 2 + len;
            }
        }
    }
    None
}

/// Cel mai mare JPEG de afișat din fișierul RAW (după număr de pixeli); `None` dacă nu există niciunul.
pub fn preview(data: &[u8]) -> Option<Preview<'_>> {
    const MIN_PIXELS: u64 = 160 * 120; // sub asta e o miniatură, nu o previzualizare
    let mut best: Option<Preview> = None;
    let mut i = 0;
    while let Some(off) = data[i..].iter().position(|&b| b == 0xFF) {
        let at = i + off;
        i = at + 1;
        if data.get(at + 1) != Some(&0xD8) || data.get(at + 2) != Some(&0xFF) {
            continue;
        }
        if let Some((w, h)) = jpeg_size(&data[at..]) {
            let px = w as u64 * h as u64;
            if px >= MIN_PIXELS && best.as_ref().is_none_or(|b| px > b.w as u64 * b.h as u64) {
                best = Some(Preview { jpeg: &data[at..], w, h });
            }
        }
    }
    best
}

/// Orientarea EXIF de aplicat: cea din fișierul RAW; dacă acolo e „normal”/lipsă, cea din JPEG-ul încorporat (niciodată ambele).
fn orientation(raw: &ExifMeta, jpeg: &[u8]) -> u32 {
    if raw.orientation != 1 {
        raw.orientation
    } else {
        exif_meta::read(jpeg).orientation
    }
}

/// Metadatele pozei: data și GPS din RAW, cu JPEG-ul încorporat ca rezervă (la CR3/RAF containerul nu se citește ca TIFF).
pub fn meta(data: &[u8], pv: &Preview) -> ExifMeta {
    let mut m = exif_meta::read(data);
    if m.taken.is_none() || m.gps.is_none() {
        let p = exif_meta::read(pv.jpeg);
        m.taken = m.taken.or(p.taken);
        m.gps = m.gps.or(p.gps);
    }
    m.orientation = orientation(&m, pv.jpeg);
    m
}

/// Decodează previzualizarea și aplică orientarea `m.orientation` (din `meta`). `None` = JPEG corupt.
pub fn decode_preview(pv: &Preview, m: &ExifMeta) -> Option<RgbImage> {
    // panică într-un decodor de JPEG pe un fișier corupt = „nedecodabil”, nu un thread mort
    let img = std::panic::catch_unwind(|| -> Option<image::DynamicImage> {
        use image::ImageDecoder;
        let dec = image::ImageReader::with_format(std::io::Cursor::new(pv.jpeg), image::ImageFormat::Jpeg).into_decoder().ok()?;
        let (w, h) = dec.dimensions();
        crate::media::check_pixels(w, h).ok()?; // antet ostil: fără alocare de zeci de GB
        image::DynamicImage::from_decoder(dec).ok()
    })
    .ok()??;
    let mut img = img;
    if let Some(o) = image::metadata::Orientation::from_exif(m.orientation as u8) {
        img.apply_orientation(o);
    }
    Some(img.to_rgb8())
}

/// Imaginea de afișat, cu orientarea aplicată, plus metadatele. `None` = nu s-a găsit o previzualizare decodabilă.
pub fn decode(data: &[u8]) -> Option<(RgbImage, ExifMeta)> {
    let pv = preview(data)?;
    let m = meta(data, &pv);
    Some((decode_preview(&pv, &m)?, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]));
        crate::media::encode_jpeg(&img, 80).unwrap()
    }

    /// „RAW” sintetic: zgomot, un SOF3 (date senzor), o miniatură, din nou zgomot, previzualizarea mare.
    fn fake_raw() -> Vec<u8> {
        let mut d = b"II*\0 senzor... ".to_vec();
        d.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xC3, 0x00, 0x0B, 0x08, 0x0F, 0xA0, 0x13, 0x88, 0x01, 0x00, 0x11, 0x00]); // lossless 5000x4000
        d.extend_from_slice(&[0xFF; 3]);
        d.extend(jpeg(64, 48));
        d.extend_from_slice(b"\0\0 mai mult zgomot \xFF\xD8\x00");
        d.extend(jpeg(320, 240));
        d
    }

    #[test]
    fn picks_the_largest_displayable_jpeg_and_skips_sensor_data() {
        let d = fake_raw();
        let p = preview(&d).expect("previzualizare");
        assert_eq!((p.w, p.h), (320, 240));
        let (img, _) = decode(&d).expect("decodare");
        assert_eq!(img.dimensions(), (320, 240));
    }

    #[test]
    fn file_without_a_usable_jpeg_has_no_preview() {
        assert!(preview(b"II*\0 nimic de afisat aici").is_none());
        assert!(preview(&jpeg(40, 30)).is_none(), "sub pragul de miniatură");
        assert!(preview(&[]).is_none());
        let mut lossless = vec![0xFF, 0xD8, 0xFF, 0xC3, 0x00, 0x0B, 0x08, 0x0F, 0xA0, 0x13, 0x88, 0x01, 0x00, 0x11, 0x00];
        lossless.extend_from_slice(&[0; 32]);
        assert!(preview(&lossless).is_none());
    }

    #[test]
    fn truncated_headers_do_not_panic() {
        let full = jpeg(320, 240);
        for cut in 0..40 {
            let mut d = b"xx".to_vec();
            d.extend_from_slice(&full[..cut]);
            let _ = preview(&d);
        }
    }
}
