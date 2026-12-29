# Đặc tả Kiến trúc & Kế hoạch Phát triển: WallSlides (Rust)

Tài liệu này là bản đặc tả kỹ thuật hoàn chỉnh để xây dựng **WallSlides** — ứng dụng thay đổi hình nền tự động lấy nguồn từ `WallpapersWide.com` (tương đương DesktopSlides), được viết bằng **Rust** với mục tiêu **đa nền tảng (Windows / Linux)**, **tốc độ nhanh gấp 100 lần bản gốc**, **có cửa sổ điều khiển trực quan**, và **kích thước file thực thi dưới 100 KB**.

---

## 1. Mục tiêu & Ràng buộc Kỹ thuật Cốt lõi (Hard Constraints)

Để AI Coding Agent / lập trình viên tuân thủ xuyên suốt quá trình triển khai:

1. **Kích thước Binary:** File thực thi thành phẩm (`wallslides.exe` trên Windows và `wallslides` ELF trên Linux) **bắt buộc < 100 KB** (không dùng UPX nén file).
2. **Zero-Dependency (Không dùng crate nặng):**
   * **Cấm dùng:** `reqwest`, `ureq`, `rustls`, `tokio`, `clap`, `serde`, `regex`, `roxmltree`, `rand`, `wallpaper`, `egui`, `iced`, `slint`, `gtk-rs`, `winit`.
   * **Thay thế:** Dùng trực tiếp Raw OS-Native FFI (`WinHTTP`, `Win32 API`, `libcurl`, `libgtk-3.so.0` qua `dlopen`) và tự viết các bộ xử lý dữ liệu zero-allocation bằng Rust thuần.
3. **Loại bỏ `core::fmt`:** Không dùng `format!`, `println!`, `eprintln!` trong luồng chính để tránh kéo theo ~20–30 KB mã định dạng chuỗi. Sử dụng buffer trên stack (`StackBuf<N>`) để nối chuỗi.
4. **Tốc độ gấp 100x DesktopSlides:**
   * Thời gian khởi động tiến trình: **< 2 ms**.
   * Thời gian đổi hình nền (từ ảnh đã tải trước - Prefetch): **< 5 ms**.
   * RAM tiêu thụ khi chạy ngầm (Daemon): **< 2 MB**.
5. **Kiến trúc Single-Binary Dual-Mode:** Chỉ biên dịch ra **1 file thực thi duy nhất** nhưng hỗ trợ 3 chế độ:
   * `wallslides --daemon`: Chạy ngầm hẹn giờ, tải trước ảnh, đổi hình nền (không nạp thư viện GUI).
   * `wallslides` hoặc `wallslides --ui`: Mở cửa sổ điều khiển; khi bấm *Lưu & Ẩn*, ghi config, gửi tín hiệu reload cho daemon rồi thoát hoàn toàn để trả lại 100% RAM GUI.
   * `wallslides --next` (và các cờ CLI): Đổi ảnh ngay lập tức hoặc chạy 1 lần rồi thoát.

---

## 2. Đặc tả Giao thức WallpapersWide.com (RSS Workflow)

Ứng dụng không dùng HTML Scraping mà hoạt động theo luồng 5 bước:

```text
[1. Tạo URL RSS] ──► [2. Tải & Parse XML] ──► [3. Tạo URL Download] ──► [4. Tải ảnh .jpg] ──► [5. Cài ảnh nền OS]
```

### Bước 1: Tạo URL RSS Feed
Cấu trúc:
```text
https://wallpaperswide.com/rss/{mode}-ds_wallpapers-r-{resolution}-p-{page}
```
* **`{mode}`** (5 chế độ):
  * `top` — Ảnh hàng đầu
  * `latest` — Ảnh mới nhất
  * `random` — Ảnh ngẫu nhiên
  * `favorites-{username}` — Ảnh yêu thích theo tài khoản
  * `category-{category_slug}` — Ảnh theo chuyên mục
