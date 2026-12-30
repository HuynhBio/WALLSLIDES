# WallSlides

> 🌐 [Tiếng Việt](README.md) | **English**

An ultra-lightweight, zero-dependency, cross-platform wallpaper changer for **WallpapersWide.com** written in pure Rust — targeting **< 100 KB** native binaries without UPX compression.

## Highlights

- **Tiny Binary (< 100 KB):** Measured **99.0 KB (`101,376` bytes)** on `x86_64-pc-windows-msvc` (including bilingual Vietnamese/English UI, embedded app icon, Common Controls v6 + PerMonitorV2 manifest, WinHTTP, Win32 Control Window, Dark Mode title bar, and System Tray) — no UPX.
- **Zero External Crates:** `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` are completely empty. Uses raw OS FFI (`winhttp.dll`, `user32.dll`, `advapi32.dll`, `shell32.dll`, `dwmapi.dll` on Windows; dynamic `dlopen` of `libcurl.so.4`, `libgtk-3.so.0`, and `libayatana-appindicator3.so.1` on Linux).
- **Bilingual UI (Vietnamese / English):** Defaults to Vietnamese (`lang=vi`) with a live **Language / Ngôn ngữ** switcher in the Control Window and localized System Tray menus on both Windows and Linux (persisted in `config.ini`).
- **Always-On System Tray (Windows & Linux) & Hide-to-Tray:**
  - Launching the Control Window automatically ensures `--daemon` + System Tray icon are active (`Shell_NotifyIconW` on Windows; `AppIndicator3` with `GtkStatusIcon` fallback on Linux, silently skipped in headless sessions).
  - Clicking **Minimize (`_`)**, **Close (`X`)**, or **Save & Hide** hides the window to the System Tray and releases 100% of Control Window RAM.
  - Double-clicking `wallslides.exe` on Windows opens no console window (`windows_subsystem = "windows"`), while CLI invocations still attach to the parent console.
- **Embedded Custom App Icon:** `assets/wallslides.ico` embedded into the Windows PE binary via a pure-Rust `.res` generator in `build.rs`; `assets/wallslides.svg` auto-installed to `~/.local/share/icons/hicolor/scalable/apps/` on Linux.
- **Zero `core::fmt` in Runtime Code:** Uses stack-allocated byte buffers (`StackBuf<N>`) and direct OS stdout/stderr writes.
- **Single-Binary Dual-Mode Architecture:**
  - `wallslides --daemon` — Low-RAM background scheduler (0% CPU while idle) with instant IPC wakeup and native System Tray on both Windows and Linux.
  - `wallslides` / `wallslides --ui` — Native Control Window (~430×344 px); focuses the existing window if already open.
  - `wallslides --next` — Signals the running daemon for instant switching or runs standalone.
- **Double-Buffered Prefetch & Offline Fallback:**
  - Swaps pre-downloaded `next.jpg` → `current.jpg` and sets desktop wallpaper immediately, then prefetches the next unseen wallpaper in the background.
  - Tracks seen slugs using 8-byte **FNV-1a 64-bit** hashes in `history.bin` with automatic page advancement.
  - Detects `DSMsg` daily rate-limit headers and network failures, falling back to cached wallpapers in `pool/`.

## Supported WallpapersWide Feeds

- `top` — Top wallpapers
- `latest` — Latest wallpapers
- `random` — Random wallpapers
- `category` — All 27 standard categories (`Aero`, `Animals`, `Architecture`, ..., `Nature`, ..., `Vintage`)
- `favorites` — Favorites by WallpapersWide username

## Usage

```text
wallslides [MODE] [OPTIONS]

MODES:
  --ui                   Open control window (default; ensures daemon + System Tray)
  --daemon               Run background scheduler with System Tray (Windows & Linux)
  --next                 Signal running daemon (or switch immediately if no daemon)
  --reload               Signal running daemon to reload config.ini
  --quit                 Signal running daemon to exit cleanly
  --print-url            Print the resolved RSS feed URL for the active config
  -h, --help             Print help
  -V, --version          Print version

OPTIONS:
  --mode <MODE>          top | latest | random | favorites | category
  --category <NAME>      Category name (e.g. "Nature", "Black and White")
  --user <USERNAME>      WallpapersWide username (for favorites mode)
  --resolution <WxH>     Target resolution (e.g. 1920x1080) or auto
  --style <STYLE>        fill | stretch | center | tile
  --interval <MINUTES>   Rotation interval in minutes (1..10080)
  --page <N>             Starting RSS page number (>= 1)
  --no-prefetch          Skip post-switch prefetch during standalone --next
  --out <PATH>           Download .jpg to PATH without changing desktop wallpaper
```

### Examples

```bash
# Open the native Control Window (also ensures System Tray daemon is running)
wallslides

# Start background daemon with System Tray icon (Windows & Linux)
wallslides --daemon

# Switch wallpaper immediately (signals daemon if running)
wallslides --next

# Download a single wallpaper without modifying the desktop
wallslides --next --mode category --category "Black and White" --resolution 2560x1440 --out wall.jpg
```

## Configuration & Data Paths

| Platform | `config.ini` | Cache (`current.jpg`, `next.jpg`, `history.bin`, `pool/`) |
| :--- | :--- | :--- |
| **Windows** | `%LOCALAPPDATA%\WallSlides\config.ini` | `%LOCALAPPDATA%\WallSlides\` |
| **Linux** | `~/.config/wallslides/config.ini` | `~/.cache/wallslides/` |

### Linux Desktop Environment Support

Display resolution is detected from `/sys/class/drm/card*-*/modes`. Wallpaper application automatically dispatches by `$WAYLAND_DISPLAY` and `$XDG_CURRENT_DESKTOP`:

- **Wayland (Sway / Hyprland / Niri):** `swww` (fallback `swaybg`)
- **GNOME / Cinnamon:** `gsettings` (`picture-uri` + `picture-uri-dark`)
- **KDE Plasma:** `plasma-apply-wallpaperimage`
- **XFCE:** `xfconf-query`
- **Minimal X11:** `feh`

## Building from Source

### Development & Tests (Stable Rust, Edition 2024)

```bash
cargo check --all-targets
cargo test
```

### Sub-100 KB Release Build (Rust Nightly + `rust-src`)

Install the `nightly` toolchain and `rust-src` component once:

```bash
rustup toolchain install nightly
rustup component add rust-src --toolchain nightly
```

Then run the platform release script (invokes nightly via `rustup`, uses `-Z build-std` + `-C panic=immediate-abort`, and enforces the `< 100 KB` size gate):

- **Windows (`x86_64-pc-windows-msvc`):**
  ```powershell
  .\scripts\build-release.ps1
  ```
- **Linux (`x86_64-unknown-linux-gnu`):**
  ```sh
  ./scripts/build-release.sh
  ```

> **Note for Arch / Manjaro Linux:** Install Rust via `rustup` (rather than only the distro `rust` package) so `rustup run nightly` and `rust-src` are available.

## Project Layout

```text
├── Cargo.toml                 # Zero external crates + size-optimized [profile.release]
├── .cargo/config.toml         # Target-isolated MSVC and GNU linker flags
├── build.rs                   # Zero-dep MSVC manifest + pure-Rust Win32 .res icon embedding
├── assets/
│   ├── app.manifest           # Windows Common Controls v6 + PerMonitorV2 DPI
│   ├── wallslides.ico         # Windows app icon (16×16 & 32×32 PNG-in-ICO)
│   └── wallslides.svg         # Linux scalable tray & launcher icon
├── scripts/                   # Nightly build-std <100 KB release build scripts
└── src/
    ├── main.rs                # Entrypoint, manual CLI parser, daemon scheduler
    ├── buf.rs                 # StackBuf<N> zero-allocation string/number builder
    ├── rng.rs                 # Xorshift64 PRNG & 32-hex DSID generator
    ├── rss.rs                 # URL builder, slug normalizer, zero-copy XML parser
    ├── config.rs              # Flat key=value config.ini parser/writer (with lang=vi|en)
    ├── cache.rs               # FNV-1a history.bin, prefetch double-buffer, offline pool
    ├── ipc.rs                 # Windows Named Events / Linux PID + SIGUSR1/SIGUSR2
    ├── platform/
    │   ├── mod.rs             # Platform trait, URL/header/JPEG validation
    │   ├── windows.rs         # Raw FFI: WinHTTP, DPI/GetSystemMetrics, Registry, SPI
    │   └── linux.rs           # Raw FFI: dlopen libcurl.so.4, DRM modes, DE setters
    └── ui/
        ├── mod.rs             # Shared FormState, Vi/En string tables, presets, autostart
        ├── win32_gui.rs       # Raw Win32 Control Window + Dark Mode + System Tray
        └── linux_gtk_ffi.rs   # Raw dlopen GTK3 Control Window + AppIndicator3/GtkStatusIcon Tray
```

## License

Copyright (C) 2026 HuynhBio

This program is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License** as published by the Free Software Foundation, either **version 3** of the License, or (at your option) any later version (`GPL-3.0-or-later`).

See [LICENSE](LICENSE) for the full license text.

