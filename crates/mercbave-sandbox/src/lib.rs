//! Aislamiento de los procesos de contenido en Windows.
//!
//! Cada proceso que ejecuta páginas nace dentro de un AppContainer sin ninguna
//! capacidad (no puede abrir los archivos del usuario, la red ni otros
//! procesos), dentro de un job object que le impide lanzar programas, usar el
//! portapapeles o cambiar el escritorio, y con varias mitigaciones de Windows.
//!
//! En otros sistemas este módulo no hace nada.

/// Variable de entorno con el SID del contenedor. Si existe en el proceso
/// principal, Servo arranca el contenido dentro (ver `vendor/`).
pub const ENV_SID: &str = "IPC_APPCONTAINER_SID";

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{prepare, self_check, spawn};

#[cfg(not(windows))]
pub fn prepare() -> Result<String, String> {
    Err("el sandbox solo existe en Windows".into())
}

#[cfg(not(windows))]
pub fn spawn(_sid: &str, _args: &[&str]) -> Result<u32, String> {
    Err("el sandbox solo existe en Windows".into())
}

#[cfg(not(windows))]
pub fn self_check() -> String {
    String::new()
}
