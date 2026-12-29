//! The log file and crash capture. Panics on any thread go in with a backtrace. On Linux and
//! macOS so do fatal signals, and, when not started from a terminal, whatever system libraries
//! print to stderr. A "started" line with no "exited" line after it means the process was killed.
//! DALERIS_LOG=debug or DALERIS_LOG=trace logs more.

use std::fs::File;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

const MAX_SIZE: u64 = 2 * 1024 * 1024;

static FILE: Mutex<Option<File>> = Mutex::new(None);
static PATH: OnceLock<PathBuf> = OnceLock::new();
static STARTED: OnceLock<std::time::Instant> = OnceLock::new();

/// The log file, if one could be opened.
pub fn path() -> Option<&'static PathBuf> {
    PATH.get()
}

/// How long ago the process started, as near as it can tell: opening the log is the first thing it does.
pub fn since_start() -> std::time::Duration {
    STARTED.get().map_or(std::time::Duration::ZERO, std::time::Instant::elapsed)
}

/// A path of the person's, for a log line. The names of their files and folders are theirs, so only where it starts
/// is written ("C:\...", "\\server\...", "/..."), and the whole path when DALERIS_LOG asks for more. Text without a
/// `/` or `\` is no path and stays as it is, so icon keys such as `e:pdf|32` keep saying which icon.
pub fn private(path: impl AsRef<std::ffi::OsStr>) -> String {
    let text = path.as_ref().to_string_lossy();
    // it names what somebody downloads, and the addresses in it can hold a key
    if text.get(..7).is_some_and(|t| t.eq_ignore_ascii_case("magnet:")) {
        return "magnet:...".into();
    }
    if log::log_enabled!(log::Level::Debug) || !text.contains(['/', '\\']) {
        return text.into_owned();
    }
    let lead = text.len() - text.trim_start_matches(['/', '\\']).len();
    match text[lead..].find(['/', '\\']) {
        Some(i) => format!("{}...", &text[..lead + i + 1]),
        None => format!("{}...", &text[..lead]),
    }
}

fn stamp() -> String {
    let ft = crate::util::now_filetime();
    let t = crate::util::filetime_local(ft);
    let sec = ft / 10_000_000 % 60;
    let ms = ft / 10_000 % 1000;
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{sec:02}.{ms:03}", t.year, t.month, t.day, t.hour, t.minute)
}

fn write_line(line: &str) {
    let mut file = FILE.lock().unwrap_or_else(PoisonError::into_inner);
    if let (Some(f), Some(path)) = (file.as_mut(), PATH.get()) {
        // Over the size, the log becomes daleris.old.log and a new one starts. Several processes share it, so one whose
        // file another has moved (it's no longer as long as the file at the path) opens the new one.
        let at_path = std::fs::metadata(path).map(|m| m.len()).ok();
        let full = at_path.is_some_and(|n| n > MAX_SIZE);
        if full {
            let _ = std::fs::rename(path, path.with_file_name("daleris.old.log"));
        }
        if full || at_path != f.metadata().map(|m| m.len()).ok() {
            if let Ok(new) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                #[cfg(unix)]
                crash::follow(&new);
                *f = new;
            }
        }
        let _ = f.write_all(line.as_bytes());
    }
    let mut err = std::io::stderr();
    if err.is_terminal() {
        let _ = err.write_all(line.as_bytes());
    }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // what the library for torrents says has their names and the addresses of trackers in it, and those for servers
        // write down what they send, sign-ins and all. The one for SVGs quotes them, and those can be a person's own
        m.level() <= log::max_level() && !["usvg", "resvg", "simplecss", "librqbit", "tracing::", "reqwest", "hyper", "suppaftp", "russh", "rustls"].iter().any(|t| m.target().starts_with(t))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            write_line(&format!("{} [{}] {:<5} {}: {}\n", stamp(), std::process::id(), r.level(), r.target(), r.args()));
        }
    }
    fn flush(&self) {}
}

/// The system, desktop and session type are the first things to know about a crash.
fn log_start() {
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| "-".into());
    // switches and words as they are, paths as `private` writes them
    let arg = |a: std::ffi::OsString| {
        let a = a.to_string_lossy().into_owned();
        match a.split_once('=') {
            Some((switch, value)) if a.starts_with('-') => format!("{switch}={}", private(value)),
            _ => private(&a),
        }
    };
    log::info!("{} {} started on {} {}, arguments: {:?}", daleris_integration::app::NAME, crate::update::CURRENT, std::env::consts::OS, std::env::consts::ARCH, std::env::args_os().skip(1).map(arg).collect::<Vec<_>>());
    if cfg!(target_os = "linux") {
        log::info!(
            "session: XDG_SESSION_TYPE={} XDG_CURRENT_DESKTOP={} WAYLAND_DISPLAY={} DISPLAY={} WINIT_UNIX_BACKEND={}",
            env("XDG_SESSION_TYPE"),
            env("XDG_CURRENT_DESKTOP"),
            env("WAYLAND_DISPLAY"),
            env("DISPLAY"),
            env("WINIT_UNIX_BACKEND")
        );
    }
}

pub fn init() {
    let _ = STARTED.set(std::time::Instant::now());
    let level = match std::env::var("DALERIS_LOG").as_deref() {
        Ok("trace") => log::LevelFilter::Trace,
        Ok("debug") => log::LevelFilter::Debug,
        _ => log::LevelFilter::Info,
    };
    if let Some(dir) = crate::util::log_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("daleris.log");
        if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            #[cfg(unix)]
            crash::install(&f);
            *FILE.lock().unwrap_or_else(PoisonError::into_inner) = Some(f);
            let _ = PATH.set(path);
        }
    }
    let _ = log::set_logger(&Logger);
    log::set_max_level(level);
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        write_line(&format!("{} [{}] CRASH panic on thread '{name}': {info}\n{}\n", stamp(), std::process::id(), std::backtrace::Backtrace::force_capture())); // i18n-ignore: crash text for the log file
    }));
    log_start();
    test_crash();
}

