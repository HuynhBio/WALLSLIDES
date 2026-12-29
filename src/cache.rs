//! Local wallpaper cache, FNV-1a 64-bit deduplication history (`history.bin`),
//! double-buffered prefetching (`next.jpg` -> `current.jpg`), and offline fallback.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::buf::StackBuf;
use crate::config::{Config, WallpaperStyle};
use crate::platform::{HttpError, Platform, WallpaperError, download_jpeg, fetch_rss, is_jpeg_bytes};
use crate::rng::Xorshift64;
use crate::rss::{build_download_url, build_fallback_rss_url, build_rss_url, extract_slug, parse_rss_links};

/// FNV-1a 64-bit offset basis.
pub const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime.
pub const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Maximum RSS pages scanned in a single prefetch cycle when all links on a page are already seen.
const MAX_PAGES_PER_PREFETCH: u32 = 3;

/// Maximum archived wallpapers retained in `pool/` for offline fallback.
const MAX_POOL_FILES: usize = 32;

/// Computes the 64-bit FNV-1a hash of `bytes`.
#[must_use]
pub const fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(FNV1A_PRIME);
        i += 1;
    }
    hash
}

/// Errors returned by cache and history operations.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum CacheError {
    Io,
    NoOfflineFallback,
    Wallpaper(WallpaperError),
}

impl From<WallpaperError> for CacheError {
    fn from(err: WallpaperError) -> Self {
        Self::Wallpaper(err)
    }
}

/// Errors returned while prefetching the next wallpaper from WallpapersWide.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum PrefetchError {
    InvalidConfig,
    RateLimited(StackBuf<256>),
    Network(HttpError),
    NoNewWallpapers,
    Io,
}

/// Result of prefetching a wallpaper into `next.jpg`.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct PrefetchResult {
    pub slug: StackBuf<128>,
    pub bytes: usize,
    pub page_advanced: bool,
}

/// How the active wallpaper was sourced during a switch operation.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum SwitchSource {
    /// Promoted directly from pre-downloaded `next.jpg` (< 5 ms hot path).
    Prefetched,
    /// Downloaded synchronously because `next.jpg` did not exist yet.
    FreshDownload,
    /// Selected randomly from local cached `.jpg` files after network/rate-limit failure.
    OfflineFallback,
}

/// Result of switching the desktop wallpaper.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct SwitchResult {
    pub source: SwitchSource,
    pub slug: StackBuf<128>,
    pub path: PathBuf,
    pub rate_limit_msg: Option<StackBuf<256>>,
    pub page_advanced: bool,
}

/// Packed 8-byte FNV-1a hash log stored in `history.bin`.
pub struct History {
    hashes: Vec<u64>,
}

impl History {
    /// Loads existing 8-byte little-endian hashes from `path`, or starts empty if absent.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self { hashes: Vec::new() };
        };
        let count = bytes.len() / 8;
        let mut hashes = Vec::with_capacity(count);
        for chunk in bytes.chunks_exact(8) {
            let arr = [
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ];
            hashes.push(u64::from_le_bytes(arr));
        }
        Self { hashes }
    }

    /// Returns `true` if `hash` is already recorded in history.
    #[must_use]
    pub fn contains(&self, hash: u64) -> bool {
        self.hashes.contains(&hash)
    }

    /// Returns the number of recorded wallpaper hashes.
    #[allow(dead_code)] // Used in tests and Phase 5 diagnostics
    #[must_use]
    pub fn len(&self) -> usize {
        self.hashes.len()
    }

    /// Appends `hash` to `history.bin` and in-memory state if not already present.
    pub fn record(&mut self, path: &Path, hash: u64) -> Result<(), CacheError> {
        if self.contains(hash) {
            return Ok(());
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|_| CacheError::Io)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|_| CacheError::Io)?;
        file.write_all(&hash.to_le_bytes())
            .map_err(|_| CacheError::Io)?;
        self.hashes.push(hash);
        Ok(())
    }
}

