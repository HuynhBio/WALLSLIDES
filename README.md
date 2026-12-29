# WallSlides

> 🌐 **Tiếng Việt** | [English](README.en.md)

Ứng dụng tự động thay đổi hình nền lấy nguồn từ **WallpapersWide.com**, viết hoàn toàn bằng **Rust thuần** với mục tiêu **đa nền tảng (Windows / Linux)**, **không dùng crate phụ thuộc ngoài**, **có cửa sổ điều khiển trực quan & System Tray**, và **file thực thi nhỏ hơn 100 KB** (không nén UPX).

## Điểm nổi bật

- **Binary siêu nhỏ (< 100 KB):** Đã đo thực tế **94.0 KB (`96,256` bytes)** trên `x86_64-pc-windows-msvc` (đã nhúng sẵn manifest Common Controls v6 + PerMonitorV2, WinHTTP, cửa sổ Win32, Dark Mode tiêu đề và System Tray) — hoàn toàn không dùng UPX.
- **Zero-Dependency (0 crate ngoài):** `[dependencies]`, `[dev-dependencies]` và `[build-dependencies]` hoàn toàn trống. Gọi trực tiếp Raw OS FFI (`winhttp.dll`, `user32.dll`, `advapi32.dll`, `shell32.dll`, `dwmapi.dll` trên Windows; nạp động `libcurl.so.4` và `libgtk-3.so.0` qua `dlopen` trên Linux).
- **Không dùng `core::fmt` ở runtime:** Tự xây dựng bộ đệm stack (`StackBuf<N>`) và ghi thẳng stdout/stderr qua lời gọi hệ điều hành.
- **Kiến trúc Single-Binary Dual-Mode:**
  - `wallslides --daemon` — Chạy ngầm hẹn giờ (0% CPU khi chờ), hỗ trợ đánh thức tức thì qua IPC và tích hợp **System Tray** (`Shell_NotifyIconW`) trên Windows. Trên Linux tuyệt đối không nạp thư viện GTK3.
  - `wallslides` hoặc `wallslides --ui` — Mở cửa sổ điều khiển gốc (~420×340 px); khi bấm **Save & Hide**, ứng dụng lưu `config.ini`, gửi tín hiệu reload nóng tới daemon rồi thoát hoàn toàn để trả lại 100% RAM giao diện.
  - `wallslides --next` — Gửi tín hiệu đổi ảnh ngay tới daemon đang chạy (hoặc chạy trực tiếp nếu daemon chưa bật).
- **Tải trước (Double-Buffered Prefetch) & Fallback Offline:**
  - Hoán đổi tức thì ảnh tải sẵn `next.jpg` → `current.jpg` và áp dụng hình nền ngay, sau đó tải trước ảnh kế tiếp ở luồng nền.
  - Lưu lịch sử ảnh đã xem bằng mã băm **FNV-1a 64-bit** (8 byte/ảnh) trong `history.bin`, tự động chuyển trang khi hết ảnh mới.
  - Tự bắt header giới hạn tải `DSMsg` hoặc lỗi mạng để tự động chuyển sang chọn ngẫu nhiên ảnh đã lưu trong thư mục `pool/`.

## Các nguồn ảnh WallpapersWide hỗ trợ

- `top` — Ảnh nền hàng đầu
- `latest` — Ảnh nền mới nhất
- `random` — Ảnh nền ngẫu nhiên
- `category` — Đầy đủ 27 chuyên mục chuẩn (`Aero`, `Animals`, `Architecture`, ..., `Nature`, ..., `Vintage`)
- `favorites` — Ảnh yêu thích theo tài khoản WallpapersWide (`username`)

## Cách sử dụng

```text
wallslides [CHẾ_ĐỘ] [TÙY_CHỌN]

CHẾ ĐỘ (MODES):
  --ui                   Mở cửa sổ điều khiển (mặc định)
  --daemon               Chạy nền theo lịch (kèm biểu tượng System Tray trên Windows)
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
# Mở cửa sổ điều khiển giao diện
wallslides

# Chạy nền kèm biểu tượng ở System Tray (Windows)
wallslides --daemon

# Đổi hình nền ngay lập tức
wallslides --next

# Tải 1 ảnh nền về file riêng mà không thay đổi màn hình nền hiện tại
wallslides --next --mode category --category "Black and White" --resolution 2560x1440 --out wall.jpg
```

> **Mẹo dùng giao diện:** Ô **Category / User** chỉ mở khóa khi **Mode** là `Category` (chọn trong 27 chuyên mục) hoặc `Favorites` (nhập `username`). Khi để `Top` / `Latest` / `Random`, ô này sẽ tự động khóa vì 3 feed đó không lọc theo chuyên mục.

