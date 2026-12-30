//! Shared Control Window state, actions, autostart management, and OS GUI dispatch.

#[cfg(target_os = "windows")]
pub mod win32_gui;

#[cfg(target_os = "linux")]
pub mod linux_gtk_ffi;

use std::fs;
use std::path::{Path, PathBuf};

use crate::buf::StackBuf;
use crate::cache::{Cache, SwitchSource};
use crate::config::{
    Config, FeedMode, Language, MAX_INTERVAL_MINUTES, MIN_INTERVAL_MINUTES, WallpaperStyle,
    default_cache_dir, default_config_path,
};
use crate::ipc::{is_daemon_running, signal_next, signal_reload};
use crate::platform::{NativePlatform, resolve_resolution};
use crate::rng::Xorshift64;
use crate::rss::CATEGORIES;

/// Labels displayed in the Language dropdown.
pub const LANG_LABELS: [&str; 2] = ["Tiếng Việt", "English"];

/// Static localized UI & System Tray string table (zero heap allocation).
#[derive(Clone, Copy)]
pub struct UiStrings {
    pub title: &'static str,
    pub lbl_mode: &'static str,
    pub lbl_cat_user: &'static str,
    pub lbl_resolution: &'static str,
    pub lbl_style: &'static str,
    pub lbl_interval: &'static str,
    pub lbl_system: &'static str,
    pub lbl_lang: &'static str,
    pub chk_auto: &'static str,
    pub chk_autostart: &'static str,
    pub status_prefix: &'static str,
    pub status_ready: &'static str,
    pub status_signaled: &'static str,
    pub status_prefetched: &'static str,
    pub status_downloaded: &'static str,
    pub status_offline: &'static str,
    pub status_failed: &'static str,
    pub btn_next: &'static str,
    pub btn_folder: &'static str,
    pub btn_save: &'static str,
    pub auto_res_prefix: &'static str,
    pub modes: [&'static str; 5],
    pub styles: [&'static str; 4],
    pub tray_next: &'static str,
    pub tray_settings: &'static str,
    pub tray_exit: &'static str,
}

const STRINGS_VI: UiStrings = UiStrings {
    title: "WallSlides - Điều khiển",
    lbl_mode: "Chế độ:",
    lbl_cat_user: "Chuyên mục / User:",
    lbl_resolution: "Độ phân giải:",
    lbl_style: "Kiểu hiển thị:",
    lbl_interval: "Chu kỳ (phút):",
    lbl_system: "Hệ thống:",
    lbl_lang: "Ngôn ngữ:",
    chk_auto: "Tự động đổi",
    chk_autostart: "Khởi động cùng máy",
    status_prefix: "Trạng thái: ",
    status_ready: "Sẵn sàng",
    status_signaled: "Đã gửi lệnh đổi ảnh tới nền...",
    status_prefetched: "Đã tải trước",
    status_downloaded: "Đã tải",
    status_offline: "Dùng ảnh cache",
    status_failed: "Đổi ảnh thất bại (kiểm tra mạng/cache)",
    btn_next: "Đổi ảnh ngay",
    btn_folder: "Mở thư mục",
    #[cfg(target_os = "windows")]
    btn_save: "Lưu && Ẩn",
    #[cfg(not(target_os = "windows"))]
    btn_save: "Lưu & Ẩn",
    auto_res_prefix: "Tự động (",
    modes: [
        "Hàng đầu (Top)",
        "Mới nhất (Latest)",
        "Ngẫu nhiên (Random)",
        "Chuyên mục (Category)",
        "Yêu thích (Favorites)",
    ],
    styles: [
        "Lấp đầy (Fill)",
        "Kéo giãn (Stretch)",
        "Căn giữa (Center)",
        "Lặp ô (Tile)",
    ],
    tray_next: "Đổi ảnh ngay",
    tray_settings: "Cài đặt",
    tray_exit: "Thoát",
};

const STRINGS_EN: UiStrings = UiStrings {
    title: "WallSlides Control",
    lbl_mode: "Mode:",
    lbl_cat_user: "Category / User:",
    lbl_resolution: "Resolution:",
    lbl_style: "Display Style:",
    lbl_interval: "Interval (min):",
    lbl_system: "System:",
    lbl_lang: "Language:",
    chk_auto: "Auto change",
    chk_autostart: "Start with OS",
    status_prefix: "Status: ",
    status_ready: "Ready",
    status_signaled: "Signaled daemon: switching wallpaper...",
    status_prefetched: "Prefetched",
    status_downloaded: "Downloaded",
    status_offline: "Offline fallback",
    status_failed: "Switch failed (check network or cache)",
    btn_next: "Next Now",
    btn_folder: "Open Folder",
    #[cfg(target_os = "windows")]
    btn_save: "Save && Hide",
    #[cfg(not(target_os = "windows"))]
    btn_save: "Save & Hide",
    auto_res_prefix: "Auto (",
    modes: ["Top", "Latest", "Random", "Category", "Favorites"],
    styles: ["Fill", "Stretch", "Center", "Tile"],
    tray_next: "Next Wallpaper",
    tray_settings: "Settings",
    tray_exit: "Exit",
};

/// Returns the static UI string table for `lang`.
#[must_use]
pub const fn ui_strings(lang: Language) -> &'static UiStrings {
    match lang {
        Language::Vi => &STRINGS_VI,
        Language::En => &STRINGS_EN,
    }
}

/// Converts [`Language`] to its index in [`LANG_LABELS`].
#[must_use]
pub const fn lang_to_index(lang: Language) -> usize {
    match lang {
        Language::Vi => 0,
        Language::En => 1,
    }
}

/// Converts an index in [`LANG_LABELS`] back to [`Language`].
#[must_use]
pub const fn index_to_lang(idx: usize) -> Language {
    match idx {
        1 => Language::En,
        _ => Language::Vi,
    }
}

/// Standard resolution presets (index 0 represents `"auto"`).
pub const RESOLUTION_PRESETS: [&str; 6] = [
    "auto",
    "1920x1080",
    "2560x1440",
    "2560x1600",
    "3440x1440",
    "3840x2160",
];

/// Controls what the second row ("Category / User") displays for a given [`FeedMode`].
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum SecondaryFieldKind {
    Category,
    Username,
    Disabled,
}

/// Maps a [`FeedMode`] to its secondary control state.
#[must_use]
pub const fn secondary_field_kind(mode: FeedMode) -> SecondaryFieldKind {
    match mode {
        FeedMode::Category => SecondaryFieldKind::Category,
        FeedMode::Favorites => SecondaryFieldKind::Username,
        FeedMode::Top | FeedMode::Latest | FeedMode::Random => SecondaryFieldKind::Disabled,
    }
}

/// Converts [`FeedMode`] to its index in [`MODE_LABELS`].
#[must_use]
pub const fn mode_to_index(mode: FeedMode) -> usize {
    match mode {
        FeedMode::Top => 0,
        FeedMode::Latest => 1,
        FeedMode::Random => 2,
        FeedMode::Category => 3,
        FeedMode::Favorites => 4,
    }
}

/// Converts an index in [`MODE_LABELS`] back to [`FeedMode`].
#[must_use]
pub const fn index_to_mode(idx: usize) -> FeedMode {
    match idx {
        0 => FeedMode::Top,
        1 => FeedMode::Latest,
        2 => FeedMode::Random,
        4 => FeedMode::Favorites,
        _ => FeedMode::Category,
    }
}

/// Converts [`WallpaperStyle`] to its index in [`STYLE_LABELS`].
#[must_use]
pub const fn style_to_index(style: WallpaperStyle) -> usize {
    match style {
        WallpaperStyle::Fill => 0,
        WallpaperStyle::Stretch => 1,
        WallpaperStyle::Center => 2,
        WallpaperStyle::Tile => 3,
    }
}

/// Converts an index in [`STYLE_LABELS`] back to [`WallpaperStyle`].
#[must_use]
pub const fn index_to_style(idx: usize) -> WallpaperStyle {
    match idx {
        1 => WallpaperStyle::Stretch,
        2 => WallpaperStyle::Center,
        3 => WallpaperStyle::Tile,
        _ => WallpaperStyle::Fill,
    }
}

/// Finds the index of `category` in [`CATEGORIES`], defaulting to `"Nature"` (index 21).
#[must_use]
pub fn category_to_index(category: &str) -> usize {
    for (i, &cat) in CATEGORIES.iter().enumerate() {
        if cat.eq_ignore_ascii_case(category) {
            return i;
        }
    }
    21
}

/// Finds the index of `resolution` in [`RESOLUTION_PRESETS`], defaulting to `0` (`"auto"`).
#[must_use]
pub fn resolution_to_index(resolution: &str) -> usize {
    for (i, &preset) in RESOLUTION_PRESETS.iter().enumerate() {
        if preset.eq_ignore_ascii_case(resolution) {
            return i;
        }
    }
    0
}

/// Formats localized `"Auto (<detected>)"` / `"Tự động (<detected>)"` into `out` without `core::fmt`.
pub fn format_auto_resolution_label(lang: Language, detected: &str, out: &mut StackBuf<48>) {
    out.clear();
    let _ = out.push_str(ui_strings(lang).auto_res_prefix);
    let _ = out.push_str(detected);
    let _ = out.push_byte(b')');
}

/// Shared form model driving both the Win32 and GTK3 control windows.
pub struct FormState {
    pub cfg: Config,
    pub cfg_path: Option<PathBuf>,
    pub cache_dir: PathBuf,
    pub detected_res: StackBuf<32>,
    pub status: StackBuf<256>,
}

impl FormState {
    /// Loads current `config.ini`, resolves live display resolution, and reads `status.txt`.
    #[must_use]
    pub fn load() -> Self {
        let cfg_path = default_config_path();
        let mut cfg = match cfg_path.as_deref() {
            Some(p) => Config::load_or_default(p).unwrap_or_default(),
            None => Config::default(),
        };
        let mut rng = Xorshift64::from_entropy();
        if cfg.ensure_dsid(&mut rng)
            && let Some(p) = cfg_path.as_deref()
        {
            let _ = cfg.save_to_path(p);
        }

        let platform = NativePlatform;
        let mut detected_res = StackBuf::<32>::new();
        resolve_resolution(&platform, "auto", &mut detected_res);

        let cache_dir = default_cache_dir().unwrap_or_else(|| PathBuf::from("."));
        let mut state = Self {
            cfg,
            cfg_path,
            cache_dir,
            detected_res,
            status: StackBuf::new(),
        };
        state.refresh_status();
        state
    }

