//! Lightweight zero-allocation `config.ini` (`key=value`) parser, serializer, and OS path helpers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::buf::{BufOverflow, StackBuf, parse_u32_ascii};
use crate::rng::{Xorshift64, is_valid_dsid};
use crate::rss::{RssMode, is_valid_resolution};

/// Minimum allowed wallpaper rotation interval in minutes.
pub const MIN_INTERVAL_MINUTES: u32 = 1;
/// Maximum allowed wallpaper rotation interval in minutes (7 days).
pub const MAX_INTERVAL_MINUTES: u32 = 10_080;
/// Default wallpaper rotation interval in minutes.
pub const DEFAULT_INTERVAL_MINUTES: u32 = 30;

/// Configured wallpaper feed source mode.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum FeedMode {
    Top,
    Latest,
    Random,
    Favorites,
    Category,
}

impl FeedMode {
    /// Returns the canonical lowercase INI/CLI representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Latest => "latest",
            Self::Random => "random",
            Self::Favorites => "favorites",
            Self::Category => "category",
        }
    }

    /// Parses an ASCII case-insensitive mode name.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.eq_ignore_ascii_case(b"top") {
            Some(Self::Top)
        } else if bytes.eq_ignore_ascii_case(b"latest") {
            Some(Self::Latest)
        } else if bytes.eq_ignore_ascii_case(b"random") {
            Some(Self::Random)
        } else if bytes.eq_ignore_ascii_case(b"favorites") {
            Some(Self::Favorites)
        } else if bytes.eq_ignore_ascii_case(b"category") {
            Some(Self::Category)
        } else {
            None
        }
    }
}

/// Wallpaper display fitting mode.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum WallpaperStyle {
    Fill,
    Stretch,
    Center,
    Tile,
}

impl WallpaperStyle {
    /// Returns the canonical lowercase INI/CLI representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stretch => "stretch",
            Self::Center => "center",
            Self::Tile => "tile",
        }
    }

    /// Parses an ASCII case-insensitive style name.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.eq_ignore_ascii_case(b"fill") {
            Some(Self::Fill)
        } else if bytes.eq_ignore_ascii_case(b"stretch") {
            Some(Self::Stretch)
        } else if bytes.eq_ignore_ascii_case(b"center") {
            Some(Self::Center)
        } else if bytes.eq_ignore_ascii_case(b"tile") {
            Some(Self::Tile)
        } else {
            None
        }
    }
}

/// UI and System Tray display language.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Language {
    Vi,
    En,
}

impl Language {
    /// Returns the canonical lowercase INI/CLI language code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vi => "vi",
            Self::En => "en",
        }
    }

    /// Parses an ASCII case-insensitive language code (`vi` or `en`).
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.eq_ignore_ascii_case(b"vi") || bytes.eq_ignore_ascii_case(b"vn") {
            Some(Self::Vi)
        } else if bytes.eq_ignore_ascii_case(b"en") {
            Some(Self::En)
        } else {
            None
        }
    }
}

/// Errors returned while loading or saving `config.ini`.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum ConfigError {
    Io,
    BufferOverflow,
}

impl From<BufOverflow> for ConfigError {
    fn from(_: BufOverflow) -> Self {
        Self::BufferOverflow
    }
}

/// Application configuration persisted as flat `key=value` lines in `config.ini`.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Config {
    pub mode: FeedMode,
    pub category: StackBuf<64>,
    pub username: StackBuf<64>,
    pub resolution: StackBuf<32>,
    pub style: WallpaperStyle,
    pub interval_minutes: u32,
    pub auto_change: bool,
    pub autostart: bool,
    pub page: u32,
    pub dsid: StackBuf<32>,
    pub lang: Language,
}

impl Default for Config {
    fn default() -> Self {
        let mut category = StackBuf::<64>::new();
        let _ = category.push_str("Nature");
        let mut resolution = StackBuf::<32>::new();
        let _ = resolution.push_str("auto");
        Self {
            mode: FeedMode::Category,
            category,
            username: StackBuf::new(),
            resolution,
            style: WallpaperStyle::Fill,
            interval_minutes: DEFAULT_INTERVAL_MINUTES,
            auto_change: true,
            autostart: false,
            page: 1,
            dsid: StackBuf::new(),
            lang: Language::Vi,
        }
    }
}