/// Manages `current.jpg`, `next.jpg`, `history.bin`, `status.txt`, and `pool/` in a cache directory.
#[derive(Clone)]
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    /// Creates a cache handle rooted at `dir`.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Returns the path to `current.jpg`.
    #[must_use]
    pub fn current_path(&self) -> PathBuf {
        self.dir.join("current.jpg")
    }

    /// Returns the path to `next.jpg`.
    #[must_use]
    pub fn next_path(&self) -> PathBuf {
        self.dir.join("next.jpg")
    }

    /// Returns the path to `history.bin`.
    #[must_use]
    pub fn history_path(&self) -> PathBuf {
        self.dir.join("history.bin")
    }

    /// Returns the path to `status.txt` (human-readable status line for CLI/UI).
    #[must_use]
    pub fn status_path(&self) -> PathBuf {
        self.dir.join("status.txt")
    }

    /// Returns the offline fallback image pool directory (`pool/`).
    #[must_use]
    pub fn pool_dir(&self) -> PathBuf {
        self.dir.join("pool")
    }

    fn next_tmp_path(&self) -> PathBuf {
        self.dir.join("next.tmp")
    }

    fn next_slug_path(&self) -> PathBuf {
        self.dir.join("next.slug")
    }

    fn current_slug_path(&self) -> PathBuf {
        self.dir.join("current.slug")
    }

    /// Returns `true` if a valid prefetched `next.jpg` is waiting on disk.
    #[must_use]
    pub fn has_prefetched(&self) -> bool {
        is_valid_jpeg_file(&self.next_path())
    }

    /// Fast hot path (< 5 ms): promotes `next.jpg` -> `current.jpg` and applies it as wallpaper.
    ///
    /// Returns `Ok(None)` if `next.jpg` does not exist or is invalid.
    pub fn apply_prefetched<P: Platform>(
        &self,
        platform: &P,
        style: WallpaperStyle,
    ) -> Result<Option<SwitchResult>, CacheError> {
        let next = self.next_path();
        if !is_valid_jpeg_file(&next) {
            return Ok(None);
        }

        let current = self.current_path();
        replace_file(&next, &current)?;
        platform.set_wallpaper(&current, style)?;

        let slug = read_slug_file(&self.next_slug_path()).unwrap_or_else(|| {
            StackBuf::from_str_checked("current").unwrap_or_default()
        });
        let _ = fs::remove_file(self.next_slug_path());
        let _ = fs::write(self.current_slug_path(), slug.as_bytes());
        self.write_status(slug.as_str(), "Active");

        Ok(Some(SwitchResult {
            source: SwitchSource::Prefetched,
            slug,
            path: current,
            rate_limit_msg: None,
            page_advanced: false,
        }))
    }

    /// Downloads the next unseen wallpaper from RSS into `next.jpg` (atomic staging via `next.tmp`),
    /// records its FNV-1a hash in `history.bin`, and archives a copy in `pool/`.
    ///
    /// Automatically advances `cfg.page += 1` when every link on the current page is already in `history.bin`.
    pub fn prefetch_next<P: Platform>(
        &self,
        platform: &P,
        cfg: &mut Config,
        resolution: &str,
    ) -> Result<PrefetchResult, PrefetchError> {
        fs::create_dir_all(&self.dir).map_err(|_| PrefetchError::Io)?;
        let history_path = self.history_path();
        let mut history = History::load(&history_path);

        let start_page = cfg.page;
        let mut rss_url = StackBuf::<256>::new();
        let mut fallback_url = StackBuf::<256>::new();
        let mut dl_url = StackBuf::<256>::new();
        let mut last_http_err: Option<HttpError> = None;
        let mut used_public_fallback = false;

        for _attempt in 0..MAX_PAGES_PER_PREFETCH {
            build_rss_url(cfg.rss_mode(), resolution, cfg.page, &mut rss_url)
                .map_err(|_| PrefetchError::InvalidConfig)?;

            let mut rss_xml = match fetch_rss(platform, rss_url.as_str(), cfg.dsid.as_str()) {
                Ok(xml) => xml,
                Err(HttpError::RateLimited(msg)) => return Err(PrefetchError::RateLimited(msg)),
                Err(err) => return Err(PrefetchError::Network(err)),
            };

            if parse_rss_links(&rss_xml).next().is_none()
                && !used_public_fallback
                && build_fallback_rss_url(cfg.rss_mode(), &mut fallback_url).is_ok()
            {
                used_public_fallback = true;
                match fetch_rss(platform, fallback_url.as_str(), cfg.dsid.as_str()) {
                    Ok(xml) => rss_xml = xml,
                    Err(HttpError::RateLimited(msg)) => {
                        return Err(PrefetchError::RateLimited(msg));
                    }
                    Err(err) => {
                        last_http_err = Some(err);
                    }
                }
            }

            let mut total_links = 0usize;
            let mut skipped_seen = 0usize;

            for link in parse_rss_links(&rss_xml) {
                let Some(slug_str) = extract_slug(link) else {
                    continue;
                };
                total_links += 1;
                let hash = fnv1a_64(slug_str.as_bytes());
                if history.contains(hash) {
                    skipped_seen += 1;
                    continue;
                }
                if build_download_url(slug_str, resolution, &mut dl_url).is_err() {
                    continue;
                }

                match download_jpeg(platform, dl_url.as_str(), cfg.dsid.as_str()) {
                    Ok(jpeg_bytes) => {
                        let tmp = self.next_tmp_path();
                        let next = self.next_path();
                        fs::write(&tmp, &jpeg_bytes).map_err(|_| PrefetchError::Io)?;
                        replace_file(&tmp, &next).map_err(|_| PrefetchError::Io)?;

                        let mut slug_buf = StackBuf::<128>::new();
                        let _ = slug_buf.push_bytes(&slug_str.as_bytes()[..slug_str.len().min(128)]);
                        let _ = fs::write(self.next_slug_path(), slug_buf.as_bytes());

                        let _ = history.record(&history_path, hash);
                        self.store_in_pool(slug_buf.as_str(), &jpeg_bytes);
                        self.write_status(slug_buf.as_str(), "Prefetched");

                        return Ok(PrefetchResult {
                            slug: slug_buf,
                            bytes: jpeg_bytes.len(),
                            page_advanced: cfg.page != start_page,
                        });
                    }
                    Err(HttpError::RateLimited(msg)) => {
                        return Err(PrefetchError::RateLimited(msg));
                    }
                    Err(err) => {
                        last_http_err = Some(err);
                    }
                }
            }

            // If every item on this page was already viewed, advance to the next page.
            if total_links > 0 && skipped_seen == total_links && !used_public_fallback {
                cfg.page = cfg.page.saturating_add(1);
                continue;
            }
            break;
        }

        if let Some(err) = last_http_err {
            Err(PrefetchError::Network(err))
        } else {
            Err(PrefetchError::NoNewWallpapers)
        }
    }

    /// Selects a random cached `.jpg` from `pool/` (or `current.jpg` if pool is empty)
    /// and applies it as wallpaper when offline or rate-limited.
    pub fn apply_offline_fallback<P: Platform>(
        &self,
        platform: &P,
        style: WallpaperStyle,
        rng: &mut Xorshift64,
        rate_limit_msg: Option<StackBuf<256>>,
    ) -> Result<SwitchResult, CacheError> {
        let mut candidates = Vec::new();
        let current_slug = read_slug_file(&self.current_slug_path());

        if let Ok(entries) = fs::read_dir(self.pool_dir()) {
            for entry in entries.flatten() {
                let p = entry.path();
                if has_jpg_extension(&p) && is_valid_jpeg_file(&p) {
                    candidates.push(p);
                }
            }
        }

        // Prefer a different wallpaper than the currently active one when multiple exist.
        if candidates.len() > 1
            && let Some(ref active) = current_slug
        {
            candidates.retain(|p| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_none_or(|stem| stem != active.as_str())
            });
        }

        let current = self.current_path();
        let (chosen_slug, applied_path) = if !candidates.is_empty() {
            let idx = rng.next_usize(candidates.len());
            let picked = &candidates[idx];
            let stem = picked
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cached");
            let mut slug_buf = StackBuf::<128>::new();
            let _ = slug_buf.push_bytes(&stem.as_bytes()[..stem.len().min(128)]);

            let tmp = self.next_tmp_path();
            fs::copy(picked, &tmp).map_err(|_| CacheError::Io)?;
            replace_file(&tmp, &current)?;
            (slug_buf, current)
        } else if is_valid_jpeg_file(&current) {
            let slug_buf = current_slug
                .unwrap_or_else(|| StackBuf::from_str_checked("current").unwrap_or_default());
            (slug_buf, current)
        } else {
            return Err(CacheError::NoOfflineFallback);
        };

        platform.set_wallpaper(&applied_path, style)?;
        let _ = fs::write(self.current_slug_path(), chosen_slug.as_bytes());
        self.write_status(chosen_slug.as_str(), "Offline fallback");

        Ok(SwitchResult {
            source: SwitchSource::OfflineFallback,
            slug: chosen_slug,
            path: applied_path,
            rate_limit_msg,
            page_advanced: false,
        })
    }

    /// Executes the full switch workflow:
    /// 1. If `next.jpg` is already prefetched, swaps and applies it immediately (< 5 ms).
    /// 2. Otherwise fetches synchronously into `next.jpg` and promotes it.
    /// 3. If fetching fails (offline or `DSMsg` rate-limit), falls back to a random cached `.jpg`.
    pub fn switch_next<P: Platform>(
        &self,
        platform: &P,
        cfg: &mut Config,
        resolution: &str,
        rng: &mut Xorshift64,
    ) -> Result<SwitchResult, CacheError> {
        if let Some(res) = self.apply_prefetched(platform, cfg.style)? {
            return Ok(res);
        }

        match self.prefetch_next(platform, cfg, resolution) {
            Ok(prefetched) => {
                let Some(mut switched) = self.apply_prefetched(platform, cfg.style)? else {
                    return Err(CacheError::Io);
                };
                switched.source = SwitchSource::FreshDownload;
                switched.page_advanced = prefetched.page_advanced;
                Ok(switched)
            }
            Err(PrefetchError::RateLimited(msg)) => {
                self.apply_offline_fallback(platform, cfg.style, rng, Some(msg))
            }
            Err(_) => self.apply_offline_fallback(platform, cfg.style, rng, None),
        }
    }

    fn store_in_pool(&self, slug: &str, jpeg_bytes: &[u8]) {
        let pool = self.pool_dir();
        if fs::create_dir_all(&pool).is_err() {
            return;
        }
        let mut fname = StackBuf::<140>::new();
        for &b in slug.as_bytes() {
            let safe = if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                b
            } else {
                b'_'
            };
            if fname.push_byte(safe).is_err() {
                break;
            }
        }
        if fname.is_empty() {
            let _ = fname.push_str("wallpaper");
        }
        if fname.push_str(".jpg").is_err() {
            return;
        }

        let target = pool.join(fname.as_str());
        let _ = fs::write(&target, jpeg_bytes);
        prune_pool(&pool, MAX_POOL_FILES);
    }

    fn write_status(&self, slug: &str, note: &str) {
        let mut line = StackBuf::<256>::new();
        let _ = line.push_str(slug);
        if !slug.ends_with(".jpg") {
            let _ = line.push_str(".jpg");
        }
        let _ = line.push_str(" (");
        let _ = line.push_str(note);
        let _ = line.push_str(")\n");
        let _ = fs::write(self.status_path(), line.as_bytes());
    }
}

