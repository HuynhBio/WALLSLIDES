//! Linux OS-native networking (`dlopen` `libcurl.so.4`), DRM display detection (`/sys/class/drm`),
//! and desktop wallpaper setters (zero external crates).

use core::ffi::{CStr, c_char, c_int, c_long, c_void};
use std::fs;
use std::path::Path;

use crate::buf::StackBuf;
use crate::config::WallpaperStyle;
use crate::platform::{
    CONNECT_TIMEOUT_MS, DEFAULT_USER_AGENT, HttpError, HttpResponse, IO_TIMEOUT_MS, LinuxDesktop,
    WallpaperError, parse_drm_mode_line, parse_header_line, parse_url, select_linux_desktop,
};

const RTLD_LAZY: c_int = 1;

const CURLE_OK: c_int = 0;

// ABI-stable libcurl option and info constants from `<curl/curl.h>`.
const CURLOPT_WRITEDATA: c_int = 10_001;
const CURLOPT_URL: c_int = 10_002;
const CURLOPT_TIMEOUT: c_int = 13;
const CURLOPT_USERAGENT: c_int = 10_018;
const CURLOPT_HTTPHEADER: c_int = 10_023;
const CURLOPT_HEADERDATA: c_int = 10_029;
const CURLOPT_FOLLOWLOCATION: c_int = 52;
const CURLOPT_CONNECTTIMEOUT: c_int = 78;
const CURLOPT_NOSIGNAL: c_int = 99;
const CURLOPT_WRITEFUNCTION: c_int = 20_011;
const CURLOPT_HEADERFUNCTION: c_int = 20_079;

const CURLINFO_RESPONSE_CODE: c_int = 0x20_0002;

const LIBCURL_CANDIDATES: [&CStr; 3] = [c"libcurl.so.4", c"libcurl.so", c"libcurl-gnutls.so.4"];

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

const O_RDWR: c_int = 2;

unsafe extern "C" {
    fn fork() -> c_int;
    fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn open(pathname: *const c_char, flags: c_int, ...) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
}

#[link(name = "pthread")]
unsafe extern "C" {
    fn pthread_create(
        thread: *mut usize,
        attr: *const c_void,
        start_routine: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        arg: *mut c_void,
    ) -> c_int;
    fn pthread_detach(thread: usize) -> c_int;
}

/// Spawns a detached OS thread via `pthread_create` + `pthread_detach` (avoids `std::thread` bloat).
pub fn spawn_detached_thread(
    entry: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    arg: *mut c_void,
) -> bool {
    let mut tid: usize = 0;
    // SAFETY: `entry` has the exact POSIX `void* (*)(void*)` signature; `arg` ownership transfers on 0.
    let rc = unsafe { pthread_create(&mut tid, core::ptr::null(), entry, arg) };
    if rc != 0 {
        return false;
    }
    // SAFETY: `tid` was just created by `pthread_create` and is detached once.
    unsafe {
        let _ = pthread_detach(tid);
    }
    true
}

type CurlEasyInitFn = unsafe extern "C" fn() -> *mut c_void;
type CurlEasySetoptFn = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
type CurlEasyPerformFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type CurlEasyGetinfoFn = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
type CurlEasyCleanupFn = unsafe extern "C" fn(*mut c_void);
type CurlSlistAppendFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type CurlSlistFreeAllFn = unsafe extern "C" fn(*mut c_void);
type CurlWriteCallback = unsafe extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize;

struct CurlLib {
    handle: *mut c_void,
    easy_init: CurlEasyInitFn,
    easy_setopt: CurlEasySetoptFn,
    easy_perform: CurlEasyPerformFn,
    easy_getinfo: CurlEasyGetinfoFn,
    easy_cleanup: CurlEasyCleanupFn,
    slist_append: CurlSlistAppendFn,
    slist_free_all: CurlSlistFreeAllFn,
}

