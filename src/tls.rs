//! HTTPS fără pași manuali: cu `LAN_ACCESS=1` și fără `TLS_CERT`/`TLS_KEY`, aplicația își generează un certificat auto-semnat
//! în `data/tls/` (cert.pem, key.pem, meta.txt). Se regenerează când se schimbă numele/adresele pe care e valabil sau când expiră curând.
//!
//! Fără `Strict-Transport-Security`: la un certificat auto-semnat HSTS ar face eroarea din browser imposibil de trecut.
use crate::config::Config;
use anyhow::{Context, Result};
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use std::net::UdpSocket;
use std::path::Path;

/// Valabilitate: sub 825 de zile (limita iOS/macOS pentru certificate adăugate manual la încredere).
const VALID_DAYS: i64 = 800;
/// Cu atâtea zile înainte de expirare certificatul se înlocuiește la pornire.
const RENEW_DAYS: i64 = 30;

/// Numele și adresele pe care certificatul trebuie să fie valabil: local, calculatorul, adresa din rețea, `ALLOWED_HOSTS`.
fn names(cfg: &Config, hostname: Option<String>, lan_ip: Option<String>) -> Vec<String> {
    let mut v: Vec<String> = ["localhost", "127.0.0.1", "::1"].map(String::from).into();
    v.extend(hostname);
    v.extend(lan_ip);
    v.extend(cfg.allowed_hosts.iter().cloned());
    v.retain(|n| n.is_ascii() && !n.is_empty() && !n.contains(['/', ' ', '\0'])); // nume IDN: browserul folosește forma punycode, pe care o scrii tu în ALLOWED_HOSTS
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup_by_key(|n| n.to_lowercase());
    v
}

/// Adresa principală a calculatorului în rețea: un socket UDP „conectat” alege interfața de ieșire, fără să trimită nimic.
fn lan_ip() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // adresă de documentație (RFC 5737): nu se trimite niciun pachet
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

fn hostname() -> Option<String> {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok().map(|h| h.trim().to_string()).filter(|h| !h.is_empty())
}

/// `meta.txt`: prima linie = expirarea (secunde unix), a doua = numele acoperite, separate prin virgulă.
fn meta(expires: i64, names: &[String]) -> String {
    format!("{expires}\n{}\n", names.join(","))
}

/// Certificatul existent mai e bun? (aceleași nume, nu expiră în curând)
fn still_valid(existing_meta: &str, wanted: &[String], now: i64) -> bool {
    let mut l = existing_meta.lines();
    let expires = l.next().and_then(|e| e.trim().parse::<i64>().ok());
    let same = l.next() == Some(wanted.join(",").as_str());
    same && expires.is_some_and(|e| e - now > RENEW_DAYS * 86_400)
}

/// Creează (sau reînnoiește) certificatul auto-semnat la căile din `cfg.tls_cert` / `cfg.tls_key`. Întoarce `true` dacă a scris unul nou.
pub fn ensure_self_signed(cfg: &Config) -> Result<bool> {
    let (Some(cert), Some(key)) = (&cfg.tls_cert, &cfg.tls_key) else { return Ok(false) };
    generate_if_needed(cert, key, &names(cfg, hostname(), lan_ip()), chrono::Utc::now())
}

fn generate_if_needed(cert: &Path, key: &Path, names: &[String], now: chrono::DateTime<chrono::Utc>) -> Result<bool> {
    let meta_path = cert.with_file_name("meta.txt");
    if cert.is_file() && key.is_file() && still_valid(&std::fs::read_to_string(&meta_path).unwrap_or_default(), names, now.timestamp()) {
        return Ok(false);
    }
    let mut params = CertificateParams::new(names.to_vec()).context("nume invalid pentru certificat")?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "PhotosFusionHub");
    params.distinguished_name = dn;
    let ymd = |d: chrono::DateTime<chrono::Utc>| {
        use chrono::Datelike;
        rcgen::date_time_ymd(d.year(), d.month() as u8, d.day() as u8)
    };
    let expires = now + chrono::Duration::days(VALID_DAYS);
    params.not_before = ymd(now - chrono::Duration::days(1)); // toleranță pentru ceasuri puțin decalate
    params.not_after = ymd(expires);
    let kp = KeyPair::generate().context("nu pot genera cheia")?;
    let c = params.self_signed(&kp).context("nu pot genera certificatul")?;
    if let Some(dir) = cert.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_private(key, kp.serialize_pem().as_bytes())?;
    std::fs::write(cert, c.pem())?;
    std::fs::write(cert.with_file_name("meta.txt"), meta(expires.timestamp(), names))?;
    Ok(true)
}

/// Cheia privată: pe Unix doar proprietarul o citește (0600); pe Windows moștenește drepturile folderului `data/` al utilizatorului.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(bytes)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn n(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn generates_once_then_reuses_and_renews_on_change_or_expiry() {
        let d = tempfile::tempdir().unwrap();
        let (c, k) = (d.path().join("tls").join("cert.pem"), d.path().join("tls").join("key.pem"));
        let t0 = Utc.with_ymd_and_hms(2026, 12, 13, 12, 0, 0).unwrap();
        let names = n(&["127.0.0.1", "localhost", "pc.local"]);
        assert!(generate_if_needed(&c, &k, &names, t0).unwrap(), "prima dată se generează");
        let first = std::fs::read(&c).unwrap();
        assert!(std::fs::read_to_string(&c).unwrap().starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(std::fs::read_to_string(&k).unwrap().contains("PRIVATE KEY"));
        assert!(!generate_if_needed(&c, &k, &names, t0 + chrono::Duration::days(100)).unwrap(), "aceleași nume, încă valabil: se reutilizează");
        assert_eq!(std::fs::read(&c).unwrap(), first);
        assert!(generate_if_needed(&c, &k, &n(&["127.0.0.1", "localhost", "alt.local"]), t0).unwrap(), "nume schimbate: se regenerează");
        assert!(generate_if_needed(&c, &k, &n(&["127.0.0.1", "localhost", "alt.local"]), t0 + chrono::Duration::days(VALID_DAYS - 10)).unwrap(), "expiră în < 30 zile: se reînnoiește");
        std::fs::remove_file(&k).unwrap();
        assert!(generate_if_needed(&c, &k, &n(&["127.0.0.1", "localhost", "alt.local"]), t0).unwrap(), "cheie lipsă: se regenerează");
    }

    #[test]
    fn a_name_that_cannot_be_a_san_is_a_clear_error() {
        let d = tempfile::tempdir().unwrap();
        let r = generate_if_needed(&d.path().join("c.pem"), &d.path().join("k.pem"), &n(&["pășări.local"]), Utc::now());
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn the_generated_pair_is_accepted_by_rustls() {
        let d = tempfile::tempdir().unwrap();
        let (c, k) = (d.path().join("cert.pem"), d.path().join("key.pem"));
        generate_if_needed(&c, &k, &n(&["localhost", "127.0.0.1"]), Utc::now()).unwrap();
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        axum_server::tls_rustls::RustlsConfig::from_pem_file(&c, &k).await.expect("rustls citește perechea generată");
    }

    #[test]
    fn names_are_deduplicated_and_unsafe_ones_dropped() {
        let mut cfg = Config::from_env();
        cfg.allowed_hosts = n(&["PC.local", "pc.local", "a b", "pășări.local", "10.0.0.5"]);
        let v = names(&cfg, Some("pc.LOCAL".into()), Some("10.0.0.5".into()));
        assert_eq!(v, n(&["10.0.0.5", "127.0.0.1", "::1", "localhost", "pc.LOCAL"]));
    }
}
