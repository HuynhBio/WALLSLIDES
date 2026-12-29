//! Windows OS-native networking (`winhttp.dll`), display detection (`user32.dll`),
//! and wallpaper application (`advapi32.dll` + `user32.dll`) via raw FFI (zero external crates).

use core::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use crate::buf::{StackBuf, parse_u64_ascii};
use crate::config::WallpaperStyle;
use crate::platform::{
    CONNECT_TIMEOUT_MS, DEFAULT_USER_AGENT, HttpError, HttpResponse, IO_TIMEOUT_MS,
    WallpaperError, parse_url,
};

type Hinternet = *mut c_void;
type Hkey = *mut c_void;
type Lstatus = i32;
type Dword = u32;
type Bool = i32;
type Word = u16;
type Lpcwstr = *const u16;
type Lpvoid = *mut c_void;

const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: *mut c_void = (-4isize) as *mut c_void;
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const SPI_SETDESKWALLPAPER: Dword = 0x0014;
const SPIF_UPDATEINIFILE: Dword = 0x0001;
const SPIF_SENDCHANGE: Dword = 0x0002;

const HKEY_CURRENT_USER: Hkey = 0x8000_0001usize as Hkey;
const KEY_SET_VALUE: Dword = 0x0002;
const REG_SZ: Dword = 1;
const ERROR_SUCCESS: Lstatus = 0;

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: Dword = 0;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: Dword = 4;
const WINHTTP_FLAG_SECURE: Dword = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: Dword = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: Dword = 0x8000_0000;

const WINHTTP_QUERY_CONTENT_TYPE: Dword = 1;
const WINHTTP_QUERY_CONTENT_LENGTH: Dword = 5;
const WINHTTP_QUERY_STATUS_CODE: Dword = 19;
const WINHTTP_QUERY_CUSTOM: Dword = 65_535;
const WINHTTP_QUERY_FLAG_NUMBER: Dword = 0x2000_0000;

const WIDE_GET: &[u16] = &[b'G' as u16, b'E' as u16, b'T' as u16, 0];
const WIDE_DSMSG: &[u16] = &[
    b'D' as u16,
    b'S' as u16,
    b'M' as u16,
    b's' as u16,
    b'g' as u16,
    0,
];

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(
        psz_agent_w: Lpcwstr,
        dw_access_type: Dword,
        psz_proxy_w: Lpcwstr,
        psz_proxy_bypass_w: Lpcwstr,
        dw_flags: Dword,
    ) -> Hinternet;

    fn WinHttpSetTimeouts(
        h_internet: Hinternet,
        n_resolve_timeout: i32,
        n_connect_timeout: i32,
        n_send_timeout: i32,
        n_receive_timeout: i32,
    ) -> Bool;

    fn WinHttpConnect(
        h_session: Hinternet,
        pswz_server_name: Lpcwstr,
        n_server_port: Word,
        dw_reserved: Dword,
    ) -> Hinternet;

    fn WinHttpOpenRequest(
        h_connect: Hinternet,
        pwsz_verb: Lpcwstr,
        pwsz_object_name: Lpcwstr,
        pwsz_version: Lpcwstr,
        pwsz_referrer: Lpcwstr,
        ppwsz_accept_types: *const Lpcwstr,
        dw_flags: Dword,
    ) -> Hinternet;

    fn WinHttpAddRequestHeaders(
        h_request: Hinternet,
        lpsz_headers: Lpcwstr,
        dw_headers_length: Dword,
        dw_modifiers: Dword,
    ) -> Bool;

    fn WinHttpSendRequest(
        h_request: Hinternet,
        lpsz_headers: Lpcwstr,
        dw_headers_length: Dword,
        lp_optional: Lpvoid,
        dw_optional_length: Dword,
        dw_total_length: Dword,
        dw_context: usize,
    ) -> Bool;

    fn WinHttpReceiveResponse(h_request: Hinternet, lp_reserved: Lpvoid) -> Bool;

    fn WinHttpQueryHeaders(
        h_request: Hinternet,
        dw_info_level: Dword,
        pwsz_name: Lpcwstr,
        lp_buffer: Lpvoid,
        lpdw_buffer_length: *mut Dword,
        lpdw_index: *mut Dword,
    ) -> Bool;

    fn WinHttpQueryDataAvailable(
        h_request: Hinternet,
        lpdw_number_of_bytes_available: *mut Dword,
    ) -> Bool;

    fn WinHttpReadData(
        h_request: Hinternet,
        lp_buffer: Lpvoid,
        dw_number_of_bytes_to_read: Dword,
        lpdw_number_of_bytes_read: *mut Dword,
    ) -> Bool;

    fn WinHttpCloseHandle(h_internet: Hinternet) -> Bool;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetProcessDpiAwarenessContext(value: *mut c_void) -> Bool;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn SystemParametersInfoW(
        ui_action: Dword,
        ui_param: Dword,
        pv_param: Lpvoid,
        f_win_ini: Dword,
    ) -> Bool;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        h_key: Hkey,
        lp_sub_key: Lpcwstr,
        ul_options: Dword,
        sam_desired: Dword,
        phk_result: *mut Hkey,
    ) -> Lstatus;

    fn RegSetValueExW(
        h_key: Hkey,
        lp_value_name: Lpcwstr,
        reserved: Dword,
        dw_type: Dword,
        lp_data: *const u8,
        cb_data: Dword,
    ) -> Lstatus;

    fn RegCloseKey(h_key: Hkey) -> Lstatus;
}

