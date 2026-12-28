//! A window kept ready for Win + E. Starting Daleris takes Windows a third of a second or more, most of it making the
//! window and loading the graphics driver, so with the switch on one copy of Daleris waits from sign-in with its window
//! made and drawn, but cloaked: it's on no screen, in no taskbar and in no Alt + Tab. Win + E hands it the place to
//! show through a pipe of its own (`pipe::ready_pipe_name`), it draws that, and comes out of its cloak a frame later.
//! From then on it's an ordinary window, and a few seconds later it starts the next one to wait. Starting Daleris any
//! other way asks for it too, see `took`.
//!
//! While it waits it draws nothing and asks for nothing: no frames, no update check, no settings written. It goes away
//! by itself when it's no longer wanted (a switch turned off) or no longer current (Daleris updated or moved).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use daleris_integration::pipe::{Request, Server};
use daleris_integration::reg::{ready_window_wanted, Hive};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, ReleaseMutex, ResetEvent, WaitForSingleObject};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The pipe, taken in `main` before the window is made, so a second copy started meanwhile stops at once.
static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// `--front`: the launcher started this window for someone waiting for it. See `App::ready_window`.
pub static FRONT_ON_START: AtomicBool = AtomicBool::new(false);

/// Still out of sight. Read by the thread that ends the process when Daleris is uninstalled or the switch goes off.
static WAITING: AtomicBool = AtomicBool::new(false);

/// Where a request from Win + E is, between the pipe's thread and the window's. The pipe answers "ok" only once the
/// window has taken it: a window that can't (its thread stuck, its graphics gone after a display change) says no,
/// Win + E starts a new window instead, and this one ends.
static HANDOVER: AtomicU8 = AtomicU8::new(NONE);
const NONE: u8 = 0;
const ASKED: u8 = 1;
const TAKEN: u8 = 2;
const GIVEN_UP: u8 = 3;
/// How long the window may take to pick a request up. Under the launcher's own wait for the answer.
const TAKE_WITHIN: Duration = Duration::from_millis(1000);
/// How long after the request the window is out of its cloak, drawn or not.
const SHOW_WITHIN: Duration = Duration::from_millis(300);
/// Out of the cloak, by the window's thread or the pipe's, whichever came first.
static REVEALED: AtomicBool = AtomicBool::new(false);
/// Held while waiting, so `hookctl::READY` can tell; let go when shown.
static RUNNING: Mutex<Option<isize>> = Mutex::new(None);

/// Takes the ready pipe for this process. False if another window is ready already, or none is wanted.
pub fn claim() -> bool {
    if !ready_window_wanted(&Hive::real()) || crate::update::in_the_way() {
        return false;
    }
    let Some(server) = Server::start_ready() else { return false };
    *SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(server);
    WAITING.store(true, Ordering::SeqCst);
    // out of sight, Windows would slow this process down, and with it the next Win + E; from its start, which a busy
    // PC makes slow too
    daleris_integration::front::stay_quick(true);
    let agent = daleris_integration::hookctl::READY;
    if let Ok(mutex) = unsafe { CreateMutexW(None, true, agent.running) } {
        *RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(mutex.0 as isize);
    }
    // uninstalling, "Restore File Explorer" and the switch going off ask it to go: at once while it waits
    if let Ok(stop) = unsafe { CreateEventW(None, true, false, agent.stop) } {
        // the event may be left from an earlier ask, for a window that has gone since: this one is wanted
        let _ = unsafe { ResetEvent(stop) };
        let stop = stop.0 as isize;
        let exe = program_now();
        let _ = std::thread::Builder::new().name("ready window stop".into()).spawn(move || { // i18n-ignore: thread name
            // Once a minute too, without a frame, as one that waits draws none: Daleris updated, moved or uninstalled,
            // or the switch turned off, and this one ends rather than wait on as a stale copy.
            loop {
                let asked = unsafe { WaitForSingleObject(HANDLE(stop as *mut _), 60_000) } == windows::Win32::Foundation::WAIT_OBJECT_0;
                // shown since, and an ordinary window now: what comes next is for the next one
                if !WAITING.load(Ordering::SeqCst) {
                    return;
                }
                if asked {
                    log::info!("the window kept ready was asked to go");
                    std::process::exit(0);
                }
                let hive = Hive::real();
                if program_now() != exe || hive.program_path() != exe.as_ref().map(|(p, _)| p.clone()) || !ready_window_wanted(&hive) || crate::update::in_the_way() {
                    log::info!("the window kept ready is no longer wanted, or Daleris changed or is about to: ending it");
                    std::process::exit(0);
                }
            }
        });
    }
    true
}

