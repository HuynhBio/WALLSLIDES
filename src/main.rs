//! WallSlides — ultra-lightweight cross-platform WallpapersWide.com wallpaper changer.

// Prevent Windows from spawning a console window when launched from Explorer, tray, or autostart,
// while keeping `cargo test` on the console subsystem.
#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

mod buf;
mod cache;
mod config;
mod ipc;
mod platform;
mod rng;
mod rss;
mod ui;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use buf::{StackBuf, parse_u32_ascii};
use cache::{Cache, CacheError, PrefetchError, SwitchSource};
use config::{
    Config, FeedMode, MAX_INTERVAL_MINUTES, MIN_INTERVAL_MINUTES, WallpaperStyle,
    default_cache_dir, default_config_path,
};
use ipc::{IpcError, IpcEvent, IpcServer, signal_next, signal_quit, signal_reload};
use platform::{
    HttpError, NativePlatform, WallpaperError, download_jpeg, fetch_rss, resolve_resolution,
};
use rng::Xorshift64;
use rss::{
    build_fallback_rss_url, build_rss_url, is_valid_resolution, link_to_download_url,
    parse_rss_links,
};

const VERSION_BANNER: &[u8] = concat!("wallslides ", env!("CARGO_PKG_VERSION"), "\n").as_bytes();
const HELP_TEXT: &[u8] = b"\
WallSlides - Ultra-lightweight WallpapersWide.com wallpaper changer

USAGE:
  wallslides [MODE] [OPTIONS]

MODES:
  --ui                   Open control window (default)
  --daemon               Run background scheduler without loading GUI libraries
  --next                 Signal running daemon (or switch immediately if no daemon)
  --reload               Signal running daemon to reload config.ini
  --quit                 Signal running daemon to exit cleanly
  --print-url            Print the resolved RSS feed URL for the active config
  -h, --help             Print this help message
  -V, --version          Print version

OPTIONS:
  --mode <MODE>          top | latest | random | favorites | category
  --category <NAME>      Category name (e.g. \"Nature\", \"Black and White\")
  --user <USERNAME>      WallpapersWide username (for favorites mode)
  --resolution <WxH>     Target resolution (e.g. 1920x1080) or auto
  --style <STYLE>        fill | stretch | center | tile
  --interval <MINUTES>   Rotation interval in minutes (1..10080)
  --page <N>             Starting RSS page number (>= 1)
  --no-prefetch          Skip post-switch prefetch during standalone --next
  --out <PATH>           Download .jpg to PATH without changing desktop wallpaper
";

/// Primary CLI execution mode parsed from command-line flags.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
enum CliCommand {
    Ui,
    Daemon,
    Next,
    Reload,
    Quit,
    PrintUrl,
    Help,
    Version,
}

/// Parsed command-line arguments stored inline on the stack.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
struct CliArgs {
    command: CliCommand,
    mode: Option<FeedMode>,
    category: Option<StackBuf<64>>,
    username: Option<StackBuf<64>>,
    resolution: Option<StackBuf<32>>,
    style: Option<WallpaperStyle>,
    interval_minutes: Option<u32>,
    page: Option<u32>,
    no_prefetch: bool,
    out_path: Option<StackBuf<260>>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            command: CliCommand::Ui,
            mode: None,
            category: None,
            username: None,
            resolution: None,
            style: None,
            interval_minutes: None,
            page: None,
            no_prefetch: false,
            out_path: None,
        }
    }
}

/// Errors produced by the manual CLI parser.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
enum CliError {
    UnknownFlag,
    MissingValue,
    InvalidValue,
    ValueTooLong,
}