/// RAII wrapper ensuring Windows Registry keys are always closed on scope exit.
struct RegKey(Hkey);

impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was returned by `RegOpenKeyExW` and is owned solely by this guard.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

/// RAII wrapper ensuring WinHTTP handles are always closed on scope exit.
struct WinHttpHandle(Hinternet);

impl WinHttpHandle {
    fn from_raw(raw: Hinternet) -> Option<Self> {
        if raw.is_null() { None } else { Some(Self(raw)) }
    }

    fn as_raw(&self) -> Hinternet {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a valid non-null HINTERNET owned solely by this guard.
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Fixed-capacity stack UTF-16 NUL-terminated buffer for Win32/WinHTTP FFI.
struct WideBuf<const N: usize> {
    buf: [u16; N],
    len: usize,
}

impl<const N: usize> WideBuf<N> {
    const fn new() -> Self {
        Self {
            buf: [0u16; N],
            len: 0,
        }
    }

    #[inline]
    fn push_str(&mut self, s: &str) -> Result<(), HttpError> {
        wide_push_str(&mut self.buf, &mut self.len, s)
    }

    #[inline]
    fn from_str(s: &str) -> Result<Self, HttpError> {
        let mut out = Self::new();
        out.push_str(s)?;
        Ok(out)
    }

    fn as_ptr(&self) -> Lpcwstr {
        self.buf.as_ptr()
    }

    fn as_slice_with_nul(&self) -> &[u16] {
        &self.buf[..=self.len]
    }

    fn from_os_str(s: &std::ffi::OsStr) -> Result<Self, WallpaperError> {
        let mut out = Self::new();
        for unit in s.encode_wide() {
            if unit == 0 || out.len + 1 >= N {
                return Err(WallpaperError::InvalidPath);
            }
            out.buf[out.len] = unit;
            out.len += 1;
        }
        out.buf[out.len] = 0;
        Ok(out)
    }
}

fn wide_push_str(buf: &mut [u16], len: &mut usize, s: &str) -> Result<(), HttpError> {
    for unit in s.encode_utf16() {
        if *len + 1 >= buf.len() {
            return Err(HttpError::InvalidUrl);
        }
        buf[*len] = unit;
        *len += 1;
    }
    buf[*len] = 0;
    Ok(())
}

/// Detects the primary display resolution `(width, height)` in physical pixels after enabling
/// PerMonitorV2 DPI awareness.
pub fn detect_resolution() -> Option<(u32, u32)> {
    // SAFETY: `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` is a documented pseudo-handle constant.
    // Ignoring a false return is safe because DPI awareness may already be set for this process.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // SAFETY: `GetSystemMetrics` is safe to call with `SM_CXSCREEN` and `SM_CYSCREEN`.
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if w > 0 && h > 0 {
        Some((w as u32, h as u32))
    } else {
        None
    }
}

/// Maps [`WallpaperStyle`] to Windows `HKCU\Control Panel\Desktop` `(WallpaperStyle, TileWallpaper)` values.
fn registry_style_values(style: WallpaperStyle) -> (&'static str, &'static str) {
    match style {
        WallpaperStyle::Fill => ("10", "0"),
        WallpaperStyle::Stretch => ("2", "0"),
        WallpaperStyle::Center => ("0", "0"),
        WallpaperStyle::Tile => ("0", "1"),
    }
}

/// Updates `HKCU\Control Panel\Desktop` wallpaper style registry keys and applies `path`
/// via `SystemParametersInfoW(SPI_SETDESKWALLPAPER)`.
pub fn set_wallpaper(path: &Path, style: WallpaperStyle) -> Result<(), WallpaperError> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let mut cwd = std::env::current_dir().map_err(|_| WallpaperError::InvalidPath)?;
        cwd.push(path);
        cwd
    };

