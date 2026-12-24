<div align="center">

<img src="crates/mercbave-window/assets/icon.png" width="96" alt="Icono de MercBave">

# MercBave

**Un navegador de escritorio escrito en Rust, sobre Servo, con bloqueador propio y sandbox en Windows.**

[![ci](https://github.com/MercuGmes/mercbave/actions/workflows/ci.yml/badge.svg)](https://github.com/MercuGmes/mercbave/actions/workflows/ci.yml)
[![Licencia MIT](https://img.shields.io/badge/licencia-MIT-green.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)
![Plataforma](https://img.shields.io/badge/plataforma-Windows-blue.svg)

<img src="docs/img/menu.png" width="840" alt="MercBave con el menú abierto sobre rust-lang.org">

</div>

> **Estado: experimental.** Sirve para probar y desarrollar. No lo uses para banca ni para
> sitios críticos (ver [SECURITY.md](SECURITY.md)).

## Descargar

**[MercBave 0.2.0 para Windows](https://github.com/MercuGmes/mercbave/releases/tag/v0.2.0)** (64 bits,
sin instalación). Es una versión preliminar sin firma de confianza, así que Windows SmartScreen avisará.

## Por qué Rust

MercBave está escrito en Rust sobre todo por su **rapidez**: se compila a código nativo y no
tiene recolector de basura, así que no hay pausas mientras navegas. Además:

- **Memoria segura:** el compilador evita clases enteras de fallos (accesos a memoria ya
  liberada, desbordamientos) que en un navegador suelen acabar en vulnerabilidades. El único
  código propio con `unsafe` es el que habla con Windows para montar el sandbox.
- **Concurrencia sin sustos:** repartir trabajo entre hilos es mucho más seguro, y
  [Servo](https://servo.org), el motor, está diseñado alrededor de eso.
- **Un solo ejecutable:** sin máquinas virtuales ni entornos que instalar aparte.

Casi todos los navegadores actuales comparten motor. MercBave prueba otra ruta: Servo, una
interfaz pequeña y un bloqueador hecho desde cero. No hay cuentas, sincronización ni telemetría.

## Capturas

| Tema claro | Tema oscuro |
|---|---|
| ![Nueva pestaña en claro](docs/img/inicio-claro.png) | ![Nueva pestaña en oscuro](docs/img/inicio-oscuro.png) |
| **Navegando** | **Ajustes y personalización** |
| ![rust-lang.org en MercBave](docs/img/pagina.png) | ![Página de ajustes](docs/img/ajustes.png) |

## Qué incluye

- **Bloqueador propio** de anuncios y rastreadores, compatible con la sintaxis Adblock, con contador por pestaña.
- **HTTPS por defecto:** las direcciones `http` se suben a `https`.
- **Personalización:** tema claro, oscuro o automático, cinco colores de acento y buscador (DuckDuckGo o Brave Search).
- **Lo básico bien hecho:** pestañas, marcadores, historial, favicons, zoom y pantalla completa.
- **Sandbox en Windows:** las páginas se ejecutan en un AppContainer, sin acceso a tus archivos
  ni a la red, y sin poder lanzar programas. No llega al nivel de Chrome: ver [docs/SANDBOX.md](docs/SANDBOX.md).
- **Datos locales:** todo se guarda en `%APPDATA%\MercBave`.

## Atajos

| Atajo | Acción |
|---|---|
| `Ctrl+T` / `Ctrl+W` | Nueva pestaña / cerrar |
| `Ctrl+Tab`, `Ctrl+1..9` | Cambiar de pestaña |
| `Ctrl+L`, `F6` | Barra de direcciones |
| `Ctrl+D` | Guardar marcador |
| `Ctrl+H` | Biblioteca |
| `Ctrl` `+` / `-` / `0` | Zoom |
| `Alt+←` / `Alt+→` | Atrás / adelante |
| `F5`, `Ctrl+R` | Recargar |
| `F11` | Pantalla completa |

## Cómo está hecho

```mermaid
flowchart LR
    UI["Interfaz<br/>HTML sobre Servo"] -->|comandos| APP["mercbave-window<br/>ventana y motor"]
    APP --> CORE["mercbave-core<br/>pestañas, historial,<br/>ajustes y filtros"]
    APP --> SERVO["Servo<br/>páginas web"]
    CORE -->|bloquea o permite| SERVO
```

| Crate | Función |
|---|---|
| `mercbave-core` | Lógica independiente del motor: barra de direcciones, pestañas, historial, marcadores, ajustes y filtros. |
| `mercbave-window` | Ventana nativa con Servo. La interfaz es HTML (`crates/mercbave-window/ui`). |
| `mercbave-sandbox` | AppContainer, job object y mitigaciones para los procesos de contenido. |
| `mercbave-desktop` | Interfaz de texto para probar el núcleo sin motor. |

## Compilar (Windows)

Necesitas Rust, LLVM/clang, NASM, CMake y Ninja en el `PATH`, y `LIBCLANG_PATH`
apuntando a la carpeta `bin` de LLVM.

```powershell
git clone https://github.com/MercuGmes/mercbave
cd mercbave
cargo run --profile fast -p mercbave-window -- example.com
```

La primera compilación de Servo tarda bastante; las siguientes, pocos minutos.
El binario final sale con `cargo build --release -p mercbave-window`.
Las pruebas del núcleo corren con `cargo test`.

## Hoja de ruta

- [x] Pestañas, marcadores, historial y ajustes
- [x] Bloqueador propio y HTTPS por defecto
- [ ] Descargas
- [ ] Listas de filtros grandes (EasyList) desde la interfaz
- [x] Sandbox en Windows (AppContainer, ver [docs/SANDBOX.md](docs/SANDBOX.md))
- [ ] Versiones firmadas para descargar
- [ ] Linux, macOS y Android

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Authors, reviewers and approvers: [@MercuGmes](https://github.com/MercuGmes)
- Privacy policy: [PRIVACY.md](PRIVACY.md)

Todavía no hay versiones firmadas publicadas; la solicitud está pendiente. Detalles en [docs/FIRMA.md](docs/FIRMA.md).

## Licencia

El código de MercBave es [MIT](LICENSE). Servo se distribuye bajo MPL-2.0; ver [NOTICE](NOTICE).
