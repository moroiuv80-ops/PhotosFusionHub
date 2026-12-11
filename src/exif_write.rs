//! PNG lipsește intenționat: little_exif îl scrie doar ca zTXt, ilizibil pentru kamadak-exif (datele s-ar pierde la reindexare).
//! Scrie data fotografierii și coordonatele GPS direct în EXIF-ul fișierului (JPEG, WebP, TIFF).
//! Scrierea e atomică: fișier temporar lângă original, apoi redenumire; mtime-ul originalului se păstrează.

use chrono::{Datelike, Local, TimeZone};
use little_exif::exif_tag::ExifTag;
use little_exif::filetype::FileExtension;
use little_exif::metadata::Metadata;
use little_exif::rational::uR64;
use std::io::{Cursor, Write};
use std::path::Path;

/// Anii acceptați la scriere: în afara lor e aproape sigur o greșeală de tastare, iar un an de 5 cifre nu se mai citește la reindexare.
pub const YEARS: std::ops::RangeInclusive<i32> = 1900..=2100;

/// Tipul de fișier în care știm să scriem EXIF, după extensie; `None` pentru HEIC, GIF, BMP, video etc.
fn kind(path: &Path) -> Option<FileExtension> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(FileExtension::JPEG),
        "webp" => Some(FileExtension::WEBP),
        "tif" | "tiff" => Some(FileExtension::TIFF),
        _ => None,
    }
}

pub fn supported(path: &Path) -> bool {
    kind(path).is_some()
}

fn dms(deg: f64) -> Vec<uR64> {
    let d = deg.floor();
    let m = ((deg - d) * 60.0).floor();
    let s = (deg - d - m / 60.0) * 3600.0;
    vec![uR64::from(d), uR64::from(m), uR64::from(s)]
}

/// Dimensiunile din antetul imaginii (fără decodarea pixelilor); `None` dacă antetul nu se poate citi.
fn dims(buf: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(Cursor::new(buf)).with_guessed_format().ok()?.into_dimensions().ok()
}

/// Ce am scris trebuie să se citească înapoi exact cum o va face reindexarea, iar imaginea să aibă aceleași dimensiuni; altfel originalul rămâne neatins.
fn verify(buf: &[u8], before: Option<(u32, u32)>, taken: Option<f64>, gps: Option<(f64, f64)>) -> Result<(), String> {
    if dims(buf) != before {
        return Err("verificare eșuată: fișierul rezultat nu se mai citește la fel; originalul a rămas neschimbat".into());
    }
    let m = crate::exif_meta::read(buf);
    let bad_date = taken.is_some() && m.taken != taken;
    let bad_gps = gps.is_some_and(|(la, lo)| m.gps.is_none_or(|(a, o)| (a - la).abs() > 1e-4 || (o - lo).abs() > 1e-4));
    if bad_date || bad_gps {
        return Err("verificare eșuată: valorile scrise nu se citesc înapoi; originalul a rămas neschimbat".into());
    }
    Ok(())
}

