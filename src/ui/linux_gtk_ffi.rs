//! Linux Control Window (~420x340) and System Tray via dynamic `dlopen` FFI (zero external crates).
//!
//! - Control Window: dynamically loads `libgtk-3.so.0`; Minimize (`GDK_WINDOW_STATE_ICONIFIED`)
//!   and Close (`delete-event`) hide to the System Tray and exit the short-lived UI process.
//! - System Tray: dynamically loads `libayatana-appindicator3.so.1` (or `libappindicator3.so.1`)
//!   for modern Wayland/GNOME/KDE/XFCE trays, falling back to GTK3 `GtkStatusIcon` on X11,
//!   or silently skipping on headless systems with no display.

use core::ffi::{CStr, c_char, c_double, c_int, c_uint, c_void};
use std::fs;
use std::path::{Path, PathBuf};

/// Embedded vector application icon installed once to hicolor theme on Linux.
const APP_ICON_SVG: &[u8] = include_bytes!("../../assets/wallslides.svg");

use crate::buf::{StackBuf, parse_u32_ascii};
use crate::config::{Language, MAX_INTERVAL_MINUTES, MIN_INTERVAL_MINUTES};
use crate::ipc::{signal_next, signal_quit};
use crate::rss::CATEGORIES;
use crate::ui::{
    FormState, LANG_LABELS, RESOLUTION_PRESETS, SecondaryFieldKind, category_to_index,
    ensure_daemon_running, format_auto_resolution_label, index_to_lang, index_to_mode,
    index_to_style, lang_to_index, mode_to_index, resolution_to_index, secondary_field_kind,
    spawn_self_ui, style_to_index, ui_strings,
};

const RTLD_LAZY: c_int = 1;
const GTK_WINDOW_TOPLEVEL: c_int = 0;
const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ALIGN_START: c_int = 1;
const GDK_WINDOW_STATE_ICONIFIED: u32 = 1 << 1;

const APP_INDICATOR_CATEGORY_APPLICATION_STATUS: c_int = 0;
const APP_INDICATOR_STATUS_ACTIVE: c_int = 1;

const SIGTERM: c_int = 15;
const UI_PID_PATH: &str = "/tmp/wallslides-ui.pid";

const LIBGTK_CANDIDATES: [&CStr; 2] = [c"libgtk-3.so.0", c"libgtk-3.so"];
const LIBAPPINDICATOR_CANDIDATES: [&CStr; 2] = [
    c"libayatana-appindicator3.so.1",
    c"libappindicator3.so.1",
];

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

unsafe extern "C" {
    fn kill(pid: c_int, sig: c_int) -> c_int;
}

/// Exact `GdkEventWindowState` layout from `<gdk/gdkevents.h>`.
#[repr(C)]
struct GdkEventWindowState {
    event_type: c_int,
    window: *mut c_void,
    send_event: i8,
    changed_mask: u32,
    new_window_state: u32,
}

type GtkInitCheckFn = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int;
type GtkWindowNewFn = unsafe extern "C" fn(c_int) -> *mut c_void;
type GtkWindowSetTitleFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkWindowSetDefaultSizeFn = unsafe extern "C" fn(*mut c_void, c_int, c_int);
type GtkWindowSetResizableFn = unsafe extern "C" fn(*mut c_void, c_int);
type GtkWindowSetIconFromFileFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut *mut c_void) -> c_int;
type GtkContainerSetBorderWidthFn = unsafe extern "C" fn(*mut c_void, c_uint);
type GtkContainerAddFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type GtkGridNewFn = unsafe extern "C" fn() -> *mut c_void;
type GtkGridSetSpacingFn = unsafe extern "C" fn(*mut c_void, c_uint);
type GtkGridAttachFn = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_int, c_int);
type GtkLabelNewFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkLabelSetTextFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkWidgetSetIntFn = unsafe extern "C" fn(*mut c_void, c_int);
type GtkComboBoxTextNewFn = unsafe extern "C" fn() -> *mut c_void;
type GtkComboBoxTextAppendTextFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkComboBoxTextRemoveAllFn = unsafe extern "C" fn(*mut c_void);
type GtkComboBoxGetActiveFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type GtkComboBoxSetActiveFn = unsafe extern "C" fn(*mut c_void, c_int);
type GtkButtonSetLabelFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkEntryNewFn = unsafe extern "C" fn() -> *mut c_void;
type GtkEntrySetTextFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkEntryGetTextFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type GtkSpinButtonNewWithRangeFn =
    unsafe extern "C" fn(c_double, c_double, c_double) -> *mut c_void;
type GtkSpinButtonSetValueFn = unsafe extern "C" fn(*mut c_void, c_double);
type GtkSpinButtonGetValueAsIntFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type GtkCheckButtonNewWithLabelFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkToggleButtonSetActiveFn = unsafe extern "C" fn(*mut c_void, c_int);
type GtkToggleButtonGetActiveFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type GtkButtonNewWithLabelFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkBoxNewFn = unsafe extern "C" fn(c_int, c_int) -> *mut c_void;
type GtkBoxPackStartFn = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_uint);
type GSignalConnectDataFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_void,
    *mut c_void,
    *const c_void,
    c_int,
) -> usize;
type GtkWidgetVoidFn = unsafe extern "C" fn(*mut c_void);
type GtkMainFn = unsafe extern "C" fn();

// Tray menu & StatusIcon symbols (inside libgtk-3.so.0).
type GtkMenuNewFn = unsafe extern "C" fn() -> *mut c_void;
type GtkMenuItemNewWithLabelFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkSeparatorMenuItemNewFn = unsafe extern "C" fn() -> *mut c_void;
type GtkMenuShellAppendFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type GtkMenuPopupAtPointerFn = unsafe extern "C" fn(*mut c_void, *const c_void);
type GtkStatusIconNewFromIconNameFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkStatusIconNewFromFileFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GtkStatusIconSetTooltipTextFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkStatusIconSetVisibleFn = unsafe extern "C" fn(*mut c_void, c_int);

