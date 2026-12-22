# MercBave

Navegador de escritorio escrito en Rust, con bloqueo de rastreadores y HTTPS por defecto.
Usa [Servo](https://servo.org) como motor en lugar de Chromium y un bloqueador propio.

![MercBave](docs/screenshot.png)

> Estado: experimental. Sirve para probar y desarrollar; no lo uses para banca ni para
> sitios críticos (ver [SECURITY.md](SECURITY.md)).

## Qué incluye

- Pestañas, barra de direcciones, marcadores, historial y favicons.
- Bloqueador de rastreadores y anuncios propio, con listas en sintaxis Adblock.
- HTTPS por defecto.
- Ajustes: buscador, tema claro/oscuro, color de acento.
- Todo se guarda solo en el equipo, en `%APPDATA%\MercBave`.

## Atajos

| Atajo | Acción |
|---|---|
| Ctrl+T / Ctrl+W | Nueva pestaña / cerrar |
| Ctrl+Tab, Ctrl+1..9 | Cambiar de pestaña |
| Ctrl+L, F6 | Barra de direcciones |
| Ctrl+D | Guardar marcador |
| Ctrl+H | Biblioteca |
| Ctrl++, Ctrl+-, Ctrl+0 | Zoom |
| Alt+Izq / Alt+Der | Atrás / adelante |
| F5, Ctrl+R | Recargar |
| F11 | Pantalla completa |

## Estructura

| Crate | Función |
|---|---|
| `mercbave-core` | Lógica independiente del motor: barra de direcciones, pestañas, historial, marcadores, ajustes y motor de filtros. |
| `mercbave-window` | Ventana nativa con Servo. La interfaz es HTML (`crates/mercbave-window/ui`). |
| `mercbave-desktop` | Interfaz de texto para probar el núcleo sin motor. |

## Compilar (Windows)

Hace falta Rust, LLVM/clang, NASM, CMake y Ninja en el `PATH`, y `LIBCLANG_PATH` apuntando
a la carpeta `bin` de LLVM.

```
cargo run --profile fast -p mercbave-window -- example.com
```

La primera compilación de Servo tarda un buen rato. Para el binario final:
`cargo build --release -p mercbave-window`.

Pruebas del núcleo: `cargo test`.

## Pendiente

- Descargas.
- Listas de filtros grandes (EasyList) cargadas desde la interfaz.
- Aislamiento por procesos con sandbox (Servo aún no lo soporta en Windows).
- Linux, macOS y Android.

## Firma

Las versiones publicadas para Windows se firman con el certificado que SignPath Foundation ofrece a proyectos libres. La política y los pasos están en [docs/FIRMA.md](docs/FIRMA.md).

## Licencia

MIT para el código de MercBave. Servo se distribuye bajo MPL-2.0; ver [NOTICE](NOTICE).
