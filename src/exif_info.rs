//! „Cameră și setări” pentru lightbox: rânduri [etichetă, valoare] din EXIF, citite la cerere din fișier.
//! Se afișează doar ce există (fără șiruri goale). Textele vin din fișiere și sunt NESIGURE: interfața le pune doar cu textContent.

use chrono::{Local, NaiveDateTime, TimeZone};
use exif::{Exif, In, Reader, Tag, Value};
use std::io::Cursor;
use std::path::Path;

use crate::video;

const MAX_TEXT: usize = 120;

pub type Row = [String; 2];

fn row(a: &str, b: String) -> Row {
    [a.to_string(), b]
}

/// Șir curat dintr-o valoare EXIF: fără NUL-uri, spații comprimate, trunchiat.
pub fn clean_text(s: &str) -> String {
    let c = s.replace('\0', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if c.chars().count() <= MAX_TEXT {
        c
    } else {
        format!("{}…", c.chars().take(MAX_TEXT - 1).collect::<String>())
    }
}

/// Octeți EXIF -> text: UTF-8 dacă e valid, altfel Latin-1 (cum scriu multe aparate/programe; Pillow citește Latin-1).
pub fn decode_text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

fn text(ex: &Exif, tag: Tag) -> String {
    match ex.get_field(tag, In::PRIMARY).map(|f| &f.value) {
        Some(Value::Ascii(v)) => v.first().map(|b| clean_text(&decode_text(b))).unwrap_or_default(),
        Some(Value::Byte(b)) | Some(Value::Undefined(b, _)) => clean_text(&decode_text(b)),
        _ => String::new(),
    }
}

/// float dintr-un rațional/număr EXIF (primul element) sau None; fără NaN / inf.
fn num(ex: &Exif, tag: Tag) -> Option<f64> {
    let f = ex.get_field(tag, In::PRIMARY)?;
    let v = match &f.value {
        Value::Rational(r) => r.first().map(|x| x.to_f64()),
        Value::SRational(r) => r.first().map(|x| x.to_f64()),
        Value::Short(s) => s.first().map(|x| *x as f64),
        Value::Long(s) => s.first().map(|x| *x as f64),
        Value::SShort(s) => s.first().map(|x| *x as f64),
        Value::SLong(s) => s.first().map(|x| *x as f64),
        Value::Byte(s) => s.first().map(|x| *x as f64),
        Value::Float(s) => s.first().map(|x| *x as f64),
        Value::Double(s) => s.first().copied(),
        _ => None,
    }?;
    v.is_finite().then_some(v)
}

/// Ca `%g` din C (6 cifre semnificative, fără zerouri de coadă).
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().log10().floor() as i32;
    if !(-4..6).contains(&exp) {
        // notație științifică, ca %g
        let s = format!("{:.5e}", x);
        let (m, e) = s.split_once('e').unwrap();
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        let e: i32 = e.parse().unwrap_or(0);
        return format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (5 - exp).max(0) as usize;
    let s = format!("{:.*}", decimals, x);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn shutter(t: Option<f64>) -> String {
    match t {
        Some(t) if t > 0.0 => {
            if t >= 1.0 {
                format!("{} s", fmt_g(t))
            } else {
                format!("1/{} s", ((1.0 / t).round() as i64).max(1))
            }
        }
        _ => String::new(),
    }
}

fn camera(make: &str, model: &str) -> String {
    if !model.is_empty() && !make.is_empty() && model.to_lowercase().starts_with(&make.to_lowercase()) {
        return model.to_string(); // „Canon” + „Canon EOS R5” -> „Canon EOS R5”
    }
    format!("{make} {model}").trim().to_string()
}

fn fmt_local(ts: f64, with_secs: bool) -> Option<String> {
    Local.timestamp_opt(ts as i64, 0).single().map(|d| d.format(if with_secs { "%Y-%m-%d %H:%M:%S" } else { "%Y-%m-%d %H:%M" }).to_string())
}

/// „Data și ora”: data din EXIF; altfel data fișierului (`taken`).
fn date_row(raw: &[(String, &str)], offset: &str, taken: Option<f64>) -> Option<String> {
    for (value, note) in raw {
        let v: String = value.chars().take(19).collect();
        if let Ok(dt) = NaiveDateTime::parse_from_str(&v, "%Y:%m:%d %H:%M:%S") {
            let off = if offset.is_empty() { String::new() } else { format!(" (UTC{offset})") };
            return Some(format!("{}{} · {note}", dt.format("%Y-%m-%d %H:%M:%S"), off));
        }
    }
    taken.filter(|t| *t != 0.0).and_then(|t| fmt_local(t, false)).map(|s| format!("{s} · data fișierului"))
}

fn duration(sec: f64) -> String {
    let s = sec.round() as i64;
    let (h, rem) = (s / 3600, s % 3600);
    let (m, s) = (rem / 60, rem % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

pub fn describe_video(path: &Path, taken: Option<f64>) -> Vec<Row> {
    let Ok(p) = video::probe(path, taken) else {
        let mut rows: Vec<Row> = date_row(&[], "", taken).map(|d| row("Data și ora", d)).into_iter().collect();
        rows.push(row("Format", "Nu pot citi metadatele videoclipului".into()));
        return rows;
    };
    let mut rows: Vec<Row> = vec![];
    if let Some(t) = fmt_local(p.taken, p.taken_src == "metadate") {
        rows.push(row("Data și ora", if p.taken_src == "metadate" { format!("{t} · din metadate") } else { format!("{t} · data fișierului") }));
    }
    rows.push(row("Durată", duration(p.duration)));
    rows.push(row("Rezoluție video", format!("{} × {}{}", p.w, p.h, p.fps.map(|f| format!(" · {} fps", fmt_g(f))).unwrap_or_default())));
    rows.push(row(
        "Codec",
        format!("Video {} · {}", clean_text(&p.vcodec), p.acodec.as_ref().map(|a| format!("audio {}", clean_text(a))).unwrap_or_else(|| "fără sunet".into())),
    ));
    if let Some(b) = p.bitrate.filter(|b| *b != 0) {
        rows.push(row("Bitrate", format!("{:.1} Mb/s", b as f64 / 1e6)));
    }
    let cam = camera(&clean_text(&p.make), &clean_text(&p.model));
    if !cam.is_empty() {
        rows.push(row("Dispozitiv", cam));
    }
    rows
}

fn read_exif(path: &Path) -> Option<Exif> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let data = std::fs::read(path).ok()?;
    if ext == "heic" || ext == "heif" {
        let raw = heic::DecoderConfig::new().extract_exif(&data).ok()??;
        return Reader::new().read_raw(raw.to_vec()).ok();
    }
    let parsed = Reader::new().read_from_container(&mut Cursor::new(&data)).ok();
    if parsed.is_none() && crate::raw::is_raw(path) {
        // CR3/RAF etc.: containerul nu e TIFF, dar JPEG-ul încorporat are EXIF
        let pv = crate::raw::preview(&data)?;
        return Reader::new().read_from_container(&mut Cursor::new(pv.jpeg)).ok();
    }
    parsed
}

fn program_name(p: i64) -> Option<&'static str> {
    Some(match p {
        1 => "Manual",
        2 => "Program normal",
        3 => "Prioritate diafragmă",
        4 => "Prioritate obturator",
        _ => return None,
    })
}

/// [[etichetă, valoare], ...]; la un fișier fără EXIF sau ilizibil rămâne doar „Data și ora” (din data fișierului).
pub fn describe(path: &Path, taken: Option<f64>) -> Vec<Row> {
    if video::is_video(&path.to_string_lossy()) && video::available() {
        return describe_video(path, taken);
    }
    let ex = read_exif(path);
    let mut rows: Vec<Row> = vec![];
    let Some(ex) = ex else {
        rows.extend(date_row(&[], "", taken).map(|d| row("Data și ora", d)));
        return rows;
    };
    let mut add = |label: &str, v: String| {
        if !v.is_empty() {
            rows.push(row(label, v));
        }
    };
    let raw = [
        (text(&ex, Tag::DateTimeOriginal), "din EXIF"),
        (text(&ex, Tag::DateTimeDigitized), "din EXIF"),
        (text(&ex, Tag::DateTime), "din EXIF (data modificării)"),
    ];
    add("Data și ora", date_row(&raw, &text(&ex, Tag::OffsetTimeOriginal), taken).unwrap_or_default());
    add("Dispozitiv", camera(&text(&ex, Tag::Make), &text(&ex, Tag::Model)));
    add("Obiectiv", text(&ex, Tag::LensModel));

    let (f, iso) = (num(&ex, Tag::FNumber), num(&ex, Tag::PhotographicSensitivity));
    let expo: Vec<String> = [
        shutter(num(&ex, Tag::ExposureTime)),
        f.filter(|f| *f > 0.0).map(|f| format!("f/{}", fmt_g(f))).unwrap_or_default(),
        iso.filter(|i| *i > 0.0).map(|i| format!("ISO {}", i as i64)).unwrap_or_default(),
    ]
    .into_iter()
    .filter(|x| !x.is_empty())
    .collect();
    add("Expunere", expo.join(" · "));

    if let Some(fl) = num(&ex, Tag::FocalLength).filter(|f| *f > 0.0) {
        let eq = num(&ex, Tag::FocalLengthIn35mmFilm).filter(|e| *e > 0.0);
        add("Distanță focală", format!("{} mm{}", fmt_g(fl), eq.map(|e| format!(" (≈ {} mm echiv. 35 mm)", e as i64)).unwrap_or_default()));
    }
    if let Some(b) = num(&ex, Tag::ExposureBiasValue).filter(|b| b.abs() > 0.01) {
        add("Corecție expunere", format!("{b:+.1} EV"));
    }
    if let Some(p) = num(&ex, Tag::ExposureProgram) {
        add("Mod expunere", program_name(p as i64).unwrap_or("").to_string());
    }
    if let Some(fl) = num(&ex, Tag::Flash) {
        add("Bliț", if (fl as i64) & 1 != 0 { "Declanșat" } else { "Nedeclanșat" }.to_string());
    }
    if let Some(wb) = num(&ex, Tag::WhiteBalance).filter(|w| *w == 0.0 || *w == 1.0) {
        add("Balans alb", if wb == 0.0 { "Automat" } else { "Manual" }.to_string());
    }
    add("Software", text(&ex, Tag::Software));
    add("Autor", text(&ex, Tag::Artist));
    add("Drepturi", text(&ex, Tag::Copyright));
    add("Descriere", text(&ex, Tag::ImageDescription));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_format_like_python() {
        // valori verificate cu f"{x:g}"
        for (x, want) in [(2.0, "2"), (1.8, "1.8"), (2.8, "2.8"), (24.0, "24"), (0.5, "0.5"), (4.38, "4.38"), (6.9, "6.9"), (30.0, "30"), (1234567.0, "1.23457e+06"), (0.00001, "1e-05")] {
            assert_eq!(fmt_g(x), want, "{x}");
        }
    }

    #[test]
    fn shutter_camera_text_duration() {
        assert_eq!(shutter(Some(0.004)), "1/250 s");
        assert_eq!(shutter(Some(2.5)), "2.5 s");
        assert_eq!(shutter(Some(30.0)), "30 s");
        assert_eq!(shutter(None), "");
        assert_eq!(camera("Canon", "Canon EOS R5"), "Canon EOS R5");
        assert_eq!(camera("Google", "Pixel 7"), "Google Pixel 7");
        assert_eq!(camera("", "X"), "X");
        assert_eq!(clean_text("  a \0 b\t\nc "), "a b c");
        assert_eq!(clean_text(&"x".repeat(300)).chars().count(), 120);
        assert_eq!(duration(59.6), "1:00");
        assert_eq!(duration(3725.0), "1:02:05");
    }

    #[test]
    fn date_row_priority() {
        let raw = [("2024:05:06 07:08:09".to_string(), "din EXIF")];
        assert_eq!(date_row(&raw, "+03:00", Some(1.0)).unwrap(), "2024-05-06 07:08:09 (UTC+03:00) · din EXIF");
        let bad = [("nu e dată".to_string(), "din EXIF")];
        assert!(date_row(&bad, "", Some(1_700_000_000.0)).unwrap().ends_with("· data fișierului"));
        assert!(date_row(&bad, "", None).is_none());
    }

    #[test]
    fn unreadable_file_gives_only_file_date() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("x.jpg");
        std::fs::write(&p, b"nu e imagine").unwrap();
        let rows = describe(&p, Some(1_700_000_000.0));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "Data și ora");
        assert!(describe(&tmp.path().join("lipsa.jpg"), None).is_empty());
    }
}
