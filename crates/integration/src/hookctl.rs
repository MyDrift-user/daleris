//! Telling whether the small programs that stay running do so, and stopping them: the Win + E hook and the Ctrl + G
//! watcher, both in the launcher, and the window kept ready for Win + E.

use crate::by_build;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenEventW, OpenMutexW, SetEvent, EVENT_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE};

#[derive(Clone, Copy)]
pub struct Agent {
    /// held while it runs
    pub running: PCWSTR,
    /// set to make it stop
    pub stop: PCWSTR,
    /// the launcher's argument for it
    pub arg: &'static str,
}

// SAFETY: these only ever point at string constants.
unsafe impl Sync for Agent {}

pub const HOOK: Agent = Agent { running: by_build!(w!(r"Local\DalerisWinEHook"), w!(r"Local\DalerisNightlyWinEHook")), stop: by_build!(w!(r"Local\DalerisWinEHookStop"), w!(r"Local\DalerisNightlyWinEHookStop")), arg: "--win-e-hook" };
pub const JUMP: Agent = Agent { running: by_build!(w!(r"Local\DalerisDialogJump"), w!(r"Local\DalerisNightlyDialogJump")), stop: by_build!(w!(r"Local\DalerisDialogJumpStop"), w!(r"Local\DalerisNightlyDialogJumpStop")), arg: "--dialog-jump" };
/// The window kept ready for Win + E, while it waits: Daleris itself, started by the launcher with this argument.
pub const READY: Agent = Agent { running: by_build!(w!(r"Local\DalerisReadyWindow"), w!(r"Local\DalerisNightlyReadyWindow")), stop: by_build!(w!(r"Local\DalerisReadyWindowStop"), w!(r"Local\DalerisNightlyReadyWindowStop")), arg: "--ready-window" };

impl Agent {
    pub fn is_running(&self) -> bool {
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, self.running) } {
            Ok(h) => {
                let _ = unsafe { CloseHandle(h) };
                true
            }
            Err(_) => false,
        }
    }

    /// Tells it to stop, and returns once it has or after two seconds.
    pub fn stop(&self) {
        if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, self.stop) } {
            let _ = unsafe { SetEvent(event) };
            let _ = unsafe { CloseHandle(event) };
            for _ in 0..40 {
                if !self.is_running() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// Stops everything that stays running.
pub fn stop_all() {
    HOOK.stop();
    JUMP.stop();
    READY.stop();
}
