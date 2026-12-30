//! Cross-platform OS-native abstraction layer, shared HTTP logic, display parsing, and wallpaper dispatch.

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) mod linux;

use std::path::Path;

use crate::buf::{BufOverflow, StackBuf, parse_u32_ascii, parse_u64_ascii};
use crate::config::WallpaperStyle;

/// Browser-like User-Agent required by WallpapersWide.com.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Upper bound on RSS feed response size (2 MiB).
pub const MAX_RSS_BYTES: usize = 2 * 1024 * 1024;

/// Upper bound on downloaded wallpaper `.jpg` size (32 MiB).
pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// Network connect timeout in milliseconds.
pub const CONNECT_TIMEOUT_MS: u32 = 10_000;

/// Network send/receive timeout in milliseconds.
pub const IO_TIMEOUT_MS: u32 = 20_000;

/// Fallback display resolution when OS detection fails.
pub const FALLBACK_RESOLUTION: &str = "1920x1080";

/// Zero-copy parsed HTTP(S) URL components.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct ParsedUrl<'a> {
    pub is_https: bool,
    pub host: &'a str,
    pub port: u16,
    pub path: &'a str,
}

/// Raw HTTP response returned by an OS-native networking backend.
#[cfg_attr(test, derive(Debug))]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: StackBuf<128>,
    pub content_length: Option<u64>,
    pub ds_msg: StackBuf<256>,
    pub body: Vec<u8>,
}

/// Errors produced by OS-native networking and response validation.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum HttpError {
    InvalidUrl,
    #[allow(dead_code)] // Returned on Linux if libcurl.so.4 cannot be dlopen'd
    LibraryLoadFailed,
    InitFailed,
    #[allow(dead_code)] // Returned on Windows WinHttpConnect failure
    ConnectFailed,
    RequestFailed,
    ResponseReadFailed,
    ResponseTooLarge,
    HttpStatus(u16),
    RateLimited(StackBuf<256>),
    InvalidContentType,
    EmptyContent,
    InvalidJpeg,
}

/// Errors produced while applying a desktop wallpaper.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum WallpaperError {
    InvalidPath,
    #[allow(dead_code)] // Returned on Windows if HKCU Registry update fails
    RegistryFailed,
    #[allow(dead_code)] // Returned on Windows SystemParametersInfoW failure
    ApplyFailed,
    #[allow(dead_code)] // Returned on Linux if wallpaper setter command fails
    CommandFailed,
}

/// Linux desktop environment family selected from `$WAYLAND_DISPLAY` and `$XDG_CURRENT_DESKTOP`.
#[allow(dead_code)] // Used on Linux backend and cross-platform unit tests
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum LinuxDesktop {
    Gnome,
    Cinnamon,
    Kde,
    Xfce,
    WaylandWlroots,
    X11Minimal,
}

/// Platform operations trait implemented by each OS backend.
pub trait Platform {
    /// Performs an HTTP(S) `GET` request with `User-Agent` and optional `DSID` header.
    fn http_get(&self, url: &str, dsid: &str, max_bytes: usize) -> Result<HttpResponse, HttpError>;

    /// Detects the primary display resolution `(width, height)` in physical pixels.
    fn detect_resolution(&self) -> Option<(u32, u32)>;

    /// Sets the desktop wallpaper to the given image file path using the specified fit style.
    fn set_wallpaper(&self, path: &Path, style: WallpaperStyle) -> Result<(), WallpaperError>;
}

/// Zero-sized handle to the active operating system's native backend.
#[derive(Clone, Copy, Default)]
pub struct NativePlatform;

impl Platform for NativePlatform {
    fn http_get(&self, url: &str, dsid: &str, max_bytes: usize) -> Result<HttpResponse, HttpError> {
        #[cfg(target_os = "windows")]
        {
            windows::http_get(url, dsid, max_bytes)
        }
        #[cfg(target_os = "linux")]
        {
            linux::http_get(url, dsid, max_bytes)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = (url, dsid, max_bytes);
            Err(HttpError::InitFailed)
        }
    }

    fn detect_resolution(&self) -> Option<(u32, u32)> {
        #[cfg(target_os = "windows")]
        {
            windows::detect_resolution()
        }
        #[cfg(target_os = "linux")]
        {
            linux::detect_resolution()
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            None
        }
    }

