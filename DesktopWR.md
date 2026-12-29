# Đặc tả kỹ thuật: Ứng dụng tải và cài đặt ảnh nền từ WallpapersWide.com (Rust)

Tài liệu này mô tả cơ chế hoạt động được phân tích từ ứng dụng chính thức **DesktopSlides** của `WallpapersWide.com`, dùng làm đặc tả để xây dựng lại ứng dụng bằng **Rust**.

---

## 1. Tổng quan luồng hoạt động (Workflow)

Ứng dụng **không sử dụng HTML Scraping**, mà lấy danh sách ảnh thông qua **RSS Feed (XML)** của hệ thống, sau đó chuyển đổi đường dẫn để tải trực tiếp file ảnh `.jpg` và áp dụng làm hình nền hệ thống.

```text
[1. Tạo URL RSS] ──► [2. Tải & Parse XML] ──► [3. Tạo URL Download] ──► [4. Tải ảnh .jpg] ──► [5. Cài ảnh nền OS]
```

---

## 2. Chi tiết kỹ thuật từng bước

### Bước 1: Tạo URL lấy danh sách ảnh (RSS Feed)

Cấu trúc URL RSS có dạng:
```text
https://wallpaperswide.com/rss/{mode}-ds_wallpapers-r-{resolution}-p-{page}
```

Trong đó:
* **`{mode}`**: Chế độ lấy ảnh, hỗ trợ 5 loại:
  * `top` — Ảnh nền hàng đầu (Top Wallpapers)
  * `latest` — Ảnh nền mới nhất (Latest Wallpapers)
  * `random` — Ảnh nền ngẫu nhiên (Random Wallpapers)
  * `favorites-{username}` — Ảnh yêu thích của một tài khoản trên WallpapersWide
  * `category-{category_slug}` — Ảnh theo chuyên mục cụ thể
* **`{resolution}`**: Độ phân giải màn hình mục tiêu (ví dụ: `1920x1080`, `2560x1440`, `3840x2160`).
* **`{page}`**: Số trang phân trang (bắt đầu từ `1`, `2`, `3`,...).

**Quy tắc chuẩn hóa `{category_slug}`:**
* Chuyển toàn bộ tên chuyên mục sang chữ thường (lowercase).
* Thay thế khoảng trắng và các ký tự đặc biệt khớp với Regex `[&'\` ]` thành dấu gạch dưới (`_`).
* *Ví dụ:* `Nature` -> `category-nature`, `Black and White` -> `category-black_and_white`, `Sun & Sky` -> `category-sun___sky` (hoặc rút gọn tùy theo slug thực tế của web).

**Ví dụ URL hoàn chỉnh:**
```text
https://wallpaperswide.com/rss/latest-ds_wallpapers-r-1920x1080-p-1
```

---

### Bước 2: Bóc tách dữ liệu XML

* Gửi HTTP `GET` request tới URL RSS ở Bước 1.
* Parse nội dung XML trả về và trích xuất toàn bộ giá trị text nằm trong đường dẫn XPath:
  ```text
  rss/channel/item/link
  ```
* Mỗi `<link>` trả về sẽ có dạng trang chi tiết ảnh, ví dụ:
  ```text
  https://wallpaperswide.com/some_image_name-wallpapers.html
  ```

---

### Bước 3: Chuyển đổi sang URL tải ảnh trực tiếp

Từ URL trang chi tiết lấy được ở Bước 2, thực hiện tách lấy **slug (tên ảnh)**:
1. Lấy phần tên file sau dấu `/` cuối cùng.
2. Cắt bỏ hậu tố `-wallpapers.html` (hoặc phần mở rộng `.html`).
3. Ghép thành URL tải trực tiếp theo công thức:
   ```text
   https://wallpaperswide.com/download/{slug}-wallpaper-{resolution}.jpg
   ```

**Ví dụ:**
* Input `<link>`: `https://wallpaperswide.com/mountain_sunset_2-wallpapers.html`
* `{slug}`: `mountain_sunset_2`
* Output Download URL: `https://wallpaperswide.com/download/mountain_sunset_2-wallpaper-1920x1080.jpg`

---

### Bước 4: Tải ảnh & Xử lý HTTP Headers / Rate Limit

Khi gửi HTTP `GET` request để tải file ảnh (`.jpg`) hoặc gọi RSS:

* **Request Headers:**
  * `User-Agent`: Bắt buộc thiết lập (nên giả lập User-Agent của trình duyệt hoặc chuỗi định danh hợp lệ, tránh để trống).
  * `DSID` *(tùy chọn)*: Ứng dụng gốc gửi kèm một mã định danh thiết bị/phiên làm việc (có thể tạo ngẫu nhiên 1 chuỗi hash MD5/UUID và lưu lại trong file config).