fn replace_file(from: &Path, to: &Path) -> Result<(), CacheError> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if to.exists() {
        let _ = fs::remove_file(to);
    }
    fs::rename(from, to).map_err(|_| CacheError::Io)
}

fn is_valid_jpeg_file(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && is_jpeg_bytes(&magic)
}

fn has_jpg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"))
}

fn read_slug_file(path: &Path) -> Option<StackBuf<128>> {
    let bytes = fs::read(path).ok()?;
    let trimmed = core::str::from_utf8(&bytes).ok()?.trim_ascii();
    if trimmed.is_empty() {
        return None;
    }
    let mut buf = StackBuf::<128>::new();
    let max = trimmed.len().min(128);
    let _ = buf.push_bytes(&trimmed.as_bytes()[..max]);
    Some(buf)
}

fn prune_pool(pool: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(pool) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !has_jpg_extension(&p) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        files.push((modified, p));
    }
    // Linear min-removal avoids pulling `alloc::slice::sort` (driftsort) into the binary.
    while files.len() > max_files {
        let mut oldest_idx = 0usize;
        for i in 1..files.len() {
            if files[i].0 < files[oldest_idx].0 {
                oldest_idx = i;
            }
        }
        let (_, path) = files.swap_remove(oldest_idx);
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    use crate::platform::HttpResponse;

    fn make_temp_cache_dir(tag: &str) -> PathBuf {
        let mut rng = Xorshift64::from_entropy();
        let mut dir = std::env::temp_dir();
        let mut name = StackBuf::<64>::new();
        name.push_str("wallslides_").unwrap();
        name.push_str(tag).unwrap();
        name.push_byte(b'_').unwrap();
        name.push_hex_u64(rng.next_u64()).unwrap();
        dir.push(name.as_str());
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct TestPlatform {
        responder: Box<dyn Fn(&str) -> Result<HttpResponse, HttpError>>,
        applied: RefCell<Vec<(PathBuf, WallpaperStyle)>>,
    }

    impl TestPlatform {
        fn new(responder: impl Fn(&str) -> Result<HttpResponse, HttpError> + 'static) -> Self {
            Self {
                responder: Box::new(responder),
                applied: RefCell::new(Vec::new()),
            }
        }
    }

    impl Platform for TestPlatform {
        fn http_get(
            &self,
            url: &str,
            _dsid: &str,
            _max_bytes: usize,
        ) -> Result<HttpResponse, HttpError> {
            (self.responder)(url)
        }

        fn detect_resolution(&self) -> Option<(u32, u32)> {
            Some((1920, 1080))
        }

        fn set_wallpaper(&self, path: &Path, style: WallpaperStyle) -> Result<(), WallpaperError> {
            self.applied.borrow_mut().push((path.to_path_buf(), style));
            Ok(())
        }
    }

    fn xml_response(xml: &[u8]) -> HttpResponse {
        HttpResponse {
            status: 200,
            content_type: StackBuf::from_str_checked("application/rss+xml").unwrap(),
            content_length: Some(xml.len() as u64),
            ds_msg: StackBuf::new(),
            body: xml.to_vec(),
        }
    }

    fn jpeg_response(tag: u8) -> HttpResponse {
        HttpResponse {
            status: 200,
            content_type: StackBuf::from_str_checked("image/jpeg").unwrap(),
            content_length: Some(4),
            ds_msg: StackBuf::new(),
            body: vec![0xFF, 0xD8, tag, 0xD9],
        }
    }

    #[test]
    fn fnv1a_64_matches_standard_reference_vectors() {
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn history_bin_persists_8_byte_hashes_and_deduplicates() {
        let dir = make_temp_cache_dir("hist");
        let path = dir.join("history.bin");

        let mut h = History::load(&path);
        assert_eq!(h.len(), 0);

        let h1 = fnv1a_64(b"mountain_sunset_2");
        let h2 = fnv1a_64(b"night_city");
        h.record(&path, h1).unwrap();
        h.record(&path, h1).unwrap(); // duplicate ignored
        h.record(&path, h2).unwrap();

        assert_eq!(fs::metadata(&path).unwrap().len(), 16);

        let reloaded = History::load(&path);
        assert_eq!(reloaded.len(), 2);
        assert!(reloaded.contains(h1));
        assert!(reloaded.contains(h2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefetch_auto_paginates_when_page_1_already_seen() {
        let dir = make_temp_cache_dir("paginate");
        let cache = Cache::new(dir.clone());
        let mut cfg = Config::default();
        cfg.page = 1;

        let platform = TestPlatform::new(|url| {
            if url.contains("-p-1") {
                Ok(xml_response(
                    b"<rss><item><link>https://wallpaperswide.com/old_one-wallpapers.html</link></item></rss>",
                ))
            } else if url.contains("-p-2") {
                Ok(xml_response(
                    b"<rss><item><link>https://wallpaperswide.com/fresh_two-wallpapers.html</link></item></rss>",
                ))
            } else if url.contains("fresh_two-wallpaper-1920x1080.jpg") {
                Ok(jpeg_response(0x42))
            } else {
                Err(HttpError::HttpStatus(404))
            }
        });

        let mut hist = History::load(&cache.history_path());
        hist.record(&cache.history_path(), fnv1a_64(b"old_one"))
            .unwrap();

        let res = cache.prefetch_next(&platform, &mut cfg, "1920x1080").unwrap();
        assert_eq!(res.slug.as_str(), "fresh_two");
        assert!(res.page_advanced);
        assert_eq!(cfg.page, 2);
        assert!(cache.has_prefetched());
        assert_eq!(fs::read(cache.next_path()).unwrap(), vec![0xFF, 0xD8, 0x42, 0xD9]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_prefetched_promotes_next_to_current_and_calls_set_wallpaper() {
        let dir = make_temp_cache_dir("swap");
        let cache = Cache::new(dir.clone());
        fs::write(cache.current_path(), [0xFF, 0xD8, 0x01, 0xD9]).unwrap();
        fs::write(cache.next_path(), [0xFF, 0xD8, 0x99, 0xD9]).unwrap();
        fs::write(cache.next_slug_path(), b"aurora_sky").unwrap();

        let platform = TestPlatform::new(|_| Err(HttpError::ConnectFailed));
        let mut cfg = Config::default();
        cfg.style = WallpaperStyle::Stretch;
        let mut rng = Xorshift64::from_seed(1);

        let switched = cache
            .switch_next(&platform, &mut cfg, "1920x1080", &mut rng)
            .unwrap();
        assert_eq!(switched.source, SwitchSource::Prefetched);
        assert_eq!(switched.slug.as_str(), "aurora_sky");
        assert!(!cache.next_path().exists());
        assert_eq!(
            fs::read(cache.current_path()).unwrap(),
            vec![0xFF, 0xD8, 0x99, 0xD9]
        );
        assert_eq!(platform.applied.borrow().len(), 1);
        assert_eq!(platform.applied.borrow()[0].1, WallpaperStyle::Stretch);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rate_limit_dsmsg_triggers_offline_pool_fallback() {
        let dir = make_temp_cache_dir("fallback");
        let cache = Cache::new(dir.clone());
        fs::create_dir_all(cache.pool_dir()).unwrap();
        fs::write(
            cache.pool_dir().join("cached_forest.jpg"),
            [0xFF, 0xD8, 0x77, 0xD9],
        )
        .unwrap();

        let platform = TestPlatform::new(|_| {
            let mut msg = StackBuf::<256>::new();
            msg.push_str("Daily download ratio exceeded").unwrap();
            Err(HttpError::RateLimited(msg))
        });

        let mut cfg = Config::default();
        let mut rng = Xorshift64::from_seed(9);
        let switched = cache
            .switch_next(&platform, &mut cfg, "1920x1080", &mut rng)
            .unwrap();

        assert_eq!(switched.source, SwitchSource::OfflineFallback);
        assert_eq!(switched.slug.as_str(), "cached_forest");
        assert_eq!(
            switched.rate_limit_msg.unwrap().as_str(),
            "Daily download ratio exceeded"
        );
        assert_eq!(
            fs::read(cache.current_path()).unwrap(),
            vec![0xFF, 0xD8, 0x77, 0xD9]
        );
        assert_eq!(platform.applied.borrow().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}