    /// Refreshes `self.status` from `<cache_dir>/status.txt`.
    pub fn refresh_status(&mut self) {
        self.status.clear();
        let cache = Cache::new(self.cache_dir.clone());
        if let Ok(bytes) = fs::read(cache.status_path())
            && let Ok(text) = core::str::from_utf8(&bytes)
        {
            let trimmed = text.trim_ascii();
            if !trimmed.is_empty() {
                let max = trimmed.len().min(256);
                let _ = self.status.push_bytes(&trimmed.as_bytes()[..max]);
                return;
            }
        }
        let _ = self.status.push_str(ui_strings(self.cfg.lang).status_ready);
    }

    /// Applies interval clamping safely.
    pub fn set_interval(&mut self, minutes: u32) {
        self.cfg.interval_minutes = minutes.clamp(MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES);
    }

    /// Handles the **Next Now** button: signals daemon via IPC or switches directly if offline/standalone.
    pub fn action_next_now(&mut self) {
        let s = ui_strings(self.cfg.lang);
        if signal_next() {
            self.status.clear();
            let _ = self.status.push_str(s.status_signaled);
            return;
        }

        let platform = NativePlatform;
        let mut resolution = StackBuf::<32>::new();
        resolve_resolution(&platform, self.cfg.resolution.as_str(), &mut resolution);
        let cache = Cache::new(self.cache_dir.clone());
        let mut rng = Xorshift64::from_entropy();

        match cache.switch_next(&platform, &mut self.cfg, resolution.as_str(), &mut rng) {
            Ok(res) => {
                if res.page_advanced
                    && let Some(p) = self.cfg_path.as_deref()
                {
                    let _ = self.cfg.save_to_path(p);
                }
                self.status.clear();
                let _ = self.status.push_str(res.slug.as_str());
                let _ = self.status.push_str(".jpg (");
                match res.source {
                    SwitchSource::Prefetched => {
                        let _ = self.status.push_str(s.status_prefetched);
                    }
                    SwitchSource::FreshDownload => {
                        let _ = self.status.push_str(s.status_downloaded);
                    }
                    SwitchSource::OfflineFallback => {
                        let _ = self.status.push_str(s.status_offline);
                    }
                }
                let _ = self.status.push_byte(b')');
            }
            Err(_) => {
                self.status.clear();
                let _ = self.status.push_str(s.status_failed);
            }
        }
    }

