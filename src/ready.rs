//! A window kept ready for Win + E. Starting Daleris takes Windows a third of a second or more, most of it making the
//! window and loading the graphics driver, so with the switch on one copy of Daleris waits from sign-in with its window
//! made and drawn, but cloaked: it's on no screen, in no taskbar and in no Alt + Tab. Win + E hands it the place to
//! show through a pipe of its own (`pipe::ready_pipe_name`), it draws that, and comes out of its cloak a frame later.
//! From then on it's an ordinary window, and a few seconds later it starts the next one to wait.
//!
//! While it waits it draws nothing and asks for nothing: no frames, no update check, no settings written. It goes away
//! by itself when it's no longer wanted (a switch turned off) or no longer current (Daleris updated or moved).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use daleris_integration::pipe::{Request, Server};
use daleris_integration::reg::{ready_window_wanted, Hive};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, ReleaseMutex, ResetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The pipe, taken in `main` before the window is made, so a second copy started meanwhile stops at once.
static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// Still out of sight. Read by the thread that ends the process when Daleris is uninstalled or the switch goes off.
static WAITING: AtomicBool = AtomicBool::new(false);
/// Held while waiting, so `hookctl::READY` can tell; let go when shown.
static RUNNING: Mutex<Option<isize>> = Mutex::new(None);

/// Takes the ready pipe for this process. False if another window is ready already, or none is wanted.
pub fn claim() -> bool {
    if !ready_window_wanted(&Hive::real()) {
        return false;
    }
    let Some(server) = Server::start_ready() else { return false };
    *SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(server);
    WAITING.store(true, Ordering::SeqCst);
    let agent = daleris_integration::hookctl::READY;
    if let Ok(mutex) = unsafe { CreateMutexW(None, true, agent.running) } {
        *RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(mutex.0 as isize);
    }
    // uninstalling, "Restore File Explorer" and the switch going off ask it to go: at once while it waits
    if let Ok(stop) = unsafe { CreateEventW(None, true, false, agent.stop) } {
        // the event may be left from an earlier ask, for a window that has gone since: this one is wanted
        let _ = unsafe { ResetEvent(stop) };
        let stop = stop.0 as isize;
        let _ = std::thread::Builder::new().name("ready window stop".into()).spawn(move || { // i18n-ignore: thread name
            loop {
                unsafe { WaitForSingleObject(HANDLE(stop as *mut _), INFINITE) };
                if WAITING.load(Ordering::SeqCst) {
                    log::info!("the window kept ready was asked to go");
                    std::process::exit(0);
                }
                // shown since, and an ordinary window now: this was for the next one
                let _ = unsafe { ResetEvent(HANDLE(stop as *mut _)) };
                std::thread::sleep(Duration::from_secs(5));
            }
        });
    }
    true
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
    requests: Receiver<Request>,
    /// the place to show was drawn: out of the cloak at the next frame
    pub reveal_next: bool,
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
                    log::info!("the window kept ready is asked for {request:?}");
                    let _ = tx.send(request);
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                    ctx.request_repaint();
                },
            );
        });
        let exe = std::env::current_exe().ok().map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, modified)
        });
        Some(Ready { requests: rx, reveal_next: false, hidden_from_taskbar: false, exe, checked: Instant::now() })
    }

    /// The place Win + E asked for, once.
    pub fn take_request(&mut self) -> Option<Request> {
        self.requests.try_recv().ok()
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
pub fn reveal(hwnd: isize) {
    stop_waiting();
    cloak(hwnd, false);
    taskbar(hwnd, true);
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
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