    let mut path_wide = WideBuf::<1024>::from_os_str(abs_path.as_os_str())?;
    if path_wide.len == 0 {
        return Err(WallpaperError::InvalidPath);
    }

    apply_registry_style(style)?;

    // SAFETY: `path_wide` is a NUL-terminated UTF-16 path string; `SPI_SETDESKWALLPAPER`
    // reads it synchronously and does not retain the pointer after returning.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            path_wide.buf.as_mut_ptr().cast::<c_void>(),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if ok == 0 {
        Err(WallpaperError::ApplyFailed)
    } else {
        Ok(())
    }
}

fn apply_registry_style(style: WallpaperStyle) -> Result<(), WallpaperError> {
    let subkey =
        WideBuf::<64>::from_str("Control Panel\\Desktop").map_err(|_| WallpaperError::RegistryFailed)?;
    let mut raw_key: Hkey = core::ptr::null_mut();

    // SAFETY: `HKEY_CURRENT_USER` is a predefined root key; `subkey` is NUL-terminated UTF-16.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut raw_key,
        )
    };
    if status != ERROR_SUCCESS || raw_key.is_null() {
        return Err(WallpaperError::RegistryFailed);
    }
    let key = RegKey(raw_key);

    let (wp_style, tile_wp) = registry_style_values(style);
    set_reg_sz(&key, "WallpaperStyle", wp_style)?;
    set_reg_sz(&key, "TileWallpaper", tile_wp)?;
    Ok(())
}

fn set_reg_sz(key: &RegKey, name: &str, value: &str) -> Result<(), WallpaperError> {
    let wide_name = WideBuf::<32>::from_str(name).map_err(|_| WallpaperError::RegistryFailed)?;
    let wide_val = WideBuf::<16>::from_str(value).map_err(|_| WallpaperError::RegistryFailed)?;
    let slice = wide_val.as_slice_with_nul();
    let byte_len = (slice.len() * 2) as Dword;

    // SAFETY: `key.0` is an open HKEY with `KEY_SET_VALUE`; `wide_name` and `slice` are valid
    // NUL-terminated UTF-16 buffers with `byte_len` matching the exact byte size of `slice`.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            wide_name.as_ptr(),
            0,
            REG_SZ,
            slice.as_ptr().cast::<u8>(),
            byte_len,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(WallpaperError::RegistryFailed)
    }
}

