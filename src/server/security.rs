//! Protecții pentru o aplicație locală deschisă dintr-un browser:
//! DNS rebinding (Host), CSRF (Origin + Sec-Fetch-Site + antetul `X-PFH`), clickjacking/CSP, acces din rețea (LAN)
//! cu sesiuni în cookie HttpOnly, limitarea încercărilor de login, roluri admin / editor / viewer.

use crate::util::{now};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use regex::Regex;
use scrypt::Params;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use subtle::ConstantTimeEq;

use super::AppState;
use crate::config::Config;
use crate::logbus::log;

pub const COOKIE: &str = "pfh_session";
const LOCAL_NAMES: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];
const PROXY_HEADERS: [&str; 4] = ["x-forwarded-for", "forwarded", "x-real-ip", "x-forwarded-host"];
const MAX_FAILS: u32 = 5;
const LOCK_SECONDS: f64 = 300.0;
/// Eșecurile mai vechi de atât nu se mai adună (înainte, 5 greșeli răzlețe în luni de zile blocau contul 5 minute) și intrarea se uită.
const FAIL_WINDOW: f64 = 900.0;
/// Verificări scrypt simultane: fiecare ține ~16 MiB și un thread blocant, iar login-ul e deschis oricui de pe LAN.
static SCRYPT_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
const CSP: &str = "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; \
connect-src 'self'; font-src 'self'; media-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const HEADERS: [(&str, &str); 6] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-resource-policy", "same-origin"),
    ("content-security-policy", CSP),
    ("permissions-policy", "camera=(), microphone=(), geolocation=(), payment=()"),
];
/// Ce poate vedea un client din rețea în modul doar-citire (GET); restul rutelor API sunt blocate.
const RO_GET_PREFIXES: [&str; 21] = [
    "/api/status", "/api/settings", "/api/photos", "/api/search", "/api/similar/", "/api/saved", "/api/events", "/api/tree",
    "/api/timeline", "/api/places", "/api/tags", "/api/photo/", "/api/albums", "/api/thumb/", "/api/image/", "/api/video/",
    "/api/people", "/api/face/", "/api/memories", "/api/map", "/api/stacks",
];
const OPEN_PATHS: [&str; 3] = ["/manifest.webmanifest", "/favicon.ico", "/sw.js"];
pub const ROLES: [&str; 3] = ["admin", "editor", "viewer"];
pub const MIN_PASSWORD: usize = 10;

#[derive(Clone, Debug)]
pub struct Role(pub String);

/// Contul sesiunii curente (None = client local sau parola comună).
#[derive(Clone, Copy, Debug)]
pub struct SessionUid(pub Option<i64>);

struct Session {
    exp: f64,
    uid: Option<i64>,
    name: Option<String>,
    role: String,
    ip: String,
    since: f64,
    last: f64, // ultima acțiune a utilizatorului (cererile de fundal nu o reîmprospătează)
}

/// Peste atâția octeți, `access.log` trece în `access.log.1` (se păstrează o singură generație veche: ~2× limita pe disc).
const ACCESS_LOG_MAX: u64 = 5 * 1024 * 1024;

/// Jurnal persistent de acces: `data/access.log`, o linie pe eveniment, cu rotație la `ACCESS_LOG_MAX`.
pub fn audit(cfg: &Config, line: &str) {
    log(line.to_string());
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    write_audit(&cfg.data_dir.join("access.log"), line, ACCESS_LOG_MAX);
}

fn write_audit(path: &std::path::Path, line: &str, max: u64) {
    use std::io::Write;
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max) {
        let _ = std::fs::rename(path, path.with_extension("log.1")); // înlocuiește generația veche (și pe Windows)
    }
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{ts} {line}");
    }
}

fn dead(v: &Session, cfg: &Config, t: f64) -> bool {
    v.exp < t || (cfg.session_idle_minutes > 0.0 && v.last + cfg.session_idle_minutes * 60.0 < t)
}

#[derive(Default)]
pub struct Security {
    sessions: Mutex<HashMap<String, Session>>,
    /// ip -> (încercări, blocat până la, ultima încercare)
    fails: Mutex<HashMap<String, (u32, f64, f64)>>,
    has_users: AtomicBool,
}

// ------------------------------------------------------------------------------------------------ parole
pub fn hash_password(pw: &str) -> String {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("generator aleator");
    let mut out = [0u8; 32];
    scrypt::scrypt(pw.as_bytes(), &salt, &Params::new(14, 8, 1, 32).expect("parametri scrypt"), &mut out).expect("scrypt");
    format!("scrypt${}${}", hex(&salt), hex(&out))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Compatibil cu `hashlib.scrypt(n=2**14, r=8, p=1, dklen=32)` (formatul `scrypt$salt$hash`).
pub fn verify_password(pw: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 3 {
        return false;
    }
    let (Some(salt), Some(want)) = (unhex(parts[1]), unhex(parts[2])) else { return false };
    let mut out = vec![0u8; want.len().max(1)];
    let Ok(params) = Params::new(14, 8, 1, out.len()) else { return false };
    if scrypt::scrypt(pw.as_bytes(), &salt, &params, &mut out).is_err() {
        return false;
    }
    out.ct_eq(&want).into()
}

fn dummy_hash() -> &'static str {
    static H: OnceLock<String> = OnceLock::new();
    H.get_or_init(|| hash_password("dummy-pentru-timp-constant")) // un nume necunoscut costă la fel de mult ca unul cunoscut
}

