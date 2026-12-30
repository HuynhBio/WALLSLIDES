# WallSlides

> 🌐 [Tiếng Việt](README.md) | **English**

An ultra-lightweight, zero-dependency, cross-platform wallpaper changer for **WallpapersWide.com** written in pure Rust — featuring a **bilingual Vietnamese / English native GUI & always-on System Tray** while targeting **< 100 KB** native binaries without UPX compression.

---

## Table of Contents

- [Highlights](#highlights)
- [Requirements & Dependencies](#requirements--dependencies)
  - [1. Runtime Dependencies](#1-runtime-dependencies)
  - [2. Build Dependencies](#2-build-dependencies)
- [Building & Installing](#building--installing)
- [Usage Guide](#usage-guide)
  - [Control Window & System Tray](#control-window--system-tray)
  - [Command-Line Interface (CLI)](#command-line-interface-cli)
  - [Quick Examples](#quick-examples)
- [Configuration (`config.ini`) & Data Paths](#configuration-configini--data-paths)
- [Linux Desktop Environment Support](#linux-desktop-environment-support)
- [Troubleshooting](#troubleshooting)
- [Project Layout](#project-layout)
- [License](#license)

---

## Highlights

- **Tiny Binary (< 100 KB, no UPX):**
  - **Windows (`x86_64-pc-windows-msvc`):** Measured **99.0 KB (`101,376` bytes)** including bilingual Vietnamese/English UI, embedded app icon, Common Controls v6 + PerMonitorV2 manifest, WinHTTP, Win32 Control Window, Dark Mode title bar, and System Tray.
  - **Linux (`x86_64-unknown-linux-gnu`):** Eliminates `std::process::Command`, `std::thread`, `.eh_frame`, and `-z separate-code` page padding using raw POSIX FFI (`fork`/`execvp`/`pthread`/`dlopen`).
- **Zero External Crates:** `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` are completely empty.
- **Bilingual UI (Vietnamese / English):** Defaults to Vietnamese (`lang=vi`) with a live **Language / Ngôn ngữ** switcher in the Control Window and localized System Tray context menus on both Windows and Linux (persisted in `config.ini`).
- **Always-On System Tray (Windows & Linux) & Hide-to-Tray:**
  - Opening the Control Window automatically ensures `--daemon` + System Tray icon are active (`Shell_NotifyIconW` on Windows; `AppIndicator3` with `GtkStatusIcon` fallback on Linux, silently skipped in headless sessions).
  - Clicking **Minimize (`_`)**, **Close (`X`)**, or **Save & Hide** hides the window to the System Tray and releases 100% of Control Window RAM.
  - Double-clicking `wallslides.exe` on Windows opens no console window (`windows_subsystem = "windows"`), while CLI invocations still attach to the parent console.
- **Embedded Custom App Icon:** `assets/wallslides.ico` (16×16 & 32×32 PNG-in-ICO) embedded into the Windows PE binary via a pure-Rust `.res` generator in `build.rs`; `assets/wallslides.svg` auto-installed to `~/.local/share/icons/hicolor/scalable/apps/` on Linux.
- **Zero `core::fmt` in Runtime Code:** Uses stack-allocated byte buffers (`StackBuf<N>`) and direct OS stdout/stderr writes.
- **Double-Buffered Prefetch & Offline Fallback:**
  - Swaps pre-downloaded `next.jpg` → `current.jpg` and sets desktop wallpaper immediately, then prefetches the next unseen wallpaper in the background.
  - Tracks seen slugs using 8-byte **FNV-1a 64-bit** hashes in `history.bin` with automatic page advancement.
  - Detects `DSMsg` daily rate-limit headers and network failures, falling back to cached wallpapers in `pool/`.

---

## Requirements & Dependencies

### 1. Runtime Dependencies

#### Windows (Windows 10 / 11 x64)
- **No extra runtime installation required** — uses built-in Windows DLLs (`winhttp.dll`, `user32.dll`, `advapi32.dll`, `shell32.dll`, `dwmapi.dll`, `gdi32.dll`).
- On a bare Windows installation missing `VCRUNTIME140.dll`, install the [Microsoft Visual C++ Redistributable (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe).

#### Linux (x86_64 glibc)

Because WallSlides loads system libraries dynamically via `dlopen`, **no `-dev`/`-devel` header packages are needed** — only the runtime shared libraries:

| Component | Shared Library / Binary | Requirement | Purpose |
| :--- | :--- | :--- | :--- |
| **HTTPS Networking** | `libcurl.so.4` (`curl` / `libcurl4`) | **Required** | Fetch WallpapersWide RSS feeds & JPEG images |
| **Control Window** | `libgtk-3.so.0` (`gtk3`) | Optional (for `--ui`) | Native GTK3 Control Window & X11 tray fallback |
| **Modern System Tray** | `libayatana-appindicator3.so.1` (or `libappindicator3.so.1`) | Recommended | System Tray icon on Wayland / GNOME / KDE / XFCE |
| **Open Cache Folder** | `xdg-open` (`xdg-utils`) | Optional | **Open Folder** button in the Control Window |
| **Desktop Wallpaper Setter** | `gsettings` / `plasma-apply-wallpaperimage` / `xfconf-query` / `swww` / `swaybg` / `feh` | Per your DE/WM | Applies the downloaded wallpaper to your desktop |

**Quick runtime install commands by distribution:**

- **Arch Linux / Manjaro / EndeavourOS:**
  ```bash
  sudo pacman -S --needed curl gtk3 libayatana-appindicator xdg-utils
  # For Hyprland / Sway / Niri (Wayland wlroots), also install swww (or swaybg):
  # sudo pacman -S --needed swww
  # For minimal X11 WMs (i3 / bspwm / dwm / Openbox), also install feh:
  # sudo pacman -S --needed feh
  ```
- **Ubuntu / Debian / Linux Mint / Pop!_OS:**
  ```bash
  # Debian 12 / Ubuntu 22.04:
  sudo apt update && sudo apt install -y libcurl4 libgtk-3-0 libayatana-appindicator3-1 xdg-utils
  # Ubuntu 24.04+ / Debian testing (t64 transition):
  sudo apt update && sudo apt install -y libcurl4t64 libgtk-3-0t64 libayatana-appindicator3-1 xdg-utils
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y libcurl gtk3 libayatana-appindicator-gtk3 xdg-utils
  ```

> **GNOME Note:** On GNOME Shell, enable the **AppIndicator and KStatusNotifierItem Support** extension (`gnome-shell-extension-appindicator`) to display System Tray icons in the top bar.

---

### 2. Build Dependencies

> WallSlides uses **0 external Rust crates** and loads `libcurl` / `libgtk-3` via `dlopen` at runtime, so `pkg-config`, `libgtk-3-dev`, and `libcurl-dev` are **not required** to compile.

#### Windows
1. **Visual Studio Build Tools** (or Visual Studio) with the **Desktop development with C++** workload (MSVC `link.exe` + Windows SDK).
2. **Rustup** ([rustup.rs](https://rustup.rs)) with `stable` and `nightly` + `rust-src` (for sub-100 KB release builds):
   ```powershell
   rustup toolchain install stable-x86_64-pc-windows-msvc
   rustup toolchain install nightly-x86_64-pc-windows-msvc --component rust-src
   ```

#### Linux
1. **Base C toolchain / linker** (`gcc`, `binutils`, `libc`) and **`rustup`**:
   - **Arch / Manjaro:**
     ```bash
     sudo pacman -S --needed base-devel rustup
     ```
     > ⚠️ Replace the distro `rust` package with `rustup` if installed, since system `/usr/bin/cargo` does not support `+nightly` toolchains or `rust-src`.
   - **Ubuntu / Debian:**
     ```bash
     sudo apt update && sudo apt install -y build-essential curl
     curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
     source "$HOME/.cargo/env"
     ```
   - **Fedora:**
     ```bash
     sudo dnf groupinstall -y "Development Tools"
     curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
     source "$HOME/.cargo/env"
     ```
2. **Install Rust `stable` and `nightly` + `rust-src`:**
   ```bash
   rustup toolchain install stable
   rustup toolchain install nightly --component rust-src
   ```

---

## Building & Installing

### 1. Development Check & Unit Tests (Stable Rust, Edition 2024)

```bash
git clone https://github.com/HuynhBio/WALLSLIDES.git
cd WALLSLIDES
cargo check --all-targets
cargo test
```

### 2. Sub-100 KB Release Build (Rust Nightly + `build-std`)

Run the platform release script (automatically invokes nightly via `rustup`, builds with `-Z build-std=std,panic_abort` + `-C panic=immediate-abort`, and checks the `< 100 KB` budget):

- **Windows (`x86_64-pc-windows-msvc`):**
  ```powershell
  .\scripts\build-release.ps1
  # Output: target\x86_64-pc-windows-msvc\release\wallslides.exe
  ```
- **Linux (`x86_64-unknown-linux-gnu`):**
  ```sh
  ./scripts/build-release.sh
  # Output: target/x86_64-unknown-linux-gnu/release/wallslides
  ```

### 3. Installing

- **Windows:** Place `wallslides.exe` anywhere (e.g. `C:\Tools\WallSlides\wallslides.exe`), double-click to launch, and check **Start with OS** if desired.
- **Linux:**
  ```sh
  sudo install -m 755 target/x86_64-unknown-linux-gnu/release/wallslides /usr/local/bin/wallslides
  # Launch Control Window (also installs ~/.local/share/icons/hicolor/scalable/apps/wallslides.svg):
  wallslides
  ```

---

## Usage Guide

### Control Window & System Tray

Launching `wallslides` opens the native Control Window and ensures the background `--daemon` + System Tray icon are running:

- **Mode:** Choose among 5 WallpapersWide feeds:
  - `Top` — Top wallpapers
  - `Latest` — Latest uploads
  - `Random` — Random wallpapers
  - `Category` — All 27 standard categories (`Aero`, `Animals`, `Architecture`, ..., `Nature`, ..., `Vintage`)
  - `Favorites` — Favorites by WallpapersWide username
- **Category / User:** Automatically enabled when **Mode** is `Category` (27-category dropdown) or `Favorites` (username field), and disabled for `Top` / `Latest` / `Random`.
- **Resolution:** Defaults to `Auto (WxH)` detected from your primary display, or pick a fixed preset (`1920x1080`, `2560x1440`, `2560x1600`, `3840x2160`, `3440x1440`).
- **Display Style:** `Fill`, `Stretch`, `Center`, or `Tile`.
- **Interval (min) & Auto change:** Set rotation interval (`1..10080` minutes) or uncheck *Auto change* for manual-only switching.
- **System:** Check *Start with OS* to manage OS login autostart (`HKCU\...\Run` on Windows; `~/.config/autostart/wallslides.desktop` on Linux).
- **Language:** Switch live between **Tiếng Việt** and **English**; click **Save & Hide** to persist to `config.ini` and update the System Tray menu.
- **System Tray actions:**
  - **Double-click** (Windows): Reopen the Control Window.
  - **Right-click menu:** **Next Wallpaper**, **Settings**, and **Exit** (stops the background daemon).
  - Clicking Minimize (`_`) or Close (`X`) hides to the System Tray and releases GUI memory.

### Command-Line Interface (CLI)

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

### Quick Examples

```bash
# Open the native Control Window (also ensures System Tray daemon is running)
wallslides

# Start background daemon with System Tray icon (Windows & Linux)
wallslides --daemon

# Switch wallpaper immediately (signals daemon if running)
wallslides --next

# Stop the running background daemon
wallslides --quit

# Download a single wallpaper without modifying the desktop
wallslides --next --mode category --category "Black and White" --resolution 2560x1440 --out wall.jpg
```

---

## Configuration (`config.ini`) & Data Paths

| Platform | `config.ini` | Cache (`current.jpg`, `next.jpg`, `history.bin`, `pool/`) | Login Autostart |
| :--- | :--- | :--- | :--- |
| **Windows** | `%LOCALAPPDATA%\WallSlides\config.ini` | `%LOCALAPPDATA%\WallSlides\` | Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WallSlides` |
| **Linux** | `~/.config/wallslides/config.ini` | `~/.cache/wallslides/` | `~/.config/autostart/wallslides.desktop` |

Example `config.ini`:

```ini
mode=top
category=Nature
username=
resolution=auto
style=fill
interval_minutes=30
auto_change=true
autostart=false
lang=vi
page=1
dsid=0123456789abcdef0123456789abcdef
```

---

## Linux Desktop Environment Support

Display resolution is detected from `/sys/class/drm/card*-*/modes`. Wallpaper application automatically dispatches by `$WAYLAND_DISPLAY` and `$XDG_CURRENT_DESKTOP`:

| Desktop / WM | Tool Used | Notes |
| :--- | :--- | :--- |
| **Wayland (Hyprland / Sway / Niri)** | `swww` (fallback `swaybg`) | Start `swww-daemon` at login for smooth wallpaper updates |
| **GNOME / Cinnamon** | `gsettings` | Updates `picture-uri`, `picture-uri-dark`, and `picture-options` |
| **KDE Plasma** | `plasma-apply-wallpaperimage` | Built into KDE Plasma 5/6 |
| **XFCE** | `xfconf-query` | Updates all `/last-image` monitor/workspace properties in `xfce4-desktop` |
| **Minimal X11 (i3 / bspwm / dwm)** | `feh` | Maps `--bg-fill`, `--bg-scale`, `--bg-center`, `--bg-tile` |

---

## Troubleshooting

- **Linux build reports `error: no such command: +nightly` or missing `library/Cargo.lock`:**
  - Caused by system `/usr/bin/cargo` taking precedence over `rustup`, or missing `rust-src` on the active `nightly` toolchain.
  - Fix:
    ```bash
    rustup toolchain install nightly --component rust-src
    ./scripts/build-release.sh
    ```
- **Linux `--ui` does not open or System Tray icon does not appear:**
  - Verify `gtk3` (`libgtk-3.so.0`) and `libayatana-appindicator` are installed; on GNOME, enable the *AppIndicator* shell extension.
- **Windows `.\scripts\build-release.ps1` fails with `Access is denied` while linking:**
  - An older `wallslides.exe` daemon is still running and holding the binary lock. Stop it first with `.\target\x86_64-pc-windows-msvc\release\wallslides.exe --quit`.

---

## Project Layout

```text
├── Cargo.toml                 # Zero external crates + size-optimized [profile.release]
├── .cargo/config.toml         # Target-isolated MSVC and GNU linker flags
├── build.rs                   # Zero-dep MSVC manifest + pure-Rust Win32 .res icon embedding
├── assets/
│   ├── app.manifest           # Windows Common Controls v6 + PerMonitorV2 DPI
│   ├── wallslides.ico         # Windows app icon (16×16 & 32×32 PNG-in-ICO)
│   └── wallslides.svg         # Linux scalable tray & launcher icon
├── scripts/
│   ├── build-release.ps1      # Windows nightly <100 KB release build script
│   └── build-release.sh       # Linux nightly <100 KB release build script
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
    │   └── linux.rs           # Raw FFI: dlopen libcurl.so.4, POSIX fork/exec/pthread, DRM, DE setters
    └── ui/
        ├── mod.rs             # Shared FormState, Vi/En string tables, presets, autostart
        ├── win32_gui.rs       # Raw Win32 Control Window + Dark Mode + System Tray
        └── linux_gtk_ffi.rs   # Raw dlopen GTK3 Control Window + AppIndicator3/GtkStatusIcon Tray
```

## License

Copyright (C) 2026 HuynhBio

This program is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License** as published by the Free Software Foundation, either **version 3** of the License, or (at your option) any later version (`GPL-3.0-or-later`).

See [LICENSE](LICENSE) for the full license text.