impl CurlLib {
    fn load() -> Result<Self, HttpError> {
        let mut handle = core::ptr::null_mut();
        for name in LIBCURL_CANDIDATES {
            // SAFETY: `name` is a static NUL-terminated C string; `RTLD_LAZY` is valid.
            let h = unsafe { dlopen(name.as_ptr(), RTLD_LAZY) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return Err(HttpError::LibraryLoadFailed);
        }

        let load_res = (|| -> Result<Self, HttpError> {
            // SAFETY: Symbols resolved from libcurl match their documented C ABI signatures.
            unsafe {
                let easy_init: CurlEasyInitFn = load_sym(handle, c"curl_easy_init")?;
                let easy_setopt: CurlEasySetoptFn = load_sym(handle, c"curl_easy_setopt")?;
                let easy_perform: CurlEasyPerformFn = load_sym(handle, c"curl_easy_perform")?;
                let easy_getinfo: CurlEasyGetinfoFn = load_sym(handle, c"curl_easy_getinfo")?;
                let easy_cleanup: CurlEasyCleanupFn = load_sym(handle, c"curl_easy_cleanup")?;
                let slist_append: CurlSlistAppendFn = load_sym(handle, c"curl_slist_append")?;
                let slist_free_all: CurlSlistFreeAllFn = load_sym(handle, c"curl_slist_free_all")?;
                Ok(Self {
                    handle,
                    easy_init,
                    easy_setopt,
                    easy_perform,
                    easy_getinfo,
                    easy_cleanup,
                    slist_append,
                    slist_free_all,
                })
            }
        })();

        if load_res.is_err() {
            // SAFETY: `handle` was just returned non-null by `dlopen` and is not owned elsewhere.
            unsafe {
                dlclose(handle);
            }
        }
        load_res
    }
}

impl Drop for CurlLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: All `CurlEasy` and `CurlSlist` guards borrow `&CurlLib`, so they drop first.
            unsafe {
                dlclose(self.handle);
            }
        }
    }
}

/// # Safety
/// Caller must ensure `T` has the exact C ABI function pointer signature of `name` in `handle`.
unsafe fn load_sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Result<T, HttpError> {
    // SAFETY: `handle` is a valid dlopen handle and `name` is NUL-terminated.
    let ptr = unsafe { dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        return Err(HttpError::LibraryLoadFailed);
    }
    // SAFETY: POSIX guarantees function pointers fit in `void*`; caller verified exact signature.
    Ok(unsafe { core::mem::transmute_copy(&ptr) })
}

struct CurlEasy<'a> {
    lib: &'a CurlLib,
    raw: *mut c_void,
}

impl<'a> CurlEasy<'a> {
    fn new(lib: &'a CurlLib) -> Result<Self, HttpError> {
        // SAFETY: `lib.easy_init` is a valid `curl_easy_init` pointer.
        let raw = unsafe { (lib.easy_init)() };
        if raw.is_null() {
            return Err(HttpError::InitFailed);
        }
        Ok(Self { lib, raw })
    }
}

impl Drop for CurlEasy<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is a valid CURL easy handle owned by this guard.
            unsafe {
                (self.lib.easy_cleanup)(self.raw);
            }
        }
    }
}

struct CurlSlist<'a> {
    lib: &'a CurlLib,
    raw: *mut c_void,
}

impl<'a> CurlSlist<'a> {
    fn new(lib: &'a CurlLib) -> Self {
        Self {
            lib,
            raw: core::ptr::null_mut(),
        }
    }

    fn append(&mut self, header_nul: &[u8]) -> Result<(), HttpError> {
        // SAFETY: `header_nul` is NUL-terminated; `self.raw` is null or a valid `curl_slist`.
        let next = unsafe { (self.lib.slist_append)(self.raw, header_nul.as_ptr().cast::<c_char>()) };
        if next.is_null() {
            return Err(HttpError::RequestFailed);
        }
        self.raw = next;
        Ok(())
    }
}

impl Drop for CurlSlist<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is a valid `curl_slist` head owned by this guard.
            unsafe {
                (self.lib.slist_free_all)(self.raw);
            }
        }
    }
}

struct TransferState {
    content_type: StackBuf<128>,
    content_length: Option<u64>,
    ds_msg: StackBuf<256>,
    body: Vec<u8>,
    max_bytes: usize,
    too_large: bool,
}

