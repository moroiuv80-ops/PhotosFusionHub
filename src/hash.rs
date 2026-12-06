//! Identitatea unei poze = blake2b pe 16 octeți din conținut.

use blake2::{
    digest::{Update, VariableOutput},
    Blake2bVar,
};
use std::io::Read;
use std::path::Path;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_bytes(data: &[u8]) -> String {
    let mut h = Blake2bVar::new(16).expect("lungime validă");
    h.update(data);
    let mut out = [0u8; 16];
    h.finalize_variable(&mut out).expect("buffer de 16 octeți");
    hex(&out)
}

/// Amprenta completă a fișierului (citit în blocuri de 1 MiB).
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Blake2bVar::new(16).expect("lungime validă");
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let mut out = [0u8; 16];
    h.finalize_variable(&mut out).expect("buffer de 16 octeți");
    Ok(hex(&out))
}

/// Identitatea după conținut. Pozele: amprenta completă. Videoclipurile mari (> `video_sample_mb`): amprentă pe eșantion
/// (dimensiune + început/mijloc/sfârșit), ca să nu citim câțiva GB pentru fiecare clip.
pub fn hash_media(path: &Path, video_sample_mb: u64) -> std::io::Result<String> {
    if crate::video::is_video(&path.to_string_lossy()) {
        let size = std::fs::metadata(path)?.len();
        if size > video_sample_mb * (1 << 20) {
            return crate::video::sample_hash(path, size);
        }
    }
    hash_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_blake2b_16() {
        // python -c "import hashlib;print(hashlib.blake2b(b'abc',digest_size=16).hexdigest())"
        assert_eq!(hash_bytes(b"abc"), "cf4ab791c62b8d2b2109c90275287816");
    }

    #[test]
    fn file_hash_equals_bytes_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("x.bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        assert_eq!(hash_file(&p).unwrap(), hash_bytes(&data));
    }
}
