# Seguridad

## Qué protege MercBave
- Todo el código propio es Rust seguro (sin `unsafe`).
- Las páginas web no pueden enviar órdenes al navegador: los comandos internos solo los acepta la
  interfaz propia y las páginas internas (Ajustes, Biblioteca), nunca una página de internet.
- Una página web no puede llevar la pestaña a `file:`, `data:` ni a otros esquemas.
- Los textos que vienen de la web (títulos, direcciones) se escapan antes de mostrarse en páginas internas.
- HTTPS por defecto y bloqueo de rastreadores propio. Ningún dato sale a servicios de terceros.
- Datos locales (historial, marcadores, ajustes) en `%APPDATA%\MercBave`, sin cifrar.

## Límites conocidos
- El motor Servo es joven y **no tiene el aislamiento por procesos de Chrome o Firefox**. Un fallo grave en
  el motor podría afectar a todo el programa. No lo uses para banca, trabajo sensible ni sitios críticos.
- El `.exe` no está firmado con certificado de editor, así que Windows puede mostrar "editor desconocido".
- Las actualizaciones no son automáticas: descarga siempre la versión más reciente.

## Comprobar la descarga
Compara el SHA-256 del `.exe` con el publicado junto a la versión:
`Get-FileHash .\MercBave.exe -Algorithm SHA256`

## Reportar un fallo de seguridad
Abre un aviso privado en el repositorio (Security > Report a vulnerability) en vez de una incidencia pública.