* **`{resolution}`**: Độ phân giải mục tiêu (vd: `1920x1080`, `2560x1440`, `3840x2160`).
* **`{page}`**: Số trang bắt đầu từ `1`.
* **Chuẩn hóa `{category_slug}` (Không dùng Regex):** Duyệt từng byte ASCII, chuyển chữ hoa sang chữ thường (`to_ascii_lowercase`), thay thế các ký tự `&`, `'`, `` ` `` và dấu cách (` `) thành dấu gạch dưới (`_`).
  * *Ví dụ:* `Black and White` -> `category-black_and_white`.

### Bước 2: Bóc tách XML Zero-Copy
* Gửi HTTP `GET` tới URL RSS.
* Quét trực tiếp `&[u8]` buffer để tìm các cặp thẻ `<item>...</item>`, trích xuất nội dung bên trong `<link>...</link>`.
* Định dạng mẫu: `https://wallpaperswide.com/mountain_sunset_2-wallpapers.html`.

### Bước 3: Chuyển đổi sang URL Tải ảnh trực tiếp
1. Tìm vị trí dấu `/` cuối cùng trong `<link>`.
2. Cắt bỏ hậu tố `-wallpapers.html` (hoặc `.html`) để lấy `{slug}`.
3. Ráp URL tải trực tiếp:
```text
https://wallpaperswide.com/download/{slug}-wallpaper-{resolution}.jpg
```

### Bước 4: HTTP Headers & Xử lý Rate Limit
* **Request Headers:**
  * `User-Agent`: Chuỗi User-Agent trình duyệt hợp lệ (bắt buộc).
  * `DSID`: Mã định danh ngẫu nhiên (32 ký tự hex), sinh 1 lần duy nhất khi chạy lần đầu và lưu trong `config.ini`.
* **Response Validation:**
  * Kiểm tra HTTP Status `200 OK`.
  * Kiểm tra `Content-Type` chứa `image/jpeg` và `Content-Length > 0`.
  * **Bắt Rate Limit:** Kiểm tra header tùy chỉnh `DSMsg`. Nếu tồn tại `DSMsg` (Daily download ratio exceeded) hoặc lỗi mạng/file không hợp lệ -> ghi trạng thái cảnh báo và chuyển sang chế độ **Fallback** (chọn ngẫu nhiên ảnh `.jpg` có sẵn trong thư mục cache cục bộ).

### Bước 5: Danh sách 27 Chuyên mục chuẩn (Categories)
```text
Aero, Animals, Architecture, Army, Artistic, Black and White, Cartoons,
Celebrities, City, Computers, Cute, Elements, Food and Drink, Funny,
Games, Girls, Holidays, Love, Motors, Movies, Music, Nature, Seasons,
Space, Sports, Travel, Vintage
```

---

## 3. Cấu trúc Thư mục Dự án

```text
wallslides/
├── Cargo.toml                  # Cấu hình tối ưu kích thước tối đa
├── .cargo/
│   └── config.toml             # Cờ Linker cho MSVC và GNU ld
├── assets/
│   └── app.manifest            # Windows Common Controls v6 + PerMonitorV2 DPI
└── src/
    ├── main.rs                 # Entry point, CLI parser tay, điều phối Daemon / UI
    ├── buf.rs                  # StackBuf<N> thay thế format! (zero-allocation)
    ├── config.rs               # Đọc/ghi config.ini dạng key=value siêu nhẹ
    ├── rng.rs                  # Xorshift64 PRNG (thay crate rand)
    ├── rss.rs                  # Tạo URL, chuẩn hóa slug, quét XML zero-copy
    ├── cache.rs                # Quản lý thư mục ảnh, history.bin (FNV-1a 64-bit), Prefetch
    ├── ipc.rs                  # Tín hiệu reload nóng (Windows Event / Linux SIGUSR1)
    ├── platform/
    │   ├── mod.rs              # Trait Platform chung
    │   ├── windows.rs          # Raw FFI: WinHTTP, User32, Advapi32 (Registry + Wallpaper)
    │   └── linux.rs            # Raw FFI: libcurl, đọc /sys/class/drm, gọi trình đổi nền
    └── ui/
        ├── mod.rs              # Trạng thái Form chung & xử lý sự kiện nút bấm
        ├── win32_gui.rs        # Cửa sổ Win32 thuần + Dark Mode + System Tray
        └── linux_gtk_ffi.rs    # Raw FFI nạp động libgtk-3.so.0 qua dlopen
```