impl Config {
    /// Returns the borrowed [`RssMode`] corresponding to the current configuration.
    #[must_use]
    pub fn rss_mode(&self) -> RssMode<'_> {
        match self.mode {
            FeedMode::Top => RssMode::Top,
            FeedMode::Latest => RssMode::Latest,
            FeedMode::Random => RssMode::Random,
            FeedMode::Favorites => RssMode::Favorites(self.username.as_str()),
            FeedMode::Category => RssMode::Category(self.category.as_str()),
        }
    }

    /// Ensures `dsid` holds a valid 32-char hex token, generating one if absent or invalid.
    ///
    /// Returns `true` if a new `DSID` was generated and should be persisted.
    pub fn ensure_dsid(&mut self, rng: &mut Xorshift64) -> bool {
        if is_valid_dsid(self.dsid.as_str()) {
            return false;
        }
        self.dsid = rng.gen_dsid();
        true
    }

    /// Parses flat `key=value` INI bytes into a [`Config`], falling back to defaults for
    /// omitted or invalid fields.
    #[must_use]
    pub fn parse(input: &[u8]) -> Self {
        let mut cfg = Self::default();
        // Strip optional UTF-8 BOM.
        let data = input.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(input);

        for raw_line in data.split(|&b| b == b'\n') {
            let line = trim_ws(raw_line);
            if line.is_empty() || line[0] == b'#' || line[0] == b';' || line[0] == b'[' {
                continue;
            }
            let Some(eq_pos) = line.iter().position(|&b| b == b'=') else {
                continue;
            };
            let key = trim_ws(&line[..eq_pos]);
            let val = trim_ws(&line[eq_pos + 1..]);

            if key.eq_ignore_ascii_case(b"mode") {
                if let Some(m) = FeedMode::parse(val) {
                    cfg.mode = m;
                }
            } else if key.eq_ignore_ascii_case(b"category") {
                if let Ok(s) = core::str::from_utf8(val)
                    && !s.is_empty()
                    && let Ok(buf) = StackBuf::<64>::from_str_checked(s)
                {
                    cfg.category = buf;
                }
            } else if key.eq_ignore_ascii_case(b"username") {
                if let Ok(s) = core::str::from_utf8(val)
                    && let Ok(buf) = StackBuf::<64>::from_str_checked(s)
                {
                    cfg.username = buf;
                }
            } else if key.eq_ignore_ascii_case(b"resolution") {
                if let Ok(s) = core::str::from_utf8(val)
                    && (s.eq_ignore_ascii_case("auto") || is_valid_resolution(s))
                    && let Ok(buf) = StackBuf::<32>::from_str_checked(s)
                {
                    cfg.resolution = buf;
                }
            } else if key.eq_ignore_ascii_case(b"style") {
                if let Some(st) = WallpaperStyle::parse(val) {
                    cfg.style = st;
                }
            } else if key.eq_ignore_ascii_case(b"interval_minutes")
                || key.eq_ignore_ascii_case(b"interval")
            {
                if let Some(mins) = parse_u32_ascii(val) {
                    cfg.interval_minutes = mins.clamp(MIN_INTERVAL_MINUTES, MAX_INTERVAL_MINUTES);
                }
            } else if key.eq_ignore_ascii_case(b"auto_change") {
                if let Some(b) = parse_bool_ascii(val) {
                    cfg.auto_change = b;
                }
            } else if key.eq_ignore_ascii_case(b"autostart") {
                if let Some(b) = parse_bool_ascii(val) {
                    cfg.autostart = b;
                }
            } else if key.eq_ignore_ascii_case(b"page") {
                if let Some(p) = parse_u32_ascii(val)
                    && p >= 1
                {
                    cfg.page = p;
                }
            } else if key.eq_ignore_ascii_case(b"dsid")
                && let Ok(s) = core::str::from_utf8(val)
                && is_valid_dsid(s)
                && let Ok(buf) = StackBuf::<32>::from_str_checked(s)
            {
                cfg.dsid = buf;
            } else if key.eq_ignore_ascii_case(b"lang")
                && let Some(l) = Language::parse(val)
            {
                cfg.lang = l;
            }
        }
        cfg
    }

    /// Serializes the configuration into `out` as flat `key=value` lines without `core::fmt`.
    pub fn serialize<const N: usize>(&self, out: &mut StackBuf<N>) -> Result<(), BufOverflow> {
        out.clear();
        write_kv_str(out, "mode", self.mode.as_str())?;
        write_kv_str(out, "category", self.category.as_str())?;
        write_kv_str(out, "username", self.username.as_str())?;
        write_kv_str(out, "resolution", self.resolution.as_str())?;
        write_kv_str(out, "style", self.style.as_str())?;
        write_kv_u32(out, "interval_minutes", self.interval_minutes)?;
        write_kv_bool(out, "auto_change", self.auto_change)?;
        write_kv_bool(out, "autostart", self.autostart)?;
        write_kv_u32(out, "page", self.page)?;
        write_kv_str(out, "dsid", self.dsid.as_str())?;
        write_kv_str(out, "lang", self.lang.as_str())?;
        Ok(())
    }

    /// Loads `config.ini` from `path`, returning [`Config::default()`] if the file does not exist.
    pub fn load_or_default(path: &Path) -> Result<Self, ConfigError> {
        match fs::read(path) {
            Ok(bytes) => Ok(Self::parse(&bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(ConfigError::Io),
        }
    }

    /// Persists `config.ini` to `path`, creating parent directories as needed.
    pub fn save_to_path(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|_| ConfigError::Io)?;
        }
        let mut buf = StackBuf::<1024>::new();
        self.serialize(&mut buf)?;
        fs::write(path, buf.as_bytes()).map_err(|_| ConfigError::Io)
    }
}