/// Hands a start to the window kept ready, which is on screen a few times sooner than a new one. False if there's none,
/// and then the next one is started, for the time after. Only for the Daleris that's set up here, not for another copy
/// of it, and not with administrator rights, which the waiting one doesn't have.
pub fn took(request: &Request) -> bool {
    let hive = Hive::real();
    if !ready_window_wanted(&hive) || crate::integration::is_elevated() || hive.program_path() != std::env::current_exe().ok() {
        return false;
    }
    let taken = daleris_integration::pipe::send_to_ready(request);
    if taken {
        log::info!("handed to the window kept ready {} ms after start", crate::logging::since_start().as_millis());
    } else {
        start_next();
    }
    taken
}

/// This program file and when it was written, to notice an update.
fn program_now() -> Option<(PathBuf, Option<SystemTime>)> {
    std::env::current_exe().ok().map(|p| {
        let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
        (p, modified)
    })
}

/// Shown: no longer waiting, which the next window to wait can say from now on.
fn stop_waiting() {
    WAITING.store(false, Ordering::SeqCst);
    if let Some(m) = RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        let _ = unsafe { ReleaseMutex(HANDLE(m as *mut _)) };
        let _ = unsafe { CloseHandle(HANDLE(m as *mut _)) };
    }
}

/// Whether this process was started to wait, and still is.
pub fn claimed() -> bool {
    SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()
}

pub struct Ready {
    requests: Receiver<(Request, Instant)>,
    /// the place to show was drawn: out of the cloak at the next frame
    pub reveal_next: bool,
    /// when the request came, for the log
    pub asked_at: Option<Instant>,
    hidden_from_taskbar: bool,
    /// the program file as it was when this copy started, to notice an update
    exe: Option<(PathBuf, Option<SystemTime>)>,
    checked: Instant,
}

impl Ready {
    /// Starts waiting for a request, with the window cloaked. Call once the window exists.
    pub fn begin(ctx: &eframe::egui::Context, hwnd: isize) -> Option<Ready> {
        let server = SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()?;
        cloak(hwnd, true);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("ready window".into()).spawn(move || { // i18n-ignore: thread name
            let done = std::sync::atomic::AtomicBool::new(false);
            server.run(
                || done.load(std::sync::atomic::Ordering::SeqCst),
                |request| {
                    let asked = Instant::now();
                    let what = match &request {
                        Request::Show => "a window".to_string(), // i18n-ignore: log text
                        Request::ThisPc => "This PC".to_string(), // i18n-ignore: log text
                        Request::Open(p) | Request::Select(p) => crate::logging::private(p),
                    };
                    log::info!("the window kept ready is asked for {what}");
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                    // To the front at once, still cloaked, while the launcher's right to hand that on is fresh: it
                    // lapses with the next key let go, and drawing the place first takes a frame or two.
                    let how = daleris_integration::front::bring_to_front(hwnd);
                    log::info!("to the front while still out of sight: {how:?}, {} ms after the ask", asked.elapsed().as_millis());
                    HANDOVER.store(ASKED, Ordering::SeqCst);
                    let _ = tx.send((request, asked));
                    ctx.request_repaint();
                    while asked.elapsed() < TAKE_WITHIN {
                        if HANDOVER.load(Ordering::SeqCst) == TAKEN {
                            // The window comes out of its cloak at its next frame, which Windows sometimes holds
                            // back for seconds while it's cloaked. Out of it from here then, a frame late at worst.
                            std::thread::spawn(move || {
                                std::thread::sleep(SHOW_WITHIN.saturating_sub(asked.elapsed()));
                                if !REVEALED.load(Ordering::SeqCst) {
                                    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
                                    WAITING.store(false, Ordering::SeqCst);
                                    log::warn!("the window kept ready didn't draw within {} ms: shown from the pipe's thread", SHOW_WITHIN.as_millis());
                                    show(hwnd, Some(asked));
                                }
                            });
                            return true;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if HANDOVER.compare_exchange(ASKED, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                        log::warn!("the window kept ready didn't take Win + E within {} ms: ending it, a new window opens instead", TAKE_WITHIN.as_millis());
                        // after the answer is written: the launcher opens a window of its own on "no"
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_millis(200));
                            std::process::exit(0);
                        });
                        return false;
                    }
                    true
                },
            );
        });
        let exe = std::env::current_exe().ok().map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, modified)
        });
        Some(Ready { requests: rx, reveal_next: false, asked_at: None, hidden_from_taskbar: false, exe, checked: Instant::now() })
    }

    /// The place Win + E asked for, once, unless the pipe's thread already gave up on this window.
    pub fn take_request(&mut self) -> Option<Request> {
        let (request, asked) = self.requests.try_recv().ok()?;
        if HANDOVER.compare_exchange(ASKED, TAKEN, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return None;
        }
        self.asked_at = Some(asked);
        Some(request)
    }

    /// Out of the taskbar, which shows the window's button once it's shown, cloak or not. Called each frame while
    /// waiting, which is only the few at the start.
    pub fn keep_out_of_taskbar(&mut self, hwnd: isize) {
        // a new taskbar, as after Explorer restarts, lists the window again
        if crate::shell::TASKBAR_CREATED.swap(false, Ordering::Relaxed) {
            self.hidden_from_taskbar = false;
        }
        if !self.hidden_from_taskbar && hwnd != 0 {
            self.hidden_from_taskbar = taskbar(hwnd, false);
        }
    }

    /// Still wanted and still the installed Daleris? Looked at once a minute; the caller ends the process if not.
    pub fn still_current(&mut self) -> bool {
        if self.checked.elapsed() < Duration::from_secs(60) {
            return true;
        }
        self.checked = Instant::now();
        let hive = Hive::real();
        let same_exe = match (&self.exe, hive.program_path()) {
            (Some((p, modified)), Some(installed)) => *p == installed && std::fs::metadata(p).and_then(|m| m.modified()).ok() == *modified,
            _ => false,
        };
        same_exe && ready_window_wanted(&hive)
    }
}

