//! Win + E through a low-level keyboard hook, for Windows builds where the shortcut no longer asks the registry.
//!
//! This is a process of its own that stays running, started at sign-in. A low-level hook is called in this process, so
//! nothing loads into any other app, and only Win + E is ever kept back; every other key passes straight through
//! without being stored or looked at further.
//!
//! Windows gives a low-level hook a fraction of a second per key (`LowLevelHooksTimeout`). One that takes longer loses
//! that key (and Win + E opens File Explorer), and Windows may take the hook away without a word. So the hook has a
//! thread of its own that does nothing but answer it, at a high priority, and everything slow (the registry, the disk,
//! the log, opening a window) happens on the main thread. The main thread asks the hook's thread twice a second how
//! quickly it answers: only when it was slow enough for Windows to have given up on it (a busy PC, this process
//! stopped, the PC asleep) is the hook put in place again, the new one before the old one goes. Hooks are asked newest
//! first, so putting it in place again for no reason would keep changing its place among other programs' hooks.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use daleris_integration::hookctl::HOOK;
use daleris_integration::reg::{policy_fixed, Hive};
use daleris_integration::Feature;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Asks the thread with the message loop to act on a press, as the hook itself must return quickly.
const WM_PRESSED: u32 = WM_APP + 1;
/// What the hook decided for an E, for the log.
const WM_NOTE: u32 = WM_APP + 2;
/// A key with no meaning, pressed so that releasing Win doesn't open the Start menu.
const MASK_KEY: u16 = 0xE8;

static WIN_DOWN: AtomicBool = AtomicBool::new(false);
/// Was E kept back during this press of Win? Then so is the Start menu when Win goes up.
static KEPT_BACK: AtomicBool = AtomicBool::new(false);
/// Is the E key that was kept back still down? Its release is kept back too, and only that one.
static E_KEPT: AtomicBool = AtomicBool::new(false);
/// When E last went down while kept back, in the hook's own milliseconds: a held key repeats faster than this.
static E_LAST: AtomicU32 = AtomicU32::new(0);
/// Daleris is there and no administrator turned this off: looked at outside the hook, which must answer at once.
static USABLE: AtomicBool = AtomicBool::new(true);
/// The main thread, which acts on what the hook saw.
static THREAD: AtomicU32 = AtomicU32::new(0);
/// Presses counted from the start, so the log can tell them apart.
static PRESSES: AtomicU32 = AtomicU32::new(0);

/// How long a held E takes to repeat, at most: Windows lets the first repeat wait up to a second.
const REPEAT: u32 = 1100;
/// Asks the hook's thread how quickly it answers: the time it was sent, in `GetTickCount` milliseconds.
const WM_PING: u32 = WM_APP + 3;
/// The hook's thread put the hook in place again, for the log: how late the ping was.
const WM_RENEWED: u32 = WM_APP + 4;
/// How often the hook's thread is asked, in milliseconds.
const PING_EVERY: u32 = 500;
/// The hook's thread came back late to a ping: Windows may have given up on the hook, and the next key may not reach it.
static OVERDUE: AtomicBool = AtomicBool::new(false);
/// `slow_answer`, for the hook itself: a key it hears this late may have been passed on without it.
static SLOW: AtomicU32 = AtomicU32::new(u32::MAX);

/// How late an answer may be before the hook is put in place again: half of what Windows allows a hook, which is
/// `LowLevelHooksTimeout` in milliseconds when set (at most 1000 on current Windows) and 300 otherwise.
fn slow_answer() -> u32 {
    let mut ms = 0u32;
    let mut len = 4u32;
    let set = unsafe {
        windows::Win32::System::Registry::RegGetValueW(
            windows::Win32::System::Registry::HKEY_CURRENT_USER,
            windows::core::w!(r"Control Panel\Desktop"),
            windows::core::w!("LowLevelHooksTimeout"),
            windows::Win32::System::Registry::RRF_RT_REG_DWORD,
            None,
            Some(&mut ms as *mut u32 as *mut _),
            Some(&mut len),
        )
    }
    .is_ok();
    renew_after(set.then_some(ms))
}

fn renew_after(timeout: Option<u32>) -> u32 {
    (timeout.filter(|&t| t > 0).unwrap_or(300).min(1000) / 2).max(100)
}

