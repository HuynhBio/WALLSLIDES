//! Pure Win32 API Control Window (~420x340, Dark Mode title bar) and System Tray (`Shell_NotifyIconW`).

use core::ffi::c_void;

use crate::buf::{StackBuf, parse_u32_ascii};
use crate::config::Language;
use crate::ipc::IpcEvent;
use crate::rss::CATEGORIES;
use crate::ui::{
    FormState, LANG_LABELS, RESOLUTION_PRESETS, SecondaryFieldKind, category_to_index,
    encode_utf16_nul, ensure_daemon_running, format_auto_resolution_label, index_to_lang,
    index_to_mode, index_to_style, lang_to_index, mode_to_index, resolution_to_index,
    secondary_field_kind, spawn_self_ui, style_to_index, ui_strings,
};

type Hwnd = *mut c_void;
type Hinstance = *mut c_void;
type Hicon = *mut c_void;
type Hcursor = *mut c_void;
type Hbrush = *mut c_void;
type Hmenu = *mut c_void;
type Hgdiobj = *mut c_void;
type Lpcwstr = *const u16;
type Dword = u32;
type Bool = i32;
type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const CW_USEDEFAULT: i32 = -2_147_483_648;
const COLOR_BTNFACE: isize = 15;
const DEFAULT_GUI_FONT: i32 = 17;

const WS_OVERLAPPED: u32 = 0x0000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;

const CBS_DROPDOWNLIST: u32 = 0x0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_NUMBER: u32 = 0x2000;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const SS_LEFT: u32 = 0x0000;
const SS_ENDELLIPSIS: u32 = 0x4000;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;

const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_SETFONT: u32 = 0x0030;
const WM_COMMAND: u32 = 0x0111;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_USER: u32 = 0x0400;
const WM_TRAYICON: u32 = WM_USER + 1;
const WM_APP_FORCE_CLOSE: u32 = WM_USER + 2;

const SC_MINIMIZE: usize = 0xF020;

const CB_ADDSTRING: u32 = 0x0143;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014E;
const CBN_SELCHANGE: u16 = 1;

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BST_UNCHECKED: usize = 0;
const BST_CHECKED: usize = 1;

const GWLP_USERDATA: i32 = -21;

const IDI_APPLICATION: Lpcwstr = 32_512usize as Lpcwstr;
const IDC_ARROW: Lpcwstr = 32_512usize as Lpcwstr;
const IDI_WALLSLIDES: Lpcwstr = 1usize as Lpcwstr;
const IMAGE_ICON: u32 = 1;
const LR_DEFAULTCOLOR: u32 = 0x0000;
const LR_SHARED: u32 = 0x8000;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;

const NIM_ADD: Dword = 0x0000_0000;
const NIM_DELETE: Dword = 0x0000_0002;
const NIF_MESSAGE: Dword = 0x0000_0001;
const NIF_ICON: Dword = 0x0000_0002;
const NIF_TIP: Dword = 0x0000_0004;

const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;
const TPM_RIGHTALIGN: u32 = 0x0008;
const TPM_BOTTOMALIGN: u32 = 0x0020;

const PM_REMOVE: u32 = 0x0001;
const QS_ALLINPUT: Dword = 0x04FF;
const INFINITE: Dword = 0xFFFF_FFFF;
const WAIT_OBJECT_0: Dword = 0;
const WAIT_TIMEOUT: Dword = 0x0000_0102;

// Control IDs for the Control Window.
const ID_MODE_COMBO: usize = 101;
const ID_CATEGORY_COMBO: usize = 102;
const ID_USER_EDIT: usize = 103;
const ID_RES_COMBO: usize = 104;
const ID_STYLE_COMBO: usize = 105;
const ID_INTERVAL_EDIT: usize = 106;
const ID_AUTO_CHECK: usize = 107;
const ID_AUTOSTART_CHECK: usize = 108;
const ID_STATUS_LABEL: usize = 109;
const ID_LANG_COMBO: usize = 110;
const ID_BTN_NEXT: usize = 201;
const ID_BTN_FOLDER: usize = 202;
const ID_BTN_SAVE: usize = 203;

// Menu IDs for the System Tray context menu.
const ID_TRAY_NEXT: usize = 301;
const ID_TRAY_SETTINGS: usize = 302;
const ID_TRAY_EXIT: usize = 303;

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: Hicon,
    h_cursor: Hcursor,
    hbr_background: Hbrush,
    lpsz_menu_name: Lpcwstr,
    lpsz_class_name: Lpcwstr,
    h_icon_sm: Hicon,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: Dword,
    hwnd: Hwnd,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: Hicon,
    sz_tip: [u16; 128],
    dw_state: Dword,
    dw_state_mask: Dword,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: Dword,
    guid_item: [u8; 16],
    h_balloon_icon: Hicon,
}