    /// Handles the **Open Folder** button.
    pub fn action_open_folder(&self) {
        let _ = fs::create_dir_all(&self.cache_dir);
        open_folder(&self.cache_dir);
    }

    /// Handles the **Save & Hide** button: persists `config.ini`, updates OS autostart,
    /// and notifies any running daemon to hot-reload (starting daemon + tray if not running).
    pub fn action_save_and_hide(&mut self) -> bool {
        let saved = match self.cfg_path.as_deref() {
            Some(p) => self.cfg.save_to_path(p).is_ok(),
            None => false,
        };
        let _ = sync_autostart(self.cfg.autostart);
        if !signal_reload() {
            ensure_daemon_running();
        }
        saved
    }
}

/// Ensures the background daemon (and Windows System Tray) is running.
pub fn ensure_daemon_running() {
    if is_daemon_running() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        spawn_self_with_arg("--daemon", 0);
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--daemon")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }
}

/// Opens the native Control Window UI for the current operating system.
pub fn run_control_window() -> bool {
    ensure_daemon_running();
    let state = FormState::load();
    #[cfg(target_os = "windows")]
    {
        win32_gui::run_control_window(state)
    }
    #[cfg(target_os = "linux")]
    {
        linux_gtk_ffi::run_control_window(state)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = state;
        false
    }
}

/// Spawns a separate short-lived `<self> --ui` process via `GetModuleFileNameW` + `ShellExecuteW`
/// (avoids pulling `std::process::Command` and `BTreeMap` into the Windows binary).
#[cfg(target_os = "windows")]
pub fn spawn_self_ui() {
    spawn_self_with_arg("--ui", 1);
}

/// Spawns a separate short-lived `<self> --ui` process on Linux (used by the Linux System Tray).
#[cfg(target_os = "linux")]
pub fn spawn_self_ui() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--ui")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

#[cfg(target_os = "windows")]
fn spawn_self_with_arg(arg: &str, show_cmd: i32) {
    use core::ffi::c_void;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let Some((exe_wide, _len)) = current_exe_wide() else {
        return;
    };
    let verb = encode_utf16_nul::<8>("open");
    let params = encode_utf16_nul::<16>(arg);
    // SAFETY: `verb`, `exe_wide`, and `params` are NUL-terminated UTF-16 stack arrays.
    unsafe {
        let _ = ShellExecuteW(
            core::ptr::null_mut(),
            verb.as_ptr(),
            exe_wide.as_ptr(),
            params.as_ptr(),
            core::ptr::null(),
            show_cmd,
        );
    }
}

#[cfg(target_os = "windows")]
fn current_exe_wide() -> Option<([u16; 512], usize)> {
    use core::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleFileNameW(h_module: *mut c_void, lp_filename: *mut u16, n_size: u32) -> u32;
    }

