# Estado del proyecto (guardado antes de apagar)

- Última versión funcional: commit más reciente de `master`. Pruebas: `cargo test` (24 ok).
- Exe de prueba (debug): `dist/MercBave-prueba.exe` (listo para usar, ~198 MB).
- Exe optimizado (release): pendiente. Para terminarlo, en PowerShell:

```powershell
$env:PATH += ";C:\Program Files\LLVM\bin;C:\Program Files\NASM;$env:APPDATA\Python\Python314\Scripts"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
cd D:\rust-browser
cargo build --release -p mercbave-window
```

  Resultado: `target\release\mercbave-window.exe`. Cargo retoma lo ya compilado.
- Pendiente: Android (solo se instaló el trabajo previo a medias, sin SDK/NDK), iOS descartado por ahora,
  probar `target=_blank`, CI en GitHub, firmar el exe.

## Compilar rápido
- Pruebas diarias: `cargo build --profile fast -p mercbave-window` (la primera vez tarda; luego 1 a 3 min). Salida: `target\fast\mercbave-window.exe`.
- Entrega final: `cargo build --release -p mercbave-window` (LTO completo, lento).