impl CliArgs {
    fn parse<'a, I>(mut iter: I) -> Result<Self, CliError>
    where
        I: Iterator<Item = &'a str>,
    {
        let mut parsed = Self::default();
        while let Some(arg) = iter.next() {
            match arg {
                "--ui" => parsed.command = CliCommand::Ui,
                "--daemon" => parsed.command = CliCommand::Daemon,
                "--next" => parsed.command = CliCommand::Next,
                "--reload" => parsed.command = CliCommand::Reload,
                "--quit" => parsed.command = CliCommand::Quit,
                "--print-url" => parsed.command = CliCommand::PrintUrl,
                "--no-prefetch" => parsed.no_prefetch = true,
                "-h" | "--help" => parsed.command = CliCommand::Help,
                "-V" | "--version" => parsed.command = CliCommand::Version,
                "--mode" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    let mode = FeedMode::parse(val.as_bytes()).ok_or(CliError::InvalidValue)?;
                    parsed.mode = Some(mode);
                }
                "--category" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    if val.trim_ascii().is_empty() {
                        return Err(CliError::InvalidValue);
                    }
                    let buf = StackBuf::<64>::from_str_checked(val)
                        .map_err(|_| CliError::ValueTooLong)?;
                    parsed.category = Some(buf);
                }
                "--user" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    if val.trim_ascii().is_empty() {
                        return Err(CliError::InvalidValue);
                    }
                    let buf = StackBuf::<64>::from_str_checked(val)
                        .map_err(|_| CliError::ValueTooLong)?;
                    parsed.username = Some(buf);
                }
                "--resolution" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    if !val.eq_ignore_ascii_case("auto") && !is_valid_resolution(val) {
                        return Err(CliError::InvalidValue);
                    }
                    let buf = StackBuf::<32>::from_str_checked(val)
                        .map_err(|_| CliError::ValueTooLong)?;
                    parsed.resolution = Some(buf);
                }
                "--style" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    let style =
                        WallpaperStyle::parse(val.as_bytes()).ok_or(CliError::InvalidValue)?;
                    parsed.style = Some(style);
                }
                "--interval" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    let mins = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidValue)?;
                    if !(MIN_INTERVAL_MINUTES..=MAX_INTERVAL_MINUTES).contains(&mins) {
                        return Err(CliError::InvalidValue);
                    }
                    parsed.interval_minutes = Some(mins);
                }
                "--page" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    let page = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidValue)?;
                    if page == 0 {
                        return Err(CliError::InvalidValue);
                    }
                    parsed.page = Some(page);
                }
                "--out" => {
                    let val = iter.next().ok_or(CliError::MissingValue)?;
                    if val.trim_ascii().is_empty() {
                        return Err(CliError::InvalidValue);
                    }
                    let buf = StackBuf::<260>::from_str_checked(val)
                        .map_err(|_| CliError::ValueTooLong)?;
                    parsed.out_path = Some(buf);
                }
                _ => return Err(CliError::UnknownFlag),
            }
        }
        Ok(parsed)
    }

    fn has_feed_overrides(&self) -> bool {
        self.mode.is_some()
            || self.category.is_some()
            || self.username.is_some()
            || self.page.is_some()
    }

    fn has_any_runtime_override(&self) -> bool {
        self.has_feed_overrides()
            || self.resolution.is_some()
            || self.style.is_some()
            || self.no_prefetch
    }

    fn apply_to_config(&self, cfg: &mut Config) {
        if let Some(m) = self.mode {
            cfg.mode = m;
        }
        if let Some(cat) = self.category {
            cfg.category = cat;
        }
        if let Some(user) = self.username {
            cfg.username = user;
        }
        if let Some(res) = self.resolution {
            cfg.resolution = res;
        }
        if let Some(style) = self.style {
            cfg.style = style;
        }
        if let Some(mins) = self.interval_minutes {
            cfg.interval_minutes = mins;
        }
        if let Some(page) = self.page {
            cfg.page = page;
        }
    }
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match CliArgs::parse(raw_args.iter().map(String::as_str)) {
        Ok(args) => args,
        Err(err) => {
            write_cli_error(err);
            return ExitCode::FAILURE;
        }
    };

    match cli.command {
        CliCommand::Help => {
            write_stdout(HELP_TEXT);
            ExitCode::SUCCESS
        }
        CliCommand::Version => {
            write_stdout(VERSION_BANNER);
            ExitCode::SUCCESS
        }
        CliCommand::PrintUrl => run_print_url(&cli),
        CliCommand::Daemon => run_daemon(&cli),
        CliCommand::Reload => {
            if signal_reload() {
                write_stdout(b"signaled daemon: reload\n");
                ExitCode::SUCCESS
            } else {
                write_stderr(b"wallslides: no running daemon found\n");
                ExitCode::FAILURE
            }
        }
        CliCommand::Quit => {
            if signal_quit() {
                write_stdout(b"signaled daemon: quit\n");
                ExitCode::SUCCESS
            } else {
                write_stderr(b"wallslides: no running daemon found\n");
                ExitCode::FAILURE
            }
        }
        CliCommand::Next => {
            if let Some(out) = cli.out_path {
                run_download_to_out(&cli, out.as_str())
            } else if !cli.has_any_runtime_override() && signal_next() {
                write_stdout(b"signaled daemon: next\n");
                ExitCode::SUCCESS
            } else {
                run_next_wallpaper(&cli)
            }
        }
        CliCommand::Ui => {
            if ui::run_control_window() {
                ExitCode::SUCCESS
            } else {
                write_stderr(b"wallslides: failed to open control window UI\n");
                ExitCode::FAILURE
            }
        }
    }
}