---

## 4. Đặc tả Chi tiết từng Phân hệ

### 4.1. Lớp Mạng (Networking = 0 KB nhúng)
* **Windows (`platform/windows.rs`):** Liên kết động `winhttp.dll` qua `extern "system"`. Sử dụng `WinHttpOpen`, `WinHttpConnect`, `WinHttpOpenRequest`, `WinHttpSendRequest`, `WinHttpReceiveResponse`, `WinHttpQueryHeaders` (đọc `Content-Type`, `Content-Length`, `DSMsg`), `WinHttpReadData`. Tận dụng sẵn TLS 1.3 và proxy hệ thống.
* **Linux (`platform/linux.rs`):** Liên kết động `libcurl.so.4` (hoặc nạp động qua `dlopen`). Sử dụng `curl_easy_init`, `curl_easy_setopt` (cài `CURLOPT_URL`, `CURLOPT_HTTPHEADER`, `CURLOPT_WRITEFUNCTION`, `CURLOPT_HEADERFUNCTION`), `curl_easy_perform`.

### 4.2. Độ phân giải & Cài đặt Hình nền
* **Windows:**
  * Độ phân giải: Gọi `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` rồi `GetSystemMetrics(SM_CXSCREEN / SM_CYSCREEN)`.
  * Cài hình nền: Ghi `WallpaperStyle` và `TileWallpaper` (`Fill`, `Stretch`, `Center`, `Tile`) vào `HKCU\Control Panel\Desktop` qua `advapi32.dll`, sau đó gọi `SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, path_utf16, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)`.
* **Linux:**
  * Độ phân giải: Đọc dòng đầu tiên từ `/sys/class/drm/card*-*/modes` (ưu tiên độ phân giải lớn nhất).
  * Cài hình nền: Kiểm tra `$WAYLAND_DISPLAY` và `$XDG_CURRENT_DESKTOP`, thực thi lệnh tương ứng:
    * *Wayland (Sway/Hyprland/Niri):* `swww img <path>` hoặc `swaybg -i <path> -m fill`.
    * *GNOME / Cinnamon:* `gsettings set org.gnome.desktop.background picture-uri "file://<path>"` (và `picture-uri-dark`).
    * *KDE Plasma:* `plasma-apply-wallpaperimage <path>`.
    * *XFCE:* `xfconf-query -c xfce4-desktop ...`.
    * *X11 tối giản:* `feh --bg-fill <path>`.

