# Changelog

Tất cả các thay đổi đáng chú ý của **WallSlides** sẽ được ghi lại tại đây theo chuẩn [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) và [Semantic Versioning](https://semver.org/).

## [0.0.1] - 2026-12-30

Bản phát hành đầu tiên của **WallSlides** — ứng dụng tự động đổi hình nền lấy nguồn từ **WallpapersWide.com**, viết hoàn toàn bằng Rust thuần, **0 crate phụ thuộc ngoài**, đa nền tảng **Windows & Linux**, nhắm mục tiêu file thực thi **< 100 KB** (không UPX).

### Tính năng mới (Added)
- **Kiến trúc Single-Binary Dual-Mode (`--ui`, `--daemon`, `--next`, `--reload`, `--quit`, `--print-url`):**
  - Tiến trình nền `--daemon` chạy hẹn giờ ở mức 0% CPU khi chờ, nhận tín hiệu IPC tức thì (Windows Named Events / Linux `SIGUSR1`, `SIGUSR2`, `SIGTERM`).
  - Cửa sổ điều khiển gốc siêu nhẹ: **Win32 API** (hỗ trợ Dark Mode thanh tiêu đề + PerMonitorV2 DPI + Common Controls v6) trên Windows và **GTK3** nạp động qua `dlopen("libgtk-3.so.0")` trên Linux.
- **Song ngữ Tiếng Việt / English:**
  - Mặc định giao diện **Tiếng Việt**, cho phép chuyển trực tiếp giữa **Tiếng Việt** và **English** ngay trên cửa sổ điều khiển, lưu `lang=vi|en` vào `config.ini` và đồng bộ xuống menu System Tray.
- **System Tray luôn bật (Windows & Linux) & ẩn về khay hệ thống:**
  - Mở cửa sổ điều khiển tự động đảm bảo `--daemon` và biểu tượng khay hệ thống hoạt động (`Shell_NotifyIconW` trên Windows; `libayatana-appindicator3` / `libappindicator3` với dự phòng `GtkStatusIcon` trên Linux, tự bỏ qua khi chạy headless).
  - Bấm thu nhỏ (`_`), đóng (`X`) hoặc **Lưu & Ẩn** sẽ ẩn về khay hệ thống và giải phóng 100% RAM cửa sổ điều khiển.
  - Không mở cửa sổ terminal đen khi nhấp đúp `.exe` trên Windows (`windows_subsystem = "windows"`), nhưng vẫn xuất log khi gọi từ CLI.
- **Biểu tượng ứng dụng nhúng sẵn:**
  - `assets/wallslides.ico` (16×16 & 32×32 PNG-in-ICO) nhúng trực tiếp vào PE Windows qua bộ sinh `.res` thuần Rust trong `build.rs`.
  - `assets/wallslides.svg` tự động cài vào `~/.local/share/icons/hicolor/scalable/apps/` trên Linux.
- **Hỗ trợ đầy đủ nguồn WallpapersWide & bộ nhớ đệm thông minh:**
  - 5 chế độ: `top`, `latest`, `random`, `category` (đủ 27 chuyên mục chuẩn), và `favorites` (theo `username`).
  - Tự nhận diện độ phân giải màn hình (`GetSystemMetrics` + DPI trên Windows; `/sys/class/drm/card*-*/modes` trên Linux) và hỗ trợ đủ 4 kiểu hiển thị (`fill`, `stretch`, `center`, `tile`).
  - Hỗ trợ đặt hình nền trên **Windows** và 5 nhóm môi trường Desktop Linux (**Wayland `swww`/`swaybg`**, **GNOME/Cinnamon `gsettings`**, **KDE `plasma-apply-wallpaperimage`**, **XFCE `xfconf-query`**, **X11 `feh`**).
  - **Double-Buffered Prefetch** (`next.jpg` → `current.jpg`), lịch sử mã băm **FNV-1a 64-bit** (`history.bin`) tự động chuyển trang RSS, và tự động fallback sang kho ảnh offline `pool/` khi gặp giới hạn tải `DSMsg` hoặc mất mạng.
  - Tự khởi động cùng hệ điều hành (`HKCU\...\Run` trên Windows; `~/.config/autostart/wallslides.desktop` trên Linux).

### Tối ưu & Hạ tầng (Optimization & Build)
- **Dung lượng phát hành siêu nhỏ (< 100 KB, không UPX):**
  - **Windows (`x86_64-pc-windows-msvc`):** `101,376` bytes (**99.0 KB**).
  - **Linux (`x86_64-unknown-linux-gnu`):** Loại bỏ hoàn toàn `std::process::Command` (thay bằng POSIX `fork`/`execvp`/`waitpid`/`pipe`), loại bỏ `std::thread` (thay bằng `pthread_create`/`pthread_detach`), gom bảng `dlsym` GTK3 và bổ sung `-C force-unwind-tables=no`, `-Wl,-z,noseparate-code`, `-Wl,--strip-all` trong `scripts/build-release.sh`.
- **Không dùng `core::fmt` ở runtime** (dùng `StackBuf<N>` trên stack) và **0 crate ngoài** trong `Cargo.toml`.
- **Script build release chuẩn hóa cho Windows (`scripts/build-release.ps1`) & Linux (`scripts/build-release.sh`)** tự động gọi `rustup` + `nightly` + `rust-src` + `-Z build-std` và kiểm tra ngân sách dung lượng `< 100 KB`.
- **Tài liệu & Giấy phép:** Phát hành dưới giấy phép **GPL-3.0-or-later** kèm hướng dẫn cài đặt đầy đủ phụ thuộc bằng Tiếng Việt (`README.md`) và Tiếng Anh (`README.en.md`).

[0.0.1]: https://github.com/HuynhBio/WALLSLIDES/releases/tag/v0.0.1

