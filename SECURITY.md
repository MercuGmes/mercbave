# Seguridad

## Qué protege MercBave
- Las páginas se ejecutan en un sandbox de Windows (AppContainer, job object y mitigaciones): sin
  acceso a tus archivos ni a la red y sin poder lanzar programas. Detalles en [docs/SANDBOX.md](docs/SANDBOX.md).
- El código propio es Rust seguro, salvo las llamadas a Windows de `crates/mercbave-sandbox`.
- El motor de JavaScript lleva los arreglos de seguridad de Firefox ESR 153.9.
- Las páginas web no pueden enviar órdenes al navegador: los comandos internos solo los acepta la
  interfaz propia y las páginas internas (Ajustes, Biblioteca), nunca una página de internet.
- Una página web no puede llevar la pestaña a `file:`, `data:` ni a otros esquemas.
- Los textos que vienen de la web (títulos, direcciones) se escapan antes de mostrarse en páginas internas.
- HTTPS por defecto y bloqueo de rastreadores propio. Ningún dato sale a servicios de terceros.
- Datos locales (historial, marcadores, ajustes) en `%APPDATA%\MercBave`, sin cifrar.

## Límites conocidos
- El motor Servo es joven y **su sandbox no llega al de Chrome o Firefox**: la red, parte de los gráficos y
  los datos guardados quedan en el proceso principal, que confía en los procesos aislados. No lo uses para
  banca, trabajo sensible ni sitios críticos.
- El `.exe` no está firmado con certificado de editor, así que Windows puede mostrar "editor desconocido".
- Las actualizaciones no son automáticas: descarga siempre la versión más reciente.

## Comprobar la descarga
Compara el SHA-256 del `.exe` con el publicado junto a la versión:
`Get-FileHash .\MercBave.exe -Algorithm SHA256`

## Reportar un fallo de seguridad
Abre un aviso privado en el repositorio (Security > Report a vulnerability) en vez de una incidencia pública.