/// Executes an HTTP(S) `GET` request via `winhttp.dll`, attaching `User-Agent` and `DSID`
/// and extracting status code, `Content-Type`, `Content-Length`, `DSMsg`, and response body.
pub fn http_get(url: &str, dsid: &str, max_bytes: usize) -> Result<HttpResponse, HttpError> {
    let parsed = parse_url(url)?;

    let ua_wide = WideBuf::<256>::from_str(DEFAULT_USER_AGENT)?;
    let host_wide = WideBuf::<256>::from_str(parsed.host)?;
    let path_wide = WideBuf::<1024>::from_str(parsed.path)?;

    // SAFETY: `ua_wide` is NUL-terminated UTF-16; proxy pointers are null per WinHTTP docs.
    let raw_session = unsafe {
        let h = WinHttpOpen(
            ua_wide.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            core::ptr::null(),
            core::ptr::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                ua_wide.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                core::ptr::null(),
                core::ptr::null(),
                0,
            )
        } else {
            h
        }
    };
    let session = WinHttpHandle::from_raw(raw_session).ok_or(HttpError::InitFailed)?;

    // SAFETY: `session` is a valid WinHTTP session handle.
    unsafe {
        WinHttpSetTimeouts(
            session.as_raw(),
            CONNECT_TIMEOUT_MS as i32,
            CONNECT_TIMEOUT_MS as i32,
            IO_TIMEOUT_MS as i32,
            IO_TIMEOUT_MS as i32,
        );
    }

    // SAFETY: `session` is valid and `host_wide` is NUL-terminated UTF-16.
    let raw_connect =
        unsafe { WinHttpConnect(session.as_raw(), host_wide.as_ptr(), parsed.port, 0) };
    let connect = WinHttpHandle::from_raw(raw_connect).ok_or(HttpError::ConnectFailed)?;

    let flags = if parsed.is_https {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    // SAFETY: `connect` is valid; `WIDE_GET` and `path_wide` are NUL-terminated UTF-16.
    let raw_request = unsafe {
        WinHttpOpenRequest(
            connect.as_raw(),
            WIDE_GET.as_ptr(),
            path_wide.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null(),
            flags,
        )
    };
    let request = WinHttpHandle::from_raw(raw_request).ok_or(HttpError::RequestFailed)?;

    if !dsid.is_empty() && !dsid.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        let mut dsid_hdr = WideBuf::<96>::new();
        dsid_hdr.push_str("DSID: ")?;
        dsid_hdr.push_str(dsid)?;
        dsid_hdr.push_str("\r\n")?;
        // SAFETY: `request` is valid and `dsid_hdr` is NUL-terminated UTF-16 (`u32::MAX` asks WinHTTP to compute length).
        let added = unsafe {
            WinHttpAddRequestHeaders(
                request.as_raw(),
                dsid_hdr.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            )
        };
        if added == 0 {
            return Err(HttpError::RequestFailed);
        }
    }

    // SAFETY: `request` is valid; no additional headers or optional body are passed here.
    let sent = unsafe {
        WinHttpSendRequest(
            request.as_raw(),
            core::ptr::null(),
            0,
            core::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if sent == 0 {
        return Err(HttpError::RequestFailed);
    }

    // SAFETY: `request` was sent successfully.
    let received = unsafe { WinHttpReceiveResponse(request.as_raw(), core::ptr::null_mut()) };
    if received == 0 {
        return Err(HttpError::ResponseReadFailed);
    }

    let status = query_status_code(request.as_raw())?;
    let mut content_type = StackBuf::<128>::new();
    query_header_into_buf(
        request.as_raw(),
        WINHTTP_QUERY_CONTENT_TYPE,
        core::ptr::null(),
        &mut content_type,
    );

    let mut content_length_buf = StackBuf::<32>::new();
    let content_length = if query_header_into_buf(
        request.as_raw(),
        WINHTTP_QUERY_CONTENT_LENGTH,
        core::ptr::null(),
        &mut content_length_buf,
    ) {
        parse_u64_ascii(content_length_buf.as_bytes())
    } else {
        None
    };

    let mut ds_msg = StackBuf::<256>::new();
    query_header_into_buf(
        request.as_raw(),
        WINHTTP_QUERY_CUSTOM,
        WIDE_DSMSG.as_ptr(),
        &mut ds_msg,
    );

    if let Some(cl) = content_length
        && cl > max_bytes as u64
    {
        return Err(HttpError::ResponseTooLarge);
    }

    let initial_cap = content_length
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.min(max_bytes))
        .unwrap_or(0);
    let mut body = Vec::with_capacity(initial_cap);
    let mut chunk = [0u8; 8192];

    loop {
        let mut available: Dword = 0;
        // SAFETY: `request` has a received response and `available` is a valid out-pointer.
        let ok = unsafe { WinHttpQueryDataAvailable(request.as_raw(), &mut available) };
        if ok == 0 {
            return Err(HttpError::ResponseReadFailed);
        }
        if available == 0 {
            break;
        }
        if body.len().saturating_add(available as usize) > max_bytes {
            return Err(HttpError::ResponseTooLarge);
        }

        let mut remaining = available as usize;
        while remaining > 0 {
            let to_read = remaining.min(chunk.len()) as Dword;
            let mut bytes_read: Dword = 0;
            // SAFETY: `chunk` has at least `to_read` writable bytes; `bytes_read` is a valid out-pointer.
            let read_ok = unsafe {
                WinHttpReadData(
                    request.as_raw(),
                    chunk.as_mut_ptr().cast::<c_void>(),
                    to_read,
                    &mut bytes_read,
                )
            };
            if read_ok == 0 {
                return Err(HttpError::ResponseReadFailed);
            }
            if bytes_read == 0 {
                break;
            }
            let n = bytes_read as usize;
            if body.len().saturating_add(n) > max_bytes {
                return Err(HttpError::ResponseTooLarge);
            }
            body.extend_from_slice(&chunk[..n]);
            remaining = remaining.saturating_sub(n);
        }
    }

    Ok(HttpResponse {
        status,
        content_type,
        content_length,
        ds_msg,
        body,
    })
}

