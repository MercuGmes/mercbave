# MercBave

A privacy-focused web browser written in Rust, in the spirit of Brave: ad and
tracker blocking and HTTPS-by-default, built on a Rust engine instead of Chromium.

> **Status: experimental.** Pages render through Servo in a native window with tabs,
> an address bar and a shield counter, and MercBave's own request filter sits in
> front of every sub-resource. Typing into web pages works for basic keys only.

![MercBave](docs/screenshot.png)

## Architecture

| Crate | Role |
|---|---|
| `mercbave-core` | Engine-agnostic logic: address-bar resolution, tabs and navigation history, history/bookmark storage, privacy engine (own filter engine (EasyList-style lists) + HTTPS upgrade). |
| `mercbave-desktop` | Text front-end to exercise `mercbave-core` without an engine. |
| `mercbave-window` | Native window embedding [Servo](https://servo.org); every sub-resource request goes through the privacy engine. |

Keeping the logic independent of the engine lets desktop and mobile shells share it.

## Roadmap

- [x] Omnibox, tabs, history, bookmarks, privacy engine
- [x] Servo-backed window (desktop)
- [x] Tabs, address bar, shield counter (UI is HTML in a second Servo view: `crates/mercbave-window/ui`)
- [ ] Full keyboard input, IME, text selection and clipboard in pages
- [ ] Downloads, bookmarks and history UI, settings page
- [ ] Load EasyList / Brave filter lists, block at the network layer
- [ ] Persistent profile, settings
- [ ] CI releases for Windows, Linux, macOS
- [ ] Android, then iOS

## Build the window (Windows)

Needs LLVM/clang, NASM, CMake and Ninja on `PATH`, and `LIBCLANG_PATH` pointing at LLVM's `bin`.
The first build of Servo takes 20-30 minutes.

```
cargo run -p mercbave-window -- example.com [filters.txt]
```

Shortcuts: Ctrl+T new tab, Ctrl+W close, Ctrl+L or F6 address bar, Ctrl+R or F5 reload, Alt+Left/Right back and forward.

## Try the logic only

```
cargo test
cargo run -p mercbave-desktop            # optionally: cargo run -p mercbave-desktop -- easylist.txt
```

## License

MIT. Servo is MPL-2.0; files taken from it keep that license.