// Optional Ayatana / Ubuntu AppIndicator3 symbols.
type AppIndicatorNewFn = unsafe extern "C" fn(*const c_char, *const c_char, c_int) -> *mut c_void;
type AppIndicatorSetIconThemePathFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type AppIndicatorSetStatusFn = unsafe extern "C" fn(*mut c_void, c_int);
type AppIndicatorSetTitleFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type AppIndicatorSetMenuFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

struct GtkLib {
    handle: *mut c_void,
    gtk_init_check: GtkInitCheckFn,
    gtk_window_new: GtkWindowNewFn,
    gtk_window_set_title: GtkWindowSetTitleFn,
    gtk_window_set_default_size: GtkWindowSetDefaultSizeFn,
    gtk_window_set_resizable: GtkWindowSetResizableFn,
    gtk_window_set_icon_from_file: Option<GtkWindowSetIconFromFileFn>,
    gtk_container_set_border_width: GtkContainerSetBorderWidthFn,
    gtk_container_add: GtkContainerAddFn,
    gtk_grid_new: GtkGridNewFn,
    gtk_grid_set_row_spacing: GtkGridSetSpacingFn,
    gtk_grid_set_column_spacing: GtkGridSetSpacingFn,
    gtk_grid_attach: GtkGridAttachFn,
    gtk_label_new: GtkLabelNewFn,
    gtk_label_set_text: GtkLabelSetTextFn,
    gtk_widget_set_halign: GtkWidgetSetIntFn,
    gtk_widget_set_hexpand: GtkWidgetSetIntFn,
    gtk_widget_set_sensitive: GtkWidgetSetIntFn,
    gtk_widget_set_visible: GtkWidgetSetIntFn,
    gtk_combo_box_text_new: GtkComboBoxTextNewFn,
    gtk_combo_box_text_append_text: GtkComboBoxTextAppendTextFn,
    gtk_combo_box_text_remove_all: Option<GtkComboBoxTextRemoveAllFn>,
    gtk_combo_box_get_active: GtkComboBoxGetActiveFn,
    gtk_combo_box_set_active: GtkComboBoxSetActiveFn,
    gtk_button_set_label: Option<GtkButtonSetLabelFn>,
    gtk_entry_new: GtkEntryNewFn,
    gtk_entry_set_text: GtkEntrySetTextFn,
    gtk_entry_get_text: GtkEntryGetTextFn,
    gtk_spin_button_new_with_range: GtkSpinButtonNewWithRangeFn,
    gtk_spin_button_set_value: GtkSpinButtonSetValueFn,
    gtk_spin_button_get_value_as_int: GtkSpinButtonGetValueAsIntFn,
    gtk_check_button_new_with_label: GtkCheckButtonNewWithLabelFn,
    gtk_toggle_button_set_active: GtkToggleButtonSetActiveFn,
    gtk_toggle_button_get_active: GtkToggleButtonGetActiveFn,
    gtk_button_new_with_label: GtkButtonNewWithLabelFn,
    gtk_box_new: GtkBoxNewFn,
    gtk_box_pack_start: GtkBoxPackStartFn,
    g_signal_connect_data: GSignalConnectDataFn,
    gtk_widget_show_all: GtkWidgetVoidFn,
    gtk_widget_destroy: GtkWidgetVoidFn,
    gtk_main: GtkMainFn,
    gtk_main_quit: GtkMainFn,
    gtk_menu_new: GtkMenuNewFn,
    gtk_menu_item_new_with_label: GtkMenuItemNewWithLabelFn,
    gtk_separator_menu_item_new: GtkSeparatorMenuItemNewFn,
    gtk_menu_shell_append: GtkMenuShellAppendFn,
    gtk_menu_popup_at_pointer: Option<GtkMenuPopupAtPointerFn>,
    gtk_status_icon_new_from_icon_name: Option<GtkStatusIconNewFromIconNameFn>,
    gtk_status_icon_new_from_file: Option<GtkStatusIconNewFromFileFn>,
    gtk_status_icon_set_tooltip_text: Option<GtkStatusIconSetTooltipTextFn>,
    gtk_status_icon_set_visible: Option<GtkStatusIconSetVisibleFn>,
}

