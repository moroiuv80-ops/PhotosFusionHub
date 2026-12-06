//! Videoclipuri: metadate, cadre pentru model și amprentă pe eșantion.
//!
//! În loc de PyAV, folosim `ffprobe` / `ffmpeg` ca procese externe (căutate în FFMPEG_PATH / FFPROBE_PATH, lângă executabil
//! sau în PATH). Fără ele, videoclipurile sunt ignorate, iar imaginile merg ca înainte.
//! Redarea în browser se face direct din fișier, fără conversie (vezi `/api/video/{id}`).

use anyhow::{anyhow, bail, Context, Result};
use blake2::{
    digest::{Update, VariableOutput},
    Blake2bVar,
};
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeZone};
use image::{imageops::FilterType, DynamicImage, RgbImage};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::config;

const MB: u64 = 1 << 20;
const MIN_TS: f64 = 631_152_000.0; // 1990-01-01: datele mai vechi (ex. 1904 = epoca QuickTime 0) nu sunt date reale

pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

fn find_tool(name: &str, env_key: &str) -> Option<PathBuf> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut cands: Vec<PathBuf> = vec![];
    if let Ok(p) = std::env::var(env_key) {
        cands.push(p.into());
    }
    if let Ok(me) = std::env::current_exe() {
        if let Some(d) = me.parent() {
            cands.push(d.join(&exe));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        cands.extend(std::env::split_paths(&path).map(|d| d.join(&exe)));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// `ffmpeg` + `ffprobe`, dacă există și VIDEO != 0.
pub fn tools() -> Option<&'static Tools> {
    static T: OnceLock<Option<Tools>> = OnceLock::new();
    T.get_or_init(|| {
        if std::env::var("VIDEO").as_deref() == Ok("0") {
            return None;
        }
        Some(Tools { ffmpeg: find_tool("ffmpeg", "FFMPEG_PATH")?, ffprobe: find_tool("ffprobe", "FFPROBE_PATH")? })
    })
    .as_ref()
}

pub fn available() -> bool {
    tools().is_some()
}

pub fn is_video(path: &str) -> bool {
    let ext = Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    config::VIDEO_EXTS.contains(&ext.as_str())
}

fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: fără ferestre de consolă care clipesc
    }
    c.stdin(Stdio::null());
    c
}

/// „+41.8931+012.4772/” sau „+41.8931+012.4772+021.0/” -> (lat, lon)
pub fn parse_iso6709(text: &str) -> Option<(f64, f64)> {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r"^\s*([+-]\d+(?:\.\d+)?)([+-]\d+(?:\.\d+)?)").unwrap());
    let m = rx.captures(text)?;
    let (lat, lon): (f64, f64) = (m[1].parse().ok()?, m[2].parse().ok()?);
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || (lat == 0.0 && lon == 0.0) {
        return None;
    }
    let r = |x: f64| (x * 1e6).round() / 1e6;
    Some((r(lat), r(lon)))
}

struct ParsedDt {
    naive: NaiveDateTime,
    offset: Option<FixedOffset>,
}

/// Echivalent `_parse_dt`: ISO 8601 cu „Z” / „+0200” / „+02:00”, cu sau fără fus.
fn parse_dt(raw: &str) -> Option<ParsedDt> {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r"([+-]\d{2})(\d{2})$").unwrap());
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let s = rx.replace(&raw.replace('Z', "+00:00"), "$1:$2").into_owned();
    for cand in [s.clone(), s.replacen(' ', "T", 1)] {
        if let Ok(d) = DateTime::parse_from_rfc3339(&cand) {
            return Some(ParsedDt { naive: d.naive_local(), offset: Some(*d.offset()) });
        }
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(raw, f) {
            return Some(ParsedDt { naive: n, offset: None });
        }
    }
    None
}

fn local_ts(n: &NaiveDateTime) -> Option<f64> {
    Local.from_local_datetime(n).earliest().map(|d| d.timestamp() as f64 + d.timestamp_subsec_nanos() as f64 / 1e9)
}