    fn set_wallpaper(&self, path: &Path, style: WallpaperStyle) -> Result<(), WallpaperError> {
        #[cfg(target_os = "windows")]
        {
            windows::set_wallpaper(path, style)
        }
        #[cfg(target_os = "linux")]
        {
            linux::set_wallpaper(path, style)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = (path, style);
            Err(WallpaperError::ApplyFailed)
        }
    }
}

/// Formats `(width, height)` as `"WIDTHxHEIGHT"` into a stack buffer without `core::fmt`.
pub fn format_resolution(width: u32, height: u32, out: &mut StackBuf<32>) -> Result<(), BufOverflow> {
    out.clear();
    out.push_u32(width)?;
    out.push_byte(b'x')?;
    out.push_u32(height)
}

/// Resolves `"auto"` using `platform.detect_resolution()` (falling back to `"1920x1080"`),
/// or copies an explicit configured resolution into `out`.
pub fn resolve_resolution<P: Platform>(
    platform: &P,
    configured: &str,
    out: &mut StackBuf<32>,
) {
    out.clear();
    if configured.eq_ignore_ascii_case("auto") {
        if let Some((w, h)) = platform.detect_resolution()
            && w > 0
            && h > 0
            && format_resolution(w, h, out).is_ok()
        {
            return;
        }
        let _ = out.push_str(FALLBACK_RESOLUTION);
    } else if out.push_str(configured).is_err() {
        out.clear();
        let _ = out.push_str(FALLBACK_RESOLUTION);
    }
}

/// Parses a single `/sys/class/drm/card*-*/modes` line (e.g. `"2560x1440"` or `"1920x1080i"`).
#[allow(dead_code)] // Used on Linux DRM reader and unit tests
#[must_use]
pub fn parse_drm_mode_line(line: &str) -> Option<(u32, u32)> {
    let trimmed = line.trim_ascii();
    let bytes = trimmed.as_bytes();
    let x_pos = bytes.iter().position(|&b| b == b'x')?;
    let w = parse_u32_ascii(&bytes[..x_pos])?;
    // Trim trailing mode flags such as 'i' (interlaced) or 'p' after height digits.
    let rest = &bytes[x_pos + 1..];
    let digit_end = rest
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    let h = parse_u32_ascii(&rest[..digit_end])?;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

/// Determines the target Linux wallpaper setter strategy from environment variables.
#[allow(dead_code)] // Used on Linux wallpaper setter and unit tests
#[must_use]
pub fn select_linux_desktop(
    wayland_display: Option<&str>,
    xdg_current_desktop: Option<&str>,
) -> LinuxDesktop {
    let desktop = xdg_current_desktop.unwrap_or("").as_bytes();
    if contains_ascii_ignore_case(desktop, b"cinnamon") {
        return LinuxDesktop::Cinnamon;
    }
    if contains_ascii_ignore_case(desktop, b"gnome")
        || contains_ascii_ignore_case(desktop, b"ubuntu")
        || contains_ascii_ignore_case(desktop, b"unity")
        || contains_ascii_ignore_case(desktop, b"budgie")
    {
        return LinuxDesktop::Gnome;
    }
    if contains_ascii_ignore_case(desktop, b"kde") || contains_ascii_ignore_case(desktop, b"plasma")
    {
        return LinuxDesktop::Kde;
    }
    if contains_ascii_ignore_case(desktop, b"xfce") {
        return LinuxDesktop::Xfce;
    }
    if wayland_display.is_some_and(|v| !v.is_empty())
        || contains_ascii_ignore_case(desktop, b"sway")
        || contains_ascii_ignore_case(desktop, b"hyprland")
        || contains_ascii_ignore_case(desktop, b"niri")
    {
        return LinuxDesktop::WaylandWlroots;
    }
    LinuxDesktop::X11Minimal
}

/// Parses an `http://` or `https://` URL into host, port, and path slices without allocating.
pub fn parse_url(url: &str) -> Result<ParsedUrl<'_>, HttpError> {
    let trimmed = url.trim_ascii();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(HttpError::InvalidUrl);
    };

    if rest.is_empty() || rest.bytes().any(|b| b <= 0x20 || b >= 0x7F) {
        return Err(HttpError::InvalidUrl);
    }

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    if authority.is_empty() {
        return Err(HttpError::InvalidUrl);
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((h, port_str)) if !port_str.is_empty() => {
            let parsed_port = parse_u32_ascii(port_str.as_bytes())
                .and_then(|p| u16::try_from(p).ok())
                .filter(|&p| p > 0)
                .ok_or(HttpError::InvalidUrl)?;
            (h, parsed_port)
        }
        Some(_) => return Err(HttpError::InvalidUrl),
        None => (authority, if is_https { 443 } else { 80 }),
    };

    if host.is_empty() {
        return Err(HttpError::InvalidUrl);
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path,
    })
}