unsafe extern "C" fn write_cb(
    ptr: *const u8,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    let Some(total) = size.checked_mul(nmemb) else {
        return 0;
    };
    if userdata.is_null() {
        return 0;
    }
    // SAFETY: `userdata` points to the stack-pinned `TransferState` for the duration of `curl_easy_perform`.
    let state = unsafe { &mut *userdata.cast::<TransferState>() };
    if total == 0 {
        return 0;
    }
    if ptr.is_null() {
        return 0;
    }
    if state.body.len().saturating_add(total) > state.max_bytes {
        state.too_large = true;
        return 0;
    }
    // SAFETY: libcurl guarantees `ptr` is valid for `total` readable bytes during the callback.
    let slice = unsafe { core::slice::from_raw_parts(ptr, total) };
    state.body.extend_from_slice(slice);
    total
}

unsafe extern "C" fn header_cb(
    ptr: *const u8,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    let Some(total) = size.checked_mul(nmemb) else {
        return 0;
    };
    if userdata.is_null() || ptr.is_null() || total == 0 {
        return total;
    }
    // SAFETY: `userdata` points to the stack-pinned `TransferState`; `ptr` has `total` bytes.
    let state = unsafe { &mut *userdata.cast::<TransferState>() };
    let line = unsafe { core::slice::from_raw_parts(ptr, total) };
    parse_header_line(
        line,
        &mut state.content_type,
        &mut state.content_length,
        &mut state.ds_msg,
    );
    if let Some(cl) = state.content_length
        && cl > state.max_bytes as u64
    {
        state.too_large = true;
        return 0;
    }
    total
}

/// Executes an HTTP(S) `GET` request via dynamically loaded `libcurl.so.4`.
pub fn http_get(url: &str, dsid: &str, max_bytes: usize) -> Result<HttpResponse, HttpError> {
    // Validate URL structure consistently with the Windows backend.
    let _ = parse_url(url)?;

    let mut url_c = StackBuf::<1024>::new();
    url_c
        .push_str(url.trim_ascii())
        .map_err(|_| HttpError::InvalidUrl)?;
    url_c.push_nul().map_err(|_| HttpError::InvalidUrl)?;

    let mut ua_c = StackBuf::<256>::new();
    ua_c.push_str(DEFAULT_USER_AGENT)
        .map_err(|_| HttpError::InitFailed)?;
    ua_c.push_nul().map_err(|_| HttpError::InitFailed)?;

    let lib = CurlLib::load()?;
    let easy = CurlEasy::new(&lib)?;
    let mut headers = CurlSlist::new(&lib);

    if !dsid.is_empty() && !dsid.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        let mut dsid_hdr = StackBuf::<96>::new();
        dsid_hdr
            .push_str("DSID: ")
            .map_err(|_| HttpError::RequestFailed)?;
        dsid_hdr
            .push_str(dsid)
            .map_err(|_| HttpError::RequestFailed)?;
        dsid_hdr.push_nul().map_err(|_| HttpError::RequestFailed)?;
        headers.append(dsid_hdr.as_bytes())?;
    }

    let mut state = TransferState {
        content_type: StackBuf::new(),
        content_length: None,
        ds_msg: StackBuf::new(),
        body: Vec::new(),
        max_bytes,
        too_large: false,
    };
    let state_ptr = (&mut state as *mut TransferState).cast::<c_void>();
    let write_fn: CurlWriteCallback = write_cb;
    let header_fn: CurlWriteCallback = header_cb;

    let connect_timeout_s = ((CONNECT_TIMEOUT_MS / 1000).max(1)) as c_long;
    let total_timeout_s = ((IO_TIMEOUT_MS / 1000).max(1)) as c_long;

    // SAFETY: All pointers remain alive until after `curl_easy_perform` finishes and `easy` drops.
    unsafe {
        if (lib.easy_setopt)(easy.raw, CURLOPT_URL, url_c.as_bytes().as_ptr().cast::<c_char>())
            != CURLE_OK
        {
            return Err(HttpError::RequestFailed);
        }
        if (lib.easy_setopt)(
            easy.raw,
            CURLOPT_USERAGENT,
            ua_c.as_bytes().as_ptr().cast::<c_char>(),
        ) != CURLE_OK
        {
            return Err(HttpError::RequestFailed);
        }
        if !headers.raw.is_null()
            && (lib.easy_setopt)(easy.raw, CURLOPT_HTTPHEADER, headers.raw) != CURLE_OK
        {
            return Err(HttpError::RequestFailed);
        }
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_FOLLOWLOCATION, 1 as c_long);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_CONNECTTIMEOUT, connect_timeout_s);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_TIMEOUT, total_timeout_s);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_NOSIGNAL, 1 as c_long);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_WRITEFUNCTION, write_fn);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_WRITEDATA, state_ptr);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_HEADERFUNCTION, header_fn);
        let _ = (lib.easy_setopt)(easy.raw, CURLOPT_HEADERDATA, state_ptr);

        let rc = (lib.easy_perform)(easy.raw);
        if state.too_large {
            return Err(HttpError::ResponseTooLarge);
        }
        if rc != CURLE_OK {
            return Err(HttpError::RequestFailed);
        }

        let mut status_code: c_long = 0;
        if (lib.easy_getinfo)(easy.raw, CURLINFO_RESPONSE_CODE, &mut status_code) != CURLE_OK {
            return Err(HttpError::ResponseReadFailed);
        }

        let status = u16::try_from(status_code).map_err(|_| HttpError::ResponseReadFailed)?;
        Ok(HttpResponse {
            status,
            content_type: state.content_type,
            content_length: state.content_length,
            ds_msg: state.ds_msg,
            body: state.body,
        })
    }
}

