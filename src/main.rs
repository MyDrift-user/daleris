#![windows_subsystem = "windows"]

// first, so `trf!` and `trn!` can be used everywhere below
#[macro_use]
mod i18n;
mod app;
mod archive;
mod bg;
mod check;
mod browser;
mod dirsize;
mod download;
mod duplicates;
mod eject;
mod fetch;
mod fileops;
mod fscommon;
#[cfg(windows)]
mod fsx;
#[cfg(not(windows))]
#[path = "fsx_unix.rs"]
mod fsx;
mod git;
mod history;
mod inside;
mod recent;
mod saved_search;
mod integration;
mod links;
mod listing;
mod live;
mod logging;
mod marks;
mod media;
mod motion;
mod newitems;
mod pdf;
mod policy;
#[cfg(windows)]
mod preview;
mod presence;
mod recycle;
mod recycled;
#[cfg(windows)]
mod ready;
mod remote;
mod search;
#[cfg(windows)]
mod shell;
#[cfg(not(windows))]
#[path = "shell_unix.rs"]
mod shell;
#[cfg(windows)]
mod sharing;
#[cfg(windows)]
mod shellns;
mod shellpath;
mod svg_icon;
mod theme;
mod torrent;
mod update;
mod util;

use daleris_integration::app::{ID, NAME};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use daleris_integration::target::{self, Target};