/// (nume_normalizat, eroare)
pub fn validate_new_user(username: &str, password: Option<&str>, role: Option<&str>) -> (String, Option<String>) {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r"^[a-z0-9._-]{3,32}$").unwrap());
    let u = username.trim().to_lowercase();
    if !rx.is_match(&u) {
        return (u, Some("Nume utilizator: 3–32 caractere (litere mici, cifre, . _ -).".into()));
    }
    if let Some(p) = password {
        if !(MIN_PASSWORD..=200).contains(&p.chars().count()) {
            return (u, Some(format!("Parola trebuie să aibă între {MIN_PASSWORD} și 200 de caractere.")));
        }
    }
    if let Some(r) = role {
        if !ROLES.contains(&r) {
            return (u, Some("Rol necunoscut (admin / editor / viewer).".into()));
        }
    }
    (u, None)
}

// ------------------------------------------------------------------------------------------------ roluri
fn editor_writes() -> &'static Vec<(Method, Regex)> {
    static R: OnceLock<Vec<(Method, Regex)>> = OnceLock::new();
    R.get_or_init(|| {
        let id = r"\d+";
        let tag = r"[^/]+";
        [
            ("POST", format!("/api/photo/{id}/tags")),
            ("DELETE", format!("/api/photo/{id}/tags/{tag}")),
            ("POST", format!("/api/photo/{id}/favorite")),
            ("POST", "/api/bulk/favorite".into()),
            ("POST", "/api/bulk/archive".into()),
            ("POST", "/api/bulk/tags".into()),
            ("POST", "/api/stacks".into()),
            ("POST", "/api/stacks/apply".into()),
            ("POST", "/api/stacks/ignore".into()),
            ("DELETE", format!("/api/stacks/{id}")),
            ("POST", format!("/api/stacks/{id}/cover")),
            ("POST", format!("/api/photo/{id}/unstack")),
            ("POST", "/api/albums".into()),
            ("PATCH", format!("/api/albums/{id}")),
            ("POST", format!("/api/albums/{id}/items")),
            ("POST", format!("/api/albums/{id}/items/remove")),
            ("POST", "/api/saved".into()),
            ("PATCH", format!("/api/saved/{id}")),
            ("DELETE", format!("/api/saved/{id}")),
            ("PATCH", format!("/api/people/{id}")),
            ("POST", "/api/people/merge".into()),
            ("POST", "/api/people".into()),
            ("POST", format!("/api/people/{id}/relations")),
            ("POST", format!("/api/people/{id}/relations/remove")),
            ("POST", format!("/api/faces/{id}/assign")),
            ("POST", format!("/api/people/{id}/avatar")),
        ]
        .into_iter()
        .map(|(m, p)| (Method::from_bytes(m.as_bytes()).unwrap(), Regex::new(&format!("^{p}$")).unwrap()))
        .collect()
    })
}

pub fn can_write(role: &str, method: &Method, path: &str) -> bool {
    match role {
        "admin" => true,
        "editor" => editor_writes().iter().any(|(m, rx)| m == method && rx.is_match(path)),
        _ => false,
    }
}

fn is_safe(m: &Method) -> bool {
    matches!(*m, Method::GET | Method::HEAD | Method::OPTIONS)
}

// ------------------------------------------------------------------------------------------------ Host / peer
pub fn hostname(hostport: &str) -> String {
    let h = hostport.trim().to_lowercase();
    if h.starts_with('[') {
        return format!("{}]", h.split(']').next().unwrap_or(""));
    }
    match h.rsplit_once(':') {
        Some((a, _)) => a.to_string(),
        None => h,
    }
}

fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT / Tailscale
        }
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

pub fn host_ok(cfg: &Config, hostport: &str) -> bool {
    let h = hostname(hostport);
    if LOCAL_NAMES.contains(&h.as_str()) || cfg.allowed_hosts.iter().any(|a| a.to_lowercase() == h) {
        return true;
    }
    if !cfg.lan_access {
        return false;
    }
    if let Ok(ip) = h.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
        return private_ip(ip); // un IP nu poate fi „rebound” prin DNS
    }
    let me = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default().to_lowercase();
    !me.is_empty() && [me.clone(), format!("{me}.local"), format!("{me}.lan")].contains(&h)
}

/// Local = conexiune de pe aceeași mașină, FĂRĂ antete de proxy (un proxy local ar face totul să pară local).
pub fn is_local_peer(peer: &SocketAddr, headers: &HeaderMap) -> bool {
    let ip = match peer.ip() {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),
        v4 => v4,
    };
    ip.is_loopback() && !PROXY_HEADERS.iter().any(|h| headers.contains_key(*h))
}

/// Conexiune locală tratată ca admin fără login: `is_local_peer` ȘI `LOCAL_AUTO_ADMIN` nedezactivat.
pub fn is_local_admin(cfg: &Config, peer: &SocketAddr, headers: &HeaderMap) -> bool {
    cfg.local_auto_admin && is_local_peer(peer, headers)
}

fn hdr<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    h.get(k).and_then(|v| v.to_str().ok())
}