/// Setează `taken` (timestamp local) și/sau `gps` (lat, lon); `None` lasă câmpul neatins.
pub fn set(path: &Path, taken: Option<f64>, gps: Option<(f64, f64)>) -> Result<(), String> {
    let ft = kind(path).ok_or("format neacceptat (doar JPEG, WebP, TIFF)")?;
    if let Some((lat, lon)) = gps {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || (lat == 0.0 && lon == 0.0) {
            return Err("coordonate invalide".into());
        }
    }
    let mut buf = std::fs::read(path).map_err(|e| e.to_string())?;
    let before = dims(&buf);
    let mut expect = None;
    // fișier fără EXIF: pornim de la metadate goale
    let mut md = Metadata::new_from_vec(&buf, ft).unwrap_or_else(|_| Metadata::new());
    if let Some(t) = taken {
        let dt = Local.timestamp_opt(t as i64, 0).single().ok_or("dată invalidă")?;
        if !YEARS.contains(&dt.year()) {
            return Err(format!("dată invalidă: anul trebuie să fie între {} și {}", YEARS.start(), YEARS.end()));
        }
        let txt = dt.format("%Y:%m:%d %H:%M:%S").to_string();
        expect = Some(crate::exif_meta::parse_exif_date(&txt).ok_or("dată invalidă")?);
        md.set_tag(ExifTag::DateTimeOriginal(txt));
    }
    if let Some((lat, lon)) = gps {
        md.set_tag(ExifTag::GPSLatitudeRef((if lat < 0.0 { "S" } else { "N" }).into()));
        md.set_tag(ExifTag::GPSLatitude(dms(lat.abs())));
        md.set_tag(ExifTag::GPSLongitudeRef((if lon < 0.0 { "W" } else { "E" }).into()));
        md.set_tag(ExifTag::GPSLongitude(dms(lon.abs())));
    }
    md.write_to_vec(&mut buf, ft).map_err(|e| e.to_string())?;
    verify(&buf, before, expect, gps)?;

    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let tmp = path.with_extension(format!("{}.pfhtmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&buf)?;
        if let Some(m) = mtime {
            f.set_modified(m)?;
        }
        f.sync_all()?; // pe disc înainte de înlocuirea originalului: o cădere de curent nu lasă un fișier trunchiat
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exif_meta;

    fn sample(ext: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(format!("a.{ext}"));
        image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30])).save(&p).unwrap();
        (dir, p)
    }

    #[test]
    fn roundtrip_date_and_gps() {
        let t = exif_meta::parse_exif_date("2021:06:15 10:20:30").unwrap();
        for ext in ["jpg", "tif", "webp"] {
            let (_d, p) = sample(ext);
            set(&p, Some(t), Some((47.151726, -27.587))).unwrap_or_else(|e| panic!("{ext}: {e}"));
            let m = exif_meta::read(&std::fs::read(&p).unwrap());
            assert_eq!(m.taken, Some(t), "{ext}");
            let (la, lo) = m.gps.unwrap_or_else(|| panic!("{ext}: fără gps"));
            assert!((la - 47.151726).abs() < 1e-5 && (lo + 27.587).abs() < 1e-5, "{ext}: {la} {lo}");
        }
    }

    #[test]
    fn rejects_unsupported_and_bad_coords() {
        assert!(set(Path::new("x.heic"), Some(1.0), None).is_err());
        let (_d, p) = sample("jpg");
        assert!(set(&p, None, Some((91.0, 0.0))).is_err());
        assert!(set(&p, None, Some((0.0, 0.0))).is_err());
    }

    #[test]
    fn years_outside_1900_2100_are_refused_and_the_original_is_untouched() {
        let (d, p) = sample("jpg");
        let before = std::fs::read(&p).unwrap();
        for year in [1899, 2101, 12345] {
            let t = Local.with_ymd_and_hms(year, 6, 1, 12, 0, 0).unwrap().timestamp() as f64;
            let e = set(&p, Some(t), None).unwrap_err();
            assert!(e.contains("1900"), "{year}: {e}");
        }
        assert_eq!(std::fs::read(&p).unwrap(), before);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "fără fișier temporar rămas");
        let ok = Local.with_ymd_and_hms(1900, 1, 2, 12, 0, 0).unwrap().timestamp() as f64;
        set(&p, Some(ok), None).unwrap();
    }

    #[test]
    fn verify_rejects_what_would_not_read_back() {
        let (_d, p) = sample("jpg");
        let buf = std::fs::read(&p).unwrap();
        let dm = dims(&buf);
        assert!(dm.is_some());
        assert!(verify(&buf, dm, Some(1.0), None).is_err(), "fișier fără dată");
        assert!(verify(&buf, dm, None, Some((47.0, 27.0))).is_err(), "fișier fără GPS");
        assert!(verify(&buf, Some((1, 1)), None, None).is_err(), "dimensiuni schimbate");
        assert!(verify(&buf, dm, None, None).is_ok());
    }
}