fn main() -> eframe::Result<()> {
    logging::init();
    // The extension hands over a download: one message in, one answer out, no window.
    if browser::started_by_one() {
        std::process::exit(browser::serve());
    }
    // Copying for another window of this program, see src/app/transfers.rs
    if std::env::args_os().nth(1).is_some_and(|a| a == "--transfers") {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(daleris_integration::by_build!(windows::core::w!("MyDrift.Daleris"), windows::core::w!("MyDrift.DalerisNightly")));
        }
        return app::serve_transfers();
    }
    // The small window for what the browser handed over, see src/app/download_window.rs
    if std::env::args_os().nth(1).is_some_and(|a| a == "--download-window") {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(daleris_integration::by_build!(windows::core::w!("MyDrift.Daleris"), windows::core::w!("MyDrift.DalerisNightly")));
        }
        let shown = app::serve_download_window(&std::env::args_os().nth(2).unwrap_or_default().to_string_lossy());
        if let Err(e) = &shown {
            log::error!("no window for a download: {e}");
            #[cfg(windows)]
            if let Some(code) = shell::start_with_direct3d() {
                std::process::exit(code);
            }
        }
        return shown;
    }
    // Downloading for all of them, see src/fetch.rs
    if std::env::args_os().nth(1).is_some_and(|a| a == "--downloads") {
        app::serve_downloads();
        return Ok(());
    }
    // A picker is part of another app's dialog, and does nothing but that.
    let picker = if std::env::args_os().nth(1).is_some_and(|a| a == "--pick") {
        let Some(request) = app::read_pick_request() else { std::process::exit(2) };
        Some(app::Picker::new(request))
    } else {
        util::adopt_old_settings();
        update::clean_after_update();
        if let Some(code) = update::handle_command_line().or_else(browser::handle_command_line).or_else(app::handle_integration_command) {
            std::process::exit(code);
        }
        None
    };
    // The same ID as the installers' shortcuts, so the taskbar treats the window and shortcut as one app.
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(daleris_integration::by_build!(windows::core::w!("MyDrift.Daleris"), windows::core::w!("MyDrift.DalerisNightly")));
    }
    let mut screenshot: Option<PathBuf> = None;
    let mut wanted = app::Wanted::default();
    let mut query: Option<String> = None;
    let mut new_window = false;
    // the window kept ready for Win + E: it must never take the front while it waits
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut waits_ready = false;
    let mut at: Option<(f32, f32)> = None;
    let mut named: Vec<OsString> = Vec::new();
    // Not `args()`: that panics on a path that isn't valid Unicode, which Windows allows.
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let lossy = |v: Option<OsString>| v.map(|s| s.to_string_lossy().into_owned());
        match a.to_str().unwrap_or("") {
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--path" => wanted.dir = args.next().map(PathBuf::from),
            "--select" => {
                let item = args.next().map(PathBuf::from);
                wanted.select = item.as_deref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                wanted.dir = item.as_deref().and_then(Path::parent).map(Path::to_path_buf);
            }
            "--this-pc" => wanted.this_pc = true,
            "--new-window" => new_window = true,
            // started by the launcher, for someone waiting: in front once it's drawn
            #[cfg(windows)]
            "--front" => ready::FRONT_ON_START.store(true, std::sync::atomic::Ordering::SeqCst),
            // waits out of sight for the next Win + E, see ready.rs
            #[cfg(windows)]
            "--ready-window" => {
                if !ready::claim() {
                    std::process::exit(0);
                }
                new_window = true;
                waits_ready = true;
            }
            // a tab dragged out: the new window's top left, in points
            "--at" => at = lossy(args.next()).and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?)))),
            "--pick" => {}
            "--query" => query = lossy(args.next()),
            "--search" => wanted.search = lossy(args.next()),
            // a magnet link or a .torrent file, from the system: nothing after it counts, as a website made it up
            "--torrent" => {
                wanted.offers.extend(lossy(args.next()).map(links::Offer::Torrent));
                break;
            }
            // a repository a website has a button for, from the browser's helper, see `links::deliver`
            "--offer" => {
                wanted.offers.extend(lossy(args.next()).as_deref().and_then(links::Offer::read));
                break;
            }
            // FIXME: Audit that the environment access only happens in single-threaded code.
            "--icons" => unsafe { std::env::set_var("DALERIS_VIEW", "icons") },
            // FIXME: Audit that the environment access only happens in single-threaded code.
            "--props" => unsafe { std::env::set_var("DALERIS_TEST_PROPS", args.next().unwrap_or_default()) },
            // FIXME: Audit that the environment access only happens in single-threaded code.
            "--native-title" => unsafe { std::env::set_var("DALERIS_TEST_NATIVE_TITLE", "1") },
            // FIXME: Audit that the environment access only happens in single-threaded code.
            "--settings" => unsafe { std::env::set_var("DALERIS_PAGE", args.next().unwrap_or_default()) },
            other if other.starts_with("--") => {}
            _ => named.push(a),
        }
    }
    if !named.is_empty() && wanted.dir.is_none() {
        if let Some(code) = read_named(&named, &mut wanted) {
            std::process::exit(code);
        }
    }
    wanted.dir = wanted.dir.map(whole);
    if picker.is_none() && screenshot.is_none() && !wanted.offers.is_empty() && links::hand_over(&wanted.offers) {
        std::process::exit(0);
    }
    // started again with nothing to open: a window of its own, unless the person prefers a tab in the open one
    #[cfg(windows)]
    let plain = wanted.dir.is_none() && !wanted.this_pc;
    // the others who could take this only know folders
    #[cfg(windows)]
    let new_window = new_window || !wanted.offers.is_empty();
    #[cfg(windows)]
    if picker.is_none() && screenshot.is_none() && !new_window && !(plain && app::starts_in_new_window()) && single_window_took(&wanted) {
        std::process::exit(0);
    }
    // no window at all for a drive Windows opens because it was just connected, when that's turned off
    #[cfg(windows)]
    if picker.is_none() && screenshot.is_none() && wanted.dir.as_deref().is_some_and(app::unwanted_new_drive) {
        std::process::exit(0);
    }
    // The window kept ready for Win + E is there for every other start too: from Start, the taskbar, another program
    // or Ctrl + N. Not for one that has to be somewhere or look for something, and not when the launcher just asked it.
    #[cfg(windows)]
    if picker.is_none() && screenshot.is_none() && query.is_none() && wanted.search.is_none() && at.is_none() && wanted.offers.is_empty() && !waits_ready && !ready::FRONT_ON_START.load(std::sync::atomic::Ordering::SeqCst) && ready::took(&request_for(&wanted)) {
        std::process::exit(0);
    }
    let _ = new_window;
    let is_picker = picker.is_some();
    let window_title = picker.as_ref().map_or(NAME.to_string(), app::Picker::window_title); // i18n-ignore: the app's name as window title
    if is_picker {
        app::end_pick_with_parent();
        wanted.dir = picker.as_ref().and_then(app::Picker::start_folder);
    }
    app::choose_logo(screenshot.is_some());
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(window_title)
        // matches the .desktop file, which is how Wayland desktops find the icon
        .with_app_id(ID)
        .with_inner_size(test_size().unwrap_or(if is_picker { [920.0, 600.0] } else { [1280.0, 800.0] }))
        .with_min_inner_size(if is_picker { [560.0, 400.0] } else { [720.0, 420.0] })
        .with_icon(std::sync::Arc::new(theme::logo_icon()))
        // a dialog has the frame dialogs have
        .with_decorations(is_picker || !app::starts_with_custom_titlebar(screenshot.is_some()))
        .with_drag_and_drop(true);
    // see-through, so what's behind it can show, or Mica. Not for a screenshot, which only has what Daleris draws itself:
    // the tab strip would be empty there, so it gets the colour it has without Mica instead.
    if !is_picker && (screenshot.is_none() || std::env::var_os("DALERIS_TEST_GLASS").is_some()) && app::starts_see_through() {
        viewport = viewport.with_transparent(true);
        theme::set_can_see_through(true);
    }
    // inside the work area of its screen: a dialog over the app that asked for it, a window of its own where the
    // pointer is, smaller than usual where the screen is small
    #[cfg(windows)]
    if test_size().is_none() && at.is_none() {
        let (wanted, min) = if is_picker { ([920.0, 600.0], [560.0, 400.0]) } else { ([1280.0, 800.0], [720.0, 420.0]) };
        let owner = picker.as_ref().map_or(0, |p| p.request.owner);
        // a frame Windows draws: borders and a title bar; Daleris's own title bar is inside the window
        let framed = is_picker || !app::starts_with_custom_titlebar(screenshot.is_some());
        if let Some((size, pos)) = shell::fit_window(wanted, min, owner, if framed { [16.0, 39.0] } else { [0.0, 0.0] }) {
            viewport = viewport.with_inner_size(size).with_min_inner_size([min[0].min(size[0]), min[1].min(size[1])]).with_position(pos);
        }
    }
    // under the pointer, a little left of it, as if the tab were picked up by its title
    if let Some((x, y)) = at {
        viewport = viewport.with_position([x - 120.0, y - 16.0]);
    }
    let background = std::env::var_os("DALERIS_TEST_BACKGROUND").is_some();
    if background {
        // test runs while someone is using this PC: out of sight, and it never takes focus
        // a sliver stays on screen, as a window that's wholly off it isn't asked to paint
        let width = test_size().map_or(if is_picker { 920.0 } else { 1280.0 }, |s| s[0]);
        viewport = viewport.with_active(false).with_position([2.0 - width, 40.0]);
    }
    // Shown without being activated: it was started by a window that had just come to the front, which Windows lets
    // take the front once, and that would take the keyboard from whatever the person is typing in, out of sight.
    if waits_ready {
        viewport = viewport.with_active(false);
    }
    if is_picker && !background {
        // It takes the place of a window that would be owned by the app, which another process's can't be.
        viewport = viewport.with_always_on_top().with_active(true);
    }
    log::debug!("opening the window {} ms after start", logging::since_start().as_millis());
    // On Windows the desktop compositor paces the window instead of OpenGL's swap interval, see `shell::pace_frame`
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // said, as eframe takes the other one by itself once it's there
    options.renderer = eframe::Renderer::Glow;
    options.glow_options.vsync = !cfg!(windows);
    #[cfg(windows)]
    shell::choose_renderer(&mut options);
    let result = eframe::run_native(NAME, options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, wanted, query, screenshot, picker))))); // i18n-ignore: the app's name, used as its id
    match &result {
        Ok(()) => log::info!("exited"),
        Err(e) => {
            log::error!("exited with an error: {e}");
            #[cfg(windows)]
            if let Some(code) = shell::start_with_direct3d() {
                std::process::exit(code);
            }
            #[cfg(windows)]
            shell::say_no_window(&e.to_string());
        }
    }
    result
}