/// Parses a single HTTP response header line (e.g. `"Content-Type: image/jpeg\r\n"`)
/// and updates tracked response metadata.
///
/// Resets tracked headers when a new `"HTTP/"` status line starts (e.g. after redirects).
#[allow(dead_code)] // Used by Linux libcurl header callback and unit tests
pub fn parse_header_line(
    line: &[u8],
    content_type: &mut StackBuf<128>,
    content_length: &mut Option<u64>,
    ds_msg: &mut StackBuf<256>,
) {
    let trimmed = trim_http_ws(line);
    if trimmed.is_empty() {
        return;
    }
    if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case(b"HTTP/") {
        content_type.clear();
        *content_length = None;
        ds_msg.clear();
        return;
    }
    let Some(colon) = trimmed.iter().position(|&b| b == b':') else {
        return;
    };
    let name = trim_http_ws(&trimmed[..colon]);
    let value = trim_http_ws(&trimmed[colon + 1..]);

    if name.eq_ignore_ascii_case(b"content-type") {
        copy_truncated_utf8(value, content_type);
    } else if name.eq_ignore_ascii_case(b"content-length") {
        *content_length = parse_u64_ascii(value);
    } else if name.eq_ignore_ascii_case(b"dsmsg") {
        copy_truncated_utf8(value, ds_msg);
    }
}

/// Validates an RSS XML HTTP response, checking for `DSMsg` rate-limiting and `200 OK`.
pub fn validate_rss_response(resp: &HttpResponse) -> Result<(), HttpError> {
    if !resp.ds_msg.is_empty() {
        return Err(HttpError::RateLimited(resp.ds_msg));
    }
    if resp.status != 200 {
        return Err(HttpError::HttpStatus(resp.status));
    }
    if resp.body.is_empty() {
        return Err(HttpError::EmptyContent);
    }
    Ok(())
}

/// Validates a downloaded wallpaper `.jpg` HTTP response:
/// - Rejects responses containing a non-empty `DSMsg` rate-limit header.
/// - Requires HTTP status `200 OK`.
/// - Requires `Content-Type` to contain `image/jpeg` (ASCII case-insensitive).
/// - Requires non-zero `Content-Length` (if present) and non-empty body.
/// - Verifies JPEG SOI magic bytes (`0xFF 0xD8`).
pub fn validate_jpeg_response(resp: &HttpResponse) -> Result<(), HttpError> {
    if !resp.ds_msg.is_empty() {
        return Err(HttpError::RateLimited(resp.ds_msg));
    }
    if resp.status != 200 {
        return Err(HttpError::HttpStatus(resp.status));
    }
    if !contains_ascii_ignore_case(resp.content_type.as_bytes(), b"image/jpeg") {
        return Err(HttpError::InvalidContentType);
    }
    if matches!(resp.content_length, Some(0)) || resp.body.is_empty() {
        return Err(HttpError::EmptyContent);
    }
    if !is_jpeg_bytes(&resp.body) {
        return Err(HttpError::InvalidJpeg);
    }
    Ok(())
}

/// Fetches and validates an RSS XML feed using the given [`Platform`] backend.
pub fn fetch_rss<P: Platform>(platform: &P, url: &str, dsid: &str) -> Result<Vec<u8>, HttpError> {
    let resp = platform.http_get(url, dsid, MAX_RSS_BYTES)?;
    validate_rss_response(&resp)?;
    Ok(resp.body)
}

/// Downloads and validates a `.jpg` wallpaper image using the given [`Platform`] backend.
pub fn download_jpeg<P: Platform>(
    platform: &P,
    url: &str,
    dsid: &str,
) -> Result<Vec<u8>, HttpError> {
    let resp = platform.http_get(url, dsid, MAX_IMAGE_BYTES)?;
    validate_jpeg_response(&resp)?;
    Ok(resp.body)
}

