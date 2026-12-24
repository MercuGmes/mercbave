# Sandbox en Windows

Desde la versión 0.2.0, MercBave ejecuta las páginas en procesos aislados. Servo no
trae sandbox para Windows, así que esta parte es de MercBave.

## Qué hace

Cada proceso que ejecuta páginas (JavaScript y maquetado) nace así:

- **AppContainer sin capacidades:** no puede leer ni escribir tus archivos, ni
  conectarse a la red, ni abrir el proceso principal.
- **Job object:** no puede lanzar programas, usar el portapapeles, cambiar el
  escritorio ni apagar el equipo, y muere con el navegador.
- **Mitigaciones de Windows:** sin DLL remotas, de baja integridad ni de extensión;
  solo fuentes del sistema; falla ante *handles* inválidos.
- **Entorno recortado:** solo recibe las variables que Windows necesita.

El proceso principal (ventana, red, gráficos, datos guardados) no está aislado.
Además rechaza las peticiones `file:` que no vengan de un archivo que hayas abierto
tú, para que un proceso aislado no pueda pedirle que lea por él.

## Qué NO protege

No es el sandbox de Chrome o Edge. En concreto:

- **Tus datos dentro del navegador.** Servo confía en sus procesos de contenido: uno
  comprometido podría pedir cookies o almacenamiento de otros sitios.
- **El proceso principal.** La red, la composición de gráficos y WebGL corren sin
  aislar; un fallo ahí no lo frena el sandbox.
- **La comunicación entre procesos** no se diseñó para un extremo hostil. Se
  añadieron comprobaciones a los *handles*, pero nadie externo la ha auditado.
- El kernel de Windows: se le puede atacar desde un AppContainer.

No lo uses para banca ni para sitios críticos.

## Cómo está hecho

| Pieza | Cambio |
|---|---|
| `crates/mercbave-sandbox` | Crea el contenedor, da permiso de lectura sobre el `.exe` y arranca los procesos. Es el único código propio con `unsafe`. |
| `vendor/servo-constellation` | Si hay contenedor preparado, arranca el contenido con lo anterior. |
| `vendor/ipc-channel` | Nombres de tubería válidos dentro de un AppContainer; el proceso principal recoge los *handles* del hijo (que no puede entregarlos) y comprueba lo que recibe. |

`vendor/` contiene copias de esas piezas de Servo 0.9.0 con los cambios aplicados.
Al actualizar Servo hay que volver a aplicarlos o quitarlos si ya no hacen falta.

## Desactivarlo

En Ajustes, o para una sola vez: `MercBave.exe --sin-sandbox`. Ajustes muestra si
está activo.