    let mut buf = [0u16; 512];
    // SAFETY: `buf` has 512 writable UTF-16 slots; `null_mut` queries the current executable.
    let len = unsafe { GetModuleFileNameW(core::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) }
        as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    buf[len] = 0;
    Some((buf, len))
}

/// Builds the Linux XDG `.desktop` autostart entry text into a stack buffer without `core::fmt`.
#[allow(dead_code)] // Used on Linux autostart and cross-platform unit tests
pub fn build_linux_desktop_entry(exe_path: &str, out: &mut StackBuf<512>) -> bool {
    out.clear();
    out.push_str("[Desktop Entry]\nType=Application\nName=WallSlides\nIcon=wallslides\nExec=\"")
        .is_ok()
        && out.push_str(exe_path).is_ok()
        && out
            .push_str("\" --daemon\nX-GNOME-Autostart-enabled=true\n")
            .is_ok()
}

/// Synchronizes OS autostart registration (`wallslides --daemon`).
#[cfg(target_os = "windows")]
pub fn sync_autostart(enabled: bool) -> bool {
    use core::ffi::c_void;

    type Hkey = *mut c_void;
    type Lstatus = i32;
    type Dword = u32;

    const HKEY_CURRENT_USER: Hkey = 0x8000_0001usize as Hkey;
    const KEY_SET_VALUE: Dword = 0x0002;
    const REG_SZ: Dword = 1;
    const ERROR_SUCCESS: Lstatus = 0;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            h_key: Hkey,
            lp_sub_key: *const u16,
            ul_options: Dword,
            sam_desired: Dword,
            phk_result: *mut Hkey,
        ) -> Lstatus;
        fn RegSetValueExW(
            h_key: Hkey,
            lp_value_name: *const u16,
            reserved: Dword,
            dw_type: Dword,
            lp_data: *const u8,
            cb_data: Dword,
        ) -> Lstatus;
        fn RegDeleteValueW(h_key: Hkey, lp_value_name: *const u16) -> Lstatus;
        fn RegCloseKey(h_key: Hkey) -> Lstatus;
    }

    let subkey = encode_utf16_nul::<64>("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = encode_utf16_nul::<32>("WallSlides");
    let mut raw_key: Hkey = core::ptr::null_mut();

    // SAFETY: `HKEY_CURRENT_USER` is a predefined root handle; `subkey` is NUL-terminated UTF-16.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut raw_key,
        )
    };
    if rc != ERROR_SUCCESS || raw_key.is_null() {
        return false;
    }

    let ok = if enabled {
        if let Some((exe_wide, exe_len)) = current_exe_wide() {
            let mut cmd = [0u16; 544];
            let mut idx = 0usize;
            cmd[idx] = b'"' as u16;
            idx += 1;
            let copy_len = exe_len.min(cmd.len() - 16);
            cmd[idx..idx + copy_len].copy_from_slice(&exe_wide[..copy_len]);
            idx += copy_len;
            for unit in "\" --daemon".encode_utf16() {
                if idx + 1 >= cmd.len() {
                    break;
                }
                cmd[idx] = unit;
                idx += 1;
            }
            cmd[idx] = 0;
            let byte_len = ((idx + 1) * 2) as Dword;
            // SAFETY: `raw_key` is open with `KEY_SET_VALUE`; `cmd` is NUL-terminated UTF-16.
            unsafe {
                RegSetValueExW(
                    raw_key,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr().cast::<u8>(),
                    byte_len,
                ) == ERROR_SUCCESS
            }
        } else {
            false
        }
    } else {
        // SAFETY: `raw_key` is open with `KEY_SET_VALUE`; `value_name` is NUL-terminated UTF-16.
        let del = unsafe { RegDeleteValueW(raw_key, value_name.as_ptr()) };
        // ERROR_FILE_NOT_FOUND (2) is fine when disabling an already-absent entry.
        del == ERROR_SUCCESS || del == 2
    };

    // SAFETY: `raw_key` was opened by `RegOpenKeyExW`.
    unsafe {
        let _ = RegCloseKey(raw_key);
    }
    ok
}