/// -> (timestamp, sursă). Preferă data locală a filmării (Apple `creationdate`, cu fus); apoi `creation_time` (UTC, convertit
/// în ora calculatorului); la urmă data fișierului. Ca la EXIF, ora „de perete” a locului se păstrează ca atare.
pub fn pick_taken(meta: &HashMap<String, String>, mtime: f64) -> (f64, &'static str) {
    if let Some(dt) = meta.get("com.apple.quicktime.creationdate").and_then(|s| parse_dt(s)) {
        if let Some(ts) = local_ts(&dt.naive) {
            if ts >= MIN_TS {
                return (ts, "metadate");
            }
        }
    }
    if let Some(dt) = meta.get("creation_time").and_then(|s| parse_dt(s)) {
        let ts = match dt.offset {
            Some(off) => off.from_local_datetime(&dt.naive).single().map(|d| d.timestamp() as f64),
            None => local_ts(&dt.naive),
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        if let Some(ts) = ts {
            if ts >= MIN_TS && ts <= now + 172_800.0 {
                return (ts, "metadate");
            }
        }
    }
    (mtime, "fișier")
}

#[derive(Debug, Clone)]
pub struct Probe {
    pub duration: f64,
    pub w: u32,
    pub h: u32,
    pub rotation: i64,
    pub fps: Option<f64>,
    pub vcodec: String,
    pub acodec: Option<String>,
    pub bitrate: Option<i64>,
    pub taken: f64,
    pub taken_src: &'static str,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub make: String,
    pub model: String,
}

fn str_of(v: &Value) -> Option<String> {
    v.as_str().map(String::from).or_else(|| v.as_i64().map(|n| n.to_string()))
}

fn tags_of(v: &Value) -> Vec<(String, String)> {
    v.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), str_of(v)?))).collect()).unwrap_or_default()
}

fn parse_rate(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (b != 0.0 && a != 0.0).then(|| ((a / b) * 100.0).round() / 100.0)
}

/// Metadate dintr-o ieșire `ffprobe -print_format json` (separat pentru teste).
pub fn probe_from_json(j: &Value, mtime: f64) -> Result<Probe> {
    let streams = j["streams"].as_array().cloned().unwrap_or_default();
    let v = streams.iter().find(|s| s["codec_type"] == "video").ok_or_else(|| anyhow!("fără flux video"))?;
    let a = streams.iter().find(|s| s["codec_type"] == "audio");
    let mut meta: HashMap<String, String> = HashMap::new();
    for src in [&j["format"]["tags"], &v["tags"]] {
        for (k, val) in tags_of(src) {
            meta.entry(k).or_insert(val); // containerul are prioritate (setdefault)
        }
    }
    let f64_of = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64());
    let dur = f64_of(&j["format"]["duration"]).or_else(|| f64_of(&v["duration"])).unwrap_or(0.0);
    let rot = v["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| d["rotation"].as_f64()))
        .or_else(|| meta.get("rotate").and_then(|r| r.parse::<f64>().ok()))
        .map(|r| r.round() as i64)
        .unwrap_or(0)
        .rem_euclid(360);
    let (mut w, mut h) = (v["width"].as_u64().unwrap_or(0) as u32, v["height"].as_u64().unwrap_or(0) as u32);
    if rot == 90 || rot == 270 {
        std::mem::swap(&mut w, &mut h);
    }
    let (taken, src) = pick_taken(&meta, mtime);
    let gps = ["com.apple.quicktime.location.ISO6709", "location", "location-eng"]
        .iter()
        .find_map(|k| meta.get(*k))
        .and_then(|t| parse_iso6709(t));
    Ok(Probe {
        duration: (dur * 100.0).round() / 100.0,
        w,
        h,
        rotation: rot,
        fps: v["avg_frame_rate"].as_str().and_then(parse_rate),
        vcodec: v["codec_name"].as_str().unwrap_or("").to_string(),
        acodec: a.and_then(|s| s["codec_name"].as_str().map(String::from)),
        bitrate: f64_of(&j["format"]["bit_rate"]).map(|b| b as i64),
        taken,
        taken_src: src,
        lat: gps.map(|g| g.0),
        lon: gps.map(|g| g.1),
        make: meta.get("com.apple.quicktime.make").cloned().unwrap_or_default().trim().to_string(),
        model: meta.get("com.apple.quicktime.model").cloned().unwrap_or_default().trim().to_string(),
    })
}

