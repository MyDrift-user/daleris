//! `daleris-open`: what Windows runs for a folder or for Win + E once those switches are on.
//!
//! It stays small because it has one job that must never fail: get the person to a folder. If Daleris is gone, or a
//! policy turned the switch off, it takes our registry entries away and opens File Explorer, so an uninstall can't
//! leave folders that won't open, for this person or for anyone else on the PC.
//!
//! - `--folder "%1"`: the Folder class's verbs.
//! - `--win-e`: the registry route for Win + E.
//! - `--win-e-press`: the keyboard hook saw Win + E.
//! - `--win-e-hook`: stays running with that hook. See `hook.rs`.
//! - `--dialog-jump`: stays running for Ctrl + G in file dialogs. See `jump.rs`.
//! - `--autoplay`: AutoPlay's handler for a phone or camera just plugged in. See `autoplay.rs`.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
use daleris_integration::target::{kind_within, PathKind};
#[cfg(windows)]
const LOOK_FOR: std::time::Duration = std::time::Duration::from_millis(1500);

#[cfg(windows)]
mod autoplay;
#[cfg(windows)]
mod hook;
#[cfg(windows)]
mod jump;
#[cfg(windows)]
mod shellwin;

/// Text in the language Daleris shows, as it last wrote it to the registry ("en", "de" or "it"); before it has, the
/// language Windows is shown in. Read every time, as this can run for days while the setting changes. The launcher
/// can't use the app's catalogs, so each text carries its own translations.
#[cfg(windows)]
fn three(en: &'static str, de: &'static str, it: &'static str) -> &'static str {
    use daleris_integration::reg::{self, Hive};
    let code = Hive::real().read_text(reg::OWN_KEY, reg::LANGUAGE).unwrap_or_default();
    let code = match code.as_str() {
        "en" | "de" | "it" => code,
        // the primary language of Windows's display language
        _ => match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
            0x07 => "de".to_string(),
            0x10 => "it".to_string(),
            _ => "en".to_string(),
        },
    };
    match code.as_str() {
        "de" => de,
        "it" => it,
        _ => en,
    }
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    run(args);
}

#[cfg(windows)]
fn run(args: Vec<std::ffi::OsString>) {
    use daleris_integration::Feature;
    let first = args.first().and_then(|a| a.to_str()).unwrap_or("").to_string();
    match first.as_str() {
        "--win-e-hook" => hook::run(),
        "--dialog-jump" => jump::run(),
        // COM adds `-Embedding` after it
        "--autoplay" => autoplay::serve(),
        "--ready-window" => start_ready_window(),
        "--folder" => {
            open(&args[1..], Feature::Folders);
        }
        "--win-e" => {
            open(&[], Feature::WinE);
        }
        "--win-e-press" => {
            open(&[], Feature::WinEHook);
        }
        _ => {
            open(&args, Feature::Folders);
        }
    }
}

#[cfg(windows)]
use daleris_integration::reg::ready_window_wanted;