* **Response Headers & Kiểm tra lỗi:**
  * Kiểm tra HTTP Status Code (`200 OK`).
  * Kiểm tra `Content-Length` > 0 và `Content-Type` là ảnh (`image/jpeg`).
  * **Giới hạn tải (Rate Limit):** Server có thể trả về header tùy chỉnh `DSMsg` khi vượt quá giới hạn tải trong ngày (*Daily download ratio exceeded*). Nếu phát hiện header `DSMsg` hoặc tải về file không phải ảnh hợp lệ, ứng dụng cần tạm dừng/báo lỗi và thử lại sau (hoặc dùng ảnh đã lưu cache cục bộ).

---

### Bước 5: Lưu trữ và Cài đặt ảnh nền hệ thống

1. Lưu file ảnh tải về vào thư mục cục bộ (ví dụ: `%LOCALAPPDATA%\WallpapersWide\` trên Windows hoặc `~/.cache/wallpaperswide/` trên Linux/macOS).
2. Cài đặt ảnh nền:
   * **Đa nền tảng:** Sử dụng crate `wallpaper` để tự động xử lý trên Windows, macOS và Linux.
   * **Riêng Windows (nếu gọi Win32 API trực tiếp):**
     * Thiết lập chế độ hiển thị (`Stretch`, `Center`, `Tile`) trong Registry tại `HKCU\Control Panel\Desktop` (`WallpaperStyle` và `TileWallpaper`).
     * Gọi `SystemParametersInfoW` với tham số `SPI_SETDESKWALLPAPER` (`0x0014`) và đường dẫn tuyệt đối của file ảnh.

---

## 3. Gợi ý ngăn xếp công nghệ (Rust Tech Stack)

Để triển khai gọn nhẹ, dễ bảo trì với Rust, nên sử dụng các crate sau trong `Cargo.toml`:

| Chức năng | Crate đề xuất | Ghi chú |
| :--- | :--- | :--- |
| HTTP Client | `reqwest` (features: `blocking`, `rustls-tls`) | Dùng `blocking` nếu làm CLI/daemon đơn giản, hoặc kết hợp `tokio` nếu cần async. |
| Parse XML (RSS) | `roxmltree` hoặc `quick-xml` | `roxmltree` rất nhẹ, không cần cấp phát nhiều bộ nhớ để đọc `<link>`. |
| Cài đặt ảnh nền | `wallpaper` | Hỗ trợ Windows, macOS, GNOME, KDE, XFCE... |
| Lấy độ phân giải | `display-info` | Tự động phát hiện độ phân giải màn hình chính (vd: `1920x1080`). |
| Tham số dòng lệnh | `clap` (feature: `derive`) | Tạo giao diện CLI (chọn mode, category, resolution, interval...). |
| Random ảnh | `rand` | Chọn ngẫu nhiên 1 ảnh từ danh sách RSS. |
| Khay hệ thống *(tùy chọn)* | `tray-icon` + `winit` | Nếu muốn làm app chạy ngầm có icon ở System Tray giống bản gốc. |

---

## 4. Danh sách các chuyên mục (Categories) phổ biến

Một số chuyên mục chuẩn có trong ứng dụng gốc để làm tham số chọn lọc:
* `Aero`, `Animals`, `Architecture`, `Army`, `Artistic`, `Black and White`, `Cartoons`, `Celebrities`, `City`, `Computers`, `Cute`, `Elements`, `Food and Drink`, `Funny`, `Games`, `Girls`, `Holidays`, `Love`, `Motors`, `Movies`, `Music`, `Nature`, `Seasons`, `Space`, `Sports`, `Travel`, `Vintage`.

---

## 5. Xử lý ngoại lệ & Yêu cầu phi chức năng

* **Cache & Tránh trùng lặp:** Lưu danh sách các URL/slug đã tải vào một file cục bộ (ví dụ `history.txt` hoặc `state.json`) để không tải lại ảnh cũ cho đến khi hết danh sách.
* **Fallback khi mất mạng:** Nếu không kết nối được tới `wallpaperswide.com` hoặc gặp lỗi Rate Limit (`DSMsg`), tự động chọn ngẫu nhiên một ảnh đã tải trước đó trong thư mục lưu trữ cục bộ.
* **Chế độ chạy định kỳ:** Hỗ trợ cờ `--interval <phút>` để chạy vòng lặp đổi ảnh tự động hoặc chạy 1 lần rồi thoát (để người dùng tự cấu hình với Task Scheduler / Cron).