/// Test hook: DALERIS_TEST_SIZE=w,h for a window of that size.
fn test_size() -> Option<[f32; 2]> {
    let v = std::env::var("DALERIS_TEST_SIZE").ok()?;
    let (w, h) = v.split_once(',')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

/// A folder named from the one this was started in, such as `.` or `..`, with its whole path: a tab goes up from it and is
/// kept by it, and another window that's asked to show it was started somewhere else. Touches no disk.
fn whole(dir: PathBuf) -> PathBuf {
    use std::path::Component;
    let up = dir.components().any(|c| c == Component::ParentDir);
    if remote::is_remote(&dir) || shellpath::is_shell(&dir) || (dir.is_absolute() && !up) {
        return dir;
    }
    // no folder at all is what's in front of a name alone, as in `--select a.txt`
    let here = if dir.as_os_str().is_empty() { Path::new(".") } else { dir.as_path() };
    let Ok(full) = std::path::absolute(here) else { return dir };
    let mut out = PathBuf::new();
    for c in full.components() {
        if c == Component::ParentDir {
            out.pop();
        } else {
            out.push(c);
        }
    }
    out
}

/// What a command line without switches names. Some(exit code) if it's for File Explorer rather than this program.
fn read_named(named: &[OsString], wanted: &mut app::Wanted) -> Option<i32> {
    // a server that's down doesn't get to hold up the window: the window can say what's wrong
    let wait = std::time::Duration::from_millis(600);
    let is_dir = |p: &Path| matches!(target::kind_within(p, wait), target::PathKind::Dir | target::PathKind::Unknown);
    let exists = |p: &Path| target::kind_within(p, wait) != target::PathKind::Missing;
    match target::parse(named, is_dir, exists) {
        Target::Nothing => {}
        Target::Dir(p) => wanted.dir = Some(p),
        Target::Select(p) => {
            wanted.select = p.file_name().map(|n| n.to_string_lossy().into_owned());
            wanted.dir = p.parent().map(Path::to_path_buf);
        }
        Target::ThisPc => wanted.this_pc = true,
        // a phone or camera, which Daleris shows itself
        #[cfg(windows)]
        Target::Shell(name) if target::is_device(&name) => wanted.dir = Some(PathBuf::from(name.strip_prefix("shell:").unwrap_or(&name))),
        #[cfg(windows)]
        Target::Shell(name) => match daleris_integration::explorer::resolve(&name) {
            Some(dir) => wanted.dir = Some(dir),
            // the Recycle Bin, Control Panel and so on: only Explorer can show those
            None => {
                daleris_integration::explorer::open_in_explorer(Some(std::ffi::OsStr::new(&name)));
                return Some(0);
            }
        },
        #[cfg(windows)]
        Target::Missing(m) => {
            daleris_integration::explorer::open_in_explorer(Some(&m));
            return Some(0);
        }
        // nothing else can open these on Linux or macOS, so it's just the usual window
        #[cfg(not(windows))]
        _ => {}
    }
    None
}

/// With "Open tabs in the running window" on, a window that's already there takes this.
#[cfg(windows)]
fn single_window_took(wanted: &app::Wanted) -> bool {
    use daleris_integration::pipe;
    use daleris_integration::reg::{policy_fixed, Hive};
    use daleris_integration::Feature;
    if policy_fixed(Feature::SingleWindow) == Some(false) || !Hive::real().flag(Feature::SingleWindow) {
        return false;
    }
    pipe::send(&request_for(wanted))
}

/// What a start wants shown, as another window is told it.
#[cfg(windows)]
fn request_for(wanted: &app::Wanted) -> daleris_integration::pipe::Request {
    use daleris_integration::pipe::Request;
    match (&wanted.dir, &wanted.select) {
        (Some(dir), Some(name)) => Request::Select(dir.join(name).into_os_string()),
        (Some(dir), None) => Request::Open(dir.clone().into_os_string()),
        _ if wanted.this_pc => Request::ThisPc,
        _ => Request::Show,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_named_from_here_gets_its_whole_path() {
        let here = std::env::current_dir().unwrap();
        for (named, want) in [(".", here.clone()), ("", here.clone()), ("..", here.parent().unwrap().to_path_buf()), ("Pictures", here.join("Pictures")), ("a/../b/.", here.join("b"))] {
            assert_eq!(whole(PathBuf::from(named)).as_os_str(), want.as_os_str(), "{named}");
        }
        assert_eq!(whole(here.join("a").join("..")).as_os_str(), here.as_os_str());
        for stays in [here.join("a"), PathBuf::from("sftp://nora@example.org/a")] {
            assert_eq!(whole(stays.clone()), stays);
        }
    }
}