/// Detects the largest active display resolution from `/sys/class/drm/card*-*/modes`.
pub fn detect_resolution() -> Option<(u32, u32)> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut best: Option<(u32, u32)> = None;
    let mut best_area: u64 = 0;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("card") || !name_str.contains('-') {
            continue;
        }
        let dir = entry.path();
        if let Ok(status_bytes) = fs::read(dir.join("status"))
            && status_bytes.starts_with(b"disconnected")
        {
            continue;
        }
        let Ok(modes_text) = fs::read_to_string(dir.join("modes")) else {
            continue;
        };
        let Some(first_line) = modes_text.lines().next() else {
            continue;
        };
        if let Some((w, h)) = parse_drm_mode_line(first_line) {
            let area = u64::from(w) * u64::from(h);
            if area > best_area {
                best_area = area;
                best = Some((w, h));
            }
        }
    }
    best
}

/// Applies a desktop wallpaper on Linux by dispatching to the active Wayland or X11 environment.
pub fn set_wallpaper(path: &Path, style: WallpaperStyle) -> Result<(), WallpaperError> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let mut cwd = std::env::current_dir().map_err(|_| WallpaperError::InvalidPath)?;
        cwd.push(path);
        cwd
    };
    let path_str = abs_path.to_str().ok_or(WallpaperError::InvalidPath)?;
    if path_str.is_empty() {
        return Err(WallpaperError::InvalidPath);
    }

    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    match select_linux_desktop(wayland.as_deref(), desktop.as_deref()) {
        LinuxDesktop::Gnome => set_gnome_wallpaper(path_str, style, false),
        LinuxDesktop::Cinnamon => set_gnome_wallpaper(path_str, style, true),
        LinuxDesktop::Kde => run_cmd("plasma-apply-wallpaperimage", &[path_str]),
        LinuxDesktop::Xfce => set_xfce_wallpaper(path_str),
        LinuxDesktop::WaylandWlroots => set_wayland_wlroots_wallpaper(path_str, style),
        LinuxDesktop::X11Minimal => set_feh_wallpaper(path_str, style),
    }
}