fn query_status_code(request: Hinternet) -> Result<u16, HttpError> {
    let mut code: Dword = 0;
    let mut byte_len: Dword = core::mem::size_of::<Dword>() as Dword;
    // SAFETY: `request` has a received response; `code` is a 4-byte aligned DWORD matching `WINHTTP_QUERY_FLAG_NUMBER`.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            core::ptr::null(),
            (&mut code as *mut Dword).cast::<c_void>(),
            &mut byte_len,
            core::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(HttpError::ResponseReadFailed);
    }
    u16::try_from(code).map_err(|_| HttpError::ResponseReadFailed)
}

fn query_header_into_buf<const N: usize>(
    request: Hinternet,
    info_level: Dword,
    custom_name: Lpcwstr,
    out: &mut StackBuf<N>,
) -> bool {
    let mut wide = [0u16; 256];
    let mut byte_len: Dword = core::mem::size_of_val(&wide) as Dword;
    // SAFETY: `wide` provides `byte_len` writable bytes; `custom_name` is either null or NUL-terminated UTF-16.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            info_level,
            custom_name,
            wide.as_mut_ptr().cast::<c_void>(),
            &mut byte_len,
            core::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return false;
    }
    let unit_count = ((byte_len as usize) / 2).min(wide.len());
    decode_utf16_into_stack_buf(&wide[..unit_count], out);
    true
}

fn decode_utf16_into_stack_buf<const N: usize>(units: &[u16], out: &mut StackBuf<N>) {
    out.clear();
    let trimmed_len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let mut utf8_tmp = [0u8; 4];
    for decoded in char::decode_utf16(units[..trimmed_len].iter().copied()) {
        let ch = decoded.unwrap_or('\u{FFFD}');
        let s = ch.encode_utf8(&mut utf8_tmp);
        if out.push_str(s).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_buf_encodes_nul_terminated_utf16() {
        let wb = WideBuf::<16>::from_str("GET").unwrap();
        assert_eq!(&wb.buf[..4], &[b'G' as u16, b'E' as u16, b'T' as u16, 0]);
        assert!(WideBuf::<3>::from_str("GET").is_err());
    }

    #[test]
    fn registry_style_mapping_matches_windows_desktop_values() {
        assert_eq!(registry_style_values(WallpaperStyle::Fill), ("10", "0"));
        assert_eq!(registry_style_values(WallpaperStyle::Stretch), ("2", "0"));
        assert_eq!(registry_style_values(WallpaperStyle::Center), ("0", "0"));
        assert_eq!(registry_style_values(WallpaperStyle::Tile), ("0", "1"));
    }

    #[test]
    fn detect_resolution_returns_positive_dimensions_on_desktop() {
        if let Some((w, h)) = detect_resolution() {
            assert!(w > 0 && h > 0);
        }
    }

    #[test]
    fn decode_utf16_populates_stack_buf_safely() {
        let units: Vec<u16> = "image/jpeg\0ignored".encode_utf16().collect();
        let mut out = StackBuf::<32>::new();
        decode_utf16_into_stack_buf(&units, &mut out);
        assert_eq!(out.as_str(), "image/jpeg");

        let mut tiny = StackBuf::<5>::new();
        decode_utf16_into_stack_buf(&units, &mut tiny);
        assert_eq!(tiny.as_str(), "image");
    }
}