pub fn run() {
    if policy_fixed(Feature::WinEHook) == Some(false) || !Hive::real().is_in_place(Feature::WinEHook) {
        return;
    }
    let Ok(mutex) = (unsafe { CreateMutexW(None, true, HOOK.running) }) else { return };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }
    let Ok(stop) = (unsafe { CreateEventW(None, true, false, HOOK.stop) }) else { return };
    THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    // a thread has no message queue until it asks for a message, and the hook posts to this one
    let mut msg = MSG::default();
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    daleris_integration::front::stay_quick(true);
    look_whether_usable();
    let (started, hooked) = std::sync::mpsc::channel();
    let hook_thread = std::thread::Builder::new().name("keyboard hook".into()).spawn(move || keep_hook(started)); // i18n-ignore: thread name
    let Ok(Some(hook_thread_id)) = hook_thread.map(|_| hooked.recv().ok().flatten()) else { return };
    note("hook in place"); // i18n-ignore: log line
    let mut pings = 0u32;
    let mut last_ping: Option<u32> = None;
    loop {
        // until the next ping is due, however many messages came in between
        let since = last_ping.map_or(0, |t| unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(t));
        let rc = unsafe { MsgWaitForMultipleObjects(Some(&[stop]), false, PING_EVERY.saturating_sub(since), QS_ALLINPUT) };
        if rc == WAIT_OBJECT_0 {
            break;
        }
        if rc == WAIT_TIMEOUT {
            // Stamped with when it was due, not now: if this whole process was stopped or the PC slept, the hook's
            // thread was stopped as long and sees the ping as that late.
            let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
            let due = last_ping.map_or(now, |t: u32| t.wrapping_add(PING_EVERY));
            let sent = if (now.wrapping_sub(due) as i32) > 0 { due } else { now };
            last_ping = Some(now);
            let _ = unsafe { PostThreadMessageW(hook_thread_id, WM_PING, WPARAM(0), LPARAM(sent as isize)) };
            pings += 1;
            // now and then, as Daleris can be uninstalled or a policy change while this runs
            if pings % 10 == 0 {
                look_whether_usable();
                // Task Manager's efficiency mode, or Windows deciding this process doesn't matter
                daleris_integration::front::stay_quick(true);
            }
            continue;
        }
        let mut quit = false;
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                quit = true;
            } else if msg.message == WM_PRESSED {
                // the right to bring a window to the front, which Daleris is handed: before anything else
                daleris_integration::front::claim_input();
                let n = PRESSES.fetch_add(1, Ordering::SeqCst) + 1;
                note(&format!("press {n}: Win + E received, opening Daleris")); // i18n-ignore: log line
                pressed(n);
                look_whether_usable();
            } else if msg.message == WM_RENEWED {
                note(&format!("the hook's thread answered {} ms late, so the hook was put in place again", msg.lParam.0)); // i18n-ignore: log line
            } else if msg.message == WM_NOTE {
                let bits = msg.lParam.0;
                let what = ["passed on", "Win's release went unheard: forgotten, E passed on", "kept back"].get(msg.wParam.0).copied().unwrap_or("?"); // i18n-ignore: log line
                let late = bits >> 8;
                note(&format!("E with Win {}: {what} (Win remembered {}, Win held {}, other modifier {}, the hook heard it {late} ms after the key)", if bits & 3 != 0 { "down" } else { "up" }, bits & 1 != 0, bits & 2 != 0, bits & 4 != 0)); // i18n-ignore: log line
            }
            unsafe { DispatchMessageW(&msg) };
        }
        if quit {
            break;
        }
    }
    let _ = unsafe { PostThreadMessageW(hook_thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    let _ = unsafe { ReleaseMutex(mutex) };
    let _ = unsafe { CloseHandle(mutex) };
}

/// The hook's own thread: puts the hook in place, answers it, and puts it in place again after answering a ping too
/// late (see the top of this file). Sends its thread id once the hook is in place, or None if Windows refused it.
fn keep_hook(started: std::sync::mpsc::Sender<Option<u32>>) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = started.send(None);
            return;
        };
        let install = || SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(module.into()), 0);
        let Ok(mut hook) = install() else {
            let _ = started.send(None);
            return;
        };
        let _ = started.send(Some(GetCurrentThreadId()));
        let slow = slow_answer();
        SLOW.store(slow, Ordering::SeqCst);
        let mut late_by = 0u32;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_PING {
                let late = windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(msg.lParam.0 as u32);
                if late >= slow {
                    late_by = late_by.max(late);
                    OVERDUE.store(true, Ordering::SeqCst);
                }
                // Between these two calls this thread takes no messages, so no key is seen twice or missed: the new
                // hook is in place before the old one goes. Not while a key of Win + E is down, as that's remembered;
                // the next ping does it then.
                if OVERDUE.load(Ordering::SeqCst) && !WIN_DOWN.load(Ordering::SeqCst) && !E_KEPT.load(Ordering::SeqCst) {
                    if let Ok(new) = install() {
                        let _ = UnhookWindowsHookEx(hook);
                        hook = new;
                        OVERDUE.store(false, Ordering::SeqCst);
                        let _ = PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_RENEWED, WPARAM(0), LPARAM(std::mem::take(&mut late_by) as isize));
                    }
                }
                continue;
            }
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// Opens Daleris from this process, on a thread of its own so the hook answers at once. Starting another copy of this
/// program first would add a whole process start, which antivirus software makes slow, to every Win + E.
fn pressed(n: u32) {
    let _ = std::thread::Builder::new().name("win-e".into()).spawn(move || { // i18n-ignore: thread name
        let started = std::time::Instant::now();
        let how = crate::open(&[], daleris_integration::Feature::WinEHook);
        note(&format!("press {n}: {how} after {} ms", started.elapsed().as_millis())); // i18n-ignore: log line
    });
}