### 4.3. Cache, Lịch sử & Cơ chế Tải trước (Prefetching)
* **Thư mục lưu trữ:**
  * Windows: `%LOCALAPPDATA%\WallSlides\`
  * Linux: `~/.cache/wallslides/` (config lưu tại `~/.config/wallslides/config.ini`)
* **Lịch sử tránh trùng lặp (`history.bin`):**
  * Băm `{slug}` bằng thuật toán **FNV-1a 64-bit**, lưu nối tiếp 8 byte/ảnh vào `history.bin`.
  * Khi tải RSS, bỏ qua các ảnh có mã hash đã tồn tại trong `history.bin`. Nếu toàn bộ ảnh trên trang đã xem, tự động tăng `page += 1`.
* **Double-Buffering (Prefetch):**
  1. Khi đổi ảnh: Nếu file `next.jpg` tồn tại, đổi tên thành `current.jpg` và áp dụng ngay lập tức (**< 5 ms**).
  2. Ngay sau đó, chạy luồng nền tải ảnh kế tiếp từ RSS và lưu vào `next.jpg`.

### 4.4. Giao tiếp liên tiến trình (IPC)
* **Windows:** Daemon tạo Named Event `Local\WallSlidesReload` và `Local\WallSlidesNext`. Tiến trình UI hoặc CLI gọi `OpenEventW` + `SetEvent` để đánh thức Daemon tức thì.
* **Linux:** Daemon lưu PID vào `/tmp/wallslides.pid`. Tiến trình UI/CLI gửi `SIGUSR1` (reload config) hoặc `SIGUSR2` (đổi ảnh ngay) tới PID đó.

---

## 5. Đặc tả Cửa sổ Điều khiển (Control Window UI)

### 5.1. Bố cục Giao diện (~420×340 px)
```text
┌───────────────────────────────────────────────────┐
│  WallSlides Control                           [X] │
├───────────────────────────────────────────────────┤
│  Chế độ (Mode):     [ Category (Chuyên mục)  ▼ ]  │
│  Chuyên mục / User: [ Nature                 ▼ ]  │
│  Độ phân giải:      [ Auto (1920x1080)       ▼ ]  │
│  Kiểu hiển thị:     [ Fill (Lấp đầy)         ▼ ]  │
│  Chu kỳ đổi ảnh:    [ 30  ▲▼ ] phút  [✓] Tự động  │
│  Hệ thống:          [✓] Khởi động cùng máy        │
├───────────────────────────────────────────────────┤
│  Trạng thái: mountain_sunset_2.jpg (Đã tải trước) │
├───────────────────────────────────────────────────┤
│  [ Đổi ảnh ngay ]  [ Mở thư mục ]  [ Lưu & Ẩn ]   │
└───────────────────────────────────────────────────┘
```

### 5.2. Hành vi tương tác
* **Chế độ (`Mode`):** Thay đổi động ô thứ 2:
  * `Category` -> Hiện Dropdown 27 chuyên mục.
  * `Favorites` -> Hiện ô nhập văn bản (Text Input) cho `username`.
  * `Top` / `Latest` / `Random` -> Vô hiệu hóa (disable) ô thứ 2.
* **Nút `Đổi ảnh ngay`:** Gửi tín hiệu IPC `Next` tới Daemon (hoặc chạy trực tiếp nếu Daemon chưa bật), cập nhật thanh trạng thái.
* **Nút `Mở thư mục`:** Mở thư mục cache ảnh bằng `ShellExecuteW` (Windows) hoặc `xdg-open` (Linux).
* **Nút `Lưu & Ẩn`:** Ghi `config.ini`, cập nhật Autostart (Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` trên Windows; `~/.config/autostart/wallslides.desktop` trên Linux), gửi tín hiệu IPC `Reload` cho Daemon và đóng tiến trình UI.

### 5.3. Kỹ thuật Triển khai GUI Siêu nhẹ
* **Windows (`ui/win32_gui.rs`):**
  * Dùng `CreateWindowExW` với các class chuẩn (`COMBOBOX`, `EDIT`, `BUTTON`, `STATIC`).
  * Nhúng `assets/app.manifest` để bật Common Controls v6 (giao diện hiện đại Windows 10/11).
  * Gọi `DwmSetWindowAttribute(hwnd, 20, &1, 4)` từ `dwmapi.dll` để bật Dark Mode tiêu đề cửa sổ.
  * Tích hợp luôn System Tray (`Shell_NotifyIconW`) cho tiến trình Daemon trên Windows: nhấp đúp mở cửa sổ điều khiển, chuột phải hiện menu (*Next Wallpaper*, *Settings*, *Exit*).
* **Linux (`ui/linux_gtk_ffi.rs`):**
  * Dùng `libc::dlopen("libgtk-3.so.0\0", RTLD_LAZY)` và `dlsym` để nạp động đúng ~20 hàm GTK3 cần thiết (`gtk_init`, `gtk_window_new`, `gtk_grid_new`, `gtk_combo_box_text_new`, `gtk_entry_new`, `gtk_spin_button_new_with_range`, `gtk_check_button_new_with_label`, `gtk_button_new_with_label`, `g_signal_connect_data`, `gtk_widget_show_all`, `gtk_main`, `gtk_main_quit`).
  * Tự động tương thích cả Wayland và X11, ăn theo theme/font hệ thống.

---

## 6. Cấu hình Biên dịch & Ngân sách Dung lượng (< 100 KB)

### 6.1. `Cargo.toml`
```toml
[package]
name = "wallslides"
version = "0.1.0"
edition = "2021"

[dependencies]
# Tuyệt đối không thêm crate nặng. (Chỉ dùng raw FFI)

[profile.release]
opt-level = "z"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
```