impl NotifyIconDataW {
    fn zeroed() -> Self {
        Self {
            cb_size: core::mem::size_of::<Self>() as Dword,
            hwnd: core::ptr::null_mut(),
            u_id: 0,
            u_flags: 0,
            u_callback_message: 0,
            h_icon: core::ptr::null_mut(),
            sz_tip: [0u16; 128],
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0u16; 256],
            u_timeout_or_version: 0,
            sz_info_title: [0u16; 64],
            dw_info_flags: 0,
            guid_item: [0u8; 16],
            h_balloon_icon: core::ptr::null_mut(),
        }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: Lpcwstr) -> Hinstance;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(i: i32) -> Hgdiobj;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: Hwnd,
        dw_attribute: Dword,
        pv_attribute: *const c_void,
        cb_attribute: Dword,
    ) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(dw_message: Dword, lp_data: *const NotifyIconDataW) -> Bool;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: Dword,
        lp_class_name: Lpcwstr,
        lp_window_name: Lpcwstr,
        dw_style: Dword,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: Hwnd,
        h_menu: Hmenu,
        h_instance: Hinstance,
        lp_param: *mut c_void,
    ) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn ShowWindow(hwnd: Hwnd, n_cmd_show: i32) -> Bool;
    fn UpdateWindow(hwnd: Hwnd) -> Bool;
    fn EnableWindow(hwnd: Hwnd, b_enable: Bool) -> Bool;
    fn AdjustWindowRectEx(lp_rect: *mut Rect, dw_style: Dword, b_menu: Bool, dw_ex_style: Dword)
    -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn PostQuitMessage(n_exit_code: i32);
    fn GetMessageW(lp_msg: *mut Msg, hwnd: Hwnd, w_msg_filter_min: u32, w_msg_filter_max: u32)
    -> Bool;
    fn PeekMessageW(
        lp_msg: *mut Msg,
        hwnd: Hwnd,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
        w_remove_msg: u32,
    ) -> Bool;
    fn TranslateMessage(lp_msg: *const Msg) -> Bool;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn SendMessageW(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn PostMessageW(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> Bool;
    fn FindWindowW(lp_class_name: Lpcwstr, lp_window_name: Lpcwstr) -> Hwnd;
    fn SetWindowTextW(hwnd: Hwnd, lp_string: Lpcwstr) -> Bool;
    fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: Hwnd, n_index: i32, dw_new_long: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Hwnd, n_index: i32) -> isize;
    fn LoadIconW(h_instance: Hinstance, lp_icon_name: Lpcwstr) -> Hicon;
    fn LoadImageW(
        h_inst: Hinstance,
        name: Lpcwstr,
        image_type: u32,
        cx: i32,
        cy: i32,
        fu_load: u32,
    ) -> Hicon;
    fn LoadCursorW(h_instance: Hinstance, lp_cursor_name: Lpcwstr) -> Hcursor;
    fn CreatePopupMenu() -> Hmenu;
    fn AppendMenuW(h_menu: Hmenu, u_flags: u32, u_id_new_item: usize, lp_new_item: Lpcwstr) -> Bool;
    fn TrackPopupMenu(
        h_menu: Hmenu,
        u_flags: u32,
        x: i32,
        y: i32,
        n_reserved: i32,
        hwnd: Hwnd,
        prc_rect: *const Rect,
    ) -> Bool;
    fn DestroyMenu(h_menu: Hmenu) -> Bool;
    fn GetCursorPos(lp_point: *mut Point) -> Bool;
    fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
    fn MsgWaitForMultipleObjects(
        n_count: Dword,
        p_handles: *const *mut c_void,
        f_wait_all: Bool,
        dw_milliseconds: Dword,
        dw_wake_mask: Dword,
    ) -> Dword;
}

struct ControlWindowData {
    form: FormState,
    hwnd: Hwnd,
    lbl_mode: Hwnd,
    lbl_cat_user: Hwnd,
    lbl_res: Hwnd,
    lbl_style: Hwnd,
    lbl_interval: Hwnd,
    lbl_system: Hwnd,
    lbl_lang: Hwnd,
    cb_mode: Hwnd,
    cb_category: Hwnd,
    ed_user: Hwnd,
    cb_res: Hwnd,
    cb_style: Hwnd,
    ed_interval: Hwnd,
    chk_auto: Hwnd,
    chk_autostart: Hwnd,
    cb_lang: Hwnd,
    lbl_status: Hwnd,
    btn_next: Hwnd,
    btn_folder: Hwnd,
    btn_save: Hwnd,
}

