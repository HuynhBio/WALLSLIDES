# WallSlides

> 🌐 **Tiếng Việt** | [English](README.en.md)

Ứng dụng tự động thay đổi hình nền lấy nguồn từ **WallpapersWide.com**, viết hoàn toàn bằng **Rust thuần** với mục tiêu **đa nền tảng (Windows / Linux)**, **0 crate phụ thuộc ngoài**, **giao diện song ngữ Tiếng Việt / English kèm System Tray luôn sẵn sàng**, và **file thực thi < 100 KB** (không nén UPX).

---

## Mục lục

- [Điểm nổi bật](#điểm-nổi-bật)
- [Yêu cầu & Phụ thuộc cần cài đặt](#yêu-cầu--phụ-thuộc-cần-cài-đặt)
  - [1. Phụ thuộc khi chạy (Runtime)](#1-phụ-thuộc-khi-chạy-runtime)
  - [2. Phụ thuộc để biên dịch từ mã nguồn (Build)](#2-phụ-thuộc-để-biên-dịch-từ-mã-nguồn-build)
- [Biên dịch & Cài đặt](#biên-dịch--cài-đặt)
- [Hướng dẫn sử dụng](#hướng-dẫn-sử-dụng)
  - [Cửa sổ điều khiển & System Tray](#cửa-sổ-điều-khiển--system-tray)
  - [Dòng lệnh (CLI)](#dòng-lệnh-cli)
  - [Ví dụ nhanh](#ví-dụ-nhanh)
- [Cấu hình `config.ini` & Thư mục dữ liệu](#cấu-hình-configini--thư-mục-dữ-liệu)
- [Hỗ trợ môi trường Desktop trên Linux](#hỗ-trợ-môi-trường-desktop-trên-linux)
- [Khắc phục sự cố thường gặp](#khắc-phục-sự-cố-thường-gặp)
- [Cấu trúc dự án](#cấu-trúc-dự-án)
- [Giấy phép](#giấy-phép)

---

## Điểm nổi bật

- **Binary siêu nhỏ (< 100 KB, không UPX):**
  - **Windows (`x86_64-pc-windows-msvc`):** Đã đo thực tế **99.0 KB (`101,376` bytes)** — bao gồm giao diện song ngữ Tiếng Việt/English, icon ứng dụng nhúng, manifest Common Controls v6 + PerMonitorV2, WinHTTP, cửa sổ Win32, thanh tiêu đề Dark Mode và System Tray.
  - **Linux (`x86_64-unknown-linux-gnu`):** Loại bỏ hoàn toàn `std::process::Command`, `std::thread`, bảng `.eh_frame` và đệm trang `-Wl,-z,noseparate-code`, dùng POSIX FFI thuần (`fork`/`execvp`/`pthread`/`dlopen`).
- **Zero-Dependency (0 crate ngoài):** `[dependencies]`, `[dev-dependencies]` và `[build-dependencies]` hoàn toàn trống.
- **Song ngữ Tiếng Việt / English:** Mặc định **Tiếng Việt**, đổi ngôn ngữ trực tiếp ngay trên cửa sổ điều khiển (`Ngôn ngữ`) và tự động đồng bộ xuống menu chuột phải của System Tray (lưu `lang=vi|en` trong `config.ini`).
- **System Tray luôn bật (Windows & Linux) + Ẩn về khay hệ thống:**
  - Mở cửa sổ điều khiển sẽ tự kích hoạt tiến trình nền `--daemon` kèm biểu tượng **WallSlides** trên khay hệ thống (`Shell_NotifyIconW` trên Windows; `AppIndicator3` / `GtkStatusIcon` trên Linux, tự bỏ qua nếu chạy headless không màn hình).
  - Bấm thu nhỏ (`_`), đóng (`X`) hoặc **Lưu & Ẩn** đều ẩn về System Tray và giải phóng 100% RAM cửa sổ giao diện.
  - Nhấp đúp file `.exe` trên Windows không hiện cửa sổ terminal đen (`windows_subsystem = "windows"`), nhưng vẫn in log bình thường khi chạy từ terminal/PowerShell.
- **Icon ứng dụng nhúng sẵn:** `assets/wallslides.ico` (16×16 & 32×32 PNG-in-ICO) nhúng trực tiếp vào PE Windows bằng `build.rs` thuần Rust; `assets/wallslides.svg` tự động cài vào `~/.local/share/icons/hicolor/scalable/apps/` trên Linux.
- **Không dùng `core::fmt` ở runtime:** Tự cài đặt bộ đệm stack (`StackBuf<N>`) và ghi thẳng stdout/stderr qua lời gọi hệ điều hành.
- **Tải trước (Double-Buffered Prefetch) & Fallback Offline:**
  - Đổi ảnh tức thì bằng cách chuyển `next.jpg` → `current.jpg`, áp dụng hình nền rồi tải trước ảnh tiếp theo ở luồng nền.
  - Theo dõi ảnh đã xem bằng mã băm **FNV-1a 64-bit** (8 byte/ảnh) trong `history.bin`, tự động sang trang RSS mới khi hết ảnh chưa xem.
  - Tự nhận diện header giới hạn tải `DSMsg` hoặc mất mạng để chuyển sang dùng ngẫu nhiên ảnh đã lưu trong `pool/`.

---

## Yêu cầu & Phụ thuộc cần cài đặt

### 1. Phụ thuộc khi chạy (Runtime)

#### Windows (Windows 10 / 11 x64)
- **Không cần cài thêm thư viện nào** — ứng dụng dùng trực tiếp các DLL có sẵn của Windows (`winhttp.dll`, `user32.dll`, `advapi32.dll`, `shell32.dll`, `dwmapi.dll`, `gdi32.dll`).
- Nếu chạy trên máy Windows cài mới hoàn toàn báo thiếu `VCRUNTIME140.dll`, hãy cài [Microsoft Visual C++ Redistributable (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe).

#### Linux (x86_64 glibc)

Vì WallSlides nạp thư viện động qua `dlopen`, **không cần cài các gói `-dev`/`-devel`**, chỉ cần các thư viện runtime sau:

| Thành phần | Thư viện / Lệnh | Mức độ | Vai trò |
| :--- | :--- | :--- | :--- |
| **Mạng HTTPS** | `libcurl.so.4` (`curl` / `libcurl4`) | **Bắt buộc** | Tải RSS feed và ảnh JPEG từ WallpapersWide |
| **Cửa sổ điều khiển** | `libgtk-3.so.0` (`gtk3`) | Tùy chọn (cần cho `--ui`) | Hiển thị cửa sổ cài đặt gốc & fallback tray X11 |
| **System Tray hiện đại** | `libayatana-appindicator3.so.1` (hoặc `libappindicator3.so.1`) | Khuyên dùng | Hiện biểu tượng khay hệ thống trên Wayland / GNOME / KDE / XFCE |
| **Mở thư mục cache** | `xdg-open` (`xdg-utils`) | Tùy chọn | Nút **Mở thư mục** trên giao diện |
| **Đặt hình nền DE** | `gsettings` / `plasma-apply-wallpaperimage` / `xfconf-query` / `swww` / `swaybg` / `feh` | Theo Desktop đang dùng | Áp dụng hình nền cho môi trường Desktop tương ứng |

**Cài nhanh phụ thuộc runtime theo bản phân phối Linux:**

- **Arch Linux / Manjaro / EndeavourOS:**
  ```bash
  sudo pacman -S --needed curl gtk3 libayatana-appindicator xdg-utils
  # Nếu dùng Hyprland / Sway / Niri (Wayland wlroots), cài thêm swww (hoặc swaybg):
  # sudo pacman -S --needed swww
  # Nếu dùng X11 tối giản (i3 / bspwm / dwm / Openbox), cài thêm feh:
  # sudo pacman -S --needed feh
  ```
- **Ubuntu / Debian / Linux Mint / Pop!_OS:**
  ```bash
  # Debian 12 / Ubuntu 22.04:
  sudo apt update && sudo apt install -y libcurl4 libgtk-3-0 libayatana-appindicator3-1 xdg-utils
  # Ubuntu 24.04+ / Debian testing (chuyển đổi gói t64):
  sudo apt update && sudo apt install -y libcurl4t64 libgtk-3-0t64 libayatana-appindicator3-1 xdg-utils
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y libcurl gtk3 libayatana-appindicator-gtk3 xdg-utils
  ```

> **Lưu ý cho GNOME:** Trên GNOME Shell, để hiện biểu tượng System Tray trên thanh trên cùng cần bật extension **AppIndicator and KStatusNotifierItem Support** (gói `gnome-shell-extension-appindicator` trên Ubuntu/Fedora hoặc cài từ GNOME Extensions).

---

### 2. Phụ thuộc để biên dịch từ mã nguồn (Build)

> WallSlides dùng **0 crate Rust ngoài** và nạp động `libcurl`/`libgtk-3` lúc chạy, nên lúc biên dịch **không cần** `pkg-config`, `libgtk-3-dev` hay `libcurl-dev`.

#### Windows
1. **Visual Studio Build Tools** (hoặc Visual Studio) có tích chọn workload **Desktop development with C++** (cung cấp MSVC linker `link.exe` và Windows SDK).
2. **Rustup** ([rustup.rs](https://rustup.rs)) kèm toolchain `stable` và `nightly` + thành phần `rust-src` (cho build tối ưu `< 100 KB`):
   ```powershell
   rustup toolchain install stable-x86_64-pc-windows-msvc
   rustup toolchain install nightly-x86_64-pc-windows-msvc --component rust-src
   ```

#### Linux
1. **Trình biên dịch C & linker cơ bản** (`gcc`, `ld`, `libc`) và **`rustup`**:
   - **Arch / Manjaro:**
     ```bash
     sudo pacman -S --needed base-devel rustup
     ```
     > ⚠️ Nếu máy đang cài gói `rust` của hệ thống (không phải `rustup`), hãy cài `rustup` thay thế vì `/usr/bin/cargo` của distro không hỗ trợ toolchain `+nightly` và `rust-src`.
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
2. **Cài toolchain Rust `stable` và `nightly` + `rust-src`:**
   ```bash
   rustup toolchain install stable
   rustup toolchain install nightly --component rust-src
   ```

---

## Biên dịch & Cài đặt

### 1. Kiểm tra & chạy Unit Test (Rust Stable, Edition 2024)

```bash
git clone https://github.com/HuynhBio/WALLSLIDES.git
cd WALLSLIDES
cargo check --all-targets
cargo test
```

### 2. Biên dịch bản Release siêu gọn (< 100 KB)

Chạy script build release theo hệ điều hành (tự động dùng Rust Nightly `-Z build-std=std,panic_abort`, `-C panic=immediate-abort` và kiểm tra ngưỡng dung lượng `< 100 KB`):

- **Windows (`x86_64-pc-windows-msvc`):**
  ```powershell
  .\scripts\build-release.ps1
  # File đầu ra: target\x86_64-pc-windows-msvc\release\wallslides.exe
  ```
- **Linux (`x86_64-unknown-linux-gnu`):**
  ```sh
  ./scripts/build-release.sh
  # File đầu ra: target/x86_64-unknown-linux-gnu/release/wallslides
  ```

### 3. Cài đặt để dùng hàng ngày

- **Windows:** Copy `wallslides.exe` vào thư mục bất kỳ (ví dụ `C:\Tools\WallSlides\wallslides.exe`), nhấp đúp để mở giao diện và tích **Khởi động cùng máy** nếu muốn chạy nền tự động khi đăng nhập Windows.
- **Linux:**
  ```sh
  sudo install -m 755 target/x86_64-unknown-linux-gnu/release/wallslides /usr/local/bin/wallslides
  # Chạy mở giao diện (tự cài icon vào ~/.local/share/icons/hicolor/scalable/apps/wallslides.svg):
  wallslides
  ```

---

## Hướng dẫn sử dụng

### Cửa sổ điều khiển & System Tray

Khi mở `wallslides` (nhấp đúp trên Windows hoặc gõ `wallslides` trên Linux), cửa sổ **WallSlides - Điều khiển** sẽ mở ra đồng thời tự kích hoạt biểu tượng **System Tray**:

- **Chế độ:** Chọn 1 trong 5 nguồn ảnh từ WallpapersWide:
  - *Hàng đầu (Top)* — Ảnh nổi bật nhất
  - *Mới nhất (Latest)* — Ảnh mới đăng gần đây
  - *Ngẫu nhiên (Random)* — Ảnh ngẫu nhiên
  - *Chuyên mục (Category)* — 27 chuyên mục chuẩn (`Aero`, `Animals`, `Architecture`, ..., `Nature`, ..., `Vintage`)
  - *Yêu thích (Favorites)* — Ảnh yêu thích của một tài khoản WallpapersWide (`username`)
- **Chuyên mục / User:** Tự động mở khóa khi **Chế độ** là *Chuyên mục* (hiện danh sách 27 chuyên mục) hoặc *Yêu thích* (hiện ô nhập `username`); tự khóa khi chọn *Hàng đầu / Mới nhất / Ngẫu nhiên*.
- **Độ phân giải:** Mặc định *Tự động (`WxH`)* theo màn hình thực tế, hoặc chọn cố định (`1920x1080`, `2560x1440`, `2560x1600`, `3840x2160`, `3440x1440`).
- **Kiểu hiển thị:** *Lấp đầy (Fill)*, *Kéo giãn (Stretch)*, *Căn giữa (Center)*, *Lặp ô (Tile)*.
- **Chu kỳ (phút) & Tự động đổi:** Đặt số phút đổi ảnh (`1..10080`), bỏ tích *Tự động đổi* nếu chỉ muốn đổi thủ công.
- **Hệ thống:** Tích *Khởi động cùng máy* để tự đăng ký khởi động (`HKCU\...\Run` trên Windows; `~/.config/autostart/wallslides.desktop` trên Linux).
- **Ngôn ngữ:** Chọn **Tiếng Việt** hoặc **English** — giao diện đổi ngôn ngữ tức thì; bấm **Lưu & Ẩn** để lưu vào `config.ini` và cập nhật menu System Tray.
- **3 nút thao tác:**
  - **Đổi ảnh ngay:** Tải/đổi hình nền ngay lập tức.
  - **Mở thư mục:** Mở thư mục chứa ảnh cache (`current.jpg`, `next.jpg`, `pool/`).
  - **Lưu & Ẩn:** Lưu cấu hình, gửi tín hiệu tải lại nóng tới tiến trình nền và ẩn cửa sổ về khay hệ thống.
- **Thao tác trên biểu tượng System Tray:**
  - **Nhấp đúp** (Windows): Mở lại cửa sổ cài đặt.
  - **Chuột phải:** Menu gồm **Đổi ảnh ngay**, **Cài đặt**, và **Thoát** (tắt hẳn tiến trình nền).
  - Bấm thu nhỏ (`_`) hoặc đóng (`X`) cửa sổ điều khiển sẽ tự ẩn về khay hệ thống mà không tắt daemon.

### Dòng lệnh (CLI)

```text
wallslides [CHẾ_ĐỘ] [TÙY_CHỌN]

CHẾ ĐỘ (MODES):
  --ui                   Mở cửa sổ điều khiển (mặc định; tự bật daemon + System Tray)
  --daemon               Chạy nền theo lịch kèm biểu tượng System Tray (Windows & Linux)
  --next                 Gửi lệnh đổi ảnh tới daemon (hoặc đổi ngay nếu chưa bật daemon)
  --reload               Gửi tín hiệu yêu cầu daemon tải lại config.ini
  --quit                 Yêu cầu daemon đang chạy thoát an toàn
  --print-url            In URL RSS feed theo cấu hình hiện tại
  -h, --help             Hiển thị hướng dẫn sử dụng
  -V, --version          Hiển thị phiên bản

TÙY CHỌN (OPTIONS):
  --mode <MODE>          top | latest | random | favorites | category
  --category <NAME>      Tên chuyên mục (vd: "Nature", "Black and White")
  --user <USERNAME>      Tên tài khoản WallpapersWide (khi dùng chế độ favorites)
  --resolution <WxH>     Độ phân giải mục tiêu (vd: 1920x1080) hoặc auto
  --style <STYLE>        fill | stretch | center | tile
  --interval <MINUTES>   Chu kỳ đổi ảnh theo phút (1..10080)
  --page <N>             Số trang RSS bắt đầu (>= 1)
  --no-prefetch          Bỏ qua bước tải trước sau khi chạy --next độc lập
  --out <PATH>           Tải ảnh .jpg ra đường dẫn PATH mà không đổi hình nền desktop
```

### Ví dụ nhanh

```bash
# Mở cửa sổ điều khiển giao diện (tự bật sẵn biểu tượng khay hệ thống)
wallslides

# Chạy nền kèm biểu tượng ở System Tray (Windows & Linux)
wallslides --daemon

# Đổi hình nền ngay lập tức
wallslides --next

# Dừng tiến trình nền đang chạy
wallslides --quit

# Tải 1 ảnh nền về file riêng mà không thay đổi màn hình nền hiện tại
wallslides --next --mode category --category "Black and White" --resolution 2560x1440 --out wall.jpg
```

---

## Cấu hình `config.ini` & Thư mục dữ liệu

| Hệ điều hành | File `config.ini` | Thư mục Cache (`current.jpg`, `next.jpg`, `history.bin`, `pool/`) | Tự khởi động cùng máy |
| :--- | :--- | :--- | :--- |
| **Windows** | `%LOCALAPPDATA%\WallSlides\config.ini` | `%LOCALAPPDATA%\WallSlides\` | Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\WallSlides` |
| **Linux** | `~/.config/wallslides/config.ini` | `~/.cache/wallslides/` | `~/.config/autostart/wallslides.desktop` |

Ví dụ nội dung `config.ini` chuẩn:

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

## Hỗ trợ môi trường Desktop trên Linux

Độ phân giải màn hình được tự động đọc từ `/sys/class/drm/card*-*/modes`. Ứng dụng tự nhận diện `$WAYLAND_DISPLAY` và `$XDG_CURRENT_DESKTOP` để gọi trình đặt hình nền phù hợp:

| Môi trường Desktop / WM | Công cụ sử dụng | Ghi chú |
| :--- | :--- | :--- |
| **Wayland (Hyprland / Sway / Niri)** | `swww` (dự phòng `swaybg`) | Nên khởi chạy `swww-daemon` khi đăng nhập để chuyển cảnh mượt |
| **GNOME / Cinnamon** | `gsettings` | Cập nhật cả `picture-uri`, `picture-uri-dark` và `picture-options` |
| **KDE Plasma** | `plasma-apply-wallpaperimage` | Có sẵn trên KDE Plasma 5/6 |
| **XFCE** | `xfconf-query` | Tự duyệt mọi màn hình/workspace `/last-image` trong `xfce4-desktop` |
| **X11 tối giản (i3 / bspwm / dwm)** | `feh` | Hỗ trợ `--bg-fill`, `--bg-scale`, `--bg-center`, `--bg-tile` |

---

## Khắc phục sự cố thường gặp

- **Linux báo `error: no such command: +nightly` hoặc thiếu `library/Cargo.lock` khi build:**
  - Nguyên nhân do hệ thống đang gọi `/usr/bin/cargo` của distro thay vì `rustup`, hoặc chưa cài `rust-src` cho đúng toolchain `nightly`.
  - Chạy lại:
    ```bash
    rustup toolchain install nightly --component rust-src
    ./scripts/build-release.sh
    ```
- **Linux mở `--ui` không hiện cửa sổ hoặc không có biểu tượng System Tray:**
  - Kiểm tra đã cài `gtk3` (`libgtk-3.so.0`) và `libayatana-appindicator` chưa; trên GNOME cần bật extension *AppIndicator*.
- **Windows báo `Access is denied` khi chạy lại `.\scripts\build-release.ps1`:**
  - Do tiến trình nền `wallslides.exe` cũ đang chạy giữ khóa file; chạy `.\target\x86_64-pc-windows-msvc\release\wallslides.exe --quit` trước khi build lại.

---

## Cấu trúc dự án

```text
├── Cargo.toml                 # Chính sách 0 crate ngoài & cấu hình [profile.release] tối ưu kích thước
├── .cargo/config.toml         # Cờ Linker tách riêng cho MSVC và GNU ld
├── build.rs                   # Nhúng app.manifest & tạo Win32 .res nhúng icon không cần crate ngoài
├── assets/
│   ├── app.manifest           # Bật Windows Common Controls v6 + PerMonitorV2 DPI
│   ├── wallslides.ico         # Icon ứng dụng Windows (16×16 & 32×32 PNG-in-ICO)
│   └── wallslides.svg         # Icon vector cho khay hệ thống & menu Linux
├── scripts/
│   ├── build-release.ps1      # Script build release Windows (< 100 KB)
│   └── build-release.sh       # Script build release Linux (< 100 KB)
└── src/
    ├── main.rs                # Điểm vào chương trình, CLI parser thủ công, vòng lặp daemon
    ├── buf.rs                 # StackBuf<N> thay thế format! (không cấp phát heap)
    ├── rng.rs                 # Xorshift64 PRNG & bộ sinh mã DSID 32 ký tự hex
    ├── rss.rs                 # Tạo URL RSS, chuẩn hóa slug, bóc tách XML zero-copy
    ├── config.rs              # Đọc/ghi config.ini dạng key=value siêu nhẹ (kèm lang=vi|en)
    ├── cache.rs               # Lịch sử FNV-1a (history.bin), prefetch double-buffer, pool offline
    ├── ipc.rs                 # IPC đánh thức tức thì (Windows Named Event / Linux SIGUSR1 & SIGUSR2)
    ├── platform/
    │   ├── mod.rs             # Trait Platform, parser URL/header, kiểm tra JPEG & DSMsg
    │   ├── windows.rs         # Raw FFI: WinHTTP, DPI/GetSystemMetrics, Registry, SPI
    │   └── linux.rs           # Raw FFI: dlopen libcurl.so.4, POSIX fork/exec/pthread, DRM, DE setters
    └── ui/
        ├── mod.rs             # Trạng thái Form chung, bảng ngôn ngữ Vi/En, preset, tự khởi động
        ├── win32_gui.rs       # Cửa sổ Win32 thuần + Dark Mode tiêu đề + System Tray
        └── linux_gtk_ffi.rs   # Cửa sổ GTK3 + System Tray (AppIndicator3 / GtkStatusIcon) qua dlopen
```

## Giấy phép

Bản quyền (C) 2026 HuynhBio

Dự án được phát hành theo giấy phép **GNU General Public License v3.0 hoặc mới hơn (`GPL-3.0-or-later`)** — bạn có quyền tự do sử dụng, nghiên cứu, chia sẻ và chỉnh sửa mã nguồn theo các điều khoản của giấy phép GPLv3.

Xem toàn văn giấy phép tại [LICENSE](LICENSE).