fn set_gnome_wallpaper(
    path_str: &str,
    style: WallpaperStyle,
    cinnamon: bool,
) -> Result<(), WallpaperError> {
    let mut uri = StackBuf::<1024>::new();
    uri.push_str("file://")
        .map_err(|_| WallpaperError::InvalidPath)?;
    uri.push_str(path_str)
        .map_err(|_| WallpaperError::InvalidPath)?;

    let option = match style {
        WallpaperStyle::Fill => "zoom",
        WallpaperStyle::Stretch => "stretched",
        WallpaperStyle::Center => "centered",
        WallpaperStyle::Tile => "wallpaper",
    };

    let schema = if cinnamon {
        "org.cinnamon.desktop.background"
    } else {
        "org.gnome.desktop.background"
    };

    run_cmd("gsettings", &["set", schema, "picture-uri", uri.as_str()])?;
    if !cinnamon {
        let _ = run_cmd(
            "gsettings",
            &["set", schema, "picture-uri-dark", uri.as_str()],
        );
    }
    let _ = run_cmd("gsettings", &["set", schema, "picture-options", option]);
    Ok(())
}

fn set_xfce_wallpaper(path_str: &str) -> Result<(), WallpaperError> {
    let mut applied = false;
    if let Some(stdout) = run_cmd_capture_stdout("xfconf-query", &["-c", "xfce4-desktop", "-l"])
        && let Ok(text) = core::str::from_utf8(&stdout)
    {
        for prop in text.lines() {
            if prop.ends_with("/last-image")
                && run_cmd(
                    "xfconf-query",
                    &["-c", "xfce4-desktop", "-p", prop, "-s", path_str],
                )
                .is_ok()
            {
                applied = true;
            }
        }
    }

    if applied {
        Ok(())
    } else {
        run_cmd(
            "xfconf-query",
            &[
                "-c",
                "xfce4-desktop",
                "-p",
                "/backdrop/screen0/monitor0/workspace0/last-image",
                "-s",
                path_str,
            ],
        )
    }
}

fn set_wayland_wlroots_wallpaper(path_str: &str, style: WallpaperStyle) -> Result<(), WallpaperError> {
    let swww_resize = match style {
        WallpaperStyle::Fill | WallpaperStyle::Stretch => "crop",
        WallpaperStyle::Center | WallpaperStyle::Tile => "no",
    };
    if run_cmd("swww", &["img", path_str, "--resize", swww_resize]).is_ok() {
        return Ok(());
    }

    let swaybg_mode = match style {
        WallpaperStyle::Fill => "fill",
        WallpaperStyle::Stretch => "stretch",
        WallpaperStyle::Center => "center",
        WallpaperStyle::Tile => "tile",
    };
    if spawn_detached("swaybg", &["-i", path_str, "-m", swaybg_mode]) {
        Ok(())
    } else {
        Err(WallpaperError::CommandFailed)
    }
}

fn set_feh_wallpaper(path_str: &str, style: WallpaperStyle) -> Result<(), WallpaperError> {
    let flag = match style {
        WallpaperStyle::Fill => "--bg-fill",
        WallpaperStyle::Stretch => "--bg-scale",
        WallpaperStyle::Center => "--bg-center",
        WallpaperStyle::Tile => "--bg-tile",
    };
    run_cmd("feh", &[flag, path_str])
}

/// Packed NUL-terminated argv buffer prepared on the stack before `fork()`.
struct PosixArgv {
    storage: [u8; 2048],
    offsets: [u16; 16],
    argc: usize,
    ptrs: [*const c_char; 16],
}

impl PosixArgv {
    fn build(program: &str, args: &[&str]) -> Option<Self> {
        let mut out = Self {
            storage: [0u8; 2048],
            offsets: [0u16; 16],
            argc: 0,
            ptrs: [core::ptr::null(); 16],
        };
        let mut pos = 0usize;

        for s in core::iter::once(program).chain(args.iter().copied()) {
            let bytes = s.as_bytes();
            if out.argc + 1 >= out.ptrs.len()
                || bytes.contains(&0)
                || pos.saturating_add(bytes.len()).saturating_add(1) > out.storage.len()
            {
                return None;
            }
            out.storage[pos..pos + bytes.len()].copy_from_slice(bytes);
            out.storage[pos + bytes.len()] = 0;
            out.offsets[out.argc] = pos as u16;
            out.argc += 1;
            pos += bytes.len() + 1;
        }
        Some(out)
    }