/// Into or out of the cloak: drawn and ready, but on no screen. Cloaked windows aren't in Alt + Tab either.
pub fn cloak(hwnd: isize, on: bool) {
    let value = windows::core::BOOL::from(on);
    let _ = unsafe { DwmSetWindowAttribute(HWND(hwnd as *mut _), DWMWA_CLOAK, &value as *const _ as *const _, 4) };
}

/// Shows or removes the window's taskbar button. True if the taskbar took it.
fn taskbar(hwnd: isize, show: bool) -> bool {
    let Ok(list) = (unsafe { CoCreateInstance::<_, ITaskbarList>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }) else { return false };
    unsafe {
        if list.HrInit().is_err() {
            return false;
        }
        let hwnd = HWND(hwnd as *mut _);
        if show { list.AddTab(hwnd) } else { list.DeleteTab(hwnd) }.is_ok()
    }
}

/// Out of the cloak, into the taskbar and in front: Win + E's window.
pub fn reveal(hwnd: isize, asked_at: Option<Instant>) {
    stop_waiting();
    show(hwnd, asked_at);
}

/// The part of `reveal` any thread can do. Once.
fn show(hwnd: isize, asked_at: Option<Instant>) {
    if REVEALED.swap(true, Ordering::SeqCst) {
        return;
    }
    cloak(hwnd, false);
    taskbar(hwnd, true);
    let how = daleris_integration::front::bring_to_front(hwnd);
    daleris_integration::front::stay_quick(false);
    let ms = asked_at.map_or(0, |t| t.elapsed().as_millis());
    if how == daleris_integration::front::Front::Behind {
        log::warn!("shown {ms} ms after the ask, but Windows kept it behind the window in front");
    } else {
        log::info!("shown in front {ms} ms after the ask ({how:?})");
    }
}

/// Moves the window onto the screen the pointer is on, when it isn't there or doesn't fit there any more: it was
/// placed at sign-in, and screens come and go and change size since. Keeps its size where that fits.
pub fn place_where_pointer_is(hwnd: isize) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut p = POINT::default();
        let mut r = RECT::default();
        if GetCursorPos(&mut p).is_err() || GetWindowRect(hwnd, &mut r).is_err() || IsZoomed(hwnd).as_bool() {
            return;
        }
        let screen = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(screen, &mut info).as_bool() {
            return;
        }
        let work = info.rcWork;
        let inside = r.left >= work.left && r.top >= work.top && r.right <= work.right && r.bottom <= work.bottom;
        if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) == screen && inside {
            return;
        }
        let (w, h) = ((r.right - r.left).min(work.right - work.left), (r.bottom - r.top).min(work.bottom - work.top));
        let (x, y) = (work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2);
        log::info!("the window kept ready moves to the screen the pointer is on");
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// The next window to keep ready, through the launcher, which waits a few seconds so it doesn't compete with this
/// one's first moments.
pub fn start_next() {
    if let Some(launcher) = Hive::real().read_text(daleris_integration::reg::RUN, daleris_integration::reg::RUN_READY_VALUE).and_then(|cmd| launcher_of(&cmd)) {
        let _ = std::process::Command::new(launcher).arg("--ready-window").spawn();
    }
}

/// The program in a Run command line, `"C:\path\daleris-open.exe" --ready-window`.
fn launcher_of(cmd: &str) -> Option<PathBuf> {
    let path = cmd.strip_prefix('"')?.split('"').next()?;
    Some(PathBuf::from(path)).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_is_read_from_its_run_line() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(launcher_of(&format!("\"{}\" --ready-window", exe.display())), Some(exe));
        assert_eq!(launcher_of(r#""C:\nowhere\daleris-open.exe" --ready-window"#), None, "a launcher that's gone");
        assert_eq!(launcher_of("daleris-open.exe --ready-window"), None);
    }
}
