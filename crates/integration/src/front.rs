//! Getting a window in front with the keyboard, when a process in the background was asked for it, and keeping the
//! processes that wait for Win + E quick to answer.
//!
//! Windows lets a process take the front only while it's allowed to: it's the one in front, it was handed the right by
//! one that is (`AllowSetForegroundWindow`), or it gave the last input. A keyboard hook is none of these on its own,
//! and the right handed on lapses with the next key the person lets go. So whoever acts on Win + E first gives an
//! input of its own that does nothing (a mouse move of no distance), which makes it the last to give input, and hands
//! the right on from there.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// An input that moves nothing and presses nothing, so that this process gave the last input and may take the front,
/// or hand that on.
pub fn claim_input() {
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
    let _ = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

/// How a window got to the front, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// it was in front already, or Windows let it come at the first ask
    AtOnce,
    /// after an input of its own
    AfterInput,
    /// by sharing input with the window in front for a moment
    Attached,
    /// Windows kept it behind: it flashes in the taskbar instead
    Behind,
}

/// Brings `hwnd` to the front with the keyboard focus, restoring it if minimized. Tries the polite way first.
pub fn bring_to_front(hwnd: isize) -> Front {
    let hwnd = HWND(hwnd as *mut _);
    let in_front = || unsafe { GetForegroundWindow() } == hwnd;
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if in_front() || SetForegroundWindow(hwnd).as_bool() && in_front() {
            return Front::AtOnce;
        }
        claim_input();
        if SetForegroundWindow(hwnd).as_bool() && in_front() {
            return Front::AfterInput;
        }
        // the window in front shares its input state for a moment, and with it the right to change the front
        let front = GetForegroundWindow();
        let theirs = GetWindowThreadProcessId(front, None);
        let mine = GetCurrentThreadId();
        let attached = theirs != 0 && theirs != mine && AttachThreadInput(mine, theirs, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(mine, theirs, false);
        }
        if in_front() { Front::Attached } else { Front::Behind }
    }
}

/// Keeps Windows from slowing this process down to save power, which it does to processes with nothing on screen,
/// such as the keyboard hook and the window kept ready: Win + E would wait for them. `false` gives the choice back.
pub fn stay_quick(on: bool) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: 0,
    };
    let _ = unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &state as *const _ as *const _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32) };
    // A step above other programs while waiting, so a busy PC doesn't keep Win + E waiting: these processes do almost
    // nothing until then. That also undoes efficiency mode in Task Manager, which drops it to the lowest there is.
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), if on { ABOVE_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }) };
}