fn load_effective_config(cli: &CliArgs) -> Result<(Option<PathBuf>, Config, Xorshift64), ()> {
    let cfg_path = default_config_path();
    let mut cfg = match cfg_path.as_deref() {
        Some(path) => match Config::load_or_default(path) {
            Ok(c) => c,
            Err(_) => {
                write_stderr(b"wallslides: failed to read config.ini\n");
                return Err(());
            }
        },
        None => Config::default(),
    };

    let mut rng = Xorshift64::from_entropy();
    if cfg.ensure_dsid(&mut rng)
        && let Some(path) = cfg_path.as_deref()
    {
        let _ = cfg.save_to_path(path);
    }

    cli.apply_to_config(&mut cfg);
    Ok((cfg_path, cfg, rng))
}

/// Ensures `prefetch_busy` is cleared when the background prefetch thread finishes.
struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Payload passed to the background prefetch thread.
struct PrefetchJob {
    cache: Cache,
    cfg: Config,
    resolution: StackBuf<32>,
    cfg_path: Option<PathBuf>,
    busy: Arc<AtomicBool>,
}

fn run_prefetch_job(mut job: PrefetchJob) {
    let _guard = BusyGuard(job.busy);
    let platform = NativePlatform;
    if let Ok(prefetched) = job
        .cache
        .prefetch_next(&platform, &mut job.cfg, job.resolution.as_str())
        && prefetched.page_advanced
        && let Some(path) = job.cfg_path.as_deref()
    {
        let _ = job.cfg.save_to_path(path);
    }
}

fn spawn_background_prefetch(
    cache: &Cache,
    cfg: Config,
    resolution: StackBuf<32>,
    cfg_path: Option<PathBuf>,
    busy: &Arc<AtomicBool>,
) {
    if busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let job = PrefetchJob {
        cache: cache.clone(),
        cfg,
        resolution,
        cfg_path,
        busy: Arc::clone(busy),
    };

    #[cfg(target_os = "windows")]
    {
        use core::ffi::c_void;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateThread(
                lp_thread_attributes: *mut c_void,
                dw_stack_size: usize,
                lp_start_address: unsafe extern "system" fn(*mut c_void) -> u32,
                lp_parameter: *mut c_void,
                dw_creation_flags: u32,
                lp_thread_id: *mut u32,
            ) -> *mut c_void;
            fn CloseHandle(h_object: *mut c_void) -> i32;
        }

        unsafe extern "system" fn thread_entry(param: *mut c_void) -> u32 {
            // SAFETY: `param` was produced by `Box::into_raw(Box::new(job))` and is consumed once.
            let boxed = unsafe { Box::from_raw(param.cast::<PrefetchJob>()) };
            run_prefetch_job(*boxed);
            0
        }

        let raw_job = Box::into_raw(Box::new(job)).cast::<c_void>();
        // SAFETY: `thread_entry` matches `LPTHREAD_START_ROUTINE`; on failure we reclaim `raw_job`.
        let handle = unsafe {
            CreateThread(
                core::ptr::null_mut(),
                256 * 1024,
                thread_entry,
                raw_job,
                0,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() {
            // SAFETY: Thread was not created, so `raw_job` is still uniquely owned here.
            let reclaimed = unsafe { Box::from_raw(raw_job.cast::<PrefetchJob>()) };
            reclaimed.busy.store(false, Ordering::Release);
        } else {
            // SAFETY: Detaching the thread by closing its handle is documented safe in Win32.
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let spawn_res = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || run_prefetch_job(job));
        if spawn_res.is_err() {
            busy.store(false, Ordering::Release);
        }
    }
}

fn feed_changed(old: &Config, new: &Config) -> bool {
    old.mode != new.mode
        || old.category != new.category
        || old.username != new.username
        || old.resolution != new.resolution
}

fn interval_duration(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes.max(MIN_INTERVAL_MINUTES)) * 60)
}