/// Motivul refuzului sau None dacă cererea e acceptată.
pub fn check_request(cfg: &Config, method: &Method, path: &str, headers: &HeaderMap, scheme: &str) -> Option<String> {
    let host = hdr(headers, "host").unwrap_or("");
    if !host_ok(cfg, host) {
        return Some("Host nepermis. Deschide aplicația la http://127.0.0.1:8000 (sau setează ALLOWED_HOSTS / LAN_ACCESS în mediu).".into());
    }
    let site = hdr(headers, "sec-fetch-site");
    let cross = site.is_some_and(|s| s != "same-origin" && s != "none");
    if path.starts_with("/api/") && cross {
        return Some("Cererea nu provine din aplicație.".into());
    }
    if !is_safe(method) {
        if let Some(origin) = hdr(headers, "origin") {
            // origine = exact aplicația (schemă + gazdă + port)
            let ok = origin
                .split_once("://")
                .is_some_and(|(sch, rest)| sch == scheme && rest.trim_end_matches('/').to_lowercase() == host.trim().to_lowercase());
            if !ok {
                return Some("Origine nepermisă.".into());
            }
        }
        if cross {
            return Some("Cererea nu provine din aplicație.".into());
        }
        if cfg.strict_local && hdr(headers, "x-pfh") != Some("1") {
            return Some("Cerere nepermisă: lipsește antetul de protecție X-PFH (setează STRICT_LOCAL=0 doar pentru scripturi proprii).".into());
        }
    }
    None
}

// ------------------------------------------------------------------------------------------------ răspunsuri
fn with_headers(mut r: Response) -> Response {
    for (k, v) in HEADERS {
        r.headers_mut().entry(k).or_insert(HeaderValue::from_static(v));
    }
    r
}

pub fn json_response(status: StatusCode, body: Value) -> Response {
    with_headers((status, axum::Json(body)).into_response())
}

fn deny(msg: &str) -> Response {
    json_response(StatusCode::FORBIDDEN, json!({"detail": msg}))
}

fn cookie_of(headers: &HeaderMap, name: &str) -> Option<String> {
    hdr(headers, "cookie")?
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

impl Security {
    /// Apelat după orice schimbare de conturi: actualizează cache-ul și sesiunile deschise ale utilizatorului.
    pub fn users_changed(&self, st: &crate::store::Store, uid: Option<i64>, role: Option<&str>, revoke: bool) {
        self.has_users.store(st.count_users(true).unwrap_or(0) > 0, Ordering::Relaxed);
        if let Ok(mut s) = self.sessions.lock() {
            let hit: Vec<String> = s.iter().filter(|(_, v)| uid.is_some() && v.uid == uid).map(|(k, _)| k.clone()).collect();
            for k in hit {
                if revoke {
                    s.remove(&k);
                } else if let (Some(r), Some(v)) = (role, s.get_mut(&k)) {
                    v.role = r.to_string();
                }
            }
        }
    }

    pub fn lan_ready(&self, cfg: &Config) -> bool {
        cfg.lan_access && (!cfg.access_password.is_empty() || self.has_users.load(Ordering::Relaxed))
    }

    /// Sesiunea unui token, dacă e încă validă. `refresh` = cererea e o acțiune a utilizatorului (nu o interogare de fundal).
    fn session(&self, cfg: &Config, tok: Option<&str>, refresh: bool) -> Option<(String, Option<String>, Option<i64>)> {
        let tok = tok?;
        let mut s = self.sessions.lock().ok()?;
        let t = now();
        if s.get(tok).is_some_and(|v| dead(v, cfg, t)) {
            let expired = s.remove(tok);
            drop(s); // jurnalul scrie pe disc: nu cât ținem lock-ul pe care îl așteaptă fiecare cerere autentificată
            if let Some(v) = expired {
                let why = if v.exp < t { "durata maximă" } else { "inactivitate" };
                audit(cfg, &format!("Sesiune expirată ({why}): {} ({})", v.name.as_deref().unwrap_or("(parola comună)"), v.ip));
            }
            return None;
        }
        let v = s.get_mut(tok)?;
        if refresh {
            v.last = t;
        }
        Some((v.role.clone(), v.name.clone(), v.uid))
    }

    /// Un cont are cel mult o sesiune vie; verificarea și inserarea se fac sub același lock (fără cursă între două login-uri).
    fn new_session(&self, cfg: &Config, uid: Option<i64>, name: Option<String>, role: &str, ip: &str) -> Result<String, String> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).expect("generator aleator");
        let tok = hex(&b);
        let mut s = self.sessions.lock().map_err(|_| "stare internă coruptă".to_string())?;
        let t = now();
        s.retain(|_, v| !dead(v, cfg, t));
        if let Some(v) = uid.and_then(|u| s.values().find(|v| v.uid == Some(u))) {
            let when = chrono::DateTime::from_timestamp(v.since as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
            return Err(format!(
                "Ești deja conectat de la {} (din {when}). Deconectează-te de acolo sau așteaptă {} min de inactivitate.",
                v.ip, cfg.session_idle_minutes.ceil()
            ));
        }
        s.insert(tok.clone(), Session { exp: t + cfg.lan_session_hours * 3600.0, uid, name, role: role.to_string(), ip: ip.to_string(), since: t, last: t });
        Ok(tok)
    }

    /// Sesiunile vii (pentru administrator).
    pub fn list_sessions(&self, cfg: &Config) -> Vec<Value> {
        let t = now();
        self.sessions
            .lock()
            .map(|s| s.values().filter(|v| !dead(v, cfg, t)).map(|v| json!({"uid": v.uid, "username": v.name, "role": v.role, "ip": v.ip, "since": v.since, "last": v.last})).collect())
            .unwrap_or_default()
    }

    /// Închide sesiunile unui cont; întoarce câte au fost.
    pub fn revoke_user(&self, uid: i64) -> usize {
        self.sessions.lock().map(|mut s| {
            let n = s.len();
            s.retain(|_, v| v.uid != Some(uid));
            n - s.len()
        }).unwrap_or(0)
    }

    pub(super) fn locked(&self, ip: &str) -> u64 {
        let f = self.fails.lock().ok().and_then(|f| f.get(ip).copied());
        match f {
            Some((_, until, _)) if until > now() => (until - now()).ceil() as u64,
            _ => 0,
        }
    }

    pub(super) fn clear_fails(&self, ip: &str) {
        if let Ok(mut f) = self.fails.lock() {
            f.remove(ip);
        }
    }

    pub(super) fn record_fail(&self, ip: &str) {
        if let Ok(mut f) = self.fails.lock() {
            let t = now();
            let e = f.entry(ip.to_string()).or_insert((0, 0.0, t));
            e.0 += 1;
            e.2 = t;
            if e.0 >= MAX_FAILS {
                *e = (0, t + LOCK_SECONDS, t);
            }
        }
    }

    /// Numără încercarea de login ÎNAINTE de verificarea parolei (și o iartă la succes cu `clear_fails`). Numărată abia după, cereri
    /// paralele ar fi trecut toate de `locked` și ar fi pornit câte un scrypt. Întoarce secundele de așteptare; 0 = încercarea e admisă.
    pub(super) fn reserve_attempt(&self, ip: &str) -> u64 {
        let Ok(mut f) = self.fails.lock() else { return 0 };
        let t = now();
        if f.len() > 1024 {
            f.retain(|_, e| e.1 > t || t - e.2 <= FAIL_WINDOW); // harta nu crește la nesfârșit sub un atac de pe multe adrese
        }
        let e = f.entry(ip.to_string()).or_insert((0, 0.0, t));
        if e.1 > t {
            return (e.1 - t).ceil() as u64;
        }
        if t - e.2 > FAIL_WINDOW {
            e.0 = 0;
        }
        e.0 += 1;
        e.2 = t;
        if e.0 >= MAX_FAILS {
            *e = (0, t + LOCK_SECONDS, t);
        }
        0
    }
}