/// The log is cut back to this size, in bytes, by starting a new one: the last one is kept as `.old`.
const LOG_MAX: u64 = 1024 * 1024;

/// With DALERIS_LOG set, as for the program, what the hook decided goes in `win-e-hook.log` next to Daleris's log.
pub(crate) fn note(what: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("DALERIS_LOG").is_some()) {
        return;
    }
    let Some(dir) = daleris_integration::reg::logs_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("win-e-hook.log"); // i18n-ignore: file name
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(&file, file.with_extension("log.old"));
    }
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = std::io::Write::write_all(&mut f, format!("{ms} {what}\n").as_bytes());
    }
}

/// Reads the registry and looks at the disk, which can take longer than Windows gives a keyboard hook: a hook that's
/// too slow loses that key press, and after a few Windows takes the hook away without a word.
fn look_whether_usable() {
    let usable = Hive::real().program_path().is_some_and(|p| p.is_file()) && policy_fixed(Feature::WinEHook) != Some(false);
    USABLE.store(usable, Ordering::SeqCst);
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT { unsafe {
    let next = || CallNextHookEx(None, code, wparam, lparam);
    if code != HC_ACTION as i32 {
        return next();
    }
    let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.time) >= SLOW.load(Ordering::Relaxed) {
        OVERDUE.store(true, Ordering::SeqCst);
    }
    let vk = VIRTUAL_KEY(info.vkCode as u16);
    let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    if vk == VK_LWIN || vk == VK_RWIN {
        WIN_DOWN.store(down, Ordering::SeqCst);
        if !down && KEPT_BACK.swap(false, Ordering::SeqCst) {
            mask_start_menu();
        }
        return next();
    }
    if vk == VK_E && !down && E_KEPT.swap(false, Ordering::SeqCst) {
        let _ = next();
        return LRESULT(1);
    }
    if vk == VK_E && down {
        let held = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
        let keys = Keys {
            remembered_win: WIN_DOWN.load(Ordering::SeqCst),
            win_held: held(VK_LWIN) || held(VK_RWIN),
            other_modifier: held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT),
        };
        let decision = on_e(keys);
        // for the log, written on the hook's own thread: which way it went, and what it knew
        // and how late: near Windows's limit for a hook, a key is passed on without it
        let late = (windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.time) as usize).min(1 << 20);
        let bits = keys.remembered_win as usize | (keys.win_held as usize) << 1 | (keys.other_modifier as usize) << 2 | late << 8;
        let _ = PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_NOTE, WPARAM(decision as usize), LPARAM(bits as isize));
        match decision {
            ForE::Pass => {}
            ForE::Forget => {
                WIN_DOWN.store(false, Ordering::SeqCst);
                KEPT_BACK.store(false, Ordering::SeqCst);
            }
            ForE::Take => {
                // Daleris is gone or an administrator turned this off: Windows keeps the shortcut. The launcher cleans up.
                if !USABLE.load(Ordering::SeqCst) {
                    let _ = PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_PRESSED, WPARAM(0), LPARAM(0));
                    return next();
                }
                KEPT_BACK.store(true, Ordering::SeqCst);
                // A key held down repeats, which should only open one window. Told by E itself: a release of Win this
                // hook never heard used to leave the last press counted as held, and the next Win + E did nothing.
                let last = E_LAST.swap(info.time, Ordering::SeqCst);
                if !is_repeat(E_KEPT.swap(true, Ordering::SeqCst), info.time.wrapping_sub(last)) {
                    let _ = PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_PRESSED, WPARAM(0), LPARAM(0));
                }
                // Other programs' hooks still hear of this E, only the app in front doesn't get it. One that opens
                // its own menu for a lone Win press, as Startline does, then knows this was a shortcut, whichever
                // hook Windows asked first.
                let _ = next();
                return LRESULT(1);
            }
        }
    }
    next()
}}

