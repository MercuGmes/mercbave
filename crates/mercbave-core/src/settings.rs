use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

use crate::omnibox::SearchEngine;

pub const ACCENTS: [(&str, &str, &str); 5] = [
    // nombre, color en tema oscuro, color en tema claro
    ("lima", "#bfe83c", "#4f7400"),
    ("turquesa", "#3ce0c4", "#0b7a6a"),
    ("naranja", "#ffa24a", "#b85a00"),
    ("violeta", "#b69bff", "#5a3fc4"),
    ("rosa", "#ff7fa8", "#b8315f"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub search: String,
    pub theme: String,
    pub accent: String,
    pub blocker: bool,
    pub https: bool,
    pub multiprocess: bool,
    /// Ejecutar las páginas en un AppContainer (solo Windows).
    pub sandbox: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { search: "duckduckgo".into(), theme: "auto".into(), accent: "lima".into(), blocker: true, https: true, multiprocess: false, sandbox: true }
    }
}

impl Settings {
    pub fn engine(&self) -> SearchEngine {
        if self.search == "brave" { SearchEngine::BRAVE } else { SearchEngine::DUCKDUCKGO }
    }

    /// Colores (oscuro, claro) del acento elegido.
    pub fn accent_colors(&self) -> (&'static str, &'static str) {
        let (_, d, l) = ACCENTS.iter().find(|a| a.0 == self.accent).copied().unwrap_or(ACCENTS[0]);
        (d, l)
    }

    /// Cambia un ajuste por nombre. Devuelve false si la clave o el valor no son válidos.
    pub fn apply(&mut self, key: &str, value: &str) -> bool {
        match (key, value) {
            ("search", "duckduckgo" | "brave") => self.search = value.into(),
            ("theme", "auto" | "dark" | "light") => self.theme = value.into(),
            ("accent", v) if ACCENTS.iter().any(|a| a.0 == v) => self.accent = v.into(),
            ("blocker", "on" | "off") => self.blocker = value == "on",
            ("https", "on" | "off") => self.https = value == "on",
            ("multiprocess", "on" | "off") => self.multiprocess = value == "on",
            ("sandbox", "on" | "off") => self.sandbox = value == "on",
            _ => return false,
        }
        true
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        serde_json::from_str(fs::read_to_string(path)?.trim_start_matches('\u{feff}')).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).map_err(io::Error::other)?)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_validates() {
        let mut s = Settings::default();
        assert!(s.apply("theme", "dark"));
        assert!(s.apply("accent", "rosa"));
        assert!(s.apply("blocker", "off"));
        assert!(s.sandbox);
        assert!(s.apply("sandbox", "off"));
        assert!(!s.apply("theme", "rojo"));
        assert!(!s.apply("nada", "on"));
        assert_eq!((s.theme.as_str(), s.accent.as_str(), s.blocker), ("dark", "rosa", false));
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(s.theme, "light");
        assert!(s.https && s.blocker);
    }
}