    /// Resolves stored byte offsets to pointers into `self.storage` at its final stack address.
    fn resolve_ptrs(&mut self) -> *const *const c_char {
        let base = self.storage.as_ptr();
        for i in 0..self.argc {
            let off = usize::from(self.offsets[i]);
            // SAFETY: `off` was validated in `build` to lie within `self.storage`.
            self.ptrs[i] = unsafe { base.add(off).cast::<c_char>() };
        }
        self.ptrs[self.argc] = core::ptr::null();
        self.ptrs.as_ptr()
    }
}

/// Redirects stdin/stdout/stderr (except `keep_stdout`) to `/dev/null` in a forked child.
unsafe fn redirect_stdio_devnull(keep_stdout: bool) {
    // SAFETY: Async-signal-safe POSIX syscalls inside a freshly forked child process.
    unsafe {
        let devnull = open(c"/dev/null".as_ptr(), O_RDWR);
        if devnull >= 0 {
            let _ = dup2(devnull, 0);
            if !keep_stdout {
                let _ = dup2(devnull, 1);
            }
            let _ = dup2(devnull, 2);
            if devnull > 2 {
                let _ = close(devnull);
            }
        }
    }
}

/// Spawns a detached background process via double-`fork` + `execvp` (zero zombies, avoids `std::process`).
pub fn spawn_detached(program: &str, args: &[&str]) -> bool {
    let Some(mut argv) = PosixArgv::build(program, args) else {
        return false;
    };
    let argv_ptr = argv.resolve_ptrs();
    // SAFETY: `argv` is prepared before `fork()`; children invoke only async-signal-safe syscalls.
    unsafe {
        let pid = fork();
        if pid < 0 {
            return false;
        }
        if pid == 0 {
            let grand = fork();
            if grand == 0 {
                redirect_stdio_devnull(false);
                let _ = execvp(*argv_ptr, argv_ptr);
                _exit(127);
            }
            _exit(if grand < 0 { 1 } else { 0 });
        }
        let mut status: c_int = 0;
        let _ = waitpid(pid, &mut status, 0);
        status == 0
    }
}

/// Runs a command synchronously with stdio silenced and returns `Ok(())` on exit status 0.
pub fn run_cmd(program: &str, args: &[&str]) -> Result<(), WallpaperError> {
    let mut argv = PosixArgv::build(program, args).ok_or(WallpaperError::CommandFailed)?;
    let argv_ptr = argv.resolve_ptrs();
    // SAFETY: `argv` is prepared before `fork()`; child invokes only async-signal-safe syscalls.
    unsafe {
        let pid = fork();
        if pid < 0 {
            return Err(WallpaperError::CommandFailed);
        }
        if pid == 0 {
            redirect_stdio_devnull(false);
            let _ = execvp(*argv_ptr, argv_ptr);
            _exit(127);
        }
        let mut status: c_int = 0;
        if waitpid(pid, &mut status, 0) < 0 {
            return Err(WallpaperError::CommandFailed);
        }
        if status == 0 {
            Ok(())
        } else {
            Err(WallpaperError::CommandFailed)
        }
    }
}

fn run_cmd_capture_stdout(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut argv = PosixArgv::build(program, args)?;
    let argv_ptr = argv.resolve_ptrs();
    let mut fds = [0 as c_int; 2];
    // SAFETY: `pipe` initializes `fds[0..2]`; child uses only async-signal-safe syscalls.
    unsafe {
        if pipe(fds.as_mut_ptr()) != 0 {
            return None;
        }
        let pid = fork();
        if pid < 0 {
            let _ = close(fds[0]);
            let _ = close(fds[1]);
            return None;
        }
        if pid == 0 {
            let _ = close(fds[0]);
            let _ = dup2(fds[1], 1);
            let _ = close(fds[1]);
            redirect_stdio_devnull(true);
            let _ = execvp(*argv_ptr, argv_ptr);
            _exit(127);
        }
        let _ = close(fds[1]);
        let mut out = Vec::new();
        let mut chunk = [0u8; 1024];
        while out.len() < 64 * 1024 {
            let n = read(fds[0], chunk.as_mut_ptr().cast::<c_void>(), chunk.len());
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n as usize]);
        }
        let _ = close(fds[0]);
        let mut status: c_int = 0;
        if waitpid(pid, &mut status, 0) < 0 || status != 0 {
            return None;
        }
        Some(out)
    }
}