/// Synchronizes Linux XDG autostart file (`~/.config/autostart/wallslides.desktop`).
#[cfg(target_os = "linux")]
pub fn sync_autostart(enabled: bool) -> bool {
    let Some(base) = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
    else {
        return false;
    };

    let autostart_dir = base.join("autostart");
    let desktop_file = autostart_dir.join("wallslides.desktop");

    if !enabled {
        let _ = fs::remove_file(desktop_file);
        return true;
    }

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(exe_str) = exe.to_str() else {
        return false;
    };
    let mut content = StackBuf::<512>::new();
    if !build_linux_desktop_entry(exe_str, &mut content) {
        return false;
    }
    if fs::create_dir_all(&autostart_dir).is_err() {
        return false;
    }
    fs::write(desktop_file, content.as_bytes()).is_ok()
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn sync_autostart(_enabled: bool) -> bool {
    false
}

/// Opens the cache folder in Windows Explorer via `shell32.dll::ShellExecuteW`.
#[cfg(target_os = "windows")]
pub fn open_folder(dir: &Path) {
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const SW_SHOWNORMAL: i32 = 1;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let verb = encode_utf16_nul::<8>("open");
    let mut wide_path = [0u16; 1024];
    let mut idx = 0usize;
    for unit in dir.as_os_str().encode_wide() {
        if unit == 0 || idx + 1 >= wide_path.len() {
            return;
        }
        wide_path[idx] = unit;
        idx += 1;
    }
    wide_path[idx] = 0;

    // SAFETY: `verb` and `wide_path` are NUL-terminated UTF-16 buffers.
    unsafe {
        let _ = ShellExecuteW(
            core::ptr::null_mut(),
            verb.as_ptr(),
            wide_path.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Opens the cache folder via `xdg-open` on Linux.
#[cfg(target_os = "linux")]
pub fn open_folder(dir: &Path) {
    use std::process::{Command, Stdio};
    let _ = Command::new("xdg-open")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn open_folder(_dir: &Path) {}

#[cfg(target_os = "windows")]
#[inline]
pub(crate) fn encode_utf16_nul<const N: usize>(s: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    encode_utf16_into_slice(s, &mut buf);
    buf
}

#[cfg(target_os = "windows")]
fn encode_utf16_into_slice(s: &str, dst: &mut [u16]) {
    if dst.is_empty() {
        return;
    }
    let mut idx = 0usize;
    for unit in s.encode_utf16() {
        if idx + 1 >= dst.len() {
            break;
        }
        dst[idx] = unit;
        idx += 1;
    }
    dst[idx] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_and_style_index_roundtrips() {
        for mode in [
            FeedMode::Top,
            FeedMode::Latest,
            FeedMode::Random,
            FeedMode::Category,
            FeedMode::Favorites,
        ] {
            assert_eq!(index_to_mode(mode_to_index(mode)), mode);
        }
        for style in [
            WallpaperStyle::Fill,
            WallpaperStyle::Stretch,
            WallpaperStyle::Center,
            WallpaperStyle::Tile,
        ] {
            assert_eq!(index_to_style(style_to_index(style)), style);
        }
    }

    #[test]
    fn secondary_field_matches_mode_spec() {
        assert_eq!(
            secondary_field_kind(FeedMode::Category),
            SecondaryFieldKind::Category
        );
        assert_eq!(
            secondary_field_kind(FeedMode::Favorites),
            SecondaryFieldKind::Username
        );
        assert_eq!(
            secondary_field_kind(FeedMode::Top),
            SecondaryFieldKind::Disabled
        );
        assert_eq!(
            secondary_field_kind(FeedMode::Latest),
            SecondaryFieldKind::Disabled
        );
        assert_eq!(
            secondary_field_kind(FeedMode::Random),
            SecondaryFieldKind::Disabled
        );
    }

    #[test]
    fn presets_and_desktop_entry_helpers_work() {
        assert_eq!(category_to_index("Nature"), 21);
        assert_eq!(category_to_index("black and white"), 5);
        assert_eq!(resolution_to_index("auto"), 0);
        assert_eq!(resolution_to_index("2560x1440"), 2);

        let mut auto_lbl = StackBuf::<48>::new();
        format_auto_resolution_label(Language::En, "2560x1600", &mut auto_lbl);
        assert_eq!(auto_lbl.as_str(), "Auto (2560x1600)");
        format_auto_resolution_label(Language::Vi, "2560x1600", &mut auto_lbl);
        assert_eq!(auto_lbl.as_str(), "Tự động (2560x1600)");
        assert_eq!(index_to_lang(lang_to_index(Language::Vi)), Language::Vi);
        assert_eq!(index_to_lang(lang_to_index(Language::En)), Language::En);

        let mut entry = StackBuf::<512>::new();
        assert!(build_linux_desktop_entry("/usr/local/bin/wallslides", &mut entry));
        assert!(entry.as_str().contains("Exec=\"/usr/local/bin/wallslides\" --daemon"));
    }
}

