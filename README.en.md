# WallSlides

> 🌐 [Tiếng Việt](README.md) | **English**

An ultra-lightweight, zero-dependency, cross-platform wallpaper changer for **WallpapersWide.com** written in pure Rust — targeting **< 100 KB** native binaries without UPX compression.

## Highlights

- **Tiny Binary (< 100 KB):** Measured **94.0 KB (`96,256` bytes)** on `x86_64-pc-windows-msvc` (including embedded Common Controls v6 + PerMonitorV2 manifest, WinHTTP, Win32 Control Window, Dark Mode title bar, and System Tray) — no UPX.
- **Zero External Crates:** `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` are completely empty. Uses raw OS FFI (`winhttp.dll`, `user32.dll`, `advapi32.dll`, `shell32.dll`, `dwmapi.dll` on Windows; dynamic `dlopen` of `libcurl.so.4` and `libgtk-3.so.0` on Linux).
- **Zero `core::fmt` in Runtime Code:** Uses stack-allocated byte buffers (`StackBuf<N>`) and direct OS stdout/stderr writes.
- **Single-Binary Dual-Mode Architecture:**
  - `wallslides --daemon` — Low-RAM background scheduler (0% CPU while idle) with instant IPC wakeup and Windows System Tray (`Shell_NotifyIconW`). Never loads GTK3 on Linux.
  - `wallslides` / `wallslides --ui` — Native Control Window (~420×340 px) that saves `config.ini`, signals hot reload to the daemon, and exits cleanly to return 100% of GUI memory.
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
  --ui                   Open control window (default)
  --daemon               Run background scheduler (with System Tray on Windows)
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
# Open the native Control Window
wallslides

# Start background daemon (adds System Tray icon on Windows)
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

Install the `rust-src` component for nightly once:

```bash
rustup component add rust-src --toolchain nightly
```

Then run the platform release script (enforces the `< 100 KB` size gate):

- **Windows (`x86_64-pc-windows-msvc`):**
  ```powershell
  .\scripts\build-release.ps1
  ```
- **Linux (`x86_64-unknown-linux-gnu`):**
  ```sh
  ./scripts/build-release.sh
  ```

## Project Layout

```text
├── Cargo.toml                 # Zero external crates + size-optimized [profile.release]
├── .cargo/config.toml         # Target-isolated MSVC and GNU linker flags
├── build.rs                   # Zero-dep MSVC manifest embedding
├── assets/app.manifest        # Windows Common Controls v6 + PerMonitorV2 DPI
├── scripts/                   # Nightly build-std <100 KB release build scripts
└── src/
    ├── main.rs                # Entrypoint, manual CLI parser, daemon scheduler
    ├── buf.rs                 # StackBuf<N> zero-allocation string/number builder
    ├── rng.rs                 # Xorshift64 PRNG & 32-hex DSID generator
    ├── rss.rs                 # URL builder, slug normalizer, zero-copy XML parser
    ├── config.rs              # Flat key=value config.ini parser/writer
    ├── cache.rs               # FNV-1a history.bin, prefetch double-buffer, offline pool
    ├── ipc.rs                 # Windows Named Events / Linux PID + SIGUSR1/SIGUSR2
    ├── platform/
    │   ├── mod.rs             # Platform trait, URL/header/JPEG validation
    │   ├── windows.rs         # Raw FFI: WinHTTP, DPI/GetSystemMetrics, Registry, SPI
    │   └── linux.rs           # Raw FFI: dlopen libcurl.so.4, DRM modes, DE setters
    └── ui/
        ├── mod.rs             # Shared FormState, presets, autostart, open-folder
        ├── win32_gui.rs       # Raw Win32 Control Window + Dark Mode + System Tray
        └── linux_gtk_ffi.rs   # Raw dlopen libgtk-3.so.0 Control Window
```

## License

Copyright (C) 2026 HuynhBio

This program is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License** as published by the Free Software Foundation, either **version 3** of the License, or (at your option) any later version (`GPL-3.0-or-later`).

See [LICENSE](LICENSE) for the full license text.