/// Interogări automate ale interfeței (galeria live): nu dovedesc că utilizatorul e prezent, deci nu prelungesc sesiunea.
fn is_background(path: &str) -> bool {
    path == "/api/status" || path == "/api/whoami"
}

/// Persoanele (fețele) sunt date biometrice: nu se arată vizitatorilor, nici ca rute, nici ca filtru `person=`.
fn is_people(path: &str, query: Option<&str>) -> bool {
    path.starts_with("/api/people") || path.starts_with("/api/face/") || path.starts_with("/api/faces/") || (path.starts_with("/api/photo/") && path.ends_with("/faces")) || query.is_some_and(|q| q.split('&').any(|p| p.starts_with("person=")))
}

/// Vizitatorul poate CITI persoanele și arborele (lista, graful, locațiile unei persoane, decupajul feței ca avatar și filtrul `person=`).
/// Rămân doar pentru administrator și editor: exportul GEDCOM, alegerea avatarului, chenarele fețelor din poze, datele faciale și orice scriere.
fn viewer_reads_people(method: &Method, path: &str) -> bool {
    if !is_safe(method) {
        return false;
    }
    let places = path.strip_prefix("/api/people/").and_then(|r| r.strip_suffix("/places")).is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    let people_path = path.starts_with("/api/people") || path.starts_with("/api/face") || path.ends_with("/faces");
    path == "/api/people" || path == "/api/people/graph" || places || path.starts_with("/api/face/") || !people_path // `!people_path`: doar filtrul person= pe o rută obișnuită
}

/// Control de acces pentru clienți non-locali. `Err` = răspuns de refuz; `Ok(rol)` = cererea poate continua.
/// Profilul propriu (nume, parolă) e permis oricărui rol autentificat.
fn is_profile(method: &Method, path: &str) -> bool {
    matches!((method.as_str(), path), ("GET", "/api/me") | ("PATCH", "/api/me") | ("PATCH", "/api/me/prefs") | ("POST", "/api/me/password"))
}