fn compute_wait_timeout_ms(auto_change: bool, now: Instant, next_deadline: Instant) -> Option<u32> {
    if !auto_change {
        return None;
    }
    let remaining = next_deadline.saturating_duration_since(now);
    let ms = remaining.as_millis();
    Some(ms.min(u128::from(u32::MAX)) as u32)
}

fn run_daemon(cli: &CliArgs) -> ExitCode {
    let server = match IpcServer::bind() {
        Ok(s) => s,
        Err(IpcError::AlreadyRunning) => {
            write_stderr(b"wallslides: daemon is already running\n");
            return ExitCode::FAILURE;
        }
        Err(_) => {
            write_stderr(b"wallslides: failed to initialize daemon IPC\n");
            return ExitCode::FAILURE;
        }
    };

    let Ok((cfg_path, mut cfg, mut rng)) = load_effective_config(cli) else {
        return ExitCode::FAILURE;
    };

    let platform = NativePlatform;
    let mut resolution = StackBuf::<32>::new();
    resolve_resolution(&platform, cfg.resolution.as_str(), &mut resolution);

    let cache_dir = default_cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let cache = Cache::new(cache_dir);
    let prefetch_busy = Arc::new(AtomicBool::new(false));

    if !cache.has_prefetched() {
        spawn_background_prefetch(&cache, cfg, resolution, cfg_path.clone(), &prefetch_busy);
    }

    let mut next_deadline = Instant::now() + interval_duration(cfg.interval_minutes);

    #[cfg(target_os = "windows")]
    let tray = ui::win32_gui::WindowsTray::create();

    #[cfg(target_os = "linux")]
    ui::linux_gtk_ffi::spawn_linux_tray_thread();

    loop {
        let timeout_ms = compute_wait_timeout_ms(cfg.auto_change, Instant::now(), next_deadline);
        let event = {
            #[cfg(target_os = "windows")]
            {
                if let Some(ref t) = tray {
                    Ok(t.wait_with_ipc(&server.raw_handles(), timeout_ms))
                } else {
                    server.wait(timeout_ms)
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                server.wait(timeout_ms)
            }
        };
        let event = match event {
            Ok(ev) => ev,
            Err(_) => {
                write_stderr(b"wallslides: daemon IPC wait error\n");
                return ExitCode::FAILURE;
            }
        };

        match event {
            IpcEvent::Quit => break,
            IpcEvent::Reload => {
                let prev_cfg = cfg;
                if let Some(path) = cfg_path.as_deref()
                    && let Ok(mut reloaded) = Config::load_or_default(path)
                {
                    if reloaded.ensure_dsid(&mut rng) {
                        let _ = reloaded.save_to_path(path);
                    }
                    cfg = reloaded;
                }
                resolve_resolution(&platform, cfg.resolution.as_str(), &mut resolution);

                if feed_changed(&prev_cfg, &cfg) {
                    let _ = fs::remove_file(cache.next_path());
                    spawn_background_prefetch(
                        &cache,
                        cfg,
                        resolution,
                        cfg_path.clone(),
                        &prefetch_busy,
                    );
                }
                next_deadline = Instant::now() + interval_duration(cfg.interval_minutes);
            }
            IpcEvent::Next | IpcEvent::Timeout => {
                let switched = cache.switch_next(&platform, &mut cfg, resolution.as_str(), &mut rng);
                next_deadline = Instant::now() + interval_duration(cfg.interval_minutes);

                match switched {
                    Ok(res) => {
                        if res.page_advanced
                            && let Some(path) = cfg_path.as_deref()
                        {
                            let _ = cfg.save_to_path(path);
                        }
                        if res.rate_limit_msg.is_none() && !cache.has_prefetched() {
                            spawn_background_prefetch(
                                &cache,
                                cfg,
                                resolution,
                                cfg_path.clone(),
                                &prefetch_busy,
                            );
                        }
                    }
                    Err(err) => {
                        write_cache_error(err);
                    }
                }
            }
        }
    }

    ExitCode::SUCCESS
}

fn run_print_url(cli: &CliArgs) -> ExitCode {
    let Ok((_, cfg, _)) = load_effective_config(cli) else {
        return ExitCode::FAILURE;
    };

    let platform = NativePlatform;
    let mut resolution = StackBuf::<32>::new();
    resolve_resolution(&platform, cfg.resolution.as_str(), &mut resolution);

    let mut url = StackBuf::<256>::new();
    if build_rss_url(cfg.rss_mode(), resolution.as_str(), cfg.page, &mut url).is_err() {
        write_stderr(
            b"wallslides: invalid RSS configuration (check mode/category/user/resolution)\n",
        );
        return ExitCode::FAILURE;
    }
    let _ = url.push_byte(b'\n');
    write_stdout(url.as_bytes());
    ExitCode::SUCCESS
}

fn run_next_wallpaper(cli: &CliArgs) -> ExitCode {
    let Ok((cfg_path, mut cfg, mut rng)) = load_effective_config(cli) else {
        return ExitCode::FAILURE;
    };

    let platform = NativePlatform;
    let mut resolution = StackBuf::<32>::new();
    resolve_resolution(&platform, cfg.resolution.as_str(), &mut resolution);

    let cache_dir = default_cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let cache = Cache::new(cache_dir);

    let started = Instant::now();
    let switched = match cache.switch_next(&platform, &mut cfg, resolution.as_str(), &mut rng) {
        Ok(res) => res,
        Err(err) => {
            write_cache_error(err);
            return ExitCode::FAILURE;
        }
    };
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if let Some(ref msg) = switched.rate_limit_msg {
        let mut warn = StackBuf::<320>::new();
        let _ = warn.push_str("wallslides: rate limited (DSMsg=");
        let _ = warn.push_str(msg.as_str());
        let _ = warn.push_str("), used offline cache fallback\n");
        write_stderr(warn.as_bytes());
    }

    let source_label = match switched.source {
        SwitchSource::Prefetched => "prefetched",
        SwitchSource::FreshDownload => "fresh",
        SwitchSource::OfflineFallback => "offline-fallback",
    };
    let mut out = StackBuf::<320>::new();
    let _ = out.push_str("applied ");
    let _ = out.push_str(switched.slug.as_str());
    let _ = out.push_str(".jpg [");
    let _ = out.push_str(source_label);
    let _ = out.push_str("] in ");
    let _ = out.push_u64(elapsed_ms);
    let _ = out.push_str(" ms\n");
    write_stdout(out.as_bytes());

    let mut page_changed = switched.page_advanced;
    if !cli.no_prefetch && switched.rate_limit_msg.is_none() && !cache.has_prefetched() {
        match cache.prefetch_next(&platform, &mut cfg, resolution.as_str()) {
            Ok(prefetched) => {
                page_changed |= prefetched.page_advanced;
            }
            Err(PrefetchError::RateLimited(msg)) => {
                let mut warn = StackBuf::<320>::new();
                let _ = warn.push_str("wallslides: prefetch rate limited (DSMsg=");
                let _ = warn.push_str(msg.as_str());
                let _ = warn.push_str(")\n");
                write_stderr(warn.as_bytes());
            }
            Err(_) => {}
        }
    }

    if page_changed
        && !cli.has_feed_overrides()
        && let Some(path) = cfg_path.as_deref()
    {
        let _ = cfg.save_to_path(path);
    }

    ExitCode::SUCCESS
}

fn run_download_to_out(cli: &CliArgs, dest: &str) -> ExitCode {
    let Ok((_, cfg, _)) = load_effective_config(cli) else {
        return ExitCode::FAILURE;
    };

    let platform = NativePlatform;
    let mut resolution = StackBuf::<32>::new();
    resolve_resolution(&platform, cfg.resolution.as_str(), &mut resolution);

    let mut rss_url = StackBuf::<256>::new();
    if build_rss_url(cfg.rss_mode(), resolution.as_str(), cfg.page, &mut rss_url).is_err() {
        write_stderr(
            b"wallslides: invalid RSS configuration (check mode/category/user/resolution)\n",
        );
        return ExitCode::FAILURE;
    }

    let mut rss_xml = match fetch_rss(&platform, rss_url.as_str(), cfg.dsid.as_str()) {
        Ok(xml) => xml,
        Err(err) => {
            write_http_error(b"RSS fetch failed", err);
            return ExitCode::FAILURE;
        }
    };

    if parse_rss_links(&rss_xml).next().is_none() {
        let mut fallback_url = StackBuf::<256>::new();
        if build_fallback_rss_url(cfg.rss_mode(), &mut fallback_url).is_ok() {
            match fetch_rss(&platform, fallback_url.as_str(), cfg.dsid.as_str()) {
                Ok(xml) => rss_xml = xml,
                Err(err @ HttpError::RateLimited(_)) => {
                    write_http_error(b"rate limited", err);
                    return ExitCode::FAILURE;
                }
                Err(_) => {}
            }
        }
    }

    let dest_path = PathBuf::from(dest);
    let mut dl_url = StackBuf::<256>::new();
    let mut last_err: Option<HttpError> = None;

    for link in parse_rss_links(&rss_xml) {
        if link_to_download_url(link, resolution.as_str(), &mut dl_url).is_err() {
            continue;
        }
        match download_jpeg(&platform, dl_url.as_str(), cfg.dsid.as_str()) {
            Ok(jpeg_bytes) => {
                if let Some(parent) = dest_path.parent()
                    && !parent.as_os_str().is_empty()
                    && fs::create_dir_all(parent).is_err()
                {
                    write_stderr(b"wallslides: failed to create output directory\n");
                    return ExitCode::FAILURE;
                }
                if fs::write(&dest_path, &jpeg_bytes).is_err() {
                    write_stderr(b"wallslides: failed to write downloaded .jpg file\n");
                    return ExitCode::FAILURE;
                }
                let mut msg = StackBuf::<384>::new();
                let _ = msg.push_str("downloaded ");
                let _ = msg.push_str(dl_url.as_str());
                let _ = msg.push_str(" (");
                let _ = msg.push_u64(jpeg_bytes.len() as u64);
                let _ = msg.push_str(" bytes)\n");
                write_stdout(msg.as_bytes());
                return ExitCode::SUCCESS;
            }
            Err(err @ HttpError::RateLimited(_)) => {
                write_http_error(b"rate limited", err);
                return ExitCode::FAILURE;
            }
            Err(err) => {
                last_err = Some(err);
            }
        }
    }

    if let Some(err) = last_err {
        write_http_error(b"image download failed", err);
    } else {
        write_stderr(b"wallslides: no valid wallpaper links found in RSS feed\n");
    }
    ExitCode::FAILURE
}

fn write_cache_error(err: CacheError) {
    let msg: &[u8] = match err {
        CacheError::Io => b"wallslides: cache I/O error\n",
        CacheError::NoOfflineFallback => {
            b"wallslides: unable to download wallpaper and no cached fallback image found\n"
        }
        CacheError::Wallpaper(WallpaperError::InvalidPath) => {
            b"wallslides: invalid wallpaper file path\n"
        }
        CacheError::Wallpaper(WallpaperError::RegistryFailed) => {
            b"wallslides: failed to update Windows desktop style registry keys\n"
        }
        CacheError::Wallpaper(WallpaperError::ApplyFailed) => {
            b"wallslides: OS failed to apply desktop wallpaper\n"
        }
        CacheError::Wallpaper(WallpaperError::CommandFailed) => {
            b"wallslides: desktop wallpaper command failed\n"
        }
    };
    write_stderr(msg);
}

fn write_http_error(context: &[u8], err: HttpError) {
    let mut buf = StackBuf::<384>::new();
    let _ = buf.push_str("wallslides: ");
    let _ = buf.push_bytes(context);
    let _ = buf.push_str(": ");
    match err {
        HttpError::InvalidUrl => {
            let _ = buf.push_str("invalid URL");
        }
        HttpError::LibraryLoadFailed => {
            let _ = buf.push_str("failed to load OS HTTP library");
        }
        HttpError::InitFailed => {
            let _ = buf.push_str("HTTP client initialization failed");
        }
        HttpError::ConnectFailed => {
            let _ = buf.push_str("connection failed");
        }
        HttpError::RequestFailed => {
            let _ = buf.push_str("HTTP request failed");
        }
        HttpError::ResponseReadFailed => {
            let _ = buf.push_str("failed to read HTTP response");
        }
        HttpError::ResponseTooLarge => {
            let _ = buf.push_str("response exceeds size limit");
        }
        HttpError::HttpStatus(code) => {
            let _ = buf.push_str("HTTP status ");
            let _ = buf.push_u32(u32::from(code));
        }
        HttpError::RateLimited(msg) => {
            let _ = buf.push_str("DSMsg=");
            let _ = buf.push_str(msg.as_str());
        }
        HttpError::InvalidContentType => {
            let _ = buf.push_str("unexpected Content-Type (expected image/jpeg)");
        }
        HttpError::EmptyContent => {
            let _ = buf.push_str("empty response body");
        }
        HttpError::InvalidJpeg => {
            let _ = buf.push_str("response body is not a valid JPEG");
        }
    }
    let _ = buf.push_byte(b'\n');
    write_stderr(buf.as_bytes());
}

fn write_cli_error(err: CliError) {
    let msg: &[u8] = match err {
        CliError::UnknownFlag => b"wallslides: unknown flag (run --help for usage)\n",
        CliError::MissingValue => b"wallslides: missing option value (run --help for usage)\n",
        CliError::InvalidValue => b"wallslides: invalid option value (run --help for usage)\n",
        CliError::ValueTooLong => b"wallslides: option value exceeds maximum length\n",
    };
    write_stderr(msg);
}

#[cfg(target_os = "windows")]
mod os_io {
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicBool, Ordering};

    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const ATTACH_PARENT_PROCESS: u32 = (-1i32) as u32;

    static ATTACHED_CONSOLE: AtomicBool = AtomicBool::new(false);

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn WriteFile(
            h_file: *mut c_void,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
    }

    pub fn write_stdout(bytes: &[u8]) {
        write_std_handle(STD_OUTPUT_HANDLE, bytes);
    }

    pub fn write_stderr(bytes: &[u8]) {
        write_std_handle(STD_ERROR_HANDLE, bytes);
    }

    fn write_std_handle(std_handle: u32, mut bytes: &[u8]) {
        let invalid = (-1isize) as *mut c_void;
        // SAFETY: `GetStdHandle` is safe to call with standard handle constants.
        let mut handle = unsafe { GetStdHandle(std_handle) };
        if (handle.is_null() || handle == invalid)
            && !ATTACHED_CONSOLE.swap(true, Ordering::AcqRel)
        {
            // SAFETY: Attaches to parent terminal only if one exists; never creates a new console.
            unsafe {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
                handle = GetStdHandle(std_handle);
            }
        }
        if handle.is_null() || handle == invalid {
            return;
        }
        while !bytes.is_empty() {
            let chunk = if bytes.len() > u32::MAX as usize {
                u32::MAX
            } else {
                bytes.len() as u32
            };
            let mut written: u32 = 0;
            // SAFETY: `handle` was checked non-null and not INVALID_HANDLE_VALUE; `bytes`
            // points to at least `chunk` readable bytes; `written` is a valid stack out-pointer.
            let ok = unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    chunk,
                    &mut written,
                    core::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                break;
            }
            bytes = &bytes[written as usize..];
        }
    }
}