impl GtkLib {
    fn load() -> Option<Self> {
        let mut handle = core::ptr::null_mut();
        for name in LIBGTK_CANDIDATES {
            // SAFETY: `name` is a static NUL-terminated C string.
            let h = unsafe { dlopen(name.as_ptr(), RTLD_LAZY) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return None;
        }

        // SAFETY: Every symbol matches the documented GTK3 / GObject C ABI.
        let loaded = unsafe {
            Some(Self {
                handle,
                gtk_init_check: load_sym(handle, c"gtk_init_check")?,
                gtk_window_new: load_sym(handle, c"gtk_window_new")?,
                gtk_window_set_title: load_sym(handle, c"gtk_window_set_title")?,
                gtk_window_set_default_size: load_sym(handle, c"gtk_window_set_default_size")?,
                gtk_window_set_resizable: load_sym(handle, c"gtk_window_set_resizable")?,
                gtk_window_set_icon_from_file: load_sym(
                    handle,
                    c"gtk_window_set_icon_from_file",
                ),
                gtk_container_set_border_width: load_sym(
                    handle,
                    c"gtk_container_set_border_width",
                )?,
                gtk_container_add: load_sym(handle, c"gtk_container_add")?,
                gtk_grid_new: load_sym(handle, c"gtk_grid_new")?,
                gtk_grid_set_row_spacing: load_sym(handle, c"gtk_grid_set_row_spacing")?,
                gtk_grid_set_column_spacing: load_sym(handle, c"gtk_grid_set_column_spacing")?,
                gtk_grid_attach: load_sym(handle, c"gtk_grid_attach")?,
                gtk_label_new: load_sym(handle, c"gtk_label_new")?,
                gtk_label_set_text: load_sym(handle, c"gtk_label_set_text")?,
                gtk_widget_set_halign: load_sym(handle, c"gtk_widget_set_halign")?,
                gtk_widget_set_hexpand: load_sym(handle, c"gtk_widget_set_hexpand")?,
                gtk_widget_set_sensitive: load_sym(handle, c"gtk_widget_set_sensitive")?,
                gtk_widget_set_visible: load_sym(handle, c"gtk_widget_set_visible")?,
                gtk_combo_box_text_new: load_sym(handle, c"gtk_combo_box_text_new")?,
                gtk_combo_box_text_append_text: load_sym(
                    handle,
                    c"gtk_combo_box_text_append_text",
                )?,
                gtk_combo_box_text_remove_all: load_sym(handle, c"gtk_combo_box_text_remove_all"),
                gtk_combo_box_get_active: load_sym(handle, c"gtk_combo_box_get_active")?,
                gtk_combo_box_set_active: load_sym(handle, c"gtk_combo_box_set_active")?,
                gtk_button_set_label: load_sym(handle, c"gtk_button_set_label"),
                gtk_entry_new: load_sym(handle, c"gtk_entry_new")?,
                gtk_entry_set_text: load_sym(handle, c"gtk_entry_set_text")?,
                gtk_entry_get_text: load_sym(handle, c"gtk_entry_get_text")?,
                gtk_spin_button_new_with_range: load_sym(
                    handle,
                    c"gtk_spin_button_new_with_range",
                )?,
                gtk_spin_button_set_value: load_sym(handle, c"gtk_spin_button_set_value")?,
                gtk_spin_button_get_value_as_int: load_sym(
                    handle,
                    c"gtk_spin_button_get_value_as_int",
                )?,
                gtk_check_button_new_with_label: load_sym(
                    handle,
                    c"gtk_check_button_new_with_label",
                )?,
                gtk_toggle_button_set_active: load_sym(handle, c"gtk_toggle_button_set_active")?,
                gtk_toggle_button_get_active: load_sym(handle, c"gtk_toggle_button_get_active")?,
                gtk_button_new_with_label: load_sym(handle, c"gtk_button_new_with_label")?,
                gtk_box_new: load_sym(handle, c"gtk_box_new")?,
                gtk_box_pack_start: load_sym(handle, c"gtk_box_pack_start")?,
                g_signal_connect_data: load_sym(handle, c"g_signal_connect_data")?,
                gtk_widget_show_all: load_sym(handle, c"gtk_widget_show_all")?,
                gtk_widget_destroy: load_sym(handle, c"gtk_widget_destroy")?,
                gtk_main: load_sym(handle, c"gtk_main")?,
                gtk_main_quit: load_sym(handle, c"gtk_main_quit")?,
                gtk_menu_new: load_sym(handle, c"gtk_menu_new")?,
                gtk_menu_item_new_with_label: load_sym(handle, c"gtk_menu_item_new_with_label")?,
                gtk_separator_menu_item_new: load_sym(handle, c"gtk_separator_menu_item_new")?,
                gtk_menu_shell_append: load_sym(handle, c"gtk_menu_shell_append")?,
                gtk_menu_popup_at_pointer: load_sym(handle, c"gtk_menu_popup_at_pointer"),
                gtk_status_icon_new_from_icon_name: load_sym(
                    handle,
                    c"gtk_status_icon_new_from_icon_name",
                ),
                gtk_status_icon_new_from_file: load_sym(handle, c"gtk_status_icon_new_from_file"),
                gtk_status_icon_set_tooltip_text: load_sym(
                    handle,
                    c"gtk_status_icon_set_tooltip_text",
                ),
                gtk_status_icon_set_visible: load_sym(handle, c"gtk_status_icon_set_visible"),
            })
        };

        if loaded.is_none() {
            // SAFETY: `handle` was returned non-null by `dlopen`.
            unsafe {
                let _ = dlclose(handle);
            }
        }
        loaded
    }
}

impl Drop for GtkLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `gtk_main()` has returned before `GtkLib` drops.
            unsafe {
                let _ = dlclose(self.handle);
            }
        }
    }
}

struct AppIndicatorLib {
    handle: *mut c_void,
    new: AppIndicatorNewFn,
    set_icon_theme_path: Option<AppIndicatorSetIconThemePathFn>,
    set_status: AppIndicatorSetStatusFn,
    set_title: AppIndicatorSetTitleFn,
    set_menu: AppIndicatorSetMenuFn,
}

impl AppIndicatorLib {
    fn load() -> Option<Self> {
        let mut handle = core::ptr::null_mut();
        for name in LIBAPPINDICATOR_CANDIDATES {
            // SAFETY: `name` is a static NUL-terminated C string.
            let h = unsafe { dlopen(name.as_ptr(), RTLD_LAZY) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return None;
        }
        // SAFETY: Symbols match libayatana-appindicator3 / libappindicator3 C ABI.
        let loaded = unsafe {
            Some(Self {
                handle,
                new: load_sym(handle, c"app_indicator_new")?,
                set_icon_theme_path: load_sym(handle, c"app_indicator_set_icon_theme_path"),
                set_status: load_sym(handle, c"app_indicator_set_status")?,
                set_title: load_sym(handle, c"app_indicator_set_title")?,
                set_menu: load_sym(handle, c"app_indicator_set_menu")?,
            })
        };
        if loaded.is_none() {
            // SAFETY: `handle` was returned non-null by `dlopen`.
            unsafe {
                let _ = dlclose(handle);
            }
        }
        loaded
    }
}

impl Drop for AppIndicatorLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `gtk_main()` has returned before `AppIndicatorLib` drops.
            unsafe {
                let _ = dlclose(self.handle);
            }
        }
    }
}

/// # Safety
/// Caller must guarantee `T` matches the exact C ABI signature of `symbol`.
unsafe fn load_sym<T: Copy>(handle: *mut c_void, symbol: &CStr) -> Option<T> {
    // SAFETY: `handle` is valid and `symbol` is NUL-terminated.
    let ptr = unsafe { dlsym(handle, symbol.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: POSIX guarantees function pointers convert through `void*`.
    Some(unsafe { core::mem::transmute_copy(&ptr) })
}

struct UiPidGuard;

impl UiPidGuard {
    fn acquire() -> Option<Self> {
        if let Some(pid) = read_pid_file(Path::new(UI_PID_PATH)) {
            // SAFETY: `kill(pid, 0)` tests if an existing Control Window is already open.
            if unsafe { kill(pid, 0) } == 0 {
                return None;
            }
        }
        let mut buf = StackBuf::<16>::new();
        let _ = buf.push_u32(std::process::id());
        let _ = buf.push_byte(b'\n');
        let _ = fs::write(UI_PID_PATH, buf.as_bytes());
        Some(Self)
    }
}

impl Drop for UiPidGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(UI_PID_PATH);
    }
}

fn read_pid_file(path: &Path) -> Option<c_int> {
    let bytes = fs::read(path).ok()?;
    let trimmed = core::str::from_utf8(&bytes).ok()?.trim_ascii();
    let pid_u32 = parse_u32_ascii(trimmed.as_bytes())?;
    let pid = c_int::try_from(pid_u32).ok()?;
    if pid > 1 { Some(pid) } else { None }
}

fn has_linux_display() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Installs the embedded `wallslides.svg` into `~/.local/share/icons/hicolor/scalable/apps/`
/// so Linux trays, taskbars, and `.desktop` entries resolve the custom icon natively.
fn ensure_linux_icon_installed() -> Option<(PathBuf, PathBuf)> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("share"))
        })?;
    let apps_dir = data_home
        .join("icons")
        .join("hicolor")
        .join("scalable")
        .join("apps");
    let icon_path = apps_dir.join("wallslides.svg");
    if !icon_path.exists() {
        let _ = fs::create_dir_all(&apps_dir);
        let _ = fs::write(&icon_path, APP_ICON_SVG);
    }
    if icon_path.exists() {
        Some((apps_dir, icon_path))
    } else {
        None
    }
}

fn path_to_c_buf(path: &Path) -> Option<StackBuf<512>> {
    let s = path.to_str()?;
    let mut buf = StackBuf::<512>::new();
    buf.push_str(s).ok()?;
    buf.push_nul().ok()?;
    Some(buf)
}

struct GtkUiCtx {
    gtk: GtkLib,
    form: FormState,
    window: *mut c_void,
    lbl_mode: *mut c_void,
    lbl_cat_user: *mut c_void,
    lbl_res: *mut c_void,
    lbl_style: *mut c_void,
    lbl_interval: *mut c_void,
    lbl_system: *mut c_void,
    lbl_lang: *mut c_void,
    cb_mode: *mut c_void,
    cb_category: *mut c_void,
    ed_user: *mut c_void,
    cb_res: *mut c_void,
    cb_style: *mut c_void,
    sp_interval: *mut c_void,
    chk_auto: *mut c_void,
    chk_autostart: *mut c_void,
    cb_lang: *mut c_void,
    lbl_status: *mut c_void,
    btn_next: *mut c_void,
    btn_folder: *mut c_void,
    btn_save: *mut c_void,
}

/// Opens the native GTK3 Control Window (~420x340) via `dlopen("libgtk-3.so.0")`.
///
/// Minimizing or closing `[X]` hides to the System Tray (ensuring `--daemon` is running)
/// and exits this short-lived UI process to free 100% of Control Window RAM.
pub fn run_control_window(form: FormState) -> bool {
    let Some(_pid_guard) = UiPidGuard::acquire() else {
        // Control Window is already open.
        return true;
    };
    let Some(gtk) = GtkLib::load() else {
        return false;
    };

    let mut argc: c_int = 0;
    let mut argv: *mut *mut c_char = core::ptr::null_mut();

    // SAFETY: `gtk_init_check` safely returns 0 if no display is reachable.
    let init_ok = unsafe { (gtk.gtk_init_check)(&mut argc, &mut argv) };
    if init_ok == 0 {
        return false;
    }

    let s = ui_strings(form.cfg.lang);

    // SAFETY: All widget pointers are created and owned on the GTK main thread.
    unsafe {
        let window = (gtk.gtk_window_new)(GTK_WINDOW_TOPLEVEL);
        set_window_title_str(&gtk, window, s.title);
        (gtk.gtk_window_set_default_size)(window, 430, 350);
        (gtk.gtk_window_set_resizable)(window, 0);
        (gtk.gtk_container_set_border_width)(window, 14);
        if let (Some(set_icon), Some((_, icon_path))) = (
            gtk.gtk_window_set_icon_from_file,
            ensure_linux_icon_installed(),
        ) && let Some(c_path) = path_to_c_buf(&icon_path)
        {
            let _ = set_icon(
                window,
                c_path.as_bytes().as_ptr().cast::<c_char>(),
                core::ptr::null_mut(),
            );
        }

        let grid = (gtk.gtk_grid_new)();
        (gtk.gtk_grid_set_row_spacing)(grid, 10);
        (gtk.gtk_grid_set_column_spacing)(grid, 12);
        (gtk.gtk_container_add)(window, grid);

        // Row 0: Mode
        let lbl_mode = attach_label_str(&gtk, grid, s.lbl_mode, 0);
        let cb_mode = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_mode, 1);
        for &m in &s.modes {
            append_combo_str(&gtk, cb_mode, m);
        }
        (gtk.gtk_combo_box_set_active)(cb_mode, mode_to_index(form.cfg.mode) as c_int);
        (gtk.gtk_grid_attach)(grid, cb_mode, 1, 0, 2, 1);

        // Row 1: Category / User
        let lbl_cat_user = attach_label_str(&gtk, grid, s.lbl_cat_user, 1);
        let cb_category = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_category, 1);
        for &cat in &CATEGORIES {
            append_combo_str(&gtk, cb_category, cat);
        }
        (gtk.gtk_combo_box_set_active)(
            cb_category,
            category_to_index(form.cfg.category.as_str()) as c_int,
        );
        (gtk.gtk_grid_attach)(grid, cb_category, 1, 1, 2, 1);

        let ed_user = (gtk.gtk_entry_new)();
        (gtk.gtk_widget_set_hexpand)(ed_user, 1);
        set_entry_str(&gtk, ed_user, form.cfg.username.as_str());
        (gtk.gtk_grid_attach)(grid, ed_user, 1, 1, 2, 1);

        // Row 2: Resolution
        let lbl_res = attach_label_str(&gtk, grid, s.lbl_resolution, 2);
        let cb_res = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_res, 1);
        let mut auto_lbl = StackBuf::<48>::new();
        format_auto_resolution_label(form.cfg.lang, form.detected_res.as_str(), &mut auto_lbl);
        append_combo_str(&gtk, cb_res, auto_lbl.as_str());
        for &preset in &RESOLUTION_PRESETS[1..] {
            append_combo_str(&gtk, cb_res, preset);
        }
        (gtk.gtk_combo_box_set_active)(
            cb_res,
            resolution_to_index(form.cfg.resolution.as_str()) as c_int,
        );
        (gtk.gtk_grid_attach)(grid, cb_res, 1, 2, 2, 1);

        // Row 3: Display Style
        let lbl_style = attach_label_str(&gtk, grid, s.lbl_style, 3);
        let cb_style = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_style, 1);
        for &st in &s.styles {
            append_combo_str(&gtk, cb_style, st);
        }
        (gtk.gtk_combo_box_set_active)(cb_style, style_to_index(form.cfg.style) as c_int);
        (gtk.gtk_grid_attach)(grid, cb_style, 1, 3, 2, 1);

        // Row 4: Interval + Auto
        let lbl_interval = attach_label_str(&gtk, grid, s.lbl_interval, 4);
        let sp_interval = (gtk.gtk_spin_button_new_with_range)(
            f64::from(MIN_INTERVAL_MINUTES),
            f64::from(MAX_INTERVAL_MINUTES),
            1.0,
        );
        (gtk.gtk_spin_button_set_value)(sp_interval, f64::from(form.cfg.interval_minutes));
        (gtk.gtk_grid_attach)(grid, sp_interval, 1, 4, 1, 1);

        let chk_auto = new_check_button_str(&gtk, s.chk_auto);
        (gtk.gtk_toggle_button_set_active)(chk_auto, i32::from(form.cfg.auto_change));
        (gtk.gtk_grid_attach)(grid, chk_auto, 2, 4, 1, 1);

        // Row 5: System Autostart
        let lbl_system = attach_label_str(&gtk, grid, s.lbl_system, 5);
        let chk_autostart = new_check_button_str(&gtk, s.chk_autostart);
        (gtk.gtk_toggle_button_set_active)(chk_autostart, i32::from(form.cfg.autostart));
        (gtk.gtk_grid_attach)(grid, chk_autostart, 1, 5, 2, 1);

        // Row 6: Language
        let lbl_lang = attach_label_str(&gtk, grid, s.lbl_lang, 6);
        let cb_lang = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_lang, 1);
        for &lang_name in &LANG_LABELS {
            append_combo_str(&gtk, cb_lang, lang_name);
        }
        (gtk.gtk_combo_box_set_active)(cb_lang, lang_to_index(form.cfg.lang) as c_int);
        (gtk.gtk_grid_attach)(grid, cb_lang, 1, 6, 2, 1);

        // Row 7: Status
        let mut status_c = StackBuf::<280>::new();
        let _ = status_c.push_str(s.status_prefix);
        let _ = status_c.push_str(form.status.as_str());
        let _ = status_c.push_nul();
        let lbl_status = (gtk.gtk_label_new)(status_c.as_bytes().as_ptr().cast::<c_char>());
        (gtk.gtk_widget_set_halign)(lbl_status, GTK_ALIGN_START);
        (gtk.gtk_grid_attach)(grid, lbl_status, 0, 7, 3, 1);

        // Row 8: Buttons
        let btn_box = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 8);
        let btn_next = new_button_str(&gtk, s.btn_next);
        let btn_folder = new_button_str(&gtk, s.btn_folder);
        let btn_save = new_button_str(&gtk, s.btn_save);
        (gtk.gtk_box_pack_start)(btn_box, btn_next, 1, 1, 0);
        (gtk.gtk_box_pack_start)(btn_box, btn_folder, 1, 1, 0);
        (gtk.gtk_box_pack_start)(btn_box, btn_save, 1, 1, 0);
        (gtk.gtk_grid_attach)(grid, btn_box, 0, 8, 3, 1);

        let mut ctx = Box::new(GtkUiCtx {
            gtk,
            form,
            window,
            lbl_mode,
            lbl_cat_user,
            lbl_res,
            lbl_style,
            lbl_interval,
            lbl_system,
            lbl_lang,
            cb_mode,
            cb_category,
            ed_user,
            cb_res,
            cb_style,
            sp_interval,
            chk_auto,
            chk_autostart,
            cb_lang,
            lbl_status,
            btn_next,
            btn_folder,
            btn_save,
        });

        let ctx_ptr = (&mut *ctx as *mut GtkUiCtx).cast::<c_void>();
        connect_signal(
            &ctx.gtk,
            window,
            c"delete-event",
            on_delete_event as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            window,
            c"window-state-event",
            on_window_state_event as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            window,
            c"destroy",
            on_destroy as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            cb_mode,
            c"changed",
            on_mode_changed as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            cb_lang,
            c"changed",
            on_lang_changed as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            btn_next,
            c"clicked",
            on_next_clicked as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            btn_folder,
            c"clicked",
            on_folder_clicked as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            btn_save,
            c"clicked",
            on_save_clicked as *const c_void,
            ctx_ptr,
        );

        (ctx.gtk.gtk_widget_show_all)(window);
        sync_secondary_gtk(&ctx);
        (ctx.gtk.gtk_main)();
    }

    true
}

struct LinuxTrayCtx {
    gtk: GtkLib,
    _indicator_lib: Option<AppIndicatorLib>,
    menu: *mut c_void,
}

/// Spawns the Linux System Tray thread for `--daemon` when a graphical display is present.
///
/// Uses `libayatana-appindicator3.so.1` / `libappindicator3.so.1` (Wayland/GNOME/KDE/XFCE)
/// with fallback to `GtkStatusIcon` (`libgtk-3.so.0`), and silently skips on headless sessions.
pub fn spawn_linux_tray_thread(lang: Language) {
    if !has_linux_display() {
        return;
    }
    let _ = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || run_linux_tray_loop(lang));
}

fn run_linux_tray_loop(lang: Language) {
    let Some(gtk) = GtkLib::load() else {
        return;
    };

    let mut argc: c_int = 0;
    let mut argv: *mut *mut c_char = core::ptr::null_mut();
    // SAFETY: `gtk_init_check` returns 0 without aborting if display is unavailable.
    if unsafe { (gtk.gtk_init_check)(&mut argc, &mut argv) } == 0 {
        return;
    }

    let s = ui_strings(lang);

    // SAFETY: Menu and tray widgets live on this dedicated GTK tray thread.
    unsafe {
        let menu = (gtk.gtk_menu_new)();
        let item_next = new_menu_item_str(&gtk, s.tray_next);
        let item_settings = new_menu_item_str(&gtk, s.tray_settings);
        let item_sep = (gtk.gtk_separator_menu_item_new)();
        let item_exit = new_menu_item_str(&gtk, s.tray_exit);

        (gtk.gtk_menu_shell_append)(menu, item_next);
        (gtk.gtk_menu_shell_append)(menu, item_settings);
        (gtk.gtk_menu_shell_append)(menu, item_sep);
        (gtk.gtk_menu_shell_append)(menu, item_exit);
        (gtk.gtk_widget_show_all)(menu);

        let installed_icon = ensure_linux_icon_installed();
        let indicator_lib = AppIndicatorLib::load();
        let mut tray_attached = false;

        if let Some(ref ind) = indicator_lib {
            let icon_name = if installed_icon.is_some() {
                c"wallslides"
            } else {
                c"preferences-desktop-wallpaper"
            };
            let obj = (ind.new)(
                c"wallslides".as_ptr(),
                icon_name.as_ptr(),
                APP_INDICATOR_CATEGORY_APPLICATION_STATUS,
            );
            if !obj.is_null() {
                if let (Some(set_theme_path), Some((apps_dir, _))) =
                    (ind.set_icon_theme_path, &installed_icon)
                    && let Some(c_dir) = path_to_c_buf(apps_dir)
                {
                    set_theme_path(obj, c_dir.as_bytes().as_ptr().cast::<c_char>());
                }
                (ind.set_title)(obj, c"WallSlides".as_ptr());
                (ind.set_menu)(obj, menu);
                (ind.set_status)(obj, APP_INDICATOR_STATUS_ACTIVE);
                tray_attached = true;
            }
        }

        let mut ctx = Box::new(LinuxTrayCtx {
            gtk,
            _indicator_lib: indicator_lib,
            menu,
        });
        let ctx_ptr = (&mut *ctx as *mut LinuxTrayCtx).cast::<c_void>();

        if !tray_attached {
            if let (Some(set_tip), Some(set_vis)) = (
                ctx.gtk.gtk_status_icon_set_tooltip_text,
                ctx.gtk.gtk_status_icon_set_visible,
            ) {
                let mut status_icon = core::ptr::null_mut();
                if let (Some(from_file), Some((_, icon_path))) =
                    (ctx.gtk.gtk_status_icon_new_from_file, &installed_icon)
                    && let Some(c_path) = path_to_c_buf(icon_path)
                {
                    status_icon = from_file(c_path.as_bytes().as_ptr().cast::<c_char>());
                }
                if status_icon.is_null()
                    && let Some(from_name) = ctx.gtk.gtk_status_icon_new_from_icon_name
                {
                    status_icon = from_name(c"preferences-desktop-wallpaper".as_ptr());
                }
                if !status_icon.is_null() {
                    set_tip(status_icon, c"WallSlides".as_ptr());
                    set_vis(status_icon, 1);
                    connect_signal(
                        &ctx.gtk,
                        status_icon,
                        c"activate",
                        on_tray_settings as *const c_void,
                        ctx_ptr,
                    );
                    connect_signal(
                        &ctx.gtk,
                        status_icon,
                        c"popup-menu",
                        on_tray_popup as *const c_void,
                        ctx_ptr,
                    );
                    tray_attached = true;
                }
            }
        }

        if !tray_attached {
            return;
        }

        connect_signal(
            &ctx.gtk,
            item_next,
            c"activate",
            on_tray_next as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            item_settings,
            c"activate",
            on_tray_settings as *const c_void,
            ctx_ptr,
        );
        connect_signal(
            &ctx.gtk,
            item_exit,
            c"activate",
            on_tray_exit as *const c_void,
            ctx_ptr,
        );

        (ctx.gtk.gtk_main)();
    }
}

unsafe fn attach_label_str(gtk: &GtkLib, grid: *mut c_void, text: &str, row: c_int) -> *mut c_void {
    let cbuf = str_to_c_buf(text);
    let lbl = unsafe { (gtk.gtk_label_new)(cbuf.as_bytes().as_ptr().cast::<c_char>()) };
    unsafe {
        (gtk.gtk_widget_set_halign)(lbl, GTK_ALIGN_START);
        (gtk.gtk_grid_attach)(grid, lbl, 0, row, 1, 1);
    }
    lbl
}

fn str_to_c_buf(text: &str) -> StackBuf<96> {
    let mut cbuf = StackBuf::<96>::new();
    let max = text.len().min(95);
    let _ = cbuf.push_bytes(&text.as_bytes()[..max]);
    let _ = cbuf.push_nul();
    cbuf
}

