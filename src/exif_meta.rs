//! Metadate EXIF folosite la indexare: data fotografierii, orientarea și coordonatele GPS.

use chrono::{Local, NaiveDateTime, TimeZone};
use exif::{In, Reader, Tag, Value};
use std::io::Cursor;

#[derive(Debug, Default, Clone)]
pub struct ExifMeta {
    /// timestamp UNIX (ora locală, ca `datetime.strptime(...).timestamp()` din Python)
    pub taken: Option<f64>,
    /// valoarea EXIF 1..8 (1 = normal)
    pub orientation: u32,
    pub gps: Option<(f64, f64)>,
}

fn ascii(v: &Value) -> Option<String> {
    match v {
        Value::Ascii(parts) => parts.first().map(|p| String::from_utf8_lossy(p).trim().to_string()),
        _ => None,
    }
}

/// "2025:08:28 16:30:45" -> timestamp local
pub fn parse_exif_date(raw: &str) -> Option<f64> {
    let s: String = raw.trim().chars().take(19).collect();
    let dt = NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S").ok()?;
    Local.from_local_datetime(&dt).earliest().map(|d| d.timestamp() as f64)
}

fn dms(v: &Value) -> Option<f64> {
    match v {
        Value::Rational(r) if r.len() >= 3 => Some(r[0].to_f64() + r[1].to_f64() / 60.0 + r[2].to_f64() / 3600.0),
        _ => None,
    }
}

pub fn read(data: &[u8]) -> ExifMeta {
    match Reader::new().read_from_container(&mut Cursor::new(data)) {
        Ok(ex) => from_exif(&ex),
        Err(_) => ExifMeta { orientation: 1, ..Default::default() },
    }
}

/// Din blocul TIFF brut (cum îl dă decodorul HEIC).
pub fn read_tiff(raw: &[u8]) -> ExifMeta {
    match Reader::new().read_raw(raw.to_vec()) {
        Ok(ex) => from_exif(&ex),
        Err(_) => ExifMeta { orientation: 1, ..Default::default() },
    }
}

fn from_exif(ex: &exif::Exif) -> ExifMeta {
    let mut out = ExifMeta { orientation: 1, ..Default::default() };

    let raw = ex
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .and_then(|f| ascii(&f.value))
        .or_else(|| ex.get_field(Tag::DateTime, In::PRIMARY).and_then(|f| ascii(&f.value)));
    out.taken = raw.as_deref().and_then(parse_exif_date);

    if let Some(o) = ex.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)) {
        if (1..=8).contains(&o) {
            out.orientation = o;
        }
    }

    let (lat, lon) = (
        ex.get_field(Tag::GPSLatitude, In::PRIMARY).and_then(|f| dms(&f.value)),
        ex.get_field(Tag::GPSLongitude, In::PRIMARY).and_then(|f| dms(&f.value)),
    );
    if let (Some(mut lat), Some(mut lon)) = (lat, lon) {
        let rf = |t: Tag, default: char| {
            ex.get_field(t, In::PRIMARY)
                .and_then(|f| ascii(&f.value))
                .and_then(|s| s.chars().next())
                .map(|c| c.to_ascii_uppercase())
                .unwrap_or(default)
        };
        if rf(Tag::GPSLatitudeRef, 'N') == 'S' {
            lat = -lat;
        }
        if rf(Tag::GPSLongitudeRef, 'E') == 'W' {
            lon = -lon;
        }
        let ok = (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && !(lat == 0.0 && lon == 0.0);
        if ok {
            let r = |x: f64| (x * 1e6).round() / 1e6;
            out.gps = Some((r(lat), r(lon)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exif_dates() {
        let t = parse_exif_date("2025:08:28 16:30:45").unwrap();
        let back = Local.timestamp_opt(t as i64, 0).unwrap().format("%Y-%m-%d %H:%M:%S").to_string();
        assert_eq!(back, "2025-08-28 16:30:45");
        assert!(parse_exif_date("nu e dată").is_none());
        assert!(parse_exif_date("0000:00:00 00:00:00").is_none());
    }

    #[test]
    fn no_exif_gives_defaults() {
        let m = read(b"not an image");
        assert_eq!(m.orientation, 1);
        assert!(m.taken.is_none() && m.gps.is_none());
    }
}