/// Returns `true` when `bytes` begins with the JPEG Start-Of-Image marker (`0xFF 0xD8`).
#[must_use]
pub fn is_jpeg_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8
}

/// ASCII case-insensitive substring match without allocations.
#[must_use]
pub fn contains_ascii_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[allow(dead_code)] // Used by parse_header_line
fn copy_truncated_utf8<const N: usize>(bytes: &[u8], out: &mut StackBuf<N>) {
    out.clear();
    let max = bytes.len().min(N);
    let mut end = max;
    while end > 0 && core::str::from_utf8(&bytes[..end]).is_err() {
        end -= 1;
    }
    let _ = out.push_bytes(&bytes[..end]);
}

#[allow(dead_code)] // Used by parse_header_line
fn trim_http_ws(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_jpeg_response() -> HttpResponse {
        HttpResponse {
            status: 200,
            content_type: StackBuf::from_str_checked("image/jpeg").unwrap(),
            content_length: Some(4),
            ds_msg: StackBuf::new(),
            body: vec![0xFF, 0xD8, 0xFF, 0xD9],
        }
    }

    #[test]
    fn parse_url_supports_https_http_and_ports() {
        let u = parse_url("https://wallpaperswide.com/rss/top-ds_wallpapers-r-1920x1080-p-1")
            .unwrap();
        assert!(u.is_https);
        assert_eq!(u.host, "wallpaperswide.com");
        assert_eq!(u.port, 443);
        assert_eq!(u.path, "/rss/top-ds_wallpapers-r-1920x1080-p-1");

        let custom = parse_url("http://127.0.0.1:8080/test.jpg").unwrap();
        assert!(!custom.is_https);
        assert_eq!(custom.host, "127.0.0.1");
        assert_eq!(custom.port, 8080);
        assert_eq!(custom.path, "/test.jpg");

        let root = parse_url("https://wallpaperswide.com").unwrap();
        assert_eq!(root.path, "/");

        assert_eq!(parse_url("ftp://example.com/a"), Err(HttpError::InvalidUrl));
        assert_eq!(parse_url("https:///nohost"), Err(HttpError::InvalidUrl));
        assert_eq!(parse_url("https://host:0/a"), Err(HttpError::InvalidUrl));
        assert_eq!(parse_url("https://host:99999/a"), Err(HttpError::InvalidUrl));
    }

    #[test]
    fn parse_header_line_extracts_headers_and_resets_on_redirect() {
        let mut ct = StackBuf::<128>::new();
        let mut cl = None;
        let mut ds = StackBuf::<256>::new();

        parse_header_line(b"HTTP/1.1 302 Found\r\n", &mut ct, &mut cl, &mut ds);
        parse_header_line(b"Content-Type: text/html\r\n", &mut ct, &mut cl, &mut ds);
        parse_header_line(b"Content-Length: 123\r\n", &mut ct, &mut cl, &mut ds);

        parse_header_line(b"HTTP/2 200\r\n", &mut ct, &mut cl, &mut ds);
        assert!(ct.is_empty());
        assert_eq!(cl, None);

        parse_header_line(
            b"content-type: IMAGE/JPEG; charset=binary\r\n",
            &mut ct,
            &mut cl,
            &mut ds,
        );
        parse_header_line(b"Content-Length: 524288\r\n", &mut ct, &mut cl, &mut ds);
        parse_header_line(
            b"DSMsg: Daily download ratio exceeded\r\n",
            &mut ct,
            &mut cl,
            &mut ds,
        );

        assert_eq!(ct.as_str(), "IMAGE/JPEG; charset=binary");
        assert_eq!(cl, Some(524_288));
        assert_eq!(ds.as_str(), "Daily download ratio exceeded");
    }

    #[test]
    fn validate_jpeg_response_enforces_status_type_length_magic_and_dsmsg() {
        let ok = sample_jpeg_response();
        assert_eq!(validate_jpeg_response(&ok), Ok(()));

        let mut limited = sample_jpeg_response();
        limited
            .ds_msg
            .push_str("Daily download ratio exceeded")
            .unwrap();
        assert_eq!(
            validate_jpeg_response(&limited),
            Err(HttpError::RateLimited(limited.ds_msg))
        );

        let mut not_found = sample_jpeg_response();
        not_found.status = 404;
        assert_eq!(
            validate_jpeg_response(&not_found),
            Err(HttpError::HttpStatus(404))
        );

        let mut html = sample_jpeg_response();
        html.content_type = StackBuf::from_str_checked("text/html").unwrap();
        assert_eq!(
            validate_jpeg_response(&html),
            Err(HttpError::InvalidContentType)
        );

        let mut zero_len = sample_jpeg_response();
        zero_len.content_length = Some(0);
        assert_eq!(
            validate_jpeg_response(&zero_len),
            Err(HttpError::EmptyContent)
        );

        let mut bad_body = sample_jpeg_response();
        bad_body.body = b"<html>error</html>".to_vec();
        assert_eq!(
            validate_jpeg_response(&bad_body),
            Err(HttpError::InvalidJpeg)
        );
    }

    #[test]
    fn validate_rss_response_checks_dsmsg_status_and_body() {
        let ok = HttpResponse {
            status: 200,
            content_type: StackBuf::from_str_checked("application/rss+xml").unwrap(),
            content_length: Some(12),
            ds_msg: StackBuf::new(),
            body: b"<rss></rss>".to_vec(),
        };
        assert_eq!(validate_rss_response(&ok), Ok(()));

        let mut empty = ok;
        empty.body.clear();
        assert_eq!(validate_rss_response(&empty), Err(HttpError::EmptyContent));
    }

    #[test]
    fn parse_drm_mode_line_handles_standard_and_interlaced_modes() {
        assert_eq!(parse_drm_mode_line("2560x1440\n"), Some((2560, 1440)));
        assert_eq!(parse_drm_mode_line("1920x1080i"), Some((1920, 1080)));
        assert_eq!(parse_drm_mode_line("3840x2160p"), Some((3840, 2160)));
        assert_eq!(parse_drm_mode_line("0x1080"), None);
        assert_eq!(parse_drm_mode_line("invalid"), None);
    }

    #[test]
    fn select_linux_desktop_maps_environments_correctly() {
        assert_eq!(
            select_linux_desktop(Some("wayland-0"), Some("Hyprland")),
            LinuxDesktop::WaylandWlroots
        );
        assert_eq!(
            select_linux_desktop(Some("wayland-0"), Some("ubuntu:GNOME")),
            LinuxDesktop::Gnome
        );
        assert_eq!(
            select_linux_desktop(None, Some("X-Cinnamon")),
            LinuxDesktop::Cinnamon
        );
        assert_eq!(
            select_linux_desktop(Some("wayland-0"), Some("KDE")),
            LinuxDesktop::Kde
        );
        assert_eq!(select_linux_desktop(None, Some("XFCE")), LinuxDesktop::Xfce);
        assert_eq!(select_linux_desktop(None, Some("i3")), LinuxDesktop::X11Minimal);
    }

    struct MockPlatform {
        response: fn() -> HttpResponse,
        resolution: Option<(u32, u32)>,
    }

    impl Platform for MockPlatform {
        fn http_get(
            &self,
            _url: &str,
            _dsid: &str,
            _max_bytes: usize,
        ) -> Result<HttpResponse, HttpError> {
            Ok((self.response)())
        }

        fn detect_resolution(&self) -> Option<(u32, u32)> {
            self.resolution
        }

        fn set_wallpaper(&self, _path: &Path, _style: WallpaperStyle) -> Result<(), WallpaperError> {
            Ok(())
        }
    }

    #[test]
    fn download_jpeg_and_resolve_resolution_via_platform_trait() {
        let mock = MockPlatform {
            response: sample_jpeg_response,
            resolution: Some((2560, 1440)),
        };
        let bytes =
            download_jpeg(&mock, "https://wallpaperswide.com/download/a.jpg", "deadbeef").unwrap();
        assert_eq!(bytes, vec![0xFF, 0xD8, 0xFF, 0xD9]);

        let mut res = StackBuf::<32>::new();
        resolve_resolution(&mock, "auto", &mut res);
        assert_eq!(res.as_str(), "2560x1440");

        resolve_resolution(&mock, "3840x2160", &mut res);
        assert_eq!(res.as_str(), "3840x2160");

        let no_res = MockPlatform {
            response: sample_jpeg_response,
            resolution: None,
        };
        resolve_resolution(&no_res, "auto", &mut res);
        assert_eq!(res.as_str(), FALLBACK_RESOLUTION);
    }
}