### 6.2. Lệnh Build Release (Rust Nightly + `build-std`)
```bash
# Linux (x86_64)
RUSTFLAGS="-C target-feature=-crt-static -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--as-needed" \
cargo +nightly build --release \
  -Z build-std=std,panic_abort \
  -Z build-std-features=panic_immediate_abort \
  --target x86_64-unknown-linux-gnu

# Windows (x86_64 MSVC)
RUSTFLAGS="-C target-feature=-crt-static -C link-arg=/OPT:REF -C link-arg=/OPT:ICF" \
cargo +nightly build --release \
  -Z build-std=std,panic_abort \
  -Z build-std-features=panic_immediate_abort \
  --target x86_64-pc-windows-msvc
```

### 6.3. Dự toán Ngân sách Dung lượng
| Phân hệ | Windows (`.exe`) | Linux (ELF `x86_64`) |
| :--- | :---: | :---: |
| Core (`buf`, `rss`, `cache`, `config`, `rng`, CLI) | ~18 KB | ~16 KB |
| Networking (`WinHTTP` / `libcurl` FFI) | ~8 KB | ~7 KB |
| Wallpaper & Display Detection | ~6 KB | ~6 KB |
| Control Window (`Win32` / `GTK3 dlopen`) | ~16 KB | ~14 KB |
| System Tray & IPC | ~10 KB | ~6 KB |
| Minimal Rust Runtime (`panic_immediate_abort`) | ~22 KB | ~20 KB |
| **Tổng cộng mục tiêu** | **~80 KB** | **~69 KB** |

---

## 7. Lộ trình Thực thi (Execution Roadmap)

Thực hiện tuần tự từng giai đoạn và kiểm tra dung lượng binary sau mỗi giai đoạn:

* **Phase 1: Khởi tạo & Core Engine**
  * Thiết lập `Cargo.toml`, `buf.rs` (`StackBuf`), `rng.rs` (Xorshift64), `config.rs` (INI parser/writer), `rss.rs` (URL builder + zero-copy XML `<link>` parser + category slug normalizer).
  * *Tiêu chí nghiệm thu:* Unit test parse RSS mẫu và chuyển đổi URL tải ảnh chạy đúng 100%, không cấp phát thừa.
* **Phase 2: OS-Native Networking**
  * Viết FFI `WinHTTP` (`platform/windows.rs`) và `libcurl` (`platform/linux.rs`). Hỗ trợ `User-Agent`, `DSID`, kiểm tra `image/jpeg` và bắt header `DSMsg`.
  * *Tiêu chí nghiệm thu:* Tải được RSS thật và lưu file `.jpg` hợp lệ. Binary < 55 KB.
* **Phase 3: Wallpaper, Display & Cache/Prefetch**
  * Triển khai tự dò độ phân giải, đổi hình nền Windows/Linux, `history.bin` (FNV-1a), cơ chế tải trước `next.jpg` và fallback offline.
  * *Tiêu chí nghiệm thu:* Chạy `wallslides --next` đổi hình nền thành công trong < 5 ms (khi đã có `next.jpg`).
* **Phase 4: Daemon & IPC**
  * Triển khai vòng lặp `--daemon` theo `interval` trong `config.ini` và cơ chế đánh thức tức thì (`ipc.rs`).
  * *Tiêu chí nghiệm thu:* Daemon chạy ngầm tốn < 2 MB RAM, phản hồi lệnh `--next` ngay lập tức.
* **Phase 5: Control Window & System Tray**
  * Xây dựng `ui/win32_gui.rs` (kèm `app.manifest`, Dark Mode, Tray icon) và `ui/linux_gtk_ffi.rs` (`dlopen` GTK3).
  * *Tiêu chí nghiệm thu:* Mở cửa sổ điều khiển mượt mà trên cả Windows và Linux; lưu cấu hình và thoát UI trả lại RAM.
* **Phase 6: Size Audit & Release**
  * Dùng `cargo bloat --release -n 20` rà soát các hàm lớn, cắt bỏ hoàn toàn dấu vết `core::fmt` nếu còn sót.
  * *Tiêu chí nghiệm thu:* Cả file `.exe` và file ELF cuối cùng đều **< 100 KB**.