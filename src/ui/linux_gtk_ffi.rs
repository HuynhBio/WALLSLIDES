//! Linux Control Window (~420x340) via dynamic `dlopen("libgtk-3.so.0")` FFI (zero external crates).
//!
//! Loaded ONLY when `--ui` (or default interactive mode) runs — never loaded in `--daemon` mode.

use core::ffi::{CStr, c_char, c_double, c_int, c_uint, c_void};

use crate::buf::StackBuf;
use crate::config::{MAX_INTERVAL_MINUTES, MIN_INTERVAL_MINUTES};
use crate::rss::CATEGORIES;
use crate::ui::{
    FormState, MODE_LABELS, RESOLUTION_PRESETS, STYLE_LABELS, SecondaryFieldKind,
    category_to_index, format_auto_resolution_label, index_to_mode, index_to_style, mode_to_index,
    resolution_to_index, secondary_field_kind, style_to_index,
};

const RTLD_LAZY: c_int = 1;
const GTK_WINDOW_TOPLEVEL: c_int = 0;
const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ALIGN_START: c_int = 1;

const LIBGTK_CANDIDATES: [&CStr; 2] = [c"libgtk-3.so.0", c"libgtk-3.so"];

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type GtkInitFn = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char);
type GtkWindowNewFn = unsafe extern "C" fn(c_int) -> *mut c_void;
type GtkWindowSetTitleFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type GtkWindowSetDefaultSizeFn = unsafe extern "C" fn(*mut c_void, c_int, c_int);
type GtkWindowSetResizableFn = unsafe extern "C" fn(*mut c_void, c_int);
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
type GtkComboBoxGetActiveFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type GtkComboBoxSetActiveFn = unsafe extern "C" fn(*mut c_void, c_int);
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

struct GtkLib {
    handle: *mut c_void,
    gtk_init: GtkInitFn,
    gtk_window_new: GtkWindowNewFn,
    gtk_window_set_title: GtkWindowSetTitleFn,
    gtk_window_set_default_size: GtkWindowSetDefaultSizeFn,
    gtk_window_set_resizable: GtkWindowSetResizableFn,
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
    gtk_combo_box_get_active: GtkComboBoxGetActiveFn,
    gtk_combo_box_set_active: GtkComboBoxSetActiveFn,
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
                gtk_init: load_sym(handle, c"gtk_init")?,
                gtk_window_new: load_sym(handle, c"gtk_window_new")?,
                gtk_window_set_title: load_sym(handle, c"gtk_window_set_title")?,
                gtk_window_set_default_size: load_sym(handle, c"gtk_window_set_default_size")?,
                gtk_window_set_resizable: load_sym(handle, c"gtk_window_set_resizable")?,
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
                gtk_combo_box_get_active: load_sym(handle, c"gtk_combo_box_get_active")?,
                gtk_combo_box_set_active: load_sym(handle, c"gtk_combo_box_set_active")?,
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

struct GtkUiCtx {
    gtk: GtkLib,
    form: FormState,
    window: *mut c_void,
    cb_mode: *mut c_void,
    cb_category: *mut c_void,
    ed_user: *mut c_void,
    cb_res: *mut c_void,
    cb_style: *mut c_void,
    sp_interval: *mut c_void,
    chk_auto: *mut c_void,
    chk_autostart: *mut c_void,
    lbl_status: *mut c_void,
}

/// Opens the native GTK3 Control Window (~420x340) via `dlopen("libgtk-3.so.0")`.
pub fn run_control_window(form: FormState) -> bool {
    let Some(gtk) = GtkLib::load() else {
        return false;
    };

    let mut argc: c_int = 0;
    let mut argv: *mut *mut c_char = core::ptr::null_mut();

    // SAFETY: `gtk_init` accepts `&mut 0, &mut null`.
    unsafe {
        (gtk.gtk_init)(&mut argc, &mut argv);
    }

    // SAFETY: All widget pointers are created and owned on the GTK main thread.
    unsafe {
        let window = (gtk.gtk_window_new)(GTK_WINDOW_TOPLEVEL);
        (gtk.gtk_window_set_title)(window, c"WallSlides Control".as_ptr());
        (gtk.gtk_window_set_default_size)(window, 420, 320);
        (gtk.gtk_window_set_resizable)(window, 0);
        (gtk.gtk_container_set_border_width)(window, 14);

        let grid = (gtk.gtk_grid_new)();
        (gtk.gtk_grid_set_row_spacing)(grid, 10);
        (gtk.gtk_grid_set_column_spacing)(grid, 12);
        (gtk.gtk_container_add)(window, grid);

        // Row 0: Mode
        attach_label(&gtk, grid, c"Mode:", 0);
        let cb_mode = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_mode, 1);
        for &m in &MODE_LABELS {
            append_combo_str(&gtk, cb_mode, m);
        }
        (gtk.gtk_combo_box_set_active)(cb_mode, mode_to_index(form.cfg.mode) as c_int);
        (gtk.gtk_grid_attach)(grid, cb_mode, 1, 0, 2, 1);

        // Row 1: Category / User
        attach_label(&gtk, grid, c"Category / User:", 1);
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
        attach_label(&gtk, grid, c"Resolution:", 2);
        let cb_res = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_res, 1);
        let mut auto_lbl = StackBuf::<48>::new();
        format_auto_resolution_label(form.detected_res.as_str(), &mut auto_lbl);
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
        attach_label(&gtk, grid, c"Display Style:", 3);
        let cb_style = (gtk.gtk_combo_box_text_new)();
        (gtk.gtk_widget_set_hexpand)(cb_style, 1);
        for &st in &STYLE_LABELS {
            append_combo_str(&gtk, cb_style, st);
        }
        (gtk.gtk_combo_box_set_active)(cb_style, style_to_index(form.cfg.style) as c_int);
        (gtk.gtk_grid_attach)(grid, cb_style, 1, 3, 2, 1);