/// Test hook: DALERIS_TEST_CRASH=panic or =signal, to check that a crash really reaches the log.
fn test_crash() {
    match std::env::var("DALERIS_TEST_CRASH").as_deref() {
        Ok("panic") => panic!("test panic from DALERIS_TEST_CRASH"),
        #[cfg(unix)]
        // Handlers hand over to the next one and return, which ends things for a real fault as that
        // repeats by itself. A raised signal doesn't, so keep raising it.
        Ok("signal") => loop {
            unsafe {
                libc::raise(libc::SIGSEGV);
            }
        },
        _ => {}
    }
}

/// Fatal signals, such as a segmentation fault in a graphics driver. A signal handler may only do
/// very little, so the log file is reached through a kept file descriptor, with no locks or allocation.
#[cfg(unix)]
mod crash {
    use std::ffi::{c_int, c_void};
    use std::io::IsTerminal;
    use std::os::fd::AsRawFd;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::OnceLock;

    unsafe extern "C" {
        fn backtrace(buffer: *mut *mut c_void, size: c_int) -> c_int;
        fn backtrace_symbols_fd(buffer: *const *mut c_void, size: c_int, fd: c_int);
    }

    const SIGNALS: [(c_int, &[u8]); 5] =
        [(libc::SIGSEGV, b"SIGSEGV"), (libc::SIGBUS, b"SIGBUS"), (libc::SIGABRT, b"SIGABRT"), (libc::SIGILL, b"SIGILL"), (libc::SIGFPE, b"SIGFPE")];

    struct Previous(Vec<(c_int, libc::sigaction)>);
    // Only written once, before any handler can read it.
    unsafe impl Send for Previous {}
    unsafe impl Sync for Previous {}

    static FD: AtomicI32 = AtomicI32::new(-1);
    static PREVIOUS: OnceLock<Previous> = OnceLock::new();

    fn put(fd: c_int, b: &[u8]) {
        unsafe {
            libc::write(fd, b.as_ptr() as *const c_void, b.len());
        }
    }

    extern "C" fn on_signal(sig: c_int) {
        let fd = FD.load(Ordering::Relaxed);
        put(fd, b"\nCRASH fatal signal "); // i18n-ignore: crash text for the log file
        put(fd, SIGNALS.iter().find(|(s, _)| *s == sig).map_or(b"unknown", |(_, n)| *n));
        put(fd, b", native backtrace:\n"); // i18n-ignore: crash text for the log file
        let mut frames = [std::ptr::null_mut(); 64];
        unsafe {
            let n = backtrace(frames.as_mut_ptr(), frames.len() as c_int);
            backtrace_symbols_fd(frames.as_ptr(), n, fd);
            // Hand over to what was there before; returning repeats the fault, and that ends the process.
            if let Some(prev) = PREVIOUS.get().and_then(|p| p.0.iter().find(|(s, _)| *s == sig)) {
                libc::sigaction(sig, &prev.1, std::ptr::null_mut());
            }
        }
    }

    /// Crashes and stderr go to this file from now on: the log opened, or the new one after it filled up.
    pub fn follow(file: &std::fs::File) {
        let fd = file.as_raw_fd();
        FD.store(fd, Ordering::Relaxed);
        // Started from a desktop, stderr goes nowhere. X11, Wayland and Mesa report fatal errors there.
        if !std::io::stderr().is_terminal() {
            unsafe {
                libc::dup2(fd, libc::STDERR_FILENO);
            }
        }
    }

    pub fn install(file: &std::fs::File) {
        follow(file);
        let mut frames = [std::ptr::null_mut(); 4];
        unsafe {
            // The first call loads a library, which isn't safe inside a signal handler.
            backtrace(frames.as_mut_ptr(), frames.len() as c_int);
            let mut prev = Vec::with_capacity(SIGNALS.len());
            for (sig, _) in SIGNALS {
                let mut new: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = on_signal as extern "C" fn(c_int) as usize;
                // Rust's own alternate stack lets this run after a stack overflow, and a crash inside
                // the handler itself falls through to the default action.
                new.sa_flags = libc::SA_ONSTACK | libc::SA_RESETHAND;
                libc::sigemptyset(&mut new.sa_mask);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(sig, &new, &mut old) == 0 {
                    prev.push((sig, old));
                }
            }
            let _ = PREVIOUS.set(Previous(prev));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_persons_paths_are_left_out_of_the_log() {
        // no DALERIS_LOG in tests: only where a path starts
        assert_eq!(super::private(r"C:\Users\anna\Payroll 2026.xlsx"), r"C:\...");
        assert_eq!(super::private(r"\\fileserver\hr\salaries"), r"\\fileserver\...");
        assert_eq!(super::private("/home/anna/Taxes"), "/home/...");
        assert_eq!(super::private("p:c:\\users\\anna\\desktop\\taxes.lnk|32"), "p:c:\\...");
        assert_eq!(super::private("e:pdf|32"), "e:pdf|32", "no path");
        assert_eq!(super::private("magnet:?xt=urn:btih:a6&tr=https%3A%2F%2Fa.example%2Fkey"), "magnet:...");
    }
}