fn access(st: &AppState, headers: &HeaderMap, path: &str, query: Option<&str>, method: &Method) -> Result<Option<(String, Option<i64>)>, Response> {
    if !st.sec.lan_ready(&st.cfg) {
        return Err(deny("Accesul din rețea este dezactivat sau nu are nicio metodă de autentificare (LAN_ACCESS=1 + ACCESS_PASSWORD sau conturi)."));
    }
    let Some((role, _, uid)) = st.sec.session(&st.cfg, cookie_of(headers, COOKIE).as_deref(), !is_background(path)) else {
        if OPEN_PATHS.contains(&path) || path.starts_with("/static/") {
            return Ok(None);
        }
        if path.starts_with("/api/") {
            return Err(json_response(StatusCode::UNAUTHORIZED, json!({"detail": "Autentificare necesară."})));
        }
        return Err(with_headers((StatusCode::FOUND, [(header::LOCATION, "/login")]).into_response()));
    };
    if role == "viewer" && is_people(path, query) && !viewer_reads_people(method, path) {
        return Err(deny("Persoanele sunt disponibile doar pentru administrator și editor."));
    }
    if role == "viewer" && path == "/api/stacks/suggest" {
        return Err(deny("Sugestiile de stive sunt disponibile doar pentru administrator și editor."));
    }
    if role == "admin" || is_profile(method, path) {
        return Ok(Some((role, uid)));
    }
    if !is_safe(method) {
        if can_write(&role, method, path) {
            return Ok(Some((role, uid)));
        }
        return Err(deny(&format!(
            "Nu ai dreptul la această acțiune (rol: {role}). Cere-i administratorului sau fă-o de pe calculatorul gazdă."
        )));
    }
    if path.starts_with("/api/") && !RO_GET_PREFIXES.iter().any(|p| path.starts_with(p)) {
        return Err(deny("Această secțiune e disponibilă doar administratorului sau pe calculatorul gazdă."));
    }
    Ok(Some((role, uid)))
}

async fn login(st: &AppState, ip: &str, secure: bool, body: Option<Value>) -> Response {
    let wait = st.sec.reserve_attempt(ip);
    if wait > 0 {
        return json_response(StatusCode::TOO_MANY_REQUESTS, json!({"detail": format!("Prea multe încercări. Reîncearcă peste {wait} s.")}));
    }
    let body = body.unwrap_or(Value::Null);
    let given: String = body["password"].as_str().unwrap_or("").chars().take(500).collect();
    let name: String = body["username"].as_str().unwrap_or("").trim().to_lowercase().chars().take(64).collect();
    let (mut uid, mut role, mut ok, mut why) = (None, String::new(), false, "parola comună nu e setată");
    if !name.is_empty() {
        // cont personal. Căutarea în SQLite și scrypt (~100 ms de CPU, ~16 MiB) rulează pe un thread blocant, nu pe cel async, și cel mult
        // `SCRYPT_SLOTS` simultan: login-ul e deschis oricui din rețea, iar cererile în plus așteaptă (ieftin) în loc să umfle memoria
        let _slot = SCRYPT_SLOTS.acquire().await.ok();
        let (store, uname, pw) = (st.store.clone(), name.clone(), given.clone());
        let (u, good) = tokio::task::spawn_blocking(move || {
            let u = store.get_user_by_name(&uname).ok().flatten();
            let hash = u.as_ref().map(|u| u.pw_hash.clone()).unwrap_or_else(|| dummy_hash().to_string());
            let good = verify_password(&pw, &hash);
            (u, good)
        })
        .await
        .unwrap_or((None, false));
        why = match &u {
            None => "utilizator inexistent",
            Some(u) if u.disabled => "cont dezactivat",
            _ => "parolă greșită",
        };
        if let Some(u) = u {
            if good && !u.disabled {
                (ok, uid, role) = (true, Some(u.id), u.role);
            }
        }
    } else if !st.cfg.access_password.is_empty() {
        // parola comună (veche)
        ok = bool::from(given.as_bytes().ct_eq(st.cfg.access_password.as_bytes()));
        role = if st.cfg.lan_readonly { "viewer".into() } else { "admin".into() };
        why = "parola comună greșită";
    }
    let shown = if name.is_empty() { "(parola comună)".to_string() } else { format!("{:?}", name.chars().take(32).collect::<String>()) };
    if !ok {
        audit(&st.cfg, &format!("Login eșuat de la {ip}: {shown} — {why}")); // încercarea e numărată deja de `reserve_attempt`
        return json_response(StatusCode::UNAUTHORIZED, json!({"detail": "Utilizator sau parolă greșită."}));
    }
    st.sec.clear_fails(ip);
    let tok = match st.sec.new_session(&st.cfg, uid, if name.is_empty() { None } else { Some(name) }, &role, ip) {
        Ok(t) => t,
        Err(msg) => {
            audit(&st.cfg, &format!("Login refuzat de la {ip}: {shown} — {msg}"));
            return json_response(StatusCode::CONFLICT, json!({"detail": msg}));
        }
    };
    audit(&st.cfg, &format!("Login reușit de la {ip}: {shown} ({role})"));
    if let Some(id) = uid {
        let store = st.store.clone();
        let _ = tokio::task::spawn_blocking(move || store.touch_user(id)).await;
    }
    let mut resp = json_response(StatusCode::OK, json!({"ok": true}));
    let cookie = format!(
        "{COOKIE}={tok}; Max-Age={}; HttpOnly; SameSite=Strict; Path=/{}",
        (st.cfg.lan_session_hours * 3600.0) as i64,
        if secure { "; Secure" } else { "" }
    );
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, v);
    }
    resp
}