unsafe fn set_window_title_str(gtk: &GtkLib, window: *mut c_void, text: &str) {
    let cbuf = str_to_c_buf(text);
    unsafe {
        (gtk.gtk_window_set_title)(window, cbuf.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe fn set_label_str(gtk: &GtkLib, label: *mut c_void, text: &str) {
    let cbuf = str_to_c_buf(text);
    unsafe {
        (gtk.gtk_label_set_text)(label, cbuf.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe fn set_button_label_str(gtk: &GtkLib, btn: *mut c_void, text: &str) {
    if let Some(f) = gtk.gtk_button_set_label {
        let cbuf = str_to_c_buf(text);
        unsafe {
            f(btn, cbuf.as_bytes().as_ptr().cast::<c_char>());
        }
    }
}

unsafe fn new_check_button_str(gtk: &GtkLib, text: &str) -> *mut c_void {
    let cbuf = str_to_c_buf(text);
    unsafe { (gtk.gtk_check_button_new_with_label)(cbuf.as_bytes().as_ptr().cast::<c_char>()) }
}

unsafe fn new_button_str(gtk: &GtkLib, text: &str) -> *mut c_void {
    let cbuf = str_to_c_buf(text);
    unsafe { (gtk.gtk_button_new_with_label)(cbuf.as_bytes().as_ptr().cast::<c_char>()) }
}

unsafe fn new_menu_item_str(gtk: &GtkLib, text: &str) -> *mut c_void {
    let cbuf = str_to_c_buf(text);
    unsafe { (gtk.gtk_menu_item_new_with_label)(cbuf.as_bytes().as_ptr().cast::<c_char>()) }
}

unsafe fn append_combo_str(gtk: &GtkLib, combo: *mut c_void, text: &str) {
    let mut cbuf = StackBuf::<64>::new();
    let max = text.len().min(63);
    let _ = cbuf.push_bytes(&text.as_bytes()[..max]);
    let _ = cbuf.push_nul();
    unsafe {
        (gtk.gtk_combo_box_text_append_text)(combo, cbuf.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe fn set_entry_str(gtk: &GtkLib, entry: *mut c_void, text: &str) {
    let mut cbuf = StackBuf::<65>::new();
    let max = text.len().min(64);
    let _ = cbuf.push_bytes(&text.as_bytes()[..max]);
    let _ = cbuf.push_nul();
    unsafe {
        (gtk.gtk_entry_set_text)(entry, cbuf.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe fn connect_signal(
    gtk: &GtkLib,
    instance: *mut c_void,
    signal: &CStr,
    handler: *const c_void,
    user_data: *mut c_void,
) {
    unsafe {
        let _ = (gtk.g_signal_connect_data)(
            instance,
            signal.as_ptr(),
            handler,
            user_data,
            core::ptr::null(),
            0,
        );
    }
}

fn sync_secondary_gtk(ctx: &GtkUiCtx) {
    // SAFETY: Widgets belong to the active GTK main thread window.
    unsafe {
        match secondary_field_kind(ctx.form.cfg.mode) {
            SecondaryFieldKind::Category => {
                (ctx.gtk.gtk_widget_set_visible)(ctx.cb_category, 1);
                (ctx.gtk.gtk_widget_set_sensitive)(ctx.cb_category, 1);
                (ctx.gtk.gtk_widget_set_visible)(ctx.ed_user, 0);
            }
            SecondaryFieldKind::Username => {
                (ctx.gtk.gtk_widget_set_visible)(ctx.cb_category, 0);
                (ctx.gtk.gtk_widget_set_visible)(ctx.ed_user, 1);
                (ctx.gtk.gtk_widget_set_sensitive)(ctx.ed_user, 1);
            }
            SecondaryFieldKind::Disabled => {
                (ctx.gtk.gtk_widget_set_visible)(ctx.cb_category, 1);
                (ctx.gtk.gtk_widget_set_sensitive)(ctx.cb_category, 0);
                (ctx.gtk.gtk_widget_set_visible)(ctx.ed_user, 0);
            }
        }
    }
}

fn read_gtk_controls(ctx: &mut GtkUiCtx) {
    // SAFETY: Widgets belong to the active GTK window on the main thread.
    unsafe {
        let mode_idx = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_mode).max(0) as usize;
        ctx.form.cfg.mode = index_to_mode(mode_idx);

        let cat_idx = ((ctx.gtk.gtk_combo_box_get_active)(ctx.cb_category).max(0) as usize)
            .min(CATEGORIES.len() - 1);
        ctx.form.cfg.category.clear();
        let _ = ctx.form.cfg.category.push_str(CATEGORIES[cat_idx]);

        let user_ptr = (ctx.gtk.gtk_entry_get_text)(ctx.ed_user);
        ctx.form.cfg.username.clear();
        if !user_ptr.is_null() {
            let bytes = CStr::from_ptr(user_ptr).to_bytes();
            let max = bytes.len().min(64);
            let _ = ctx.form.cfg.username.push_bytes(&bytes[..max]);
        }

        let res_idx = ((ctx.gtk.gtk_combo_box_get_active)(ctx.cb_res).max(0) as usize)
            .min(RESOLUTION_PRESETS.len() - 1);
        ctx.form.cfg.resolution.clear();
        let _ = ctx.form.cfg.resolution.push_str(RESOLUTION_PRESETS[res_idx]);

        let style_idx = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_style).max(0) as usize;
        ctx.form.cfg.style = index_to_style(style_idx);

        let mins = (ctx.gtk.gtk_spin_button_get_value_as_int)(ctx.sp_interval).max(1) as u32;
        ctx.form.set_interval(mins);

        ctx.form.cfg.auto_change = (ctx.gtk.gtk_toggle_button_get_active)(ctx.chk_auto) != 0;
        ctx.form.cfg.autostart = (ctx.gtk.gtk_toggle_button_get_active)(ctx.chk_autostart) != 0;
        let lang_idx = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_lang).max(0) as usize;
        ctx.form.cfg.lang = index_to_lang(lang_idx);
    }
}

unsafe fn apply_language_gtk(ctx: &GtkUiCtx) {
    let s = ui_strings(ctx.form.cfg.lang);
    unsafe {
        set_window_title_str(&ctx.gtk, ctx.window, s.title);
        set_label_str(&ctx.gtk, ctx.lbl_mode, s.lbl_mode);
        set_label_str(&ctx.gtk, ctx.lbl_cat_user, s.lbl_cat_user);
        set_label_str(&ctx.gtk, ctx.lbl_res, s.lbl_resolution);
        set_label_str(&ctx.gtk, ctx.lbl_style, s.lbl_style);
        set_label_str(&ctx.gtk, ctx.lbl_interval, s.lbl_interval);
        set_label_str(&ctx.gtk, ctx.lbl_system, s.lbl_system);
        set_label_str(&ctx.gtk, ctx.lbl_lang, s.lbl_lang);
        set_button_label_str(&ctx.gtk, ctx.chk_auto, s.chk_auto);
        set_button_label_str(&ctx.gtk, ctx.chk_autostart, s.chk_autostart);
        set_button_label_str(&ctx.gtk, ctx.btn_next, s.btn_next);
        set_button_label_str(&ctx.gtk, ctx.btn_folder, s.btn_folder);
        set_button_label_str(&ctx.gtk, ctx.btn_save, s.btn_save);

        if let Some(remove_all) = ctx.gtk.gtk_combo_box_text_remove_all {
            let mode_sel = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_mode).max(0);
            remove_all(ctx.cb_mode);
            for &m in &s.modes {
                append_combo_str(&ctx.gtk, ctx.cb_mode, m);
            }
            (ctx.gtk.gtk_combo_box_set_active)(ctx.cb_mode, mode_sel);

            let res_sel = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_res).max(0);
            remove_all(ctx.cb_res);
            let mut auto_lbl = StackBuf::<48>::new();
            format_auto_resolution_label(
                ctx.form.cfg.lang,
                ctx.form.detected_res.as_str(),
                &mut auto_lbl,
            );
            append_combo_str(&ctx.gtk, ctx.cb_res, auto_lbl.as_str());
            for &preset in &RESOLUTION_PRESETS[1..] {
                append_combo_str(&ctx.gtk, ctx.cb_res, preset);
            }
            (ctx.gtk.gtk_combo_box_set_active)(ctx.cb_res, res_sel);

            let style_sel = (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_style).max(0);
            remove_all(ctx.cb_style);
            for &st in &s.styles {
                append_combo_str(&ctx.gtk, ctx.cb_style, st);
            }
            (ctx.gtk.gtk_combo_box_set_active)(ctx.cb_style, style_sel);
        }

        let mut line = StackBuf::<280>::new();
        let _ = line.push_str(s.status_prefix);
        let _ = line.push_str(ctx.form.status.as_str());
        let _ = line.push_nul();
        (ctx.gtk.gtk_label_set_text)(ctx.lbl_status, line.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe extern "C" fn on_lang_changed(_widget: *mut c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &mut *user_data.cast::<GtkUiCtx>() };
    let prev_ready = ui_strings(ctx.form.cfg.lang).status_ready;
    let idx = unsafe { (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_lang).max(0) as usize };
    ctx.form.cfg.lang = index_to_lang(idx);
    if ctx.form.status.as_str() == prev_ready {
        ctx.form.status.clear();
        let _ = ctx
            .form
            .status
            .push_str(ui_strings(ctx.form.cfg.lang).status_ready);
    }
    unsafe {
        apply_language_gtk(ctx);
    }
}

unsafe extern "C" fn on_delete_event(
    _widget: *mut c_void,
    _event: *mut c_void,
    _user_data: *mut c_void,
) -> c_int {
    // Closing [X] ensures daemon + System Tray stay active, then allows window destroy.
    ensure_daemon_running();
    0
}

unsafe extern "C" fn on_window_state_event(
    _widget: *mut c_void,
    event: *const GdkEventWindowState,
    user_data: *mut c_void,
) -> c_int {
    if event.is_null() || user_data.is_null() {
        return 0;
    }
    // SAFETY: GTK passes a valid `GdkEventWindowState` pointer for `window-state-event`.
    let state = unsafe { (*event).new_window_state };
    if (state & GDK_WINDOW_STATE_ICONIFIED) != 0 {
        // Minimizing hides the Control Window to the System Tray and releases GUI RAM.
        ensure_daemon_running();
        let ctx = unsafe { &*user_data.cast::<GtkUiCtx>() };
        unsafe {
            (ctx.gtk.gtk_widget_destroy)(ctx.window);
        }
    }
    0
}

unsafe extern "C" fn on_destroy(_widget: *mut c_void, user_data: *mut c_void) {
    if !user_data.is_null() {
        let ctx = unsafe { &*user_data.cast::<GtkUiCtx>() };
        unsafe {
            (ctx.gtk.gtk_main_quit)();
        }
    }
}

unsafe extern "C" fn on_mode_changed(_widget: *mut c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &mut *user_data.cast::<GtkUiCtx>() };
    let idx = unsafe { (ctx.gtk.gtk_combo_box_get_active)(ctx.cb_mode).max(0) as usize };
    ctx.form.cfg.mode = index_to_mode(idx);
    sync_secondary_gtk(ctx);
}

unsafe extern "C" fn on_next_clicked(_widget: *mut c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &mut *user_data.cast::<GtkUiCtx>() };
    read_gtk_controls(ctx);
    ctx.form.action_next_now();

    let mut line = StackBuf::<280>::new();
    let _ = line.push_str(ui_strings(ctx.form.cfg.lang).status_prefix);
    let _ = line.push_str(ctx.form.status.as_str());
    let _ = line.push_nul();
    unsafe {
        (ctx.gtk.gtk_label_set_text)(ctx.lbl_status, line.as_bytes().as_ptr().cast::<c_char>());
    }
}

unsafe extern "C" fn on_folder_clicked(_widget: *mut c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &*user_data.cast::<GtkUiCtx>() };
    ctx.form.action_open_folder();
}

unsafe extern "C" fn on_save_clicked(_widget: *mut c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &mut *user_data.cast::<GtkUiCtx>() };
    read_gtk_controls(ctx);
    let _ = ctx.form.action_save_and_hide();
    unsafe {
        (ctx.gtk.gtk_widget_destroy)(ctx.window);
    }
}

unsafe extern "C" fn on_tray_next(_widget: *mut c_void, _user_data: *mut c_void) {
    let _ = signal_next();
}

unsafe extern "C" fn on_tray_settings(_widget: *mut c_void, _user_data: *mut c_void) {
    spawn_self_ui();
}

unsafe extern "C" fn on_tray_popup(
    _icon: *mut c_void,
    _button: c_uint,
    _activate_time: c_uint,
    user_data: *mut c_void,
) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &*user_data.cast::<LinuxTrayCtx>() };
    if let Some(popup) = ctx.gtk.gtk_menu_popup_at_pointer {
        unsafe {
            popup(ctx.menu, core::ptr::null());
        }
    }
}

unsafe extern "C" fn on_tray_exit(_widget: *mut c_void, user_data: *mut c_void) {
    if let Some(ui_pid) = read_pid_file(Path::new(UI_PID_PATH)) {
        // SAFETY: Terminates any open Control Window cleanly on Tray -> Exit.
        unsafe {
            let _ = kill(ui_pid, SIGTERM);
        }
    }
    let _ = signal_quit();
    if !user_data.is_null() {
        let ctx = unsafe { &*user_data.cast::<LinuxTrayCtx>() };
        unsafe {
            (ctx.gtk.gtk_main_quit)();
        }
    }
}