/// Runs the native Win32 Control Window (~430x344) and returns when closed.
pub fn run_control_window(form: FormState) -> bool {
    let class_name = encode_utf16_nul::<32>("WallSlidesControlClass");
    // Focus existing Control Window if already open instead of creating duplicates.
    // SAFETY: `class_name` is NUL-terminated UTF-16.
    let existing = unsafe { FindWindowW(class_name.as_ptr(), core::ptr::null()) };
    if !existing.is_null() {
        // SAFETY: `existing` is an existing top-level WallSlides Control HWND.
        unsafe {
            let _ = ShowWindow(existing, SW_RESTORE);
            let _ = SetForegroundWindow(existing);
        }
        return true;
    }

    // SAFETY: `GetModuleHandleW(null)` returns the current executable's HINSTANCE.
    let h_inst = unsafe { GetModuleHandleW(core::ptr::null()) };
    let empty_w: [u16; 1] = [0];

    // SAFETY: Registering a window class with a valid `WndProc` and embedded app icon.
    let wc = WndClassExW {
        cb_size: core::mem::size_of::<WndClassExW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfn_wnd_proc: Some(control_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: h_inst,
        h_icon: load_app_icon(h_inst, 32),
        h_cursor: unsafe { LoadCursorW(core::ptr::null_mut(), IDC_ARROW) },
        hbr_background: (COLOR_BTNFACE + 1) as Hbrush,
        lpsz_menu_name: core::ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: load_app_icon(h_inst, 16),
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 430,
        bottom: 344,
    };
    // SAFETY: `rect` is a valid mutable stack `Rect`.
    unsafe {
        let _ = AdjustWindowRectEx(&mut rect, style, 0, 0);
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    // SAFETY: Class was registered above; title and class_name are NUL-terminated UTF-16.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            empty_w.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            h_inst,
            core::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return false;
    }

    enable_dark_titlebar(hwnd);

    // SAFETY: `DEFAULT_GUI_FONT` is a valid Win32 stock font constant.
    let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };

    // Row 1: Mode
    let lbl_mode = create_label(hwnd, h_inst, font, 16, 18, 125, 22, 0);
    let cb_mode = create_combo(hwnd, h_inst, font, 148, 15, 264, 180, ID_MODE_COMBO);

    // Row 2: Category dropdown & Username edit (overlapping; visibility toggled by Mode)
    let lbl_cat_user = create_label(hwnd, h_inst, font, 16, 52, 125, 22, 0);
    let cb_category = create_combo(hwnd, h_inst, font, 148, 49, 264, 240, ID_CATEGORY_COMBO);
    for &cat in &CATEGORIES {
        combo_add_str(cb_category, cat);
    }
    combo_set_cursel(cb_category, category_to_index(form.cfg.category.as_str()));

    let ed_user = create_edit(
        hwnd,
        h_inst,
        font,
        form.cfg.username.as_str(),
        148,
        49,
        264,
        24,
        ES_AUTOHSCROLL,
        ID_USER_EDIT,
    );

    // Row 3: Resolution
    let lbl_res = create_label(hwnd, h_inst, font, 16, 86, 125, 22, 0);
    let cb_res = create_combo(hwnd, h_inst, font, 148, 83, 264, 180, ID_RES_COMBO);

    // Row 4: Display Style
    let lbl_style = create_label(hwnd, h_inst, font, 16, 120, 125, 22, 0);
    let cb_style = create_combo(hwnd, h_inst, font, 148, 117, 264, 140, ID_STYLE_COMBO);

    // Row 5: Interval + Auto checkbox
    let lbl_interval = create_label(hwnd, h_inst, font, 16, 154, 125, 22, 0);
    let mut mins_buf = StackBuf::<16>::new();
    let _ = mins_buf.push_u32(form.cfg.interval_minutes);
    let ed_interval = create_edit(
        hwnd,
        h_inst,
        font,
        mins_buf.as_str(),
        148,
        151,
        76,
        24,
        ES_NUMBER,
        ID_INTERVAL_EDIT,
    );
    let chk_auto = create_checkbox(hwnd, h_inst, font, 240, 153, 170, 22, ID_AUTO_CHECK);
    set_checkbox(chk_auto, form.cfg.auto_change);

    // Row 6: System Autostart
    let lbl_system = create_label(hwnd, h_inst, font, 16, 188, 125, 22, 0);
    let chk_autostart = create_checkbox(
        hwnd,
        h_inst,
        font,
        148,
        187,
        264,
        22,
        ID_AUTOSTART_CHECK,
    );
    set_checkbox(chk_autostart, form.cfg.autostart);

    // Row 7: Language
    let lbl_lang = create_label(hwnd, h_inst, font, 16, 222, 125, 22, 0);
    let cb_lang = create_combo(hwnd, h_inst, font, 148, 219, 264, 100, ID_LANG_COMBO);
    for &lang_name in &LANG_LABELS {
        combo_add_str(cb_lang, lang_name);
    }
    combo_set_cursel(cb_lang, lang_to_index(form.cfg.lang));

    // Row 8: Status bar
    let lbl_status = create_label(hwnd, h_inst, font, 16, 258, 396, 22, ID_STATUS_LABEL);

    // Row 9: Action buttons
    let btn_next = create_button(
        hwnd,
        h_inst,
        font,
        16,
        294,
        120,
        32,
        BS_PUSHBUTTON,
        ID_BTN_NEXT,
    );
    let btn_folder = create_button(
        hwnd,
        h_inst,
        font,
        154,
        294,
        120,
        32,
        BS_PUSHBUTTON,
        ID_BTN_FOLDER,
    );
    let btn_save = create_button(
        hwnd,
        h_inst,
        font,
        292,
        294,
        120,
        32,
        BS_DEFPUSHBUTTON,
        ID_BTN_SAVE,
    );

    let init_mode = mode_to_index(form.cfg.mode);
    let init_res = resolution_to_index(form.cfg.resolution.as_str());
    let init_style = style_to_index(form.cfg.style);
    let data = Box::new(ControlWindowData {
        form,
        hwnd,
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
        ed_interval,
        chk_auto,
        chk_autostart,
        cb_lang,
        lbl_status,
        btn_next,
        btn_folder,
        btn_save,
    });
    apply_language_win32(&data, init_mode, init_res, init_style);
    sync_secondary_control(&data);

    let data_ptr = Box::into_raw(data);
    // SAFETY: `hwnd` is our newly created window; `data_ptr` lives until `WM_DESTROY` reclaims it.
    unsafe {
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, data_ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
    }

    let mut msg = Msg {
        hwnd: core::ptr::null_mut(),
        message: 0,
        w_param: 0,
        l_param: 0,
        time: 0,
        pt: Point { x: 0, y: 0 },
    };
    // SAFETY: Standard Win32 message loop on the thread that created `hwnd`.
    unsafe {
        while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
    true
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    // SAFETY: `GWLP_USERDATA` holds either 0 or the valid `*mut ControlWindowData` set after creation.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ControlWindowData;

    match msg {
        WM_COMMAND => {
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid while the window is alive on the single GUI thread.
                let data = unsafe { &mut *ptr };
                let ctrl_id = w_param & 0xFFFF;
                let notify_code = ((w_param >> 16) & 0xFFFF) as u16;

                if ctrl_id == ID_MODE_COMBO && notify_code == CBN_SELCHANGE {
                    let sel = combo_get_cursel(data.cb_mode);
                    data.form.cfg.mode = index_to_mode(sel);
                    sync_secondary_control(data);
                } else if ctrl_id == ID_LANG_COMBO && notify_code == CBN_SELCHANGE {
                    let prev_ready = ui_strings(data.form.cfg.lang).status_ready;
                    let sel = combo_get_cursel(data.cb_lang);
                    data.form.cfg.lang = index_to_lang(sel);
                    if data.form.status.as_str() == prev_ready {
                        data.form.status.clear();
                        let _ = data
                            .form
                            .status
                            .push_str(ui_strings(data.form.cfg.lang).status_ready);
                    }
                    apply_language_win32(
                        data,
                        combo_get_cursel(data.cb_mode),
                        combo_get_cursel(data.cb_res),
                        combo_get_cursel(data.cb_style),
                    );
                } else if ctrl_id == ID_BTN_NEXT {
                    read_controls_into_form(data);
                    data.form.action_next_now();
                    update_status_label(data);
                } else if ctrl_id == ID_BTN_FOLDER {
                    data.form.action_open_folder();
                } else if ctrl_id == ID_BTN_SAVE {
                    read_controls_into_form(data);
                    let _ = data.form.action_save_and_hide();
                    // SAFETY: Destroying the main window triggers `WM_DESTROY` and exits cleanly.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
            0
        }
        WM_SYSCOMMAND if (w_param & 0xFFF0) == SC_MINIMIZE => {
            // Minimizing hides the window to the System Tray and releases GUI RAM.
            ensure_daemon_running();
            // SAFETY: Destroying the window exits the short-lived UI process cleanly.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_CLOSE => {
            // Closing [X] sends the app to the System Tray (daemon stays active).
            ensure_daemon_running();
            // SAFETY: Destroying the window exits the short-lived UI process cleanly.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_APP_FORCE_CLOSE => {
            // Sent by Tray -> Exit so the Control Window closes without restarting daemon.
            // SAFETY: Destroying the window exits the short-lived UI process cleanly.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                // SAFETY: Clear pointer before freeing `Box<ControlWindowData>` exactly once.
                unsafe {
                    let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
            }
            // SAFETY: Ends the `GetMessageW` loop.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn sync_secondary_control(data: &ControlWindowData) {
    // SAFETY: All child HWNDs belong to our live Control Window.
    unsafe {
        match secondary_field_kind(data.form.cfg.mode) {
            SecondaryFieldKind::Category => {
                let _ = ShowWindow(data.cb_category, SW_SHOW);
                let _ = EnableWindow(data.cb_category, 1);
                let _ = ShowWindow(data.ed_user, SW_HIDE);
                let _ = EnableWindow(data.ed_user, 0);
            }
            SecondaryFieldKind::Username => {
                let _ = ShowWindow(data.cb_category, SW_HIDE);
                let _ = EnableWindow(data.cb_category, 0);
                let _ = ShowWindow(data.ed_user, SW_SHOW);
                let _ = EnableWindow(data.ed_user, 1);
            }
            SecondaryFieldKind::Disabled => {
                let _ = ShowWindow(data.cb_category, SW_SHOW);
                let _ = EnableWindow(data.cb_category, 0);
                let _ = ShowWindow(data.ed_user, SW_HIDE);
                let _ = EnableWindow(data.ed_user, 0);
            }
        }
    }
}

fn read_controls_into_form(data: &mut ControlWindowData) {
    data.form.cfg.mode = index_to_mode(combo_get_cursel(data.cb_mode));

    let cat_idx = combo_get_cursel(data.cb_category).min(CATEGORIES.len() - 1);
    data.form.cfg.category.clear();
    let _ = data.form.cfg.category.push_str(CATEGORIES[cat_idx]);

    read_edit_into_buf(data.ed_user, &mut data.form.cfg.username);

    let res_idx = combo_get_cursel(data.cb_res).min(RESOLUTION_PRESETS.len() - 1);
    data.form.cfg.resolution.clear();
    let _ = data.form.cfg.resolution.push_str(RESOLUTION_PRESETS[res_idx]);

    data.form.cfg.style = index_to_style(combo_get_cursel(data.cb_style));

    let mut mins_str = StackBuf::<16>::new();
    read_edit_into_buf(data.ed_interval, &mut mins_str);
    if let Some(mins) = parse_u32_ascii(mins_str.as_bytes()) {
        data.form.set_interval(mins);
    }

    data.form.cfg.auto_change = get_checkbox(data.chk_auto);
    data.form.cfg.autostart = get_checkbox(data.chk_autostart);
    data.form.cfg.lang = index_to_lang(combo_get_cursel(data.cb_lang));
}

fn apply_language_win32(
    data: &ControlWindowData,
    mode_sel: usize,
    res_sel: usize,
    style_sel: usize,
) {
    let s = ui_strings(data.form.cfg.lang);
    let pairs: [(Hwnd, &str); 13] = [
        (data.hwnd, s.title),
        (data.lbl_mode, s.lbl_mode),
        (data.lbl_cat_user, s.lbl_cat_user),
        (data.lbl_res, s.lbl_resolution),
        (data.lbl_style, s.lbl_style),
        (data.lbl_interval, s.lbl_interval),
        (data.lbl_system, s.lbl_system),
        (data.lbl_lang, s.lbl_lang),
        (data.chk_auto, s.chk_auto),
        (data.chk_autostart, s.chk_autostart),
        (data.btn_next, s.btn_next),
        (data.btn_folder, s.btn_folder),
        (data.btn_save, s.btn_save),
    ];
    for (hwnd, text) in pairs {
        set_window_str(hwnd, text);
    }

    combo_reset(data.cb_mode);
    for &label in &s.modes {
        combo_add_str(data.cb_mode, label);
    }
    combo_set_cursel(data.cb_mode, mode_sel);

    populate_resolution_combo(
        data.cb_res,
        data.form.cfg.lang,
        data.form.detected_res.as_str(),
        res_sel,
    );

    combo_reset(data.cb_style);
    for &st in &s.styles {
        combo_add_str(data.cb_style, st);
    }
    combo_set_cursel(data.cb_style, style_sel);

    update_status_label(data);
}

fn populate_resolution_combo(cb: Hwnd, lang: Language, detected: &str, selected: usize) {
    combo_reset(cb);
    let mut auto_lbl = StackBuf::<48>::new();
    format_auto_resolution_label(lang, detected, &mut auto_lbl);
    combo_add_str(cb, auto_lbl.as_str());
    for &preset in &RESOLUTION_PRESETS[1..] {
        combo_add_str(cb, preset);
    }
    combo_set_cursel(cb, selected);
}

fn set_window_str(hwnd: Hwnd, text: &str) {
    let wide = encode_utf16_nul::<288>(text);
    // SAFETY: `hwnd` is a valid Win32 control/window handle; `wide` is NUL-terminated UTF-16.
    unsafe {
        let _ = SetWindowTextW(hwnd, wide.as_ptr());
    }
}

fn update_status_label(data: &ControlWindowData) {
    let mut line = StackBuf::<280>::new();
    let _ = line.push_str(ui_strings(data.form.cfg.lang).status_prefix);
    let _ = line.push_str(data.form.status.as_str());
    set_window_str(data.lbl_status, line.as_str());
}

fn enable_dark_titlebar(hwnd: Hwnd) {
    let dark: i32 = 1;
    // SAFETY: `hwnd` is a valid top-level window; `&dark` is a 4-byte `BOOL`.
    unsafe {
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast::<c_void>(),
            core::mem::size_of::<i32>() as Dword,
        );
        if hr != 0 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                (&dark as *const i32).cast::<c_void>(),
                core::mem::size_of::<i32>() as Dword,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn create_label(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> Hwnd {
    create_child(
        parent,
        h_inst,
        font,
        0,
        "STATIC",
        "",
        WS_VISIBLE | WS_CHILD | SS_LEFT | SS_ENDELLIPSIS,
        x,
        y,
        w,
        h,
        id,
    )
}

fn create_combo(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> Hwnd {
    create_child(
        parent,
        h_inst,
        font,
        0,
        "COMBOBOX",
        "",
        WS_VISIBLE | WS_CHILD | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        x,
        y,
        w,
        h,
        id,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_edit(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    extra_style: u32,
    id: usize,
) -> Hwnd {
    create_child(
        parent,
        h_inst,
        font,
        WS_EX_CLIENTEDGE,
        "EDIT",
        text,
        WS_VISIBLE | WS_CHILD | WS_TABSTOP | WS_BORDER | extra_style,
        x,
        y,
        w,
        h,
        id,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_checkbox(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> Hwnd {
    create_child(
        parent,
        h_inst,
        font,
        0,
        "BUTTON",
        "",
        WS_VISIBLE | WS_CHILD | WS_TABSTOP | BS_AUTOCHECKBOX,
        x,
        y,
        w,
        h,
        id,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_button(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    btn_style: u32,
    id: usize,
) -> Hwnd {
    create_child(
        parent,
        h_inst,
        font,
        0,
        "BUTTON",
        "",
        WS_VISIBLE | WS_CHILD | WS_TABSTOP | btn_style,
        x,
        y,
        w,
        h,
        id,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_child(
    parent: Hwnd,
    h_inst: Hinstance,
    font: Hgdiobj,
    ex_style: Dword,
    class: &str,
    text: &str,
    style: Dword,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> Hwnd {
    let w_class = encode_utf16_nul::<32>(class);
    let w_text = encode_utf16_nul::<288>(text);
    // SAFETY: Standard Win32 child control creation with NUL-terminated UTF-16 strings.
    let child = unsafe {
        CreateWindowExW(
            ex_style,
            w_class.as_ptr(),
            w_text.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            parent,
            id as Hmenu,
            h_inst,
            core::ptr::null_mut(),
        )
    };
    if !child.is_null() && !font.is_null() {
        // SAFETY: `child` is a valid HWND and `font` is `DEFAULT_GUI_FONT`.
        unsafe {
            let _ = SendMessageW(child, WM_SETFONT, font as usize, 1);
        }
    }
    child
}

fn combo_add_str(cb: Hwnd, text: &str) {
    let wide = encode_utf16_nul::<64>(text);
    // SAFETY: `cb` is a valid COMBOBOX HWND and `wide` is NUL-terminated UTF-16.
    unsafe {
        let _ = SendMessageW(cb, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
}

fn combo_reset(cb: Hwnd) {
    // SAFETY: `cb` is a valid COMBOBOX HWND.
    unsafe {
        let _ = SendMessageW(cb, CB_RESETCONTENT, 0, 0);
    }
}

fn combo_set_cursel(cb: Hwnd, index: usize) {
    // SAFETY: `cb` is a valid COMBOBOX HWND.
    unsafe {
        let _ = SendMessageW(cb, CB_SETCURSEL, index, 0);
    }
}

fn combo_get_cursel(cb: Hwnd) -> usize {
    // SAFETY: `cb` is a valid COMBOBOX HWND.
    let rc = unsafe { SendMessageW(cb, CB_GETCURSEL, 0, 0) };
    if rc < 0 { 0 } else { rc as usize }
}

fn set_checkbox(chk: Hwnd, checked: bool) {
    // SAFETY: `chk` is a valid BUTTON checkbox HWND.
    unsafe {
        let _ = SendMessageW(
            chk,
            BM_SETCHECK,
            if checked { BST_CHECKED } else { BST_UNCHECKED },
            0,
        );
    }
}

fn get_checkbox(chk: Hwnd) -> bool {
    // SAFETY: `chk` is a valid BUTTON checkbox HWND.
    unsafe { SendMessageW(chk, BM_GETCHECK, 0, 0) as usize == BST_CHECKED }
}

fn read_edit_into_buf<const N: usize>(edit: Hwnd, out: &mut StackBuf<N>) {
    out.clear();
    let mut wide = [0u16; 128];
    // SAFETY: `edit` is a valid EDIT HWND; `wide` holds 128 UTF-16 code units.
    let len = unsafe { GetWindowTextW(edit, wide.as_mut_ptr(), wide.len() as i32) };
    if len <= 0 {
        return;
    }
    let slice = &wide[..(len as usize).min(wide.len())];
    let mut tmp = [0u8; 4];
    for ch in char::decode_utf16(slice.iter().copied()) {
        let c = ch.unwrap_or('\u{FFFD}');
        if out.push_str(c.encode_utf8(&mut tmp)).is_err() {
            break;
        }
    }
}

/// Pending action queued by the Windows System Tray menu/double-click.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TrayCommand {
    None,
    Next,
    Exit,
}

struct TrayState {
    pending: TrayCommand,
    lang: Language,
}

/// Windows System Tray icon owned by the `--daemon` process.
///
/// Waits simultaneously on the 3 IPC Named Event handles and Win32 tray messages via
/// `MsgWaitForMultipleObjects` at 0% CPU.
pub struct WindowsTray {
    hwnd: Hwnd,
    nid: NotifyIconDataW,
    state_ptr: *mut TrayState,
}

impl WindowsTray {
    /// Creates a hidden tray host window and registers the `Shell_NotifyIconW` icon.
    pub fn create(lang: Language) -> Option<Self> {
        // SAFETY: `GetModuleHandleW(null)` returns the current executable's HINSTANCE.
        let h_inst = unsafe { GetModuleHandleW(core::ptr::null()) };
        let class_name = encode_utf16_nul::<32>("WallSlidesTrayClass");
        let empty_w: [u16; 1] = [0];

        // SAFETY: Valid `WndClassExW` with `tray_wnd_proc`.
        let wc = WndClassExW {
            cb_size: core::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(tray_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: core::ptr::null_mut(),
            h_cursor: core::ptr::null_mut(),
            hbr_background: core::ptr::null_mut(),
            lpsz_menu_name: core::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: core::ptr::null_mut(),
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        // SAFETY: Hidden window hosting the tray icon callbacks.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                empty_w.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                h_inst,
                core::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return None;
        }

        let state_ptr = Box::into_raw(Box::new(TrayState {
            pending: TrayCommand::None,
            lang,
        }));
        // SAFETY: `hwnd` is valid; `state_ptr` lives until `WindowsTray::drop`.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        let mut nid = NotifyIconDataW::zeroed();
        nid.hwnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = WM_TRAYICON;
        nid.h_icon = load_app_icon(h_inst, 16);
        let tip = encode_utf16_nul::<128>("WallSlides");
        nid.sz_tip = tip;

        // SAFETY: `nid` has `cb_size == size_of::<NotifyIconDataW>()` and valid `hwnd`/`h_icon`.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if added == 0 {
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(state_ptr));
            }
            return None;
        }

        Some(Self {
            hwnd,
            nid,
            state_ptr,
        })
    }

    /// Updates the language used for the System Tray context menu after config reload.
    pub fn set_language(&self, lang: Language) {
        if !self.state_ptr.is_null() {
            // SAFETY: `state_ptr` is owned by `WindowsTray` on the single daemon/tray thread.
            unsafe {
                (*self.state_ptr).lang = lang;
            }
        }
    }

    /// Blocks at 0% CPU until an IPC Named Event, a Tray menu action, or `timeout_ms` fires.
    pub fn wait_with_ipc(
        &self,
        ipc_handles: &[*mut c_void; 3],
        timeout_ms: Option<u32>,
    ) -> IpcEvent {
        loop {
            if let Some(ev) = self.take_tray_event() {
                return ev;
            }
            let ms = timeout_ms.unwrap_or(INFINITE);
            // SAFETY: `ipc_handles` contains 3 open Win32 Event handles owned by `IpcServer`.
            let rc = unsafe {
                MsgWaitForMultipleObjects(3, ipc_handles.as_ptr(), 0, ms, QS_ALLINPUT)
            };
            match rc {
                x if x == WAIT_OBJECT_0 => return IpcEvent::Reload,
                x if x == WAIT_OBJECT_0 + 1 => return IpcEvent::Next,
                x if x == WAIT_OBJECT_0 + 2 => return IpcEvent::Quit,
                x if x == WAIT_OBJECT_0 + 3 => {
                    self.pump_messages();
                    if let Some(ev) = self.take_tray_event() {
                        return ev;
                    }
                }
                WAIT_TIMEOUT => return IpcEvent::Timeout,
                _ => return IpcEvent::Quit,
            }
        }
    }

    fn pump_messages(&self) {
        let mut msg = Msg {
            hwnd: core::ptr::null_mut(),
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
        };
        // SAFETY: Non-blocking message drain on the tray thread.
        unsafe {
            while PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
        }
    }

    fn take_tray_event(&self) -> Option<IpcEvent> {
        if self.state_ptr.is_null() {
            return None;
        }
        // SAFETY: `state_ptr` is owned by `WindowsTray` on the single daemon/tray thread.
        let state = unsafe { &mut *self.state_ptr };
        let cmd = state.pending;
        state.pending = TrayCommand::None;
        match cmd {
            TrayCommand::None => None,
            TrayCommand::Next => Some(IpcEvent::Next),
            TrayCommand::Exit => Some(IpcEvent::Quit),
        }
    }
}

impl Drop for WindowsTray {
    fn drop(&mut self) {
        // SAFETY: Removes tray icon, clears userdata, destroys host window, and frees `TrayState`.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
            let _ = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            if !self.state_ptr.is_null() {
                drop(Box::from_raw(self.state_ptr));
                self.state_ptr = core::ptr::null_mut();
            }
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayState;

    match msg {
        WM_TRAYICON => {
            let mouse_msg = (l_param as usize & 0xFFFF) as u32;
            if mouse_msg == WM_LBUTTONDBLCLK {
                spawn_self_ui();
            } else if mouse_msg == WM_RBUTTONUP {
                let lang = if !ptr.is_null() {
                    // SAFETY: `ptr` is valid while `WindowsTray` is alive.
                    unsafe { (*ptr).lang }
                } else {
                    Language::Vi
                };
                show_tray_context_menu(hwnd, lang);
            }
            0
        }
        WM_COMMAND => {
            let cmd_id = w_param & 0xFFFF;
            match cmd_id {
                ID_TRAY_NEXT => {
                    if !ptr.is_null() {
                        // SAFETY: `ptr` is valid while `WindowsTray` is alive.
                        unsafe {
                            (*ptr).pending = TrayCommand::Next;
                        }
                    }
                }
                ID_TRAY_SETTINGS => {
                    spawn_self_ui();
                }
                ID_TRAY_EXIT => {
                    let ui_class = encode_utf16_nul::<32>("WallSlidesControlClass");
                    // SAFETY: Closes any open Control Window without re-spawning the daemon.
                    let ui_hwnd = unsafe { FindWindowW(ui_class.as_ptr(), core::ptr::null()) };
                    if !ui_hwnd.is_null() {
                        unsafe {
                            let _ = PostMessageW(ui_hwnd, WM_APP_FORCE_CLOSE, 0, 0);
                        }
                    }
                    if !ptr.is_null() {
                        // SAFETY: `ptr` is valid while `WindowsTray` is alive.
                        unsafe {
                            (*ptr).pending = TrayCommand::Exit;
                        }
                    }
                }
                _ => {}
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn show_tray_context_menu(hwnd: Hwnd, lang: Language) {
    let s = ui_strings(lang);
    // SAFETY: Standard Win32 popup menu creation, display, and destruction.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let item_next = encode_utf16_nul::<32>(s.tray_next);
        let item_settings = encode_utf16_nul::<32>(s.tray_settings);
        let item_exit = encode_utf16_nul::<32>(s.tray_exit);

        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_NEXT, item_next.as_ptr());
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_SETTINGS, item_settings.as_ptr());
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, item_exit.as_ptr());

        let mut pt = Point { x: 0, y: 0 };
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            core::ptr::null(),
        );
        let _ = DestroyMenu(menu);
    }
}

fn load_app_icon(h_inst: Hinstance, size: i32) -> Hicon {
    // SAFETY: Loads embedded RT_GROUP_ICON #1 if present, else falls back to system icon.
    let icon = unsafe {
        LoadImageW(
            h_inst,
            IDI_WALLSLIDES,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR | LR_SHARED,
        )
    };
    if !icon.is_null() {
        icon
    } else {
        // SAFETY: Standard system application icon constant.
        unsafe { LoadIconW(core::ptr::null_mut(), IDI_APPLICATION) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_struct_sizes_match_x64_abi() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(core::mem::size_of::<WndClassExW>(), 80);
            assert_eq!(core::mem::size_of::<NotifyIconDataW>(), 976);
        }
    }
}

