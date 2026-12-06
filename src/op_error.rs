//! Refuzuri previzibile ale operațiilor lungi (import, export, test de viteză, duplicate): API-ul le transformă în 400 / 409.

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    /// Intrare greșită (API: 400).
    #[error("{0}")]
    Invalid(String),
    /// O operație de același fel rulează deja (API: 409).
    #[error("{0}")]
    Busy(String),
}