/// Metadatele unui videoclip (eroare dacă nu poate fi deschis / nu are flux video).
pub fn probe(path: &Path, mtime: Option<f64>) -> Result<Probe> {
    let t = tools().ok_or_else(|| anyhow!("ffprobe indisponibil"))?;
    let out = command(&t.ffprobe)
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .context("rulare ffprobe")?;
    if !out.status.success() {
        bail!("ffprobe a eșuat: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let j: Value = serde_json::from_slice(&out.stdout)?;
    let mt = match mtime {
        Some(m) => m,
        None => std::fs::metadata(path)?.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_secs_f64(),
    };
    probe_from_json(&j, mt)
}

/// Cadre RGB din momentele `fractions` (0..1 din durată). `ffmpeg` aplică singur rotația din matricea de afișare. Un moment la
/// care nu se poate citi un cadru se sare; eroare dacă nu iese niciun cadru. Se ia primul cadru de după cheia
/// de căutare (`-noaccurate_seek`), nu cadrul exact.
pub fn grab(path: &Path, fractions: &[f64], max_side: u32) -> Result<Vec<RgbImage>> {
    let dur = probe(path, Some(0.0)).map(|p| p.duration).unwrap_or(0.0);
    grab_known(path, dur, fractions, max_side)
}

/// Ca `grab`, dar cu durata deja cunoscută (de la `probe`): nu mai rulează încă un `ffprobe` pe același fișier.
///
/// Notă (măsurat pe clipuri reale și sintetice): NU adăuga `-skip_frame nokey` (4× mai rapid, dar întoarce același cadru-cheie
/// pentru mai multe momente și uneori niciun cadru) și nu schimba PNG-ul în BMP (același timp). Costul e decodarea până la
/// momentul cerut, ~1 s/cadru la 4K pe 4 nuclee.
pub fn grab_known(path: &Path, dur: f64, fractions: &[f64], max_side: u32) -> Result<Vec<RgbImage>> {
    let t = tools().ok_or_else(|| anyhow!("ffmpeg indisponibil"))?;
    let one = |secs: f64| -> Option<RgbImage> {
        let out = command(&t.ffmpeg)
            .args(["-v", "error", "-noaccurate_seek", "-ss", &format!("{secs:.3}"), "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
            .output()
            .ok()?;
        if out.stdout.is_empty() {
            return None;
        }
        let img = image::load_from_memory(&out.stdout).ok()?;
        Some(fit(&img, max_side))
    };
    let mut frames: Vec<RgbImage> = fractions.iter().filter_map(|f| one(f.clamp(0.0, 0.99) * dur)).collect();
    if frames.is_empty() {
        // clip foarte scurt / seek imposibil: primul cadru
        frames.extend(one(0.0));
    }
    if frames.is_empty() {
        bail!("nu pot citi niciun cadru");
    }
    Ok(frames)
}

fn fit(img: &DynamicImage, max_side: u32) -> RgbImage {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w.max(h) <= max_side {
        return rgb;
    }
    let s = max_side as f64 / w.max(h) as f64;
    image::imageops::resize(&rgb, ((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1), FilterType::CatmullRom)
}

/// Amprentă pe eșantion pentru fișiere mari: dimensiunea + 4 MB de la început, mijloc și sfârșit. Prefix „s” (nu se
/// confundă cu amprenta completă a unei imagini). 32 de caractere, ca restul amprentelor.
pub fn sample_hash(path: &Path, size: u64) -> std::io::Result<String> {
    let mut h = Blake2bVar::new(16).expect("lungime validă");
    h.update(size.to_string().as_bytes());
    let mut f = std::fs::File::open(path)?;
    for off in [0, (size / 2).saturating_sub(2 * MB), size.saturating_sub(4 * MB)] {
        f.seek(SeekFrom::Start(off))?;
        let mut buf = Vec::with_capacity((4 * MB) as usize);
        (&mut f).take(4 * MB).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    let mut out = [0u8; 16];
    h.finalize_variable(&mut out).expect("buffer de 16 octeți");
    let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("s{}", &hex[..31]))
}

/// Momentele (0..1) din care se iau cadrele pentru vectorul clipului: 4 cadre -> 15/40/65/90% din durată.
pub fn fractions(n: u32) -> Vec<f64> {
    if n <= 1 {
        return vec![0.5];
    }
    (0..n).map(|i| ((0.15 + i as f64 * 0.75 / (n - 1) as f64) * 1000.0).round() / 1000.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Clip sintetic (ffmpeg `testsrc2`) în `dir`; `None` fără ffmpeg.
    fn synthetic_clip(dir: &Path, size: &str, secs: u32) -> Option<PathBuf> {
        let t = tools()?;
        let clip = dir.join("clip.mp4");
        let ok = command(&t.ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", &format!("testsrc2=size={size}:rate=30"), "-t", &secs.to_string(), "-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status()
            .ok()?
            .success();
        ok.then_some(clip)
    }

    #[test]
    fn grab_known_gives_the_same_frames_as_grab() {
        let dir = tempfile::tempdir().unwrap();
        let Some(clip) = synthetic_clip(dir.path(), "320x180", 4) else { return }; // fără ffmpeg: testul nu se aplică
        let fr = fractions(4);
        let dur = probe(&clip, Some(0.0)).unwrap().duration;
        let (a, b) = (grab(&clip, &fr, 1024).unwrap(), grab_known(&clip, dur, &fr, 1024).unwrap());
        assert_eq!(a.len(), 4);
        assert!(a.iter().zip(&b).all(|(x, y)| x.as_raw() == y.as_raw()));
    }

    fn meta(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn iso6709() {
        assert_eq!(parse_iso6709("+41.8931+012.4772/"), Some((41.8931, 12.4772)));
        assert_eq!(parse_iso6709("+41.8931+012.4772+021.0/"), Some((41.8931, 12.4772)));
        assert_eq!(parse_iso6709("-33.86-151.21/"), Some((-33.86, -151.21)));
        assert_eq!(parse_iso6709("+00.0+000.0/"), None); // GPS neinițializat
        assert_eq!(parse_iso6709("+95.0+010.0/"), None);
        assert_eq!(parse_iso6709("gunoi"), None);
    }

    #[test]
    fn taken_priority_and_fallbacks() {
        // valori produse de video.pick_taken (ora locală a calculatorului): data Apple = ora de perete, fără fus
        let (ts, src) = pick_taken(&meta(&[("com.apple.quicktime.creationdate", "2023-07-15T10:20:30+0300")]), 5.0);
        assert_eq!(src, "metadate");
        let back = Local.timestamp_opt(ts as i64, 0).unwrap().format("%Y-%m-%d %H:%M:%S").to_string();
        assert_eq!(back, "2023-07-15 10:20:30");
        // creation_time (UTC) = un moment fix în timp
        let (ts, src) = pick_taken(&meta(&[("creation_time", "2018-08-29T16:06:03.000000Z")]), 5.0);
        assert_eq!((ts, src), (1535558763.0, "metadate"));
        // 1904 (epoca QuickTime 0) și viitorul îndepărtat nu sunt date reale
        assert_eq!(pick_taken(&meta(&[("creation_time", "1904-01-01T00:00:00.000000Z")]), 7.0), (7.0, "fișier"));
        assert_eq!(pick_taken(&meta(&[("creation_time", "2999-01-01T00:00:00Z")]), 7.0), (7.0, "fișier"));
        assert_eq!(pick_taken(&meta(&[]), 9.0), (9.0, "fișier"));
        assert_eq!(pick_taken(&meta(&[("creation_time", "nu e dată")]), 9.0), (9.0, "fișier"));
    }

    #[test]
    fn probe_json_rotation_and_dims() {
        let j = json!({
            "format": {"duration": "2.932722", "bit_rate": "17260677", "tags": {"creation_time": "2018-08-29T16:06:03.000000Z"}},
            "streams": [
                {"codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080, "avg_frame_rate": "7920000/265091",
                 "side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}]},
                {"codec_type": "audio", "codec_name": "aac"}
            ]
        });
        let p = probe_from_json(&j, 1.0).unwrap();
        assert_eq!((p.w, p.h, p.rotation), (1080, 1920, 270)); // rotația se aplică la dimensiuni
        assert_eq!((p.duration, p.fps, p.acodec.as_deref(), p.bitrate), (2.93, Some(29.88), Some("aac"), Some(17260677)));
        assert_eq!((p.taken, p.taken_src), (1535558763.0, "metadate"));
        assert!(probe_from_json(&json!({"streams": [{"codec_type": "audio"}]}), 1.0).is_err());
    }

    #[test]
    fn frame_fractions_like_python() {
        assert_eq!(fractions(4), vec![0.15, 0.4, 0.65, 0.9]);
        assert_eq!(fractions(1), vec![0.5]);
        assert_eq!(fractions(2), vec![0.15, 0.9]);
    }

    #[test]
    fn sample_hash_is_deterministic_and_prefixed() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("v.bin");
        let data: Vec<u8> = (0..(10 * MB) as usize).map(|i| (i % 253) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let h = sample_hash(&p, data.len() as u64).unwrap();
        assert_eq!((h.len(), h.starts_with('s')), (32, true));
        assert_eq!(h, sample_hash(&p, data.len() as u64).unwrap());
        // o modificare în mijloc (în eșantion) schimbă amprenta; una în afara eșantionului nu
        let mut d2 = data.clone();
        d2[(5 * MB) as usize] ^= 0xFF;
        std::fs::write(&p, &d2).unwrap();
        assert_ne!(h, sample_hash(&p, d2.len() as u64).unwrap());
    }

    fn data(n: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(n)
    }

    #[test]
    fn real_ffprobe_and_ffmpeg_on_sample_clips() {
        if !available() {
            eprintln!("SKIP: ffmpeg/ffprobe indisponibile");
            return;
        }
        let p = probe(&data("clip.mp4"), Some(1.0)).unwrap();
        assert_eq!((p.w, p.h, p.rotation, p.vcodec.as_str(), p.acodec.as_deref()), (320, 240, 0, "h264", Some("aac")));
        assert!((p.duration - 3.0).abs() < 0.1);
        assert_eq!((p.lat, p.lon), (Some(44.4268), Some(26.1025)));
        assert_eq!((p.taken, p.taken_src), (1689416430.0, "metadate")); // 2023-07-15T10:20:30Z
        // matricea de rotație: 320x240 -> 240x320; cadrele ies deja rotite
        let r = probe(&data("clip_rot90.mp4"), Some(1.0)).unwrap();
        assert_eq!((r.w, r.h, r.rotation), (240, 320, 90));
        let frames = grab(&data("clip_rot90.mp4"), &fractions(4), 1024).unwrap();
        assert_eq!(frames.len(), 4);
        assert_eq!(frames[0].dimensions(), (240, 320));
        // limita de dimensiune
        assert_eq!(grab(&data("clip.mp4"), &[0.5], 100).unwrap()[0].dimensions(), (100, 75));
        // fișier care nu e video
        assert!(probe(&data("scrypt_ref.txt"), Some(1.0)).is_err());
    }
}