#[cfg(target_os = "linux")]
mod os_io {
    use core::ffi::c_void;

    unsafe extern "C" {
        fn write(fd: i32, buf: *const c_void, count: usize) -> isize;
    }

    pub fn write_stdout(bytes: &[u8]) {
        write_fd(1, bytes);
    }

    pub fn write_stderr(bytes: &[u8]) {
        write_fd(2, bytes);
    }

    fn write_fd(fd: i32, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            // SAFETY: `bytes.as_ptr()` is valid for `bytes.len()` bytes; fd is 1 or 2.
            let written = unsafe { write(fd, bytes.as_ptr().cast::<c_void>(), bytes.len()) };
            if written <= 0 {
                break;
            }
            bytes = &bytes[written as usize..];
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod os_io {
    use std::io::Write;

    pub fn write_stdout(bytes: &[u8]) {
        let _ = std::io::stdout().write_all(bytes);
    }

    pub fn write_stderr(bytes: &[u8]) {
        let _ = std::io::stderr().write_all(bytes);
    }
}

use os_io::{write_stderr, write_stdout};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_defaults_to_ui() {
        let args = CliArgs::parse(core::iter::empty()).unwrap();
        assert_eq!(args.command, CliCommand::Ui);
        assert_eq!(args.mode, None);
        assert!(!args.no_prefetch);
    }

    #[test]
    fn cli_parses_daemon_reload_quit_and_overrides() {
        assert_eq!(
            CliArgs::parse(["--daemon"].into_iter()).unwrap().command,
            CliCommand::Daemon
        );
        assert_eq!(
            CliArgs::parse(["--reload"].into_iter()).unwrap().command,
            CliCommand::Reload
        );
        assert_eq!(
            CliArgs::parse(["--quit"].into_iter()).unwrap().command,
            CliCommand::Quit
        );

        let input = [
            "--next",
            "--no-prefetch",
            "--mode",
            "category",
            "--category",
            "Black and White",
            "--resolution",
            "2560x1440",
            "--style",
            "fill",
            "--interval",
            "60",
            "--page",
            "2",
            "--out",
            "out/wall.jpg",
        ];
        let args = CliArgs::parse(input.into_iter()).unwrap();
        assert_eq!(args.command, CliCommand::Next);
        assert!(args.no_prefetch);
        assert!(args.has_any_runtime_override());
        assert_eq!(args.mode, Some(FeedMode::Category));
        assert_eq!(args.category.unwrap().as_str(), "Black and White");
        assert_eq!(args.resolution.unwrap().as_str(), "2560x1440");
        assert_eq!(args.style, Some(WallpaperStyle::Fill));
        assert_eq!(args.interval_minutes, Some(60));
        assert_eq!(args.page, Some(2));
        assert_eq!(args.out_path.unwrap().as_str(), "out/wall.jpg");
    }

    #[test]
    fn cli_rejects_invalid_flags_and_values() {
        assert_eq!(
            CliArgs::parse(["--bogus"].into_iter()),
            Err(CliError::UnknownFlag)
        );
        assert_eq!(
            CliArgs::parse(["--mode"].into_iter()),
            Err(CliError::MissingValue)
        );
        assert_eq!(
            CliArgs::parse(["--interval", "0"].into_iter()),
            Err(CliError::InvalidValue)
        );
        assert_eq!(
            CliArgs::parse(["--resolution", "wide"].into_iter()),
            Err(CliError::InvalidValue)
        );
        assert_eq!(
            CliArgs::parse(["--out", "   "].into_iter()),
            Err(CliError::InvalidValue)
        );
    }

    #[test]
    fn daemon_wait_timeout_respects_auto_change_and_deadline() {
        let now = Instant::now();
        let future = now + Duration::from_millis(2_500);
        assert_eq!(compute_wait_timeout_ms(false, now, future), None);
        assert_eq!(compute_wait_timeout_ms(true, now, future), Some(2_500));
        assert_eq!(compute_wait_timeout_ms(true, future, now), Some(0));
    }

    #[test]
    fn feed_changed_detects_mode_category_user_and_resolution_updates() {
        let a = Config::default();
        let mut b = a;
        assert!(!feed_changed(&a, &b));

        b.interval_minutes = 10;
        assert!(!feed_changed(&a, &b));

        b.mode = FeedMode::Random;
        assert!(feed_changed(&a, &b));
    }
}