/// What the hook knows when E goes down.
#[derive(Clone, Copy)]
struct Keys {
    /// Win went down, and this hook hasn't heard it go up since
    remembered_win: bool,
    /// Windows says a Win key is down right now
    win_held: bool,
    /// Ctrl, Alt or Shift is down too
    other_modifier: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ForE {
    /// an E like any other, for whatever has the focus
    Pass,
    /// Win's release happened where this hook never hears it: Win + L, the UAC prompt, Ctrl + Alt + Del or switching
    /// users. Remembering Win as held would keep back every E typed from then on, so it's forgotten and E passes.
    Forget,
    /// Win + E: kept back, and Daleris opens
    Take,
}

/// Is this E a held one repeating? Only while the last one hasn't gone up, and came moments ago: an E whose release
/// went unheard doesn't hold back the next press.
fn is_repeat(e_still_down: bool, ms_since_last: u32) -> bool {
    e_still_down && ms_since_last < REPEAT
}

fn on_e(k: Keys) -> ForE {
    match k {
        Keys { remembered_win: false, .. } => ForE::Pass,
        Keys { win_held: false, .. } => ForE::Forget,
        // Win + Ctrl + E and the like belong to someone else
        Keys { other_modifier: true, .. } => ForE::Pass,
        _ => ForE::Take,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_win_and_e_together_are_kept_back() {
        let k = |remembered_win, win_held, other_modifier| on_e(Keys { remembered_win, win_held, other_modifier });
        assert_eq!(k(true, true, false), ForE::Take, "Win + E");
        assert_eq!(k(false, false, false), ForE::Pass, "a plain E");
        assert_eq!(k(false, true, false), ForE::Pass, "Win pressed before the hook started: Windows keeps it");
        assert_eq!(k(true, true, true), ForE::Pass, "Win + Shift + E belongs to someone else");
        // the bug: Win went up on the lock screen, and every E typed afterwards vanished
        assert_eq!(k(true, false, false), ForE::Forget, "a Win release the hook never heard");
        assert_eq!(k(true, false, true), ForE::Forget);
    }

    #[test]
    fn the_hook_is_renewed_at_half_of_what_windows_allows() {
        assert_eq!(renew_after(None), 150, "Windows's default of 300 ms");
        assert_eq!(renew_after(Some(0)), 150);
        assert_eq!(renew_after(Some(1000)), 500);
        assert_eq!(renew_after(Some(5000)), 500, "Windows caps it at a second");
        assert_eq!(renew_after(Some(50)), 100, "never so soon that a busy moment counts");
    }

    #[test]
    fn only_a_held_e_counts_as_the_same_press() {
        assert!(is_repeat(true, 33), "a held E repeating");
        assert!(is_repeat(true, 1000), "the first repeat, after the longest delay Windows allows");
        assert!(!is_repeat(false, 33), "E went up in between: a new press");
        // the bug: the release went unheard, and the next Win + E was taken for a repeat and opened nothing
        assert!(!is_repeat(true, 5000), "an E whose release this hook missed");
    }
}

/// Windows opens the Start menu when Win goes up with nothing pressed in between. Something now was.
unsafe fn mask_start_menu() { unsafe {
    let press = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(MASK_KEY), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let inputs = [press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}}
