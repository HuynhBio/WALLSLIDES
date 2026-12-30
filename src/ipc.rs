//! Cross-platform inter-process communication for instant Daemon wakeup.
//!
//! - Windows: Named auto-reset Events (`Local\WallSlidesReload`, `Local\WallSlidesNext`,
//!   `Local\WallSlidesQuit`) waited via `WaitForMultipleObjects` (0% CPU while idle).
//! - Linux: PID file (`/tmp/wallslides.pid`) + POSIX signals (`SIGUSR1` reload, `SIGUSR2` next,
//!   `SIGTERM`/`SIGINT` quit) bridged into an async-signal-safe self-pipe waited via `poll`.

/// Signals delivered to the running daemon process.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum IpcSignal {
    Reload,
    Next,
    Quit,
}

/// Outcome returned by [`IpcServer::wait`].
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum IpcEvent {
    Reload,
    Next,
    Quit,
    Timeout,
}

/// Errors returned while binding or waiting on the IPC endpoint.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum IpcError {
    AlreadyRunning,
    CreateFailed,
    #[allow(dead_code)] // Returned on Windows WaitForMultipleObjects failure
    WaitFailed,
}

/// Returns `true` if a daemon instance is currently running.
#[must_use]
pub fn is_daemon_running() -> bool {
    imp::is_running()
}

/// Sends a reload-config signal to the running daemon (`true` if delivered).
#[must_use]
pub fn signal_reload() -> bool {
    imp::send_signal(IpcSignal::Reload)
}

/// Sends a switch-wallpaper-now signal to the running daemon (`true` if delivered).
#[must_use]
pub fn signal_next() -> bool {
    imp::send_signal(IpcSignal::Next)
}

/// Sends a graceful shutdown signal to the running daemon (`true` if delivered).
#[must_use]
pub fn signal_quit() -> bool {
    imp::send_signal(IpcSignal::Quit)
}

/// Server-side IPC listener owned by the `--daemon` process.
pub struct IpcServer {
    inner: imp::ServerInner,
}

impl IpcServer {
    /// Binds the default global IPC endpoint for WallSlides.
    ///
    /// Returns [`IpcError::AlreadyRunning`] if another daemon instance owns the endpoint.
    pub fn bind() -> Result<Self, IpcError> {
        Ok(Self {
            inner: imp::ServerInner::bind_default()?,
        })
    }

    /// Blocks at 0% CPU until an [`IpcSignal`] arrives or `timeout_ms` elapses.
    ///
    /// Passing `None` waits indefinitely until signaled.
    pub fn wait(&self, timeout_ms: Option<u32>) -> Result<IpcEvent, IpcError> {
        self.inner.wait(timeout_ms)
    }

    /// Exposes the 3 underlying Win32 Named Event handles (`[reload, next, quit]`)
    /// so the Windows daemon can multiplex IPC with System Tray messages via `MsgWaitForMultipleObjects`.
    #[cfg(target_os = "windows")]
    pub(crate) fn raw_handles(&self) -> [*mut core::ffi::c_void; 3] {
        self.inner.raw_handles()
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicPtr, Ordering};

    use super::{IpcError, IpcEvent, IpcSignal};

    type Handle = *mut c_void;
    type Dword = u32;
    type Bool = i32;
    type Lpcwstr = *const u16;

    const EVENT_MODIFY_STATE: Dword = 0x0002;
    const ERROR_ALREADY_EXISTS: Dword = 183;
    const INFINITE: Dword = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: Dword = 0;
    const WAIT_TIMEOUT: Dword = 0x0000_0102;

    const DEFAULT_PREFIX: &str = "Local\\WallSlides";