## Vị trí file cấu hình & bộ nhớ đệm

| Hệ điều hành | File `config.ini` | Thư mục Cache (`current.jpg`, `next.jpg`, `history.bin`, `pool/`) |
| :--- | :--- | :--- |
| **Windows** | `%LOCALAPPDATA%\WallSlides\config.ini` | `%LOCALAPPDATA%\WallSlides\` |
| **Linux** | `~/.config/wallslides/config.ini` | `~/.cache/wallslides/` |

### Hỗ trợ môi trường Desktop trên Linux

Độ phân giải màn hình được tự động đọc từ `/sys/class/drm/card*-*/modes`. Ứng dụng tự nhận diện `$WAYLAND_DISPLAY` và `$XDG_CURRENT_DESKTOP` để gọi trình đặt hình nền phù hợp:

- **Wayland (Sway / Hyprland / Niri):** `swww` (dự phòng `swaybg`)
- **GNOME / Cinnamon:** `gsettings` (`picture-uri` và `picture-uri-dark`)
- **KDE Plasma:** `plasma-apply-wallpaperimage`
- **XFCE:** `xfconf-query`
- **X11 tối giản:** `feh`

## Biên dịch từ mã nguồn

### Kiểm tra & chạy Unit Test (Rust Stable, Edition 2024)

```bash
cargo check --all-targets
cargo test
```

### Biên dịch bản Release < 100 KB (Rust Nightly + `rust-src`)

Cài đặt thành phần `rust-src` cho bản nightly (chỉ cần làm 1 lần):

```bash
rustup component add rust-src --toolchain nightly
```

Sau đó chạy script build release tương ứng (tự kiểm tra ràng buộc kích thước `< 100 KB`):

- **Windows (`x86_64-pc-windows-msvc`):**
  ```powershell
  .\scripts\build-release.ps1
  ```
- **Linux (`x86_64-unknown-linux-gnu`):**
  ```sh
  ./scripts/build-release.sh
  ```

## Cấu trúc dự án

```text
├── Cargo.toml                 # Chính sách 0 crate ngoài & cấu hình [profile.release] tối ưu kích thước
├── .cargo/config.toml         # Cờ Linker tách riêng cho MSVC và GNU ld
├── build.rs                   # Nhúng app.manifest trên MSVC không cần crate ngoài
├── assets/app.manifest        # Bật Windows Common Controls v6 + PerMonitorV2 DPI
├── scripts/                   # Script build release nightly build-std (< 100 KB)
└── src/
    ├── main.rs                # Điểm vào chương trình, CLI parser thủ công, vòng lặp daemon
    ├── buf.rs                 # StackBuf<N> thay thế format! (không cấp phát heap)
    ├── rng.rs                 # Xorshift64 PRNG & bộ sinh mã DSID 32 ký tự hex
    ├── rss.rs                 # Tạo URL RSS, chuẩn hóa slug, bóc tách XML zero-copy
    ├── config.rs              # Đọc/ghi config.ini dạng key=value siêu nhẹ
    ├── cache.rs               # Lịch sử FNV-1a (history.bin), prefetch double-buffer, pool offline
    ├── ipc.rs                 # IPC đánh thức tức thì (Windows Named Event / Linux SIGUSR1 & SIGUSR2)
    ├── platform/
    │   ├── mod.rs             # Trait Platform, parser URL/header, kiểm tra JPEG & DSMsg
    │   ├── windows.rs         # Raw FFI: WinHTTP, DPI/GetSystemMetrics, Registry, SPI
    │   └── linux.rs           # Raw FFI: dlopen libcurl.so.4, DRM modes, lệnh đổi hình nền DE
    └── ui/
        ├── mod.rs             # Trạng thái Form chung, preset, tự khởi động cùng máy, mở thư mục
        ├── win32_gui.rs       # Cửa sổ Win32 thuần + Dark Mode tiêu đề + System Tray
        └── linux_gtk_ffi.rs   # Cửa sổ GTK3 nạp động libgtk-3.so.0 qua dlopen
```

## Giấy phép

Bản quyền (C) 2026 HuynhBio

Dự án được phát hành theo giấy phép **GNU General Public License v3.0 hoặc mới hơn (`GPL-3.0-or-later`)** — bạn có quyền tự do sử dụng, nghiên cứu, chia sẻ và chỉnh sửa mã nguồn theo các điều khoản của giấy phép GPLv3.

Xem toàn văn giấy phép tại [LICENSE](LICENSE).