        // Row 4: Interval + Auto
        attach_label(&gtk, grid, c"Interval (min):", 4);
        let sp_interval = (gtk.gtk_spin_button_new_with_range)(
            f64::from(MIN_INTERVAL_MINUTES),
            f64::from(MAX_INTERVAL_MINUTES),
            1.0,
        );
        (gtk.gtk_spin_button_set_value)(sp_interval, f64::from(form.cfg.interval_minutes));
        (gtk.gtk_grid_attach)(grid, sp_interval, 1, 4, 1, 1);

        let chk_auto = (gtk.gtk_check_button_new_with_label)(c"Auto change".as_ptr());
        (gtk.gtk_toggle_button_set_active)(chk_auto, i32::from(form.cfg.auto_change));
        (gtk.gtk_grid_attach)(grid, chk_auto, 2, 4, 1, 1);

        // Row 5: System Autostart
        attach_label(&gtk, grid, c"System:", 5);
        let chk_autostart = (gtk.gtk_check_button_new_with_label)(c"Start with OS".as_ptr());
        (gtk.gtk_toggle_button_set_active)(chk_autostart, i32::from(form.cfg.autostart));
        (gtk.gtk_grid_attach)(grid, chk_autostart, 1, 5, 2, 1);

        // Row 6: Status
        let mut status_c = StackBuf::<280>::new();
        let _ = status_c.push_str("Status: ");
        let _ = status_c.push_str(form.status.as_str());
        let _ = status_c.push_nul();
        let lbl_status = (gtk.gtk_label_new)(status_c.as_bytes().as_ptr().cast::<c_char>());
        (gtk.gtk_widget_set_halign)(lbl_status, GTK_ALIGN_START);
        (gtk.gtk_grid_attach)(grid, lbl_status, 0, 6, 3, 1);

        // Row 7: Buttons
        let btn_box = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 8);
        let btn_next = (gtk.gtk_button_new_with_label)(c"Next Now".as_ptr());
        let btn_folder = (gtk.gtk_button_new_with_label)(c"Open Folder".as_ptr());
        let btn_save = (gtk.gtk_button_new_with_label)(c"Save & Hide".as_ptr());
        (gtk.gtk_box_pack_start)(btn_box, btn_next, 1, 1, 0);
        (gtk.gtk_box_pack_start)(btn_box, btn_folder, 1, 1, 0);
        (gtk.gtk_box_pack_start)(btn_box, btn_save, 1, 1, 0);
        (gtk.gtk_grid_attach)(grid, btn_box, 0, 7, 3, 1);

        let mut ctx = Box::new(GtkUiCtx {
            gtk,
            form,
            window,
            cb_mode,
            cb_category,
            ed_user,
            cb_res,
            cb_style,
            sp_interval,
            chk_auto,
            chk_autostart,
            lbl_status,
        });

        let ctx_ptr = (&mut *ctx as *mut GtkUiCtx).cast::<c_void>();
        connect_signal(&ctx.gtk, window, c"destroy", on_destroy as *const c_void, ctx_ptr);
        connect_signal(
            &ctx.gtk,
            cb_mode,
            c"changed",
            on_mode_changed as *const c_void,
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

unsafe fn attach_label(gtk: &GtkLib, grid: *mut c_void, text: &CStr, row: c_int) {
    let lbl = unsafe { (gtk.gtk_label_new)(text.as_ptr()) };
    unsafe {
        (gtk.gtk_widget_set_halign)(lbl, GTK_ALIGN_START);
        (gtk.gtk_grid_attach)(grid, lbl, 0, row, 1, 1);
    }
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
    }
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
    let _ = line.push_str("Status: ");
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