/// Returns the default OS-specific path for `config.ini`.
#[cfg(target_os = "windows")]
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    let mut dir = default_cache_dir()?;
    dir.push("config.ini");
    Some(dir)
}

/// Returns the default OS-specific path for `config.ini` (`~/.config/wallslides/config.ini`).
#[cfg(target_os = "linux")]
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        let mut p = PathBuf::from(xdg);
        p.push("wallslides");
        p.push("config.ini");
        return Some(p);
    }
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    let mut p = PathBuf::from(home);
    p.push(".config");
    p.push("wallslides");
    p.push("config.ini");
    Some(p)
}

/// Fallback default config path on non-Windows/non-Linux targets.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    let mut p = PathBuf::from(home);
    p.push(".config");
    p.push("wallslides");
    p.push("config.ini");
    Some(p)
}

/// Returns the default OS-specific cache directory (`%LOCALAPPDATA%\WallSlides` on Windows).
#[cfg(target_os = "windows")]
#[must_use]
pub fn default_cache_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    if local.is_empty() {
        return None;
    }
    let mut p = PathBuf::from(local);
    p.push("WallSlides");
    Some(p)
}

/// Returns the default OS-specific cache directory (`~/.cache/wallslides` on Linux).
#[cfg(target_os = "linux")]
#[allow(dead_code)] // Used in Phase 3 cache/prefetch engine
#[must_use]
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        let mut p = PathBuf::from(xdg);
        p.push("wallslides");
        return Some(p);
    }
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    let mut p = PathBuf::from(home);
    p.push(".cache");
    p.push("wallslides");
    Some(p)
}

/// Fallback default cache directory on non-Windows/non-Linux targets.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
#[allow(dead_code)]
#[must_use]
pub fn default_cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    let mut p = PathBuf::from(home);
    p.push(".cache");
    p.push("wallslides");
    Some(p)
}

fn write_kv_str<const N: usize>(
    out: &mut StackBuf<N>,
    key: &str,
    val: &str,
) -> Result<(), BufOverflow> {
    out.push_str(key)?;
    out.push_byte(b'=')?;
    out.push_str(val)?;
    out.push_byte(b'\n')
}

fn write_kv_u32<const N: usize>(
    out: &mut StackBuf<N>,
    key: &str,
    val: u32,
) -> Result<(), BufOverflow> {
    out.push_str(key)?;
    out.push_byte(b'=')?;
    out.push_u32(val)?;
    out.push_byte(b'\n')
}

fn write_kv_bool<const N: usize>(
    out: &mut StackBuf<N>,
    key: &str,
    val: bool,
) -> Result<(), BufOverflow> {
    out.push_str(key)?;
    out.push_byte(b'=')?;
    out.push_bool(val)?;
    out.push_byte(b'\n')
}

