# Firma del ejecutable

Los ejecutables de Windows se firman con un certificado de código gratuito para proyectos de código abierto, a través de [SignPath Foundation](https://signpath.org).

## Política de firma

- Solo se firman compilaciones hechas por GitHub Actions a partir de una etiqueta `v*` de este repositorio. Nunca se firma un binario compilado en un equipo personal.
- Cada solicitud de firma la aprueba manualmente la persona que mantiene el proyecto.
- El certificado lo emite SignPath Foundation, por eso el editor que muestra Windows es "SignPath Foundation".
- El programa no envía información a ningún servidor propio. Lo único que sale de tu equipo son las páginas que visitas. Los datos locales viven en `%APPDATA%\MercBave`.

## Configuración (una sola vez)

1. Hacer el repositorio público y confirmar que `LICENSE` es MIT.
2. Solicitar el plan gratuito en <https://signpath.org/apply> con la URL del repositorio.
3. En SignPath crear el proyecto `mercbave` con la política `release-signing` y conectar GitHub como origen de confianza.
4. En GitHub, en Settings → Secrets and variables → Actions:
   - secreto `SIGNPATH_API_TOKEN`
   - variable `SIGNPATH_ORGANIZATION_ID`
5. Publicar una etiqueta: `git tag v0.1.0 && git push origin v0.1.0`.

Mientras la variable `SIGNPATH_ORGANIZATION_ID` no exista, el trabajo `firmar-windows` se omite y la compilación sigue funcionando.

## Firma local de pruebas

`scripts/firmar.ps1` firma con un certificado autofirmado. Sirve para comprobar que el archivo no cambió, pero Windows no lo considera de confianza.