/// At sign-in: starts Daleris out of sight with a window ready, if that's wanted and Daleris is there. The window
/// itself starts the next one once it's been shown, see `ready.rs` in the program.
#[cfg(windows)]
fn start_ready_window() {
    // at sign-in the desktop has better things to do first, and after a Win + E the window just shown does
    std::thread::sleep(std::time::Duration::from_secs(3));
    let hive = daleris_integration::reg::Hive::real();
    if !ready_window_wanted(&hive) || daleris_integration::pipe::ready_is_up() {
        return;
    }
    // One start at a time per person and session: several asks at once (Win + E pressed again and again on a busy
    // PC, a window shown while another was starting) would each start a copy, and all but one would end again.
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    let Ok(starting) = (unsafe { windows::Win32::System::Threading::CreateMutexW(None, true, daleris_integration::by_build!(windows::core::w!(r"Local\DalerisReadyWindowStarting"), windows::core::w!(r"Local\DalerisNightlyReadyWindowStarting"))) }) else { return };
    let ours = unsafe { GetLastError() } != ERROR_ALREADY_EXISTS;
    if ours && !daleris_integration::pipe::ready_is_up() {
        if let Some(exe) = hive.program_path().filter(|p| p.is_file()) {
            if let Ok(mut child) = std::process::Command::new(exe).arg("--ready-window").spawn() {
                // held until it waits, or gave up, or a minute went by
                let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while std::time::Instant::now() < until && !daleris_integration::pipe::ready_is_up() && matches!(child.try_wait(), Ok(None)) {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
    }
    let _ = unsafe { CloseHandle(starting) };
}

/// The window the last plain Win + E started, while this process keeps running for the hook.
#[cfg(windows)]
static STARTING: std::sync::Mutex<Option<(std::process::Child, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Started moments ago, still running, and with no window on screen yet.
#[cfg(windows)]
fn still_starting((child, at): &(std::process::Child, std::time::Instant)) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    if at.elapsed() > std::time::Duration::from_secs(15) {
        return false;
    }
    let pid = child.id();
    let mut alive = 0u32;
    let h = unsafe { windows::Win32::System::Threading::OpenProcess(windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    if let Ok(h) = h {
        let _ = unsafe { windows::Win32::System::Threading::GetExitCodeProcess(h, &mut alive) };
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(h) };
    }
    // STILL_ACTIVE
    if alive != 259 {
        return false;
    }
    unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> windows::core::BOOL {
        let found = unsafe { &mut *(l.0 as *mut (u32, bool)) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        if owner == found.0 && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.1 = true;
            return false.into();
        }
        true.into()
    }
    let mut found = (pid, false);
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)) };
    !found.1
}

/// Gets the person to the folder. Says which way it went, for the Win + E log.
#[cfg(windows)]
fn open(args: &[std::ffi::OsString], feature: daleris_integration::Feature) -> &'static str {
    use daleris_integration::explorer::{open_in_explorer, resolve, select_in_explorer};
    use daleris_integration::pipe::Request;
    use daleris_integration::reg::{self, policy_fixed, Hive};
    use daleris_integration::target::{parse, Target};
    use daleris_integration::Feature;
    use std::ffi::{OsStr, OsString};
    use std::path::Path;

    let hive = Hive::real();
    let original: Option<OsString> = args.first().cloned();
    // Never wait long for a path: this runs in front of whatever is opening it. No answer may well be a server that's down, which Daleris can say more about than Explorer can.
    let target = parse(args, |p: &Path| matches!(kind_within(p, LOOK_FOR), PathKind::Dir | PathKind::Unknown), |p: &Path| kind_within(p, LOOK_FOR) != PathKind::Missing);
    let to_explorer = |t: &Target| match t {
        Target::Select(p) => select_in_explorer(p.as_os_str()),
        Target::Dir(p) => open_in_explorer(Some(p.as_os_str())),
        Target::ThisPc | Target::Nothing => open_in_explorer(None),
        Target::Shell(s) => open_in_explorer(Some(OsStr::new(s))),
        Target::Missing(m) => open_in_explorer(Some(m)),
    };
    // Daleris was uninstalled, or moved: put everything back for this person, and carry on with Explorer.
    let Some(exe) = hive.program_path().filter(|p| p.is_file()) else {
        daleris_integration::hookctl::stop_all();
        hive.restore_all();
        reg::remove_support_files(&hive, true);
        to_explorer(&target);
        return "Daleris is gone: put Explorer back"; // i18n-ignore: log line
    };
    // an administrator turned this off since Daleris last ran
    if policy_fixed(feature) == Some(false) {
        hive.remove(feature);
        to_explorer(&target);
        return "turned off by policy: opened File Explorer"; // i18n-ignore: log line
    }
    let route = std::cell::Cell::new("started a new window"); // i18n-ignore: log line
    let launch = |request: &Request| {
        // Daleris itself decides whether starting it again opens a window or a tab, by a setting of its own
        let show = matches!(request, Request::Show);
        if !show && hive.flag(Feature::SingleWindow) && daleris_integration::pipe::send(request) {
            route.set("handed to the running window"); // i18n-ignore: log line
            return true;
        }
        // the window kept ready shows at once, where starting one takes Windows a third of a second or more
        if ready_window_wanted(&hive) {
            if daleris_integration::pipe::send_to_ready(request) {
                route.set("handed to the window kept ready"); // i18n-ignore: log line
                return true;
            }
            route.set("no window was ready: started a new one"); // i18n-ignore: log line
            // none was waiting, as after it was ended in Task Manager: this time Daleris starts, and the next time one waits
            if let Ok(me) = std::env::current_exe() {
                let _ = std::process::Command::new(me).arg("--ready-window").spawn();
            }
        }
        // Win + E again while the window it started is still on its way, as on a busy PC: that one comes, and
        // starting more would only slow it down further
        if show && STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(still_starting) {
            route.set("a window is still on its way: no other started"); // i18n-ignore: log line
            return true;
        }
        let mut c = std::process::Command::new(&exe);
        // in front once drawn: the right this process hands on has often lapsed by then
        c.arg("--front");
        if !show {
            c.arg("--new-window");
        }
        match request {
            Request::Show => {}
            Request::ThisPc => {
                c.arg("--this-pc");
            }
            Request::Open(p) => {
                c.arg("--path").arg(p);
            }
            Request::Select(p) => {
                c.arg("--select").arg(p);
            }
        }
        // the new window may take the front, as this process is allowed to
        daleris_integration::front::claim_input();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
        }
        match c.spawn() {
            Ok(child) => {
                if show {
                    *STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((child, std::time::Instant::now()));
                }
                true
            }
            Err(_) => false,
        }
    };
    let opened = match &target {
        Target::Nothing => launch(&Request::Show),
        Target::ThisPc => launch(&Request::ThisPc),
        Target::Select(p) => launch(&Request::Select(p.clone().into_os_string())),
        Target::Dir(p) => {
            if matches!(feature, Feature::Folders) {
                // Always there for "Show in folder", switch or no switch: with no shell window to find, that call makes
                // the app wait 20 seconds and fail. The switch decides whether its file gets selected.
                let wants_it = hive.flag(Feature::Select) && policy_fixed(Feature::Select) != Some(false);
                shellwin::open_watching_for_selection(p, |selected| match selected.filter(|_| wants_it) {
                    Some(item) => launch(&Request::Select(item.into_os_string())),
                    None => launch(&Request::Open(p.clone().into_os_string())),
                })
            } else {
                launch(&Request::Open(p.clone().into_os_string()))
            }
        }
        // a phone or camera: Daleris shows those itself
        Target::Shell(name) if daleris_integration::target::is_device(name) => launch(&Request::Open(name.strip_prefix("shell:").unwrap_or(name).into())),
        Target::Shell(name) => match resolve(name) {
            Some(dir) => launch(&Request::Open(dir.into_os_string())),
            // the Recycle Bin, Control Panel and so on: only Explorer can show those
            None => {
                route.set("opened File Explorer for a place only it shows"); // i18n-ignore: log line
                to_explorer(&target)
            }
        },
        Target::Missing(_) => {
            route.set("opened File Explorer for a place that isn't there"); // i18n-ignore: log line
            to_explorer(&target)
        }
    };
    // Whatever went wrong, someone clicked a folder and should get one.
    if !opened {
        match original {
            Some(o) => {
                open_in_explorer(Some(&o));
            }
            None => {
                open_in_explorer(None);
            }
        }
        return "Daleris didn't start: opened File Explorer"; // i18n-ignore: log line
    }
    route.get()
}