fn trim_ws(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if matches!(first, b' ' | b'\t' | b'\r') {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if matches!(last, b' ' | b'\t' | b'\r') {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn parse_bool_ascii(bytes: &[u8]) -> Option<bool> {
    if bytes.eq_ignore_ascii_case(b"true")
        || bytes == b"1"
        || bytes.eq_ignore_ascii_case(b"yes")
        || bytes.eq_ignore_ascii_case(b"on")
    {
        Some(true)
    } else if bytes.eq_ignore_ascii_case(b"false")
        || bytes == b"0"
        || bytes.eq_ignore_ascii_case(b"no")
        || bytes.eq_ignore_ascii_case(b"off")
    {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_serialize_roundtrip() {
        let raw = b"\xEF\xBB\xBF# WallSlides config\r\n\
            [general]\r\n\
            mode = favorites\r\n\
            category = Black and White\r\n\
            username = alice_99\r\n\
            resolution = 2560x1440\r\n\
            style = stretch\r\n\
            interval_minutes = 45\r\n\
            auto_change = false\r\n\
            autostart = true\r\n\
            page = 4\r\n\
            dsid = 0123456789abcdef0123456789abcdef\r\n\
            lang = en\r\n\
            unknown_key = ignored\r\n";

        let parsed = Config::parse(raw);
        assert_eq!(parsed.mode, FeedMode::Favorites);
        assert_eq!(parsed.category.as_str(), "Black and White");
        assert_eq!(parsed.username.as_str(), "alice_99");
        assert_eq!(parsed.resolution.as_str(), "2560x1440");
        assert_eq!(parsed.style, WallpaperStyle::Stretch);
        assert_eq!(parsed.interval_minutes, 45);
        assert!(!parsed.auto_change);
        assert!(parsed.autostart);
        assert_eq!(parsed.page, 4);
        assert_eq!(parsed.dsid.as_str(), "0123456789abcdef0123456789abcdef");
        assert_eq!(parsed.lang, Language::En);

        let mut serialized = StackBuf::<1024>::new();
        parsed.serialize(&mut serialized).unwrap();
        let reparsed = Config::parse(serialized.as_bytes());
        assert_eq!(parsed, reparsed);
    }

    #[test]
    fn parse_clamps_and_falls_back_on_invalid_values() {
        let raw = b"mode=invalid\nresolution=not_a_res\ninterval_minutes=0\npage=0\ndsid=short\n";
        let cfg = Config::parse(raw);
        assert_eq!(cfg.mode, FeedMode::Category);
        assert_eq!(cfg.resolution.as_str(), "auto");
        assert_eq!(cfg.interval_minutes, MIN_INTERVAL_MINUTES);
        assert_eq!(cfg.page, 1);
        assert!(cfg.dsid.is_empty());
    }

    #[test]
    fn ensure_dsid_generates_once_and_preserves_existing() {
        let mut cfg = Config::default();
        let mut rng = Xorshift64::from_seed(77);

        assert!(cfg.ensure_dsid(&mut rng));
        let first = cfg.dsid;
        assert!(is_valid_dsid(first.as_str()));

        assert!(!cfg.ensure_dsid(&mut rng));
        assert_eq!(cfg.dsid, first);
    }

    #[test]
    fn load_and_save_roundtrip_on_disk() {
        let mut rng = Xorshift64::from_entropy();
        let mut path = std::env::temp_dir();
        let mut fname = StackBuf::<64>::new();
        fname.push_str("wallslides_test_").unwrap();
        fname.push_hex_u64(rng.next_u64()).unwrap();
        fname.push_str(".ini").unwrap();
        path.push(fname.as_str());

        let missing = Config::load_or_default(&path).unwrap();
        assert_eq!(missing, Config::default());

        let mut cfg = Config::default();
        cfg.mode = FeedMode::Random;
        cfg.interval_minutes = 15;
        cfg.ensure_dsid(&mut rng);
        cfg.save_to_path(&path).unwrap();

        let loaded = Config::load_or_default(&path).unwrap();
        assert_eq!(loaded, cfg);

        let _ = fs::remove_file(&path);
    }
}

