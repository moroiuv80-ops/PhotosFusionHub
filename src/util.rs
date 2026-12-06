//! Funcții mici folosite în mai multe module.

/// Produs scalar cu 8 acumulatori independenți: compilatorul îi vectorizează (suma strict secvențială de f32 nu se vectorizează).
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in ca.iter().zip(cb) {
        for (s, (p, q)) in acc.iter_mut().zip(x.iter().zip(y)) {
            *s += p * q;
        }
    }
    let tail: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    acc.iter().sum::<f32>() + tail
}

/// `?,?,?` pentru `IN (...)`.
pub fn qmarks(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// Secunde Unix.
pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