    /// Stores the active daemon's Quit event handle so Ctrl+C can wake `WaitForMultipleObjects`.
    static CTRL_QUIT_HANDLE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: Bool,
            b_initial_state: Bool,
            lp_name: Lpcwstr,
        ) -> Handle;

        fn OpenEventW(dw_desired_access: Dword, b_inherit_handle: Bool, lp_name: Lpcwstr)
        -> Handle;

        fn SetEvent(h_event: Handle) -> Bool;
        fn WaitForMultipleObjects(
            n_count: Dword,
            lp_handles: *const Handle,
            b_wait_all: Bool,
            dw_milliseconds: Dword,
        ) -> Dword;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn GetLastError() -> Dword;
        fn SetConsoleCtrlHandler(
            handler_routine: Option<unsafe extern "system" fn(Dword) -> Bool>,
            add: Bool,
        ) -> Bool;
    }

    unsafe extern "system" fn console_ctrl_handler(_ctrl_type: Dword) -> Bool {
        let handle = CTRL_QUIT_HANDLE.load(Ordering::Acquire);
        if !handle.is_null() {
            // SAFETY: `handle` is a valid open Win32 Event handle cleared before Drop closes it.
            unsafe {
                let _ = SetEvent(handle);
            }
            return 1;
        }
        0
    }

    struct EventHandle(Handle);

    impl Drop for EventHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned Win32 Event handle.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub struct ServerInner {
        reload: EventHandle,
        next: EventHandle,
        quit: EventHandle,
        installed_ctrl_handler: bool,
    }

    impl ServerInner {
        pub fn bind_default() -> Result<Self, IpcError> {
            Self::bind_with_prefix(DEFAULT_PREFIX, true)
        }

        pub fn bind_with_prefix(prefix: &str, install_ctrl: bool) -> Result<Self, IpcError> {
            let (reload, reload_existed) = create_named_event(prefix, "Reload")?;
            if reload_existed {
                return Err(IpcError::AlreadyRunning);
            }
            let (next, _) = create_named_event(prefix, "Next")?;
            let (quit, _) = create_named_event(prefix, "Quit")?;

            let mut installed_ctrl_handler = false;
            if install_ctrl {
                CTRL_QUIT_HANDLE.store(quit.0, Ordering::Release);
                // SAFETY: `console_ctrl_handler` has the exact `PHANDLER_ROUTINE` ABI signature.
                let ok = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) };
                installed_ctrl_handler = ok != 0;
            }

            Ok(Self {
                reload,
                next,
                quit,
                installed_ctrl_handler,
            })
        }

        pub fn wait(&self, timeout_ms: Option<u32>) -> Result<IpcEvent, IpcError> {
            let handles = self.raw_handles();
            let ms = timeout_ms.unwrap_or(INFINITE);
            // SAFETY: `handles` contains 3 valid open Win32 Event handles.
            let rc = unsafe { WaitForMultipleObjects(3, handles.as_ptr(), 0, ms) };
            match rc {
                x if x == WAIT_OBJECT_0 => Ok(IpcEvent::Reload),
                x if x == WAIT_OBJECT_0 + 1 => Ok(IpcEvent::Next),
                x if x == WAIT_OBJECT_0 + 2 => Ok(IpcEvent::Quit),
                WAIT_TIMEOUT => Ok(IpcEvent::Timeout),
                _ => Err(IpcError::WaitFailed),
            }
        }

        pub fn raw_handles(&self) -> [Handle; 3] {
            [self.reload.0, self.next.0, self.quit.0]
        }
    }

    impl Drop for ServerInner {
        fn drop(&mut self) {
            if self.installed_ctrl_handler {
                CTRL_QUIT_HANDLE.store(core::ptr::null_mut(), Ordering::Release);
                // SAFETY: Removes the previously registered handler before closing `quit`.
                unsafe {
                    let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 0);
                }
            }
        }
    }

    pub fn is_running() -> bool {
        let Some(name) = encode_event_name(DEFAULT_PREFIX, "Reload") else {
            return false;
        };
        // SAFETY: `name` is NUL-terminated UTF-16.
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if raw.is_null() {
            return false;
        }
        drop(EventHandle(raw));
        true
    }

    pub fn send_signal(sig: IpcSignal) -> bool {
        send_signal_with_prefix(DEFAULT_PREFIX, sig)
    }

    pub fn send_signal_with_prefix(prefix: &str, sig: IpcSignal) -> bool {
        let suffix = match sig {
            IpcSignal::Reload => "Reload",
            IpcSignal::Next => "Next",
            IpcSignal::Quit => "Quit",
        };
        let Some(name) = encode_event_name(prefix, suffix) else {
            return false;
        };
        // SAFETY: `name` is NUL-terminated UTF-16.
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if raw.is_null() {
            return false;
        }
        let handle = EventHandle(raw);
        // SAFETY: `handle.0` was opened with `EVENT_MODIFY_STATE`.
        let ok = unsafe { SetEvent(handle.0) };
        ok != 0
    }

    fn create_named_event(prefix: &str, suffix: &str) -> Result<(EventHandle, bool), IpcError> {
        let name = encode_event_name(prefix, suffix).ok_or(IpcError::CreateFailed)?;
        // SAFETY: `name` is NUL-terminated UTF-16; default security descriptor (`null_mut`).
        let raw = unsafe { CreateEventW(core::ptr::null_mut(), 0, 0, name.as_ptr()) };
        if raw.is_null() {
            return Err(IpcError::CreateFailed);
        }
        // SAFETY: `GetLastError` reads the calling thread's last-error code after `CreateEventW`.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        Ok((EventHandle(raw), existed))
    }

    fn encode_event_name(prefix: &str, suffix: &str) -> Option<[u16; 96]> {
        let mut buf = [0u16; 96];
        let mut idx = 0usize;
        for part in [prefix, suffix] {
            for unit in part.encode_utf16() {
                if idx + 1 >= buf.len() {
                    return None;
                }
                buf[idx] = unit;
                idx += 1;
            }
        }
        buf[idx] = 0;
        Some(buf)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use core::ffi::{c_int, c_short, c_void};
    use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::buf::{StackBuf, parse_u32_ascii};

    use super::{IpcError, IpcEvent, IpcSignal};

    pub const DEFAULT_PID_PATH: &str = "/tmp/wallslides.pid";

    const SIGINT: c_int = 2;
    const SIGUSR1: c_int = 10;
    const SIGUSR2: c_int = 12;
    const SIGTERM: c_int = 15;

    const F_SETFL: c_int = 4;
    const O_NONBLOCK: c_int = 0x800;
    const POLLIN: c_short = 0x0001;

    static RELOAD_FLAG: AtomicBool = AtomicBool::new(false);
    static NEXT_FLAG: AtomicBool = AtomicBool::new(false);
    static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
    static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    type SigHandler = extern "C" fn(c_int);

    unsafe extern "C" {
        fn kill(pid: c_int, sig: c_int) -> c_int;
        fn signal(sig: c_int, handler: SigHandler) -> usize;
        fn pipe(fds: *mut c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
    }

    extern "C" fn handle_signal(sig: c_int) {
        match sig {
            SIGUSR1 => RELOAD_FLAG.store(true, Ordering::Release),
            SIGUSR2 => NEXT_FLAG.store(true, Ordering::Release),
            SIGINT | SIGTERM => QUIT_FLAG.store(true, Ordering::Release),
            _ => return,
        }
        let fd = WAKE_WRITE_FD.load(Ordering::Acquire);
        if fd >= 0 {
            let byte: u8 = 1;
            // SAFETY: `write` to a non-blocking pipe fd is POSIX async-signal-safe.
            unsafe {
                let _ = write(fd, (&byte as *const u8).cast::<c_void>(), 1);
            }
        }
    }

    pub struct ServerInner {
        pid_path: PathBuf,
        read_fd: c_int,
        write_fd: c_int,
    }

    impl ServerInner {
        pub fn bind_default() -> Result<Self, IpcError> {
            Self::bind_at(Path::new(DEFAULT_PID_PATH))
        }

        pub fn bind_at(pid_path: &Path) -> Result<Self, IpcError> {
            if let Some(existing_pid) = read_pid(pid_path) {
                // SAFETY: `kill(pid, 0)` checks process liveness without sending a signal.
                if unsafe { kill(existing_pid, 0) } == 0 {
                    return Err(IpcError::AlreadyRunning);
                }
            }

            let mut fds = [-1 as c_int; 2];
            // SAFETY: `fds` points to 2 writable `c_int` slots.
            if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
                return Err(IpcError::CreateFailed);
            }
            // SAFETY: Both pipe ends are valid open fds.
            unsafe {
                let _ = fcntl(fds[0], F_SETFL, O_NONBLOCK);
                let _ = fcntl(fds[1], F_SETFL, O_NONBLOCK);
            }

            RELOAD_FLAG.store(false, Ordering::Release);
            NEXT_FLAG.store(false, Ordering::Release);
            QUIT_FLAG.store(false, Ordering::Release);
            WAKE_WRITE_FD.store(fds[1], Ordering::Release);

            // SAFETY: `handle_signal` uses only lock-free atomics and async-signal-safe `write`.
            unsafe {
                let _ = signal(SIGUSR1, handle_signal);
                let _ = signal(SIGUSR2, handle_signal);
                let _ = signal(SIGINT, handle_signal);
                let _ = signal(SIGTERM, handle_signal);
            }

            let mut pid_buf = StackBuf::<16>::new();
            let _ = pid_buf.push_u32(std::process::id());
            let _ = pid_buf.push_byte(b'\n');
            if fs::write(pid_path, pid_buf.as_bytes()).is_err() {
                WAKE_WRITE_FD.store(-1, Ordering::Release);
                // SAFETY: Closing pipe fds on initialization failure.
                unsafe {
                    let _ = close(fds[0]);
                    let _ = close(fds[1]);
                }
                return Err(IpcError::CreateFailed);
            }

            Ok(Self {
                pid_path: pid_path.to_path_buf(),
                read_fd: fds[0],
                write_fd: fds[1],
            })
        }

        pub fn wait(&self, timeout_ms: Option<u32>) -> Result<IpcEvent, IpcError> {
            if let Some(ev) = take_pending_event() {
                return Ok(ev);
            }
            let timeout = match timeout_ms {
                Some(ms) => ms.min(i32::MAX as u32) as c_int,
                None => -1,
            };
            let mut pfd = PollFd {
                fd: self.read_fd,
                events: POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` points to 1 valid `PollFd` wrapping our open `read_fd`.
            let rc = unsafe { poll(&mut pfd, 1, timeout) };
            drain_pipe(self.read_fd);

            if let Some(ev) = take_pending_event() {
                return Ok(ev);
            }
            if rc == 0 {
                Ok(IpcEvent::Timeout)
            } else if rc < 0 {
                // EINTR with no pending WallSlides signal -> treat as spurious wake/timeout.
                Ok(IpcEvent::Timeout)
            } else {
                Ok(IpcEvent::Timeout)
            }
        }
    }

    impl Drop for ServerInner {
        fn drop(&mut self) {
            WAKE_WRITE_FD.store(-1, Ordering::Release);
            let _ = fs::remove_file(&self.pid_path);
            // SAFETY: `read_fd` and `write_fd` are owned by `ServerInner`.
            unsafe {
                let _ = close(self.read_fd);
                let _ = close(self.write_fd);
            }
        }
    }

    fn take_pending_event() -> Option<IpcEvent> {
        if QUIT_FLAG.swap(false, Ordering::AcqRel) {
            Some(IpcEvent::Quit)
        } else if RELOAD_FLAG.swap(false, Ordering::AcqRel) {
            Some(IpcEvent::Reload)
        } else if NEXT_FLAG.swap(false, Ordering::AcqRel) {
            Some(IpcEvent::Next)
        } else {
            None
        }
    }

    fn drain_pipe(fd: c_int) {
        let mut scratch = [0u8; 32];
        loop {
            // SAFETY: `fd` is non-blocking and `scratch` is valid for 32 writable bytes.
            let n = unsafe { read(fd, scratch.as_mut_ptr().cast::<c_void>(), scratch.len()) };
            if n <= 0 {
                break;
            }
        }
    }

    fn read_pid(path: &Path) -> Option<c_int> {
        let bytes = fs::read(path).ok()?;
        let trimmed = core::str::from_utf8(&bytes).ok()?.trim_ascii();
        let pid_u32 = parse_u32_ascii(trimmed.as_bytes())?;
        let pid = c_int::try_from(pid_u32).ok()?;
        if pid > 1 { Some(pid) } else { None }
    }

    pub fn is_running() -> bool {
        let Some(pid) = read_pid(Path::new(DEFAULT_PID_PATH)) else {
            return false;
        };
        // SAFETY: `kill(pid, 0)` checks process liveness without delivering a signal.
        unsafe { kill(pid, 0) == 0 }
    }

    pub fn send_signal(sig: IpcSignal) -> bool {
        send_signal_at(Path::new(DEFAULT_PID_PATH), sig)
    }

    pub fn send_signal_at(pid_path: &Path, sig: IpcSignal) -> bool {
        let Some(pid) = read_pid(pid_path) else {
            return false;
        };
        let signo = match sig {
            IpcSignal::Reload => SIGUSR1,
            IpcSignal::Next => SIGUSR2,
            IpcSignal::Quit => SIGTERM,
        };
        // SAFETY: `pid` was validated > 1; `signo` is a standard POSIX signal constant.
        unsafe { kill(pid, signo) == 0 }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod imp {
    use super::{IpcError, IpcEvent, IpcSignal};

    pub struct ServerInner;

    impl ServerInner {
        pub fn bind_default() -> Result<Self, IpcError> {
            Ok(Self)
        }

        pub fn wait(&self, timeout_ms: Option<u32>) -> Result<IpcEvent, IpcError> {
            let ms = u64::from(timeout_ms.unwrap_or(60_000));
            std::thread::sleep(std::time::Duration::from_millis(ms));
            Ok(IpcEvent::Timeout)
        }
    }

    pub fn is_running() -> bool {
        false
    }

    pub fn send_signal(_sig: IpcSignal) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_named_events_deliver_reload_next_quit_and_timeout() {
        use crate::buf::StackBuf;
        use crate::rng::Xorshift64;

        let mut rng = Xorshift64::from_entropy();
        let mut prefix = StackBuf::<64>::new();
        prefix.push_str("Local\\WallSlidesTest_").unwrap();
        prefix.push_hex_u64(rng.next_u64()).unwrap();
        let p = prefix.as_str();

        let server = imp::ServerInner::bind_with_prefix(p, false).unwrap();

        // Duplicate bind on the same prefix detects already-running daemon.
        assert!(matches!(
            imp::ServerInner::bind_with_prefix(p, false),
            Err(IpcError::AlreadyRunning)
        ));

        // Short timeout returns Timeout when unsignaled.
        assert_eq!(server.wait(Some(5)).unwrap(), IpcEvent::Timeout);

        // Reload, Next, and Quit signals wake WaitForMultipleObjects immediately.
        assert!(imp::send_signal_with_prefix(p, IpcSignal::Reload));
        assert_eq!(server.wait(Some(500)).unwrap(), IpcEvent::Reload);

        assert!(imp::send_signal_with_prefix(p, IpcSignal::Next));
        assert_eq!(server.wait(Some(500)).unwrap(), IpcEvent::Next);

        assert!(imp::send_signal_with_prefix(p, IpcSignal::Quit));
        assert_eq!(server.wait(Some(500)).unwrap(), IpcEvent::Quit);

        drop(server);
        // After server drops, OpenEventW fails because no handle remains open.
        assert!(!imp::send_signal_with_prefix(p, IpcSignal::Next));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_pid_and_signals_deliver_reload_next_and_timeout() {
        use crate::buf::StackBuf;
        use crate::rng::Xorshift64;

        let mut rng = Xorshift64::from_entropy();
        let mut path = std::env::temp_dir();
        let mut fname = StackBuf::<64>::new();
        fname.push_str("wallslides_ipc_").unwrap();
        fname.push_hex_u64(rng.next_u64()).unwrap();
        fname.push_str(".pid").unwrap();
        path.push(fname.as_str());

        let server = imp::ServerInner::bind_at(&path).unwrap();
        assert!(matches!(
            imp::ServerInner::bind_at(&path),
            Err(IpcError::AlreadyRunning)
        ));
        assert_eq!(server.wait(Some(5)).unwrap(), IpcEvent::Timeout);

        assert!(imp::send_signal_at(&path, IpcSignal::Reload));
        assert_eq!(server.wait(Some(500)).unwrap(), IpcEvent::Reload);

        assert!(imp::send_signal_at(&path, IpcSignal::Next));
        assert_eq!(server.wait(Some(500)).unwrap(), IpcEvent::Next);

        drop(server);
        assert!(!path.exists());
    }
}