/// Middleware-ul care protejează toate rutele.
pub async fn guard(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    // HTTP/2 (HTTPS din browser) nu trimite `Host`, ci pseudo-antetul :authority, pe care hyper îl pune în URI: fără el, orice cerere ar fi „Host nepermis”
    if !req.headers().contains_key(header::HOST) {
        if let Some(a) = req.uri().authority().and_then(|a| HeaderValue::from_str(a.as_str()).ok()) {
            req.headers_mut().insert(header::HOST, a);
        }
    }
    // URI-ul unei cereri primite e în formă de origine (fără schemă), deci schema reală vine din configurație:
    // altfel pe HTTPS orice POST ar fi respins ca „Origine nepermisă”, iar cookie-ul de sesiune n-ar primi `Secure`
    let scheme = st.cfg.scheme().to_string();
    if let Some(reason) = check_request(&st.cfg, &method, &path, req.headers(), &scheme) {
        return deny(&reason);
    }
    let local = is_local_admin(&st.cfg, &peer, req.headers());

    if path == "/api/whoami" {
        if local {
            return json_response(StatusCode::OK, json!({"remote": false, "role": "admin"}));
        }
        let s = if st.sec.lan_ready(&st.cfg) { st.sec.session(&st.cfg, cookie_of(req.headers(), COOKIE).as_deref(), false) } else { None };
        return match s {
            None => json_response(StatusCode::UNAUTHORIZED, json!({"detail": "Autentificare necesară."})),
            Some((role, name, _)) => json_response(
                StatusCode::OK,
                json!({"remote": true, "role": role, "username": name, "readonly": role == "viewer"}),
            ),
        };
    }

    if !local {
        if path == "/login" && method == Method::GET && st.sec.lan_ready(&st.cfg) {
            return super::static_response("login.html", None).map(with_headers).unwrap_or_else(|| deny("login.html lipsește"));
        }
        if path == "/api/login" && method == Method::POST && st.sec.lan_ready(&st.cfg) {
            let (parts, body) = req.into_parts();
            let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
            let json: Option<Value> = serde_json::from_slice(&bytes).ok();
            let _ = parts; // (corpul a fost consumat; nu mai continuăm lanțul)
            return login(&st, &peer.ip().to_string(), scheme == "https", json).await;
        }
        if path == "/api/logout" && method == Method::POST {
            if let Some(t) = cookie_of(req.headers(), COOKIE) {
                let gone = st.sec.sessions.lock().ok().and_then(|mut s| s.remove(&t));
                if let Some(v) = gone {
                    audit(&st.cfg, &format!("Logout: {} ({})", v.name.as_deref().unwrap_or("(parola comună)"), v.ip));
                }
            }
            let mut resp = json_response(StatusCode::OK, json!({"ok": true}));
            resp.headers_mut().append(
                header::SET_COOKIE,
                HeaderValue::from_static("pfh_session=; Max-Age=0; HttpOnly; SameSite=Strict; Path=/"),
            );
            return resp;
        }
        match access(&st, req.headers(), &path, req.uri().query(), &method) {
            Err(r) => return r,
            Ok(Some((role, uid))) => {
                req.extensions_mut().insert(Role(role));
                req.extensions_mut().insert(SessionUid(uid));
            }
            Ok(None) => {}
        }
    } else {
        req.extensions_mut().insert(Role("admin".into()));
        req.extensions_mut().insert(SessionUid(None));
    }
    with_headers(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(lan: bool) -> Config {
        let mut c = Config::from_env();
        c.lan_access = lan;
        c.allowed_hosts = vec![];
        c.strict_local = true;
        c
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(header::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn host_rules() {
        let c = cfg(false);
        assert!(host_ok(&c, "127.0.0.1:8000") && host_ok(&c, "localhost:8000") && host_ok(&c, "[::1]:8000"));
        assert!(!host_ok(&c, "evil.example.com") && !host_ok(&c, "192.168.1.5:8000")); // fără LAN, IP-urile private sunt refuzate
        let l = cfg(true);
        assert!(host_ok(&l, "192.168.1.5:8000") && host_ok(&l, "100.101.1.1") && host_ok(&l, "10.0.0.2"));
        assert!(!host_ok(&l, "8.8.8.8") && !host_ok(&l, "evil.example.com"));
        assert_eq!(hostname("[::1]:8000"), "[::1]");
    }

    #[test]
    fn csrf_rules() {
        let c = cfg(false);
        let ok = headers(&[("host", "127.0.0.1:8000"), ("x-pfh", "1")]);
        assert!(check_request(&c, &Method::POST, "/api/scan", &ok, "http").is_none());
        // fără X-PFH
        let no_hdr = headers(&[("host", "127.0.0.1:8000")]);
        assert!(check_request(&c, &Method::POST, "/api/scan", &no_hdr, "http").unwrap().contains("X-PFH"));
        assert!(check_request(&c, &Method::GET, "/api/status", &no_hdr, "http").is_none());
        // origine străină
        let evil = headers(&[("host", "127.0.0.1:8000"), ("x-pfh", "1"), ("origin", "http://evil.com")]);
        assert!(check_request(&c, &Method::POST, "/api/scan", &evil, "http").is_some());
        let same = headers(&[("host", "127.0.0.1:8000"), ("x-pfh", "1"), ("origin", "http://127.0.0.1:8000")]);
        assert!(check_request(&c, &Method::POST, "/api/scan", &same, "http").is_none());
        // cross-site chiar și pe GET /api
        let cross = headers(&[("host", "127.0.0.1:8000"), ("sec-fetch-site", "cross-site")]);
        assert!(check_request(&c, &Method::GET, "/api/photos", &cross, "http").is_some());
        assert!(check_request(&c, &Method::GET, "/", &cross, "http").is_none());
        // STRICT_LOCAL=0
        let mut relaxed = cfg(false);
        relaxed.strict_local = false;
        assert!(check_request(&relaxed, &Method::POST, "/api/scan", &no_hdr, "http").is_none());
    }

    #[test]
    fn local_peer_detection() {
        let h = HeaderMap::new();
        assert!(is_local_peer(&"127.0.0.1:5000".parse().unwrap(), &h));
        assert!(is_local_peer(&"[::1]:5000".parse().unwrap(), &h));
        assert!(is_local_peer(&"[::ffff:127.0.0.1]:5000".parse().unwrap(), &h));
        assert!(!is_local_peer(&"192.168.1.9:5000".parse().unwrap(), &h));
        // un proxy local nu face totul „local”
        assert!(!is_local_peer(&"127.0.0.1:5000".parse().unwrap(), &headers(&[("x-forwarded-for", "8.8.8.8")])));
    }

    #[test]
    fn local_auto_admin_can_be_switched_off_for_a_local_reverse_proxy() {
        // nginx pe aceeași mașină (`proxy_pass http://127.0.0.1:8000`) nu adaugă niciun antet X-Forwarded-*: fără opțiune, toți ar fi admin
        let p: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut c = cfg(true);
        c.local_auto_admin = true;
        assert!(is_local_admin(&c, &p, &HeaderMap::new()));
        c.local_auto_admin = false;
        assert!(!is_local_admin(&c, &p, &HeaderMap::new()));
        assert!(is_local_peer(&p, &HeaderMap::new()), "detectarea rămâne aceeași; doar acordarea rolului se oprește");
    }

    #[test]
    fn roles() {
        let (post, del, patch) = (Method::POST, Method::DELETE, Method::PATCH);
        assert!(can_write("admin", &post, "/api/scan"));
        assert!(can_write("editor", &post, "/api/photo/12/tags"));
        assert!(can_write("editor", &del, "/api/photo/12/tags/vara"));
        assert!(can_write("editor", &patch, "/api/albums/3"));
        assert!(!can_write("editor", &post, "/api/scan"));
        assert!(!can_write("editor", &del, "/api/photo/12")); // ștergerea poze nu e permisă editorilor
        assert!(!can_write("editor", &post, "/api/photo/12/tags/extra"));
        assert!(!can_write("viewer", &post, "/api/photo/12/tags"));
    }

    #[test]
    fn password_hash_roundtrip_and_python_compat() {
        let h = hash_password("parola-lunga-123");
        assert!(h.starts_with("scrypt$") && verify_password("parola-lunga-123", &h));
        assert!(!verify_password("alta-parola-123", &h));
        assert!(!verify_password("x", "gunoi") && !verify_password("x", "scrypt$zz$zz"));
        // valoare produsă de hashlib.scrypt(b"parola-lunga-123", salt=bytes(range(16)), n=2**14, r=8, p=1, dklen=32)
        let stored = format!("scrypt${}${}", hex(&(0u8..16).collect::<Vec<_>>()), include_str!("../../tests/data/scrypt_ref.txt").trim());
        assert!(verify_password("parola-lunga-123", &stored), "hash-ul Python nu se verifică");
    }

    #[test]
    fn username_validation() {
        assert!(validate_new_user("Maria_1", Some("0123456789"), Some("editor")).1.is_none());
        assert!(validate_new_user("ab", None, None).1.is_some());
        assert!(validate_new_user("maria", Some("scurta"), None).1.is_some());
        assert!(validate_new_user("maria", None, Some("zeu")).1.is_some());
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn lockout_after_max_fails_is_per_ip() {
        let s = Security::default();
        for _ in 0..MAX_FAILS - 1 {
            s.record_fail("1.2.3.4");
        }
        assert_eq!(s.locked("1.2.3.4"), 0, "încă nu e blocat");
        s.record_fail("1.2.3.4");
        assert!(s.locked("1.2.3.4") > 0, "blocat după {MAX_FAILS} eșecuri");
        assert_eq!(s.locked("5.6.7.8"), 0, "alt IP nu e afectat");
    }

    #[test]
    fn access_log_rotates_and_keeps_one_old_generation() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("access.log");
        for i in 0..40 {
            write_audit(&p, &format!("linia {i:03} {}", "x".repeat(40)), 500);
        }
        let old = d.path().join("access.log.1");
        assert!(old.is_file(), "s-a făcut rotația");
        let size = |f: &std::path::Path| std::fs::metadata(f).unwrap().len();
        assert!(size(&p) <= 500 + 100 && size(&old) <= 500 + 100, "ambele fișiere rămân mici: {} / {}", size(&p), size(&old));
        let all = std::fs::read_to_string(&p).unwrap();
        assert!(all.contains("linia 039"), "cea mai nouă linie e în fișierul curent");
        assert!(std::fs::read_dir(d.path()).unwrap().count() == 2, "doar curentul și o generație veche");
    }

    #[test]
    fn concurrent_logins_cannot_slip_past_the_lockout() {
        // 20 cereri paralele de pe același IP: toate văd „nu e blocat” dacă numărarea vine după verificare. Cu rezervarea, doar
        // primele MAX_FAILS pornesc verificarea parolei, restul primesc 429 imediat.
        let s = Security::default();
        let admitted = (0..20).filter(|_| s.reserve_attempt("9.9.9.9") == 0).count();
        assert_eq!(admitted, MAX_FAILS as usize);
        assert!(s.reserve_attempt("9.9.9.9") > 0);
        assert_eq!(s.reserve_attempt("8.8.8.8"), 0, "alt IP nu e afectat");
        s.clear_fails("9.9.9.9");
        assert_eq!(s.reserve_attempt("9.9.9.9"), 0, "un login reușit ridică blocarea");
    }

    #[test]
    fn old_failures_expire_and_the_map_is_pruned() {
        let s = Security::default();
        for _ in 0..MAX_FAILS - 1 {
            assert_eq!(s.reserve_attempt("1.1.1.1"), 0);
        }
        // greșelile vechi nu se adună cu cea de azi
        s.fails.lock().unwrap().get_mut("1.1.1.1").unwrap().2 -= FAIL_WINDOW + 1.0;
        assert_eq!(s.reserve_attempt("1.1.1.1"), 0);
        assert_eq!(s.fails.lock().unwrap()["1.1.1.1"].0, 1);
        // harta se curăță de intrările expirate
        for i in 0..1100 {
            s.fails.lock().unwrap().insert(format!("ip{i}"), (1, 0.0, 0.0));
        }
        s.reserve_attempt("2.2.2.2");
        assert!(s.fails.lock().unwrap().len() < 10);
    }

    #[test]
    fn sessions_are_random_valid_then_expire() {
        let s = Security::default();
        let mut c = Config::from_env();
        c.lan_session_hours = 1.0;
        let (a, b) = (s.new_session(&c, None, None, "viewer", "1.1.1.1").unwrap(), s.new_session(&c, None, Some("ana".into()), "editor", "1.1.1.1").unwrap());
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert_eq!(s.session(&c, Some(&b), true).map(|x| x.1), Some(Some("ana".to_string())));
        assert!(s.session(&c, Some("necunoscut"), true).is_none() && s.session(&c, None, true).is_none());
        c.lan_session_hours = -1.0; // deja expirată
        let old = s.new_session(&c, None, None, "viewer", "1.1.1.1").unwrap();
        assert!(s.session(&c, Some(&old), true).is_none(), "sesiunea expirată se refuză");
    }

    #[test]
    fn idle_sessions_close_but_background_polls_do_not_keep_them_alive() {
        let s = Security::default();
        let mut c = Config::from_env();
        c.data_dir = std::env::temp_dir().join("pfh-sec-test");
        c.session_idle_minutes = 30.0;
        let t = s.new_session(&c, Some(1), Some("ana".into()), "viewer", "1.1.1.1").unwrap();
        let age = |s: &Security, secs: f64| s.sessions.lock().unwrap().get_mut(&t).map(|v| v.last -= secs);
        age(&s, 25.0 * 60.0);
        assert!(s.session(&c, Some(&t), false).is_some(), "încă în limită");
        age(&s, 4.0 * 60.0); // fără refresh: tot 29 min de la ultima acțiune reală
        assert!(s.session(&c, Some(&t), false).is_some());
        age(&s, 2.0 * 60.0); // 31 min fără acțiune (sondajele de fundal nu au prelungit nimic)
        assert!(s.session(&c, Some(&t), false).is_none(), "inactivitate");
        assert!(s.session(&c, Some(&t), true).is_none(), "sesiunea a fost ștearsă");
    }

    #[test]
    fn one_session_per_account_until_logout_or_revoke() {
        let s = Security::default();
        let mut c = Config::from_env();
        c.session_idle_minutes = 30.0;
        let a = s.new_session(&c, Some(7), Some("ana".into()), "viewer", "10.0.0.5").unwrap();
        let err = s.new_session(&c, Some(7), Some("ana".into()), "viewer", "10.0.0.9").unwrap_err();
        assert!(err.contains("10.0.0.5"), "mesajul arată IP-ul sesiunii active: {err}");
        assert!(s.new_session(&c, Some(8), Some("dan".into()), "viewer", "10.0.0.9").is_ok(), "alt cont nu e afectat");
        assert_eq!(s.list_sessions(&c).len(), 2);
        assert_eq!(s.revoke_user(7), 1);
        assert!(s.session(&c, Some(&a), true).is_none());
        assert!(s.new_session(&c, Some(7), Some("ana".into()), "viewer", "10.0.0.9").is_ok(), "după revocare se poate reloga");
        // parola comună nu are identitate: rămâne multi-sesiune
        assert!(s.new_session(&c, None, None, "viewer", "a").is_ok() && s.new_session(&c, None, None, "viewer", "b").is_ok());
    }

    #[test]
    fn cookie_parsing_picks_exact_name() {
        let mut h = HeaderMap::new();
        h.insert("cookie", "a=1; pfh_session=tok; b=2".parse().unwrap());
        assert_eq!(cookie_of(&h, "pfh_session").as_deref(), Some("tok"));
        assert_eq!(cookie_of(&h, "pfh"), None);
        assert_eq!(cookie_of(&HeaderMap::new(), "a"), None);
    }
}
