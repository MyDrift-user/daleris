//! Windows shell integration: real file icons & thumbnails, the native
//! context menu, open / open-with / properties, recycle bin, file copy/move,
//! the system clipboard (so copy/paste works with Explorer), network drives.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use windows::core::{w, Interface, PCSTR, PCWSTR, PSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::NetworkManagement::WNet::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetAsyncKeyState, GetKeyState, VK_CONTROL, VK_DELETE, VK_INSERT, VK_SHIFT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util::{from_wide, wide};

/// Windows has its own Properties dialog that can be opened instead of ours.
pub const HAS_NATIVE_PROPERTIES: bool = true;

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

/// Without a graphics driver that knows OpenGL there's no window to say so in, as on a PC that only has the one Windows
/// comes with. It would just not start.
pub fn say_no_window(error: &str) {
    let text = trf!("Daleris can't open its window, as this PC's graphics driver offers neither OpenGL 2.0 nor Direct3D 12. Installing the driver from the maker of the graphics card usually helps.\n\n{error}", error = error);
    let (text, title) = (wide(&text), daleris_integration::by_build!(w!("Daleris"), w!("Daleris Nightly"))); // i18n-ignore: the app's name
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), title, MB_OK | MB_ICONERROR);
    }
}

/// Whether this Windows has Mica for apps: Windows 11 from build 22621.
pub fn has_mica() -> bool {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    crate::fsx::reg_text(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|b| b.parse::<u32>().ok()).is_some_and(|b| b >= 22621)
}

/// Whether Windows can blur what's behind the window: from the same build on.
pub fn can_frost() -> bool {
    has_mica()
}

/// Moving the window doesn't change what's in it, but every step of a move would have the window drawn again, and
/// inside Windows's move loop each of those draws holds up the next step: a drag gets as slow as drawing is. So while
/// the window is being dragged, its moves aren't passed on, and where it ended up is told once when the drag is over.
/// The same hook takes the back and forward commands Windows sends as WM_APPCOMMAND: from mouse software such as
/// Logitech's, which can send them in place of the side buttons, and from keyboards' Back and Forward keys.
pub fn quiet_moves(hwnd: isize, ctx: &eframe::egui::Context) {
    if hwnd != 0 {
        let _ = WAKE.set(ctx.clone());
        MAIN.store(hwnd, Ordering::Relaxed);
        let _ = unsafe { SetWindowSubclass(HWND(hwnd as *mut _), Some(quiet_moves_proc), 0x6d6f7665, 0) };
        // what it was before the hook was there, see WM_ERASEBKGND
        if with_direct3d() {
            let _ = unsafe { InvalidateRect(Some(HWND(hwnd as *mut _)), None, true) };
        }
    }
}

static DRAGGING: AtomicBool = AtomicBool::new(false);
/// The window has frosted glass behind it, see `set_backdrop`.
static FROSTED: AtomicBool = AtomicBool::new(false);
/// A back (1) or forward (2) command waiting for the next frame, 0 for none.
static APP_NAV: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static WAKE: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub enum AppNav {
    Back,
    Forward,
}

/// A back or forward command Windows sent since the last frame.
pub fn take_app_command() -> Option<AppNav> {
    match APP_NAV.swap(0, Ordering::Relaxed) {
        1 => Some(AppNav::Back),
        2 => Some(AppNav::Forward),
        _ => None,
    }
}

/// Ctrl+V or Shift+Insert was pressed. With only files on the clipboard egui says nothing about it, and looking whether the key is down
/// at each frame misses a quick press between two of them.
static PASTE: AtomicBool = AtomicBool::new(false);

/// Shift+Delete was pressed. egui takes it for Cut, which it was in old Windows programs' text fields.
static SHIFT_DELETE: AtomicBool = AtomicBool::new(false);

/// Insert was the last key pressed: egui says Ctrl+Insert and Shift+Insert as it says Ctrl+C and Ctrl+V.
static INSERT: AtomicBool = AtomicBool::new(false);

pub fn insert_was_last() -> bool {
    INSERT.load(Ordering::Relaxed)
}

/// Shift+Delete since the last frame.
pub fn take_shift_delete() -> bool {
    SHIFT_DELETE.swap(false, Ordering::Relaxed)
}

/// Ctrl+V or Shift+Insert since the last frame.
pub fn take_paste() -> bool {
    PASTE.swap(false, Ordering::Relaxed)
}

/// The taskbar started again, as after Explorer restarts, and listed every window anew: the window kept ready for
/// Win + E takes itself out of it again, see `ready.rs`.
pub static TASKBAR_CREATED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn quiet_moves_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        static TASKBAR_MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        if msg == *TASKBAR_MSG.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) { // i18n-ignore: the shell's message name
            TASKBAR_CREATED.store(true, Ordering::Relaxed);
            if let Some(ctx) = WAKE.get() {
                ctx.request_repaint();
            }
        }
        if msg == WM_KEYDOWN {
            INSERT.store(wparam.0 == VK_INSERT.0 as usize, Ordering::Relaxed);
        }
        match msg {
            // Direct3D's picture lies over the window's own, which starts out white and would be what's behind the window
            // in place of Mica. Black is clear there
            WM_ERASEBKGND if with_direct3d() => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let _ = PatBlt(HDC(wparam.0 as *mut _), 0, 0, r.right, r.bottom, BLACKNESS);
                return LRESULT(1);
            }
            WM_APPCOMMAND => {
                // GET_APPCOMMAND_LPARAM: the command is in the high word, without the device bits
                use windows::Win32::System::SystemServices::{APPCOMMAND_BROWSER_BACKWARD, APPCOMMAND_BROWSER_FORWARD};
                let cmd = ((lparam.0 >> 16) & 0x0fff) as u32;
                let nav = if cmd == APPCOMMAND_BROWSER_BACKWARD.0 {
                    1
                } else if cmd == APPCOMMAND_BROWSER_FORWARD.0 {
                    2
                } else {
                    0
                };
                if nav != 0 {
                    APP_NAV.store(nav, Ordering::Relaxed);
                    if let Some(ctx) = WAKE.get() {
                        ctx.request_repaint();
                    }
                    return LRESULT(1);
                }
            }
            // bit 30: the key was down already, so this is it repeating
            WM_KEYDOWN if lparam.0 & (1 << 30) == 0 && ((wparam.0 == 0x56 && GetKeyState(VK_CONTROL.0 as i32) < 0) || (wparam.0 == VK_INSERT.0 as usize && GetKeyState(VK_SHIFT.0 as i32) < 0)) => {
                PASTE.store(true, Ordering::Relaxed);
                if let Some(ctx) = WAKE.get() {
                    ctx.request_repaint();
                }
            }
            WM_KEYDOWN if wparam.0 == VK_DELETE.0 as usize => SHIFT_DELETE.store(GetKeyState(VK_SHIFT.0 as i32) < 0 && GetKeyState(VK_CONTROL.0 as i32) >= 0, Ordering::Relaxed),
            WM_ENTERSIZEMOVE => DRAGGING.store(true, Ordering::Relaxed),
            WM_EXITSIZEMOVE => {
                DRAGGING.store(false, Ordering::Relaxed);
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() {
                    let pos = WINDOWPOS { hwnd, x: r.left, y: r.top, cx: r.right - r.left, cy: r.bottom - r.top, flags: SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE, ..Default::default() };
                    DefSubclassProc(hwnd, WM_WINDOWPOSCHANGED, WPARAM(0), LPARAM(&pos as *const WINDOWPOS as isize));
                }
            }
            WM_WINDOWPOSCHANGED if DRAGGING.load(Ordering::Relaxed) => {
                let mut pos = *(lparam.0 as *const WINDOWPOS);
                // only a move: a change of size still goes through, as the window must be drawn at its new size
                if pos.flags.contains(SWP_NOSIZE) {
                    pos.flags |= SWP_NOMOVE;
                    return DefSubclassProc(hwnd, msg, wparam, LPARAM(&pos as *const WINDOWPOS as isize));
                }
            }
            // Windows makes frosted glass a solid grey in a window that isn't in front. winit hears that it isn't, and
            // Windows is told right after that it's to look as if it were.
            WM_NCACTIVATE if wparam.0 == 0 && FROSTED.load(Ordering::Relaxed) => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                DefWindowProcW(hwnd, msg, WPARAM(1), lparam);
                return r;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// Waits for the next refresh of the screen the window is on before drawing a frame, so it draws at that screen's
/// rate, 144 or 240 times a second where the screen can. OpenGL's own wait for the screen (its swap interval) doesn't
/// know which screen that is: it can hold a window to another screen's rate, such as the main one's 60, and paces
/// unevenly under the desktop compositor. So the swap interval is off and this waits for that screen's vertical blank
/// itself, through DXGI; where that can't be had, for the compositor's next frame, as GLFW does. Called once a frame.
pub fn pace_frame(hwnd: isize) {
    use windows::Win32::Graphics::Dwm::DwmFlush;
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    // which of the three it is, said in the log when it changes
    static HOW: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    let said = |how: u8, what: &str| {
        if HOW.swap(how, Ordering::Relaxed) != how {
            log::info!("frames are paced by {what}");
        }
    };
    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // The first one after a rest has nothing to keep in step with, and would only answer a click later. More than two
    // frames of a 60 Hz screen, so that one that took long doesn't count as a rest.
    let rested = std::time::Duration::from_millis(40);
    if last.is_none_or(|t| t.elapsed() > rested) {
        *last = Some(std::time::Instant::now());
        return;
    }
    if screen_output(hwnd).is_some_and(|out| unsafe { out.WaitForVBlank() }.is_ok()) {
        said(1, "the vertical blank of the screen the window is on"); // i18n-ignore: log text
        *last = Some(std::time::Instant::now());
        return;
    }
    if unsafe { DwmFlush() }.is_ok() {
        said(2, "the desktop compositor"); // i18n-ignore: log text
    } else {
        said(3, "a timer, 60 a second"); // i18n-ignore: log text
        // no compositor to wait for, as over some remote desktops: no faster than 60 a second, rather than as fast as
        // the processor can go
        let frame = std::time::Duration::from_micros(16_667);
        if let Some(gone) = last.map(|t| t.elapsed()).filter(|g| *g < frame) {
            std::thread::sleep(frame - gone);
        }
    }
    *last = Some(std::time::Instant::now());
}

thread_local! {
    /// The screen the window was on, and its DXGI output; None for an output that can't be found or waited on.
    static OUTPUT: RefCell<Option<(isize, Option<windows::Win32::Graphics::Dxgi::IDXGIOutput>)>> = const { RefCell::new(None) };
}

/// The DXGI output of the screen window `hwnd` is on (most of it), looked up again when it moves to another screen.
fn screen_output(hwnd: isize) -> Option<windows::Win32::Graphics::Dxgi::IDXGIOutput> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    let monitor = unsafe { MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST) };
    OUTPUT.with(|cell| {
        let mut cached = cell.borrow_mut();
        if let Some((m, out)) = cached.as_ref() {
            if *m == monitor.0 as isize {
                return out.clone();
            }
        }
        let found = (|| unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            for a in 0.. {
                let adapter = factory.EnumAdapters1(a).ok()?;
                for o in 0.. {
                    let Ok(output) = adapter.EnumOutputs(o) else { break };
                    if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                        return Some(output);
                    }
                }
            }
            None
        })();
        *cached = Some((monitor.0 as isize, found.clone()));
        found
    })
}

/// Where a new window goes and how big it is, in points: `wanted` if the work area of its screen has room, smaller if
/// not, never under the taskbar or past an edge. A dialog goes on its owner's screen, centred over the owner; a window
/// of its own on the screen the pointer is on, centred. `frame` is what the window's frame adds around `wanted`.
pub fn fit_window(wanted: [f32; 2], min: [f32; 2], owner: isize, frame: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let monitor = if owner != 0 {
            MonitorFromWindow(HWND(owner as *mut _), MONITOR_DEFAULTTONEAREST)
        } else {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let scale = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() { dx as f32 / 96.0 } else { 1.0 };
        let work = info.rcWork;
        let (left, top) = (work.left as f32 / scale, work.top as f32 / scale);
        let (width, height) = ((work.right - work.left) as f32 / scale, (work.bottom - work.top) as f32 / scale);
        let fit = |want: f32, min: f32, room: f32| want.min(room).max(min.min(room));
        let size = [fit(wanted[0], min[0], width - frame[0]), fit(wanted[1], min[1], height - frame[1])];
        let outer = [size[0] + frame[0], size[1] + frame[1]];
        let mut owner_rect = RECT::default();
        let (cx, cy) = if owner != 0 && GetWindowRect(HWND(owner as *mut _), &mut owner_rect).is_ok() {
            ((owner_rect.left + owner_rect.right) as f32 / 2.0 / scale, (owner_rect.top + owner_rect.bottom) as f32 / 2.0 / scale)
        } else {
            (left + width / 2.0, top + height / 2.0)
        };
        let x = (cx - outer[0] / 2.0).clamp(left, (left + width - outer[0]).max(left));
        let y = (cy - outer[1] / 2.0).clamp(top, (top + height - outer[1]).max(top));
        Some((size, [x, y]))
    }
}

/// Whether the pointer is over some other window than this one, such as an app in front of Daleris or the taskbar.
pub fn pointer_over_other_window(own: isize) -> bool {
    let mut p = POINT::default();
    if own == 0 || unsafe { GetCursorPos(&mut p) }.is_err() {
        return false;
    }
    let under = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
    !under.is_invalid() && under.0 as isize != own
}

/// Out of sight at once, for a window that still has saving to do before it can go.
pub fn hide_window(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    if hwnd != 0 {
        let _ = unsafe { ShowWindow(HWND(hwnd as *mut _), SW_HIDE) };
    }
}

/// What Windows puts behind the window.
#[derive(Clone, Copy, PartialEq)]
pub enum Behind {
    /// the desktop and other windows as they are
    Nothing,
    Mica,
    /// the desktop and other windows, blurred
    Frost,
}

/// Asks Windows for that, tinted for a dark or light theme. The window must have been made see-through at start for it
/// to show.
pub fn set_backdrop(hwnd: isize, behind: Behind, dark: bool) {
    use windows::Win32::Graphics::Dwm::*;
    use windows::Win32::UI::Controls::MARGINS;
    let hwnd = HWND(hwnd as *mut _);
    let dark = windows::core::BOOL::from(dark);
    FROSTED.store(behind == Behind::Frost, Ordering::Relaxed);
    // Mica Alt, as Explorer uses behind its tabs: more of the wallpaper's colour comes through than plain Mica's
    let kind = match behind {
        Behind::Nothing => DWMSBT_NONE,
        Behind::Mica => DWMSBT_TABBEDWINDOW,
        Behind::Frost => DWMSBT_TRANSIENTWINDOW,
    };
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const _, 4);
        // it only shows through where the window is frame to Windows. Extended from the top, Windows draws its own
        // caption buttons there over Daleris's, so the frame comes up from the bottom instead, far enough to cover it all.
        let up = if behind != Behind::Nothing { 32_000 } else { 0 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: up });
    }
}

pub fn main_hwnd() -> HWND {
    let active = unsafe { GetActiveWindow() };
    // on any other thread there's none, but what's shown from there belongs to the window too
    if active.is_invalid() { HWND(MAIN.load(Ordering::Relaxed) as *mut _) } else { active }
}

/// The program's window, for the threads that aren't its own.
static MAIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The menu every window has under its title bar (Restore, Move, Size, Minimize, Maximize, Close), at the pointer,
/// in Windows's language. Daleris draws its own title bar, so it has to ask for it.
pub fn window_menu() {
    unsafe {
        let hwnd = main_hwnd();
        let menu = GetSystemMenu(hwnd, false);
        if hwnd.is_invalid() || menu.is_invalid() {
            return;
        }
        // as Windows sets them for a window of its own: a maximized one can be restored, not moved or sized
        let maxed = IsZoomed(hwnd).as_bool();
        let state = |on: bool| if on { MF_ENABLED } else { MF_GRAYED };
        for (cmd, on) in [(SC_RESTORE, maxed), (SC_MOVE, !maxed), (SC_SIZE, !maxed), (SC_MINIMIZE, true), (SC_MAXIMIZE, !maxed), (SC_CLOSE, true)] {
            let _ = EnableMenuItem(menu, cmd, MF_BYCOMMAND | state(on));
        }
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None);
        if picked.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(picked.0 as usize), LPARAM(0));
        }
    }
}

/// Test hook: this thread's windows can't take focus or show on the taskbar.
pub fn test_never_activate() {
    use windows::Win32::Foundation::LPARAM;
    use windows::core::BOOL;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL { unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
        true.into()
    }}
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(0));
    }
}

// ---------------------------------------------------------------- images

#[derive(Clone)]
pub struct RawImg {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub premultiplied: bool,
}

#[derive(Clone)]
pub enum ImgReq {
    /// Small icon + type name, by extension (cheap, shared) or by full path (exe/lnk/ico, drives).
    Icon { key: String, path: String, by_attrs: bool, is_dir: bool, px: u32 },
    /// Shell thumbnail (images, videos, PDFs…, falls back to a big icon).
    Thumb { key: String, path: PathBuf, size: i32, icon_only: bool, preview_only: bool, /* Windows never makes them larger */ #[allow(dead_code)] never_larger: bool },
    /// The icon Explorer shows for a known folder (Desktop, Downloads…), read from its
    /// shell identity rather than its disk folder (which can carry a custom desktop.ini icon).
    KnownFolder { key: String, id: windows::core::GUID, px: u32 },
    /// The icon a file brings itself, or with `by_app` the one an installed app has for files of its type. None where
    /// it would only be Windows's standard one.
    Own { key: String, path: String, by_app: bool, px: u32 },
    /// The icon of the app that opens files with this ending.
    Opener { key: String, ext: String, px: u32 },
}

impl ImgReq {
    fn key(&self) -> &str {
        match self {
            ImgReq::Icon { key, .. } | ImgReq::Thumb { key, .. } | ImgReq::KnownFolder { key, .. } | ImgReq::Own { key, .. } | ImgReq::Opener { key, .. } => key,
        }
    }
}

pub struct ImgResult {
    pub key: String,
    pub img: Option<RawImg>,
    pub type_name: Option<String>,
    /// the file's ending, when Windows has only its blank page for it
    pub nobody_knows: Option<String>,
}

type Queue = Arc<(Mutex<Vec<ImgReq>>, Condvar)>;

/// A queue and the workers taking from it, with when each started what it's on, so one Windows never answers can be
/// noticed.
struct Pool {
    name: &'static str,
    q: Queue,
    busy: Arc<Mutex<Vec<Option<std::time::Instant>>>>,
}

/// How long every worker of a pool may be on one thing, with more waiting, before another worker is started
const STUCK: std::time::Duration = std::time::Duration::from_secs(8);
/// workers a pool may grow to, as each stuck one stays stuck
const MOST_WORKERS: usize = 8;

/// Background image loader. LIFO so whatever just scrolled into view loads first.
pub struct Loader {
    icons: Pool,
    thumbs: Pool,
    /// Anything on a network path. Those can take a dead server's time, which local files shouldn't have to wait for.
    net: Pool,
    tx: Sender<ImgResult>,
    ctx: eframe::egui::Context,
    pub rx: Receiver<ImgResult>,
}

impl Loader {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let (tx, rx) = channel();
        let pool = |name| Pool { name, q: Arc::new((Mutex::new(Vec::new()), Condvar::new())), busy: Arc::new(Mutex::new(Vec::new())) };
        let l = Loader { icons: pool("icon"), thumbs: pool("thumbnail"), net: pool("network"), tx, ctx, rx };
        for (p, n) in [(&l.icons, 2), (&l.thumbs, 3), (&l.net, 2)] {
            for _ in 0..n {
                l.spawn_worker(p);
            }
        }
        l
    }

    pub fn request(&self, r: ImgReq) {
        let q = match &r {
            ImgReq::Icon { path, by_attrs: false, .. } if crate::fsx::is_network_path(Path::new(path)) || crate::shellpath::is_shell(Path::new(path)) => &self.net.q,
            ImgReq::Thumb { path, .. } if crate::fsx::is_network_path(path) || crate::shellpath::is_shell(path) => &self.net.q,
            ImgReq::Own { path, by_app: false, .. } if crate::fsx::is_network_path(Path::new(path)) || crate::shellpath::is_shell(Path::new(path)) => &self.net.q,
            ImgReq::Icon { .. } | ImgReq::KnownFolder { .. } | ImgReq::Own { .. } | ImgReq::Opener { .. } => &self.icons.q,
            ImgReq::Thumb { .. } => &self.thumbs.q,
        };
        let mut v = q.0.lock().unwrap();
        v.push(r);
        q.1.notify_one();
    }

    /// Drop queued thumbnails that are no longer on screen (e.g. after navigating).
    pub fn clear_thumbs(&self) -> Vec<String> {
        let mut v = self.thumbs.q.0.lock().unwrap();
        let mut gone: Vec<String> = v.drain(..).map(|r| r.key().to_string()).collect();
        // and whatever is waiting for a server: the person has moved on
        gone.extend(self.net.q.0.lock().unwrap().drain(..).map(|r| r.key().to_string()));
        gone
    }

    /// A Windows call for an icon can hang for good, and with every worker of a pool on one, nothing behind them would
    /// ever load. Then another worker starts. Cheap enough to call every frame.
    pub fn keep_going(&self) {
        for p in [&self.icons, &self.thumbs, &self.net] {
            let stuck = {
                let busy = p.busy.lock().unwrap();
                busy.len() < MOST_WORKERS && busy.iter().all(|b| b.is_some_and(|t| t.elapsed() > STUCK))
            };
            if stuck && !p.q.0.lock().unwrap().is_empty() {
                log::warn!("every {} worker has waited on Windows for over {} s; starting another", p.name, STUCK.as_secs());
                self.spawn_worker(p);
            }
        }
    }

    fn spawn_worker(&self, p: &Pool) {
        let i = {
            let mut busy = p.busy.lock().unwrap();
            busy.push(None);
            busy.len() - 1
        };
        let q = p.q.clone();
        let busy = p.busy.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name(format!("{}{i}", p.name))
            .spawn(move || {
                init_com();
                loop {
                    let req = {
                        let mut v = q.0.lock().unwrap();
                        while v.is_empty() {
                            v = q.1.wait(v).unwrap();
                        }
                        v.pop().unwrap()
                    };
                    busy.lock().unwrap()[i] = Some(std::time::Instant::now());                    let res = match &req {
                        ImgReq::Icon { key, path, by_attrs, is_dir, px } => {
                            let (img, tn) = unsafe { file_icon(path, *by_attrs, *is_dir, *px) };
                            ImgResult { key: key.clone(), img, type_name: tn, nobody_knows: if *is_dir { None } else { unknown_ending(Path::new(path)) } }
                        }
                        ImgReq::Thumb { key, path, size, icon_only, preview_only, .. } => {
                            let img = unsafe { thumbnail(path, *size, *icon_only, *preview_only) };
                            ImgResult { key: key.clone(), img, type_name: None, nobody_knows: if key.ends_with(":true") { None } else { unknown_ending(path) } }
                        }
                        ImgReq::Own { key, path, by_app, px } => {
                            let img = if *by_app { app_gives_icon(path) } else { brings_icon(path) }.then(|| unsafe { file_icon(path, *by_app, false, *px) }.0).flatten();
                            ImgResult { key: key.clone(), img, type_name: None, nobody_knows: None }
                        }
                        ImgReq::Opener { key, ext, px } => ImgResult { key: key.clone(), img: opener_icon(ext, *px), type_name: None, nobody_knows: None },
                        ImgReq::KnownFolder { key, id, px } => {
                            let img = unsafe { known_folder_icon(id, *px) };
                            ImgResult { key: key.clone(), img, type_name: None, nobody_knows: None }
                        }
                    };
                    busy.lock().unwrap()[i] = None;
                    if tx.send(res).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .ok();
    }
}

/// Whether a file has another icon than any file of its type.
fn brings_icon(path: &str) -> bool {
    let icon = |name: &str, flags| {
        let (w, mut sfi) = (wide(name), SHFILEINFOW::default());
        let r = unsafe { SHGetFileInfoW(PCWSTR(w.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | flags) };
        (r != 0).then_some(sfi.iIcon)
    };
    let ext = crate::util::ext_of(path, false);
    icon(path, SHGFI_FLAGS(0)).is_some_and(|own| icon(&format!("x.{ext}"), SHGFI_USEFILEATTRIBUTES) != Some(own))
}

/// What Windows has noted about an ending.
fn noted(ext: &str, what: ASSOCSTR) -> Option<String> {
    let ext = wide(format!(".{ext}"));
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let hr = unsafe { AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, what, PCWSTR(ext.as_ptr()), PCWSTR::null(), Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n) };
    hr.is_ok().then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

/// The icon of an app from the store, by its id, as Start and File Explorer have it.
/// The name of an app from the store.
pub fn store_app_name(id: &str) -> Option<String> {
    let item = wide(format!(r"shell:AppsFolder\{id}"));
    unsafe {
        let item: windows::Win32::UI::Shell::IShellItem = SHCreateItemFromParsingName(PCWSTR(item.as_ptr()), None).ok()?;
        let name = item.GetDisplayName(windows::Win32::UI::Shell::SIGDN_NORMALDISPLAY).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        text
    }
}

pub fn store_app_icon(id: &str, px: i32) -> Option<RawImg> {
    let item = wide(format!(r"shell:AppsFolder\{id}"));
    unsafe { SHCreateItemFromParsingName(PCWSTR(item.as_ptr()), None).ok().and_then(|f: IShellItemImageFactory| image_of(&f, px, SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_ICONONLY.0))) }
}

fn opener_icon(ext: &str, px: u32) -> Option<RawImg> {
    // an app from the store is no file one could ask for its icon, but has a place in the folder of all apps
    if let Some(app) = noted(ext, ASSOCSTR_APPID).filter(|a| a.contains('!')) {
        let img = store_app_icon(&app, px as i32);
        if img.is_some() {
            return img;
        }
    }
    let exe = noted(ext, ASSOCSTR_EXECUTABLE)?;
    unsafe { file_icon(&exe, false, false, px) }.0
}

/// Whether the icon of a file's type is an installed app's, not one that comes with Windows.
fn app_gives_icon(name: &str) -> bool {
    let ext = crate::util::ext_of(name, false);
    let ask = |what| noted(&ext, what);
    // an app picked with "Open with" may name no icon, and then its own is taken
    ask(ASSOCSTR_DEFAULTICON).or_else(|| ask(ASSOCSTR_EXECUTABLE)).is_some_and(|i| is_an_apps(&i, &std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())))
}

/// Whether an icon's place, as the registry has it, is an installed app's. What's in the Windows folder isn't, nor are
/// the apps that come with Windows, which have one for nearly everything.
fn is_an_apps(icon: &str, windows: &str) -> bool {
    let i = icon.trim().trim_start_matches(['"', '@']).to_lowercase();
    if let Some(package) = i.strip_prefix('{') {
        return !package.starts_with("microsoft");
    }
    // a name alone, such as shell32.dll,-3, is Windows's, and %1 the file itself
    let elsewhere = i.contains('\\') && !["%systemroot%", "%windir%", "%1", &windows.to_lowercase()].iter().any(|w| i.starts_with(w));
    elsewhere && ![r"\windowsapps\microsoft", r"\microsoft\edge", r"\windows nt\", r"\windows media player\", r"\windows photo viewer\", r"\internet explorer\"].iter().any(|w| i.contains(w))
}

/// The ending of a file whose type Windows doesn't know, if that's so. It has one icon for all of those, the same as for
/// an ending nobody has. Asked by name only: the file isn't touched.
fn unknown_ending(path: &Path) -> Option<String> {
    let icon = |name: &str| {
        let (w, mut sfi) = (wide(name), SHFILEINFOW::default());
        let r = unsafe { SHGetFileInfoW(PCWSTR(w.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES) };
        (r != 0).then_some(sfi.iIcon)
    };
    let ext = crate::util::ext_of(&path.file_name()?.to_string_lossy(), false);
    (icon(&format!("x.{ext}"))? == icon("x.daleris-nobody-has-this")?).then_some(ext)
}

/// The icon for a file or folder at `px` pixels, from the smallest of Windows's icon sets at least that big, and its type
/// name. Shrinking a bigger icon by averaging keeps it crisp where stretching the standard one made it soft.
unsafe fn file_icon(path: &str, by_attrs: bool, is_dir: bool, px: u32) -> (Option<RawImg>, Option<String>) { unsafe {
    // a place on a phone or camera has no path Windows knows: its item ID list instead
    if !by_attrs && crate::shellpath::is_shell(Path::new(path)) {
        return (crate::shellns::idl(Path::new(path)).and_then(|idl| idl_icon(idl.0, px)), None);
    }
    let w = wide(path);
    let mut sfi = SHFILEINFOW::default();
    let mut flags = SHGFI_SYSICONINDEX | SHGFI_ICON | SHGFI_LARGEICON | SHGFI_TYPENAME;
    if by_attrs {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    let attrs = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let r = SHGetFileInfoW(PCWSTR(w.as_ptr()), attrs, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, flags);
    if r == 0 {
        return (None, None);
    }
    let tn = from_wide(&sfi.szTypeName);
    let standard = if !sfi.hIcon.is_invalid() {
        let i = icon_to_rgba(sfi.hIcon);
        let _ = DestroyIcon(sfi.hIcon);
        i
    } else {
        None
    };
    let sized = sized_icon(sfi.iIcon, px);
    (sized.or(standard).map(|i| shrink(i, px)), (!tn.is_empty()).then_some(tn))
}}

/// The icon of whatever an item ID list points at, at `px` pixels.
unsafe fn idl_icon(pidl: *mut ITEMIDLIST, px: u32) -> Option<RawImg> { unsafe {
    let mut sfi = SHFILEINFOW::default();
    let flags = SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_ICON | SHGFI_LARGEICON;
    if SHGetFileInfoW(PCWSTR(pidl as *const u16), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, flags) == 0 {
        return None;
    }
    let standard = if !sfi.hIcon.is_invalid() {
        let i = icon_to_rgba(sfi.hIcon);
        let _ = DestroyIcon(sfi.hIcon);
        i
    } else {
        None
    };
    sized_icon(sfi.iIcon, px).or(standard).map(|i| shrink(i, px))
}}

unsafe fn known_folder_icon(id: &windows::core::GUID, px: u32) -> Option<RawImg> { unsafe {
    // the person's own folder has the plain folder's icon in Windows, and the house belongs to File Explorer's Home, a
    // page with no folder behind it. Windows 10 hasn't got it, and keeps the folder
    let home = (*id == FOLDERID_Profile).then(|| parse_idl(Path::new("shell:::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}"))).flatten();
    let pidl = match home {
        Some(p) => p,
        None => SHGetKnownFolderIDList(id, 0, None).ok()?,
    };
    // the shell image service returns the same modern icon Explorer's navigation pane shows
    let via_factory = (|| -> Option<RawImg> {
        let f: IShellItemImageFactory = SHCreateItemFromIDList(pidl).ok()?;
        let side = px.max(16) as i32;
        let hbm = f
            .GetImage(SIZE { cx: side, cy: side }, SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_ICONONLY.0))
            .map_err(|e| log::warn!("Windows gave no {px}-pixel icon for known folder {id:?}: {e}"))
            .ok()?;
        let r = bitmap_bgra(hbm);
        let _ = DeleteObject(hbm.into());
        let (w, h, mut px) = r?;
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Some(RawImg { w, h, rgba: px, premultiplied: true })
    })();
    if via_factory.is_some() {
        ILFree(Some(pidl as *const _));
        return via_factory;
    }
    let mut sfi = SHFILEINFOW::default();
    let r = SHGetFileInfoW(
        PCWSTR(pidl as *const u16),
        FILE_FLAGS_AND_ATTRIBUTES(0),
        Some(&mut sfi),
        std::mem::size_of::<SHFILEINFOW>() as u32,
        SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_ICON | SHGFI_LARGEICON,
    );
    ILFree(Some(pidl as *const _));
    if r == 0 {
        return None;
    }
    let standard = if !sfi.hIcon.is_invalid() {
        let i = icon_to_rgba(sfi.hIcon);
        let _ = DestroyIcon(sfi.hIcon);
        i
    } else {
        None
    };
    // at the size asked for, like the image service's, not the standard 32 pixels
    sized_icon(sfi.iIcon, px).or(standard).map(|i| shrink(i, px))
}}

/// The standard Windows "choose a folder" dialog.
pub fn pick_folder() -> Option<PathBuf> {
    pick(true, None)
}

/// The same for a file with this ending.
pub fn pick_file_of(ending: &str) -> Option<PathBuf> {
    pick(false, Some(ending))
}

/// The same for any file.
pub fn pick_file() -> Option<PathBuf> {
    pick(false, None)
}

fn pick(folder: bool, ending: Option<&str>) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        d.SetOptions(FILEOPENDIALOGOPTIONS(opts.0 | if folder { FOS_PICKFOLDERS.0 } else { 0 } | FOS_FORCEFILESYSTEM.0)).ok()?;
        if let Some(e) = ending {
            let only = wide(format!("*.{e}"));
            d.SetFileTypes(&[windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: PCWSTR(only.as_ptr()), pszSpec: PCWSTR(only.as_ptr()) }]).ok()?;
        }
        d.Show(Some(main_hwnd())).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

unsafe fn icon_to_rgba(h: HICON) -> Option<RawImg> { unsafe {
    let mut ii = ICONINFO::default();
    GetIconInfo(h, &mut ii).ok()?;
    let color = bitmap_bgra(ii.hbmColor);
    let mask = bitmap_bgra(ii.hbmMask);
    let _ = DeleteObject(ii.hbmColor.into());
    let _ = DeleteObject(ii.hbmMask.into());
    let (w, hh, mut px) = color?;
    let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
    if !has_alpha {
        if let Some((mw, mh, m)) = mask {
            if mw == w && mh >= hh {
                for i in 0..w * hh {
                    px[i * 4 + 3] = if m[i * 4] == 0 { 255 } else { 0 };
                }
            }
        }
    }
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Some(RawImg { w, h: hh, rgba: px, premultiplied: false })
}}

/// A bitmap's pixels, with premultiplied colours where it's see-through.
unsafe fn bitmap_bgra(hbm: HBITMAP) -> Option<(usize, usize, Vec<u8>)> { unsafe {
    if hbm.is_invalid() {
        return None;
    }
    let mut bm = BITMAP::default();
    if GetObjectW(hbm.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return None;
    }
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let hdc = CreateCompatibleDC(None);
    let n = GetDIBits(hdc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(hdc);
    crate::fscommon::premultiply(&mut buf);
    (n != 0).then_some((w as usize, h as usize, buf))
}}

/// A picture file, read by the system at about `size` pixels, such as a person's account picture.
pub fn picture(path: &Path, size: u32) -> Option<RawImg> {
    init_com();
    unsafe { thumbnail(path, size as i32, false, true) }
}

unsafe fn thumbnail(path: &Path, size: i32, icon_only: bool, preview_only: bool) -> Option<RawImg> { unsafe {
    let f: IShellItemImageFactory = if crate::shellpath::is_shell(path) {
        crate::shellns::item(path).ok()?.cast().ok()?
    } else {
        let w = wide(path.as_os_str());
        SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?
    };
    let flags = if icon_only {
        SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_ICONONLY.0)
    } else if preview_only {
        SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_THUMBNAILONLY.0)
    } else {
        SIIGBF_RESIZETOFIT
    };
    let mut img = image_of(&f, size, flags)?;
    // Windows's cache can have a folder's large picture on black, which File Explorer shows like that too. Its colours
    // are right, so all it lacks is the shape, and the icon has the same.
    if !icon_only && crate::fscommon::is_on_black(&img.rgba) && path.is_dir() {
        if let Some(icon) = image_of(&f, size, SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_ICONONLY.0)).filter(|i| (i.w, i.h) == (img.w, img.h)) {
            log::debug!("a folder's picture was on black: {}", crate::logging::private(path));
            crate::fscommon::cut_out(&mut img.rgba, &icon.rgba);
        }
    }
    Some(img)
}}

unsafe fn image_of(f: &IShellItemImageFactory, size: i32, flags: SIIGBF) -> Option<RawImg> { unsafe {
    let hbm = f.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
    let r = bitmap_bgra(hbm);
    let _ = DeleteObject(hbm.into());
    let (w, h, mut px) = r?;
    let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        if !has_alpha {
            p[3] = 255;
        }
    }
    Some(RawImg { w, h, rgba: px, premultiplied: true })
}}

// ---------------------------------------------------------------- simple verbs

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    start(PCWSTR::null(), url, "", None);
}

/// Has Windows start or open something, which takes it a while, and with a question first as long as the person does.
fn start(verb: PCWSTR, what: &str, args: &str, dir: Option<&Path>) {
    let (w, a, d, verb, owner) = (wide(what), wide(args), dir.map(|d| wide(d.as_os_str())), verb.0 as usize, main_hwnd().0 as isize);
    crate::bg::spawn("start", move || {
        init_com();
        unsafe {
            ShellExecuteW(Some(HWND(owner as *mut _)), PCWSTR(verb as *const u16), PCWSTR(w.as_ptr()), PCWSTR(a.as_ptr()), d.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())), SW_SHOWNORMAL);
        }
    });
}

pub fn open(path: &Path) {
    let owner = main_hwnd().0 as isize;
    if crate::shellpath::is_shell(path) {
        crate::shellns::open(path, owner);
        return;
    }
    let path = path.to_path_buf();
    // A file on a server that's gone keeps this waiting for as long as the server takes to not answer.
    crate::bg::submit(&path.clone(), "open", move || {
        init_com();
        let p = wide(path.as_os_str());
        let dir = path.parent().map(|d| wide(d.as_os_str()));
        unsafe {
            ShellExecuteW(
                Some(HWND(owner as *mut _)),
                PCWSTR::null(), // the file type's default action (open, play, run, edit…)
                PCWSTR(p.as_ptr()),
                PCWSTR::null(),
                dir.as_ref().map(|d| PCWSTR(d.as_ptr())).unwrap_or(PCWSTR::null()),
                SW_SHOWNORMAL,
            );
        }
    });
}

/// Credential Manager, where a server's saved account can be corrected or removed.
pub fn credential_manager() {
    run_program("control.exe", "/name Microsoft.CredentialManager", &std::env::temp_dir()); // i18n-ignore: a command line
}

/// Starts a program with these arguments in `dir`, as Explorer runs a New menu command.
pub fn run_program(program: &str, args: &str, dir: &Path) {
    start(PCWSTR::null(), program, args, Some(dir));
}

/// Runs a program as administrator, out of sight, and waits for how it ended. Not for the window's own thread.
pub fn run_elevated(program: &str, args: &str) -> Result<u32, String> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    init_com();
    let (p, a) = (wide(std::ffi::OsStr::new(program)), wide(std::ffi::OsStr::new(args)));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"), // i18n-ignore: a shell verb
        lpFile: PCWSTR(p.as_ptr()),
        lpParameters: PCWSTR(a.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        // also when the person says no
        ShellExecuteExW(&mut info).map_err(|e| e.message())?;
        let mut code = 0;
        WaitForSingleObject(info.hProcess, INFINITE);
        let read = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        read.map(|()| code).map_err(|e| e.message())
    }
}

pub fn run_as_admin(path: &Path) {
    start(w!("runas"), &path.to_string_lossy(), "", None);
}

pub fn open_with(path: &Path) {
    // Windows's Open with needs a file path, which a file on a phone hasn't got
    if crate::shellpath::is_shell(path) {
        open(path);
        return;
    }
    let (p, owner) = (wide(path.as_os_str()), main_hwnd().0 as isize);
    crate::bg::spawn("open-with", move || {
        init_com();
        let info = OPENASINFO {
            pcszFile: PCWSTR(p.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OPEN_AS_INFO_FLAGS(OAIF_EXEC.0 | OAIF_ALLOW_REGISTRATION.0 | OAIF_REGISTER_EXT.0),
        };
        unsafe {
            let _ = SHOpenWithDialog(Some(HWND(owner as *mut _)), &info);
        }
    });
}

pub fn properties(path: &Path) {
    if crate::shellpath::is_shell(path) {
        let Some(idl) = crate::shellns::idl(path) else { return };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            hwnd: main_hwnd(),
            lpVerb: w!("properties"), // i18n-ignore: a shell verb
            lpIDList: idl.0 as *mut _,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe {
            let _ = ShellExecuteExW(&mut info);
        }
        return;
    }
    let p = wide(path.as_os_str());
    unsafe {
        let _ = SHObjectProperties(Some(main_hwnd()), SHOP_FILEPATH, PCWSTR(p.as_ptr()), PCWSTR::null());
    }
}

/// The friendly name of the app that opens this file type ("Photos", "Notepad"…).
pub fn default_app(ext: &str) -> Option<String> {
    if ext.is_empty() {
        return None;
    }
    let e = wide(format!(".{ext}"));
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let hr = unsafe { AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_FRIENDLYAPPNAME, PCWSTR(e.as_ptr()), PCWSTR::null(), Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len) };
    let s = from_wide(&buf);
    (hr.is_ok() && !s.is_empty()).then_some(s)
}

pub fn open_terminal(dir: &Path) {
    use std::process::Command;
    let dir = dir.to_path_buf();
    crate::bg::spawn("terminal", move || {
        if Command::new("wt.exe").arg("-d").arg(&dir).spawn().is_err() {
            let _ = Command::new("powershell.exe").arg("-NoExit").current_dir(&dir).spawn();
        }
    });
}

pub fn map_network_drive() {
    unsafe {
        let _ = WNetConnectionDialog(main_hwnd(), RESOURCETYPE_DISK.0);
    }
}

/// Gives a share a drive letter, as Windows's own dialog does. Without a user, with the account this PC is signed in with.
/// `keep`: again at every sign-in, with the password in Credential Manager.
pub fn map_drive(letter: char, share: &str, user: &str, word: &str, keep: bool) -> Result<PathBuf, String> {
    let (mut local, mut remote) = (wide(format!("{letter}:")), wide(share));
    let (user_w, word_w) = (wide(user), wide(word));
    let res = NETRESOURCEW { dwType: RESOURCETYPE_DISK, lpLocalName: windows::core::PWSTR(local.as_mut_ptr()), lpRemoteName: windows::core::PWSTR(remote.as_mut_ptr()), ..Default::default() };
    let (u, w) = if user.is_empty() { (PCWSTR::null(), PCWSTR::null()) } else { (PCWSTR(user_w.as_ptr()), PCWSTR(word_w.as_ptr())) };
    let how = if keep { CONNECT_UPDATE_PROFILE | if user.is_empty() { NET_CONNECT_FLAGS(0) } else { CONNECT_CMD_SAVECRED } } else { CONNECT_TEMPORARY };
    let rc = unsafe { WNetAddConnection2W(&res, w, u, how) };
    if rc == NO_ERROR {
        return Ok(PathBuf::from(format!("{letter}:\\")));
    }
    Err(undash(&windows::core::Error::from_hresult(rc.to_hresult()).message()))
}

fn undash(s: &str) -> String {
    crate::fscommon::undash_text(s.trim())
}

pub fn disconnect_drive(letter: char) -> Result<(), String> {
    let w = wide(format!("{letter}:"));
    let rc = unsafe { WNetCancelConnection2W(PCWSTR(w.as_ptr()), CONNECT_UPDATE_PROFILE, false) };
    if rc == NO_ERROR {
        Ok(())
    } else {
        Err(trf!("Could not disconnect {letter}: (error {code})", letter = letter, code = rc.0))
    }
}

// ---------------------------------------------------------------- file operations

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    Recycle,
}

fn multi_sz(paths: &[PathBuf]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in paths {
        v.extend(std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()));
        v.push(0);
    }
    v.push(0);
    v
}

/// Runs on a worker thread. Daleris uses it for the Recycle Bin, and for what's left of a copy or move when the person
/// lets Windows finish it, so Windows can ask for administrator rights.
pub fn file_op(op: Op, src: Vec<PathBuf>, dest: Option<PathBuf>, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    // a phone or camera: Windows's shell copies there, with its own progress
    if crate::shellpath::needs_shell_op(&src, dest.as_deref()) {
        let op = match op {
            Op::Copy => crate::shellns::ShellOp::Copy,
            Op::Move => crate::shellns::ShellOp::Move,
            Op::Recycle => crate::shellns::ShellOp::Recycle,
        };
        crate::shellns::file_op(op, src, dest, done);
        return;
    }
    let same_dir = dest.as_ref().is_some_and(|d| src.iter().all(|s| s.parent() == Some(d.as_path())));
    let flags = if op == Op::Copy && same_dir { FOF_RENAMEONCOLLISION.0 } else { 0 };
    windows_op(op, multi_sz(&src), dest.map(|d| multi_sz(&[d])), flags, done);
}

/// The same with a place and name of its own for each: what Daleris couldn't do for want of rights, wherever in the
/// folders it was copying that turned up.
pub fn file_op_each(op: Op, pairs: Vec<(PathBuf, PathBuf)>, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let (src, dst): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    windows_op(op, multi_sz(&src), Some(multi_sz(&dst)), FOF_MULTIDESTFILES.0 | FOF_NOCONFIRMMKDIR.0, done);
}

/// Lets another process put its window in front, which only the one in front can.
pub fn may_come_to_front(process: u32) {
    let _ = unsafe { AllowSetForegroundWindow(process) };
}

/// Reads this thread's messages until its window `hwnd` is gone, half a second at most. The one that ends it is posted
/// when the window is dropped, and an event loop that has just finished doesn't read it.
pub fn see_off(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, IsWindow, PeekMessageW, MSG, PM_REMOVE};
    let window = HWND(hwnd as *mut _);
    let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
    let mut m = MSG::default();
    while hwnd != 0 && unsafe { IsWindow(Some(window)) }.as_bool() && std::time::Instant::now() < until {
        while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&m) };
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub fn minimized(hwnd: isize) -> bool {
    unsafe { IsIconic(HWND(hwnd as *mut _)) }.as_bool()
}

/// In front of every other window, without taking the keyboard from the one that has it.
pub fn raise(hwnd: isize) {
    for after in [HWND_TOPMOST, HWND_NOTOPMOST] {
        let _ = unsafe { SetWindowPos(HWND(hwnd as *mut _), Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// Up, when it has grown past the end of its screen's work area.
pub fn keep_on_screen(hwnd: isize) {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowRect(hwnd, &mut r).is_err() || !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return;
        }
        let top = r.top.min(m.rcWork.bottom - (r.bottom - r.top)).max(m.rcWork.top);
        if top != r.top {
            let _ = SetWindowPos(hwnd, None, r.left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// The part of the window's screen that no taskbar takes: left, top, right, bottom.
pub fn work_area(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool().then_some((m.rcWork.left, m.rcWork.top, m.rcWork.right, m.rcWork.bottom))
}

/// Up from the taskbar without taking the keyboard from the window in front. From any thread.
pub fn unminimize(hwnd: isize) {
    let _ = unsafe { ShowWindowAsync(HWND(hwnd as *mut _), SW_SHOWNOACTIVATE) };
}

/// Flashes the taskbar button until the person looks, unless the window is in front already.
pub fn flash(hwnd: isize) {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        if GetForegroundWindow() != hwnd {
            let _ = FlashWindowEx(&FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 3, dwTimeout: 0 });
        }
    }
}

/// How far the file operations are, for the taskbar button; each in percent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskbarState {
    Off,
    Going(u8),
    Paused(u8),
    Asking(u8),
}

pub fn taskbar_state(hwnd: isize, state: TaskbarState) {
    thread_local!(static LIST: Option<ITaskbarList3> = {
        init_com();
        unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok().filter(|l| unsafe { l.HrInit() }.is_ok())
    });
    let (flag, percent) = match state {
        TaskbarState::Off => (TBPF_NOPROGRESS, None),
        TaskbarState::Going(p) => (TBPF_NORMAL, Some(p)),
        TaskbarState::Paused(p) => (TBPF_PAUSED, Some(p)),
        TaskbarState::Asking(p) => (TBPF_ERROR, Some(p)),
    };
    LIST.with(|l| {
        let Some(l) = l else { return };
        let hwnd = HWND(hwnd as *mut _);
        unsafe {
            if let Some(p) = percent {
                // never nothing, or yellow and red wouldn't show
                let _ = l.SetProgressValue(hwnd, p.max(3) as u64, 100);
            }
            let _ = l.SetProgressState(hwnd, flag);
        }
    });
}

fn windows_op(op: Op, from: Vec<u16>, to: Option<Vec<u16>>, more_flags: u32, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let owner = main_hwnd().0 as isize;
    crate::bg::spawn("shell-op", move || {
        init_com();
        let mut flags = FOF_ALLOWUNDO.0 | more_flags;
        // Daleris says itself what went wrong; Windows still warns before something too big for the bin is deleted for good
        if op == Op::Recycle {
            flags |= FOF_SILENT.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_WANTNUKEWARNING.0;
        }
        let mut s = SHFILEOPSTRUCTW {
            hwnd: HWND(owner as *mut _),
            wFunc: match op {
                Op::Copy => FO_COPY,
                Op::Move => FO_MOVE,
                Op::Recycle => FO_DELETE,
            },
            pFrom: PCWSTR(from.as_ptr()),
            pTo: to.as_ref().map(|t| PCWSTR(t.as_ptr())).unwrap_or(PCWSTR::null()),
            fFlags: flags as u16,
            ..Default::default()
        };
        let rc = unsafe { SHFileOperationW(&mut s) };
        let code = format!("{rc:#x}");
        done(if rc == 0 { Ok(()) } else if s.fAnyOperationsAborted.as_bool() { Ok(()) } else { Err(trf!("Operation failed (code {code})", code = code)) });
    });
}

// ---------------------------------------------------------------- clipboard

/// Put files on the Windows clipboard as CF_HDROP (+ "Preferred DropEffect" for cut),
/// exactly what Explorer does, so pasting into Explorer or any app works.
pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    if paths.iter().any(|p| crate::shellpath::is_shell(p)) {
        return crate::shellns::clipboard_set(paths, cut);
    }
    if paths.iter().any(|p| crate::remote::is_remote(p)) {
        return clipboard_set_servers(paths, cut);
    }
    unsafe {
        if OpenClipboard(Some(main_hwnd())).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let list = multi_sz(paths);
        let header = std::mem::size_of::<DROPFILES>();
        let bytes = header + list.len() * 2;
        let ok = (|| -> Option<()> {
            let hg = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes).ok()?;
            let p = GlobalLock(hg) as *mut u8;
            if p.is_null() {
                return None;
            }
            let df = p as *mut DROPFILES;
            (*df).pFiles = header as u32;
            (*df).fWide = TRUE;
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(header), list.len() * 2);
            let _ = GlobalUnlock(hg);
            SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hg.0))).ok()?;

            let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect")); // i18n-ignore: Windows's clipboard format name
            let he =GlobalAlloc(GMEM_MOVEABLE, 4).ok()?;
            let pe = GlobalLock(he) as *mut u32;
            if !pe.is_null() {
                *pe = if cut { 2 } else { 5 };
                let _ = GlobalUnlock(he);
                let _ = SetClipboardData(fmt, Some(HANDLE(he.0)));
            }
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

pub fn clipboard_set_text(text: &str) {
    unsafe {
        if OpenClipboard(Some(main_hwnd())).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let w = wide(text);
        if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(hg) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(hg);
                let _ = SetClipboardData(13 /* CF_UNICODETEXT */, Some(HANDLE(hg.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// The name files on a server Daleris speaks to itself go under on the clipboard. Other programs couldn't read them.
fn servers_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Daleris.Files")) } // i18n-ignore: a clipboard format's name
}

/// For other windows of Daleris, and as text for everybody else.
fn clipboard_set_servers(paths: &[PathBuf], cut: bool) -> bool {
    clipboard_set_text(&paths.iter().map(|p| crate::remote::shown(p)).collect::<Vec<_>>().join("\r\n"));
    let list: Vec<String> = [if cut { "cut" } else { "copy" }.to_string()].into_iter().chain(paths.iter().map(|p| crate::util::esc(p))).collect();
    let bytes = [list.join("\n").as_bytes(), &[0]].concat();
    unsafe {
        if OpenClipboard(Some(main_hwnd())).is_err() {
            return false;
        }
        let set = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).is_ok_and(|hg| {
            let p = GlobalLock(hg) as *mut u8;
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(hg);
            SetClipboardData(servers_format(), Some(HANDLE(hg.0))).is_ok()
        });
        let _ = CloseClipboard();
        set
    }
}

fn clipboard_get_servers() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        IsClipboardFormatAvailable(servers_format()).ok()?;
        OpenClipboard(Some(main_hwnd())).ok()?;
        let text = GetClipboardData(servers_format()).ok().and_then(|h| {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
            if p.is_null() {
                return None;
            }
            // SAFETY: locked until below, and as large as Windows says
            let all = std::slice::from_raw_parts(p, GlobalSize(HGLOBAL(h.0)));
            let s = String::from_utf8_lossy(all.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        });
        let _ = CloseClipboard();
        let text = text?;
        let mut lines = text.lines();
        let cut = lines.next()? == "cut";
        let paths: Vec<PathBuf> = lines.map(crate::util::unesc).filter(|p| crate::remote::is_remote(p)).collect();
        (!paths.is_empty()).then_some((paths, cut))
    }
}

/// Text on the clipboard, for a text field's Paste.
pub fn clipboard_get_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(13 /* CF_UNICODETEXT */).is_err() {
            return None;
        }
        OpenClipboard(Some(main_hwnd())).ok()?;
        let text = (|| {
            let h = GetClipboardData(13).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut len = 0;
            while *p.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        })();
        let _ = CloseClipboard();
        text
    }
}

/// The files in a CF_HDROP block. Windows' own DragQueryFile goes through the list from its start for every single one,
/// which takes seconds for many thousands. None if the names aren't Unicode.
fn listed_files(block: &[u8]) -> Option<Vec<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    let at = u32::from_le_bytes(block.get(..4)?.try_into().ok()?) as usize;
    if block.get(16..20)? == [0; 4] {
        return None;
    }
    let names: Vec<u16> = block.get(at..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(names.split(|c| *c == 0).take_while(|n| !n.is_empty()).map(|n| PathBuf::from(std::ffi::OsString::from_wide(n))).collect())
}

/// Files on the clipboard and whether they were cut.
pub fn clipboard_get_files() -> Option<(Vec<PathBuf>, bool)> {
    if let Some(found) = clipboard_get_servers() {
        return Some(found);
    }
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
            return crate::shellns::clipboard_get();
        }
        OpenClipboard(Some(main_hwnd())).ok()?;
        let r = (|| {
            let h = GetClipboardData(CF_HDROP.0 as u32).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
            if p.is_null() {
                return None;
            }
            // SAFETY: locked until below, and as large as Windows says
            let listed = listed_files(std::slice::from_raw_parts(p, GlobalSize(HGLOBAL(h.0))));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            // one of the old kind, without Unicode, is left to Windows
            let out = listed.unwrap_or_else(|| {
                let hdrop = HDROP(h.0);
                let name = |i| {
                    let mut buf = vec![0u16; DragQueryFileW(hdrop, i, None) as usize + 1];
                    DragQueryFileW(hdrop, i, Some(&mut buf));
                    PathBuf::from(from_wide(&buf))
                };
                (0..DragQueryFileW(hdrop, 0xFFFF_FFFF, None)).map(name).collect()
            });
            let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect")); // i18n-ignore: Windows's clipboard format name
            let mut cut = false;
            if let Ok(he) = GetClipboardData(fmt) {
                let p = GlobalLock(HGLOBAL(he.0)) as *const u32;
                if !p.is_null() {
                    cut = *p & 2 != 0 && *p & 1 == 0;
                    let _ = GlobalUnlock(HGLOBAL(he.0));
                }
            }
            Some((out, cut))
        })();
        let _ = CloseClipboard();
        r
    }
}

pub fn clipboard_has_files() -> bool {
    (unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() || IsClipboardFormatAvailable(servers_format()).is_ok() }) ||crate::shellns::clipboard_has_items() || clipboard_has_virtual_files()
}

/// Files on the clipboard that aren't files on a disk yet: a name and size for each, and their contents to be asked
/// for one by one, often only then fetched. Remote desktop apps such as TeamViewer, AnyDesk and Windows's own Remote
/// Desktop copy files that way, and so do mail apps, archive managers and the insides of a zip in Explorer.
pub fn clipboard_has_virtual_files() -> bool {
    unsafe {
        let wide = RegisterClipboardFormatW(w!("FileGroupDescriptorW")); // i18n-ignore: Windows's clipboard format name
        let ansi = RegisterClipboardFormatW(w!("FileGroupDescriptor")); // i18n-ignore: Windows's clipboard format name
        IsClipboardFormatAvailable(wide).is_ok() || IsClipboardFormatAvailable(ansi).is_ok()
    }
}

/// What's on the clipboard, by format name, for the log when a paste finds nothing it can use.
pub fn clipboard_formats() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        if OpenClipboard(Some(main_hwnd())).is_err() {
            return out;
        }
        let mut f = EnumClipboardFormats(0);
        while f != 0 && out.len() < 64 {
            let mut buf = [0u16; 128];
            let n = GetClipboardFormatNameW(f, &mut buf);
            out.push(if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { format!("#{f}") });
            f = EnumClipboardFormats(f);
        }
        let _ = CloseClipboard();
    }
    out
}

/// Pastes what's on the clipboard into `dest` the way Explorer does: handed to the folder itself, which takes files
/// that exist only as contents to ask for (see `clipboard_has_virtual_files`), shows Windows's progress and asks about
/// names already there. On a thread of its own, as their contents can take a while to arrive.
pub fn paste_through_shell(dest: &Path, owner: isize, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    use windows::Win32::System::Ole::{OleGetClipboard, OleInitialize, OleUninitialize, DROPEFFECT_COPY, DROPEFFECT_MOVE};
    let dest = dest.to_path_buf();
    let _ = std::thread::Builder::new().name("paste".into()).spawn(move || { // i18n-ignore: thread name
        let r = unsafe {
            let _ = OleInitialize(None);
            let r = OleGetClipboard().map_err(|e| e.message().to_string()).and_then(|data| {
                // what the copying app asked for: moved when it was cut, copied otherwise
                let allowed = if clipboard_says_cut(&data) { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
                hand_to_folder(&dest, owner, &data, allowed)
            });
            OleUninitialize();
            r
        };
        if let Err(e) = &r {
            log::warn!("paste through the shell into {} failed: {e}", dest.display());
        }
        done(r);
    });
}

/// Gives `data` to the folder `dest` as if it were dropped there in Explorer, which then copies (or moves, if that's
/// what `allowed` holds) whatever it understands of it, with Windows's own progress and questions.
fn hand_to_folder(dest: &Path, owner: isize, data: &IDataObject, allowed: windows::Win32::System::Ole::DROPEFFECT) -> Result<(), String> {
    use windows::Win32::System::Ole::{IDropTarget, DROPEFFECT_NONE};
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    let text = |e: windows::core::Error| e.message().to_string();
    unsafe {
        let folder: IShellItem = if crate::shellpath::is_shell(dest) {
            crate::shellns::item(dest).map_err(|e| e.detail)?
        } else {
            SHCreateItemFromParsingName(PCWSTR(wide(dest.as_os_str()).as_ptr()), None).map_err(text)?
        };
        let sf: IShellFolder = folder.BindToHandler(None, &BHID_SFObject).map_err(text)?;
        let target: IDropTarget = sf.CreateViewObject(HWND(owner as *mut _)).map_err(text)?;
        let at = POINTL { x: 0, y: 0 };
        let mut effect = allowed;
        target.DragEnter(data, MODIFIERKEYS_FLAGS(MK_LBUTTON.0), at, &mut effect).map_err(text)?;
        if effect == DROPEFFECT_NONE {
            let _ = target.DragLeave();
            return Err(crate::i18n::tr("This folder doesn't take what's on the clipboard.").into());
        }
        let mut effect = allowed;
        target.Drop(data, MODIFIERKEYS_FLAGS(0), at, &mut effect).map_err(text)
    }
}

/// Does `data` hold clipboard format `name`?
fn data_has(data: &IDataObject, name: PCWSTR) -> bool {
    unsafe {
        let fe = FORMATETC { cfFormat: RegisterClipboardFormatW(name) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        data.QueryGetData(&fe) == S_OK
    }
}

/// Where files dropped on the window go: the folder in front, set by the window as it changes.
static DROP_FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_drop_folder(dir: Option<&Path>) {
    let mut f = DROP_FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if f.as_deref() != dir {
        *f = dir.map(Path::to_path_buf);
    }
}

/// Whether what the window shows takes addresses, and the text that was dropped on it.
static LINKS: Mutex<(bool, Option<String>)> = Mutex::new((false, None));

pub fn want_links(on: bool) {
    LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0 = on;
}

pub fn take_link() -> Option<String> {
    LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1.take()
}

const TEXT_FORMAT: FORMATETC = FORMATETC { cfFormat: 13 /* CF_UNICODETEXT */, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };

/// The text in `data`, which is what browsers give for a link being dragged.
fn dropped_text(data: &IDataObject) -> Option<String> {
    use windows::Win32::System::Ole::ReleaseStgMedium;
    unsafe {
        let mut m = data.GetData(&TEXT_FORMAT).ok()?;
        let p = GlobalLock(m.u.hGlobal) as *const u16;
        let text = (!p.is_null()).then(|| {
            // SAFETY: locked until below, and as large as Windows says, whether it ends with a zero or not
            let all = std::slice::from_raw_parts(p, GlobalSize(m.u.hGlobal) / 2);
            let text = String::from_utf16_lossy(&all[..all.iter().position(|c| *c == 0).unwrap_or(all.len())]);
            let _ = GlobalUnlock(m.u.hGlobal);
            text
        });
        ReleaseStgMedium(&mut m);
        text
    }
}

/// Files dragged in from another app that aren't on a disk, such as from TeamViewer, a mail or the inside of a zip,
/// are taken here and handed to the folder in front as Explorer would. Everything else goes on to the window's own
/// drop handling, which only knows files with a path.
pub fn take_virtual_drops(hwnd: isize) {
    use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        // the window's own, registered by winit when the window was made; OLE keeps it under this property
        let raw = GetPropW(hwnd, w!("OleDropTargetInterface")); // i18n-ignore: OLE's window property name
        let Some(inner) = (!raw.is_invalid()).then(|| IDropTarget::from_raw_borrowed(&raw.0)).flatten().cloned() else { return };
        let ours: IDropTarget = VirtualDrop { inner, hwnd: hwnd.0 as isize, ours: std::cell::Cell::new(false) }.into();
        if RevokeDragDrop(hwnd).is_ok() && RegisterDragDrop(hwnd, &ours).is_err() {
            log::warn!("dropping files from other apps that aren't on a disk won't work in this window");
        }
    }
}

#[windows::core::implement(windows::Win32::System::Ole::IDropTarget)]
struct VirtualDrop {
    inner: windows::Win32::System::Ole::IDropTarget,
    hwnd: isize,
    /// this drag is one for us, not for the window's own handling
    ours: std::cell::Cell<bool>,
}

impl windows::Win32::System::Ole::IDropTarget_Impl for VirtualDrop_Impl {
    fn DragEnter(&self, data: windows::core::Ref<IDataObject>, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        let virtual_files = data.as_ref().is_some_and(|d| {
            let hdrop = unsafe { d.QueryGetData(&FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }) } == S_OK;
            !hdrop && (data_has(d, w!("FileGroupDescriptorW")) || data_has(d, w!("FileGroupDescriptor")) || data_has(d, w!("Shell IDList Array"))) // i18n-ignore: Windows's clipboard format names
        });
        let folder = DROP_FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
        let link = LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0 && data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&TEXT_FORMAT) } == S_OK);
        self.ours.set(virtual_files && folder || link);
        if !self.ours.get() {
            return unsafe { self.inner.DragEnter(data.as_ref(), keys, *pt, effect) };
        }
        self.DragOver(keys, pt, effect)
    }

    fn DragOver(&self, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE};
        if !self.ours.get() {
            return unsafe { self.inner.DragOver(keys, *pt, effect) };
        }
        // copied, whatever keys are held: the source keeps its files
        unsafe {
            if !effect.is_null() {
                *effect = if (*effect).0 & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if self.ours.replace(false) {
            return Ok(());
        }
        unsafe { self.inner.DragLeave() }
    }

    fn Drop(&self, data: windows::core::Ref<IDataObject>, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_NONE};
        if !self.ours.replace(false) {
            return unsafe { self.inner.Drop(data.as_ref(), keys, *pt, effect) };
        }
        let folder = DROP_FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if let (Some(d), None) = (data.as_ref(), &folder) {
            LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1 = dropped_text(d);
            // the window doesn't hear of it otherwise
            let _ = unsafe { InvalidateRect(Some(HWND(self.hwnd as *mut _)), None, false) };
        }
        let (Some(d), Some(folder)) = (data.as_ref(), folder) else { return Ok(()) };
        // while the drag is still on: the app it came from may only hand over its files until then
        let r = hand_to_folder(&folder, self.hwnd, d, DROPEFFECT_COPY);
        if let Err(e) = &r {
            log::warn!("files dropped from another app couldn't go into {}: {e}", folder.display());
        }
        unsafe {
            if !effect.is_null() {
                *effect = if r.is_ok() { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        Ok(())
    }
}

/// Whether the clipboard's "Preferred DropEffect" says its files were cut.
fn clipboard_says_cut(data: &IDataObject) -> bool {
    use windows::Win32::System::Ole::ReleaseStgMedium;
    unsafe {
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect")); // i18n-ignore: Windows's clipboard format name
        let fe = FORMATETC { cfFormat: fmt as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = data.GetData(&fe) else { return false };
        let p = GlobalLock(m.u.hGlobal) as *const u32;
        let cut = !p.is_null() && *p & 2 != 0 && *p & 1 == 0;
        if !p.is_null() {
            let _ = GlobalUnlock(m.u.hGlobal);
        }
        ReleaseStgMedium(&mut m);
        cut
    }
}

// ---------------------------------------------------------------- native context menu

thread_local! {
    static ACTIVE_MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
    static HELPER: RefCell<Option<HWND>> = const { RefCell::new(None) };
}

unsafe extern "system" fn helper_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    // Submenus like "Send to", "Open with" and "New" are filled lazily through these messages.
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        let res = ACTIVE_MENU.with(|m| {
            let m = m.borrow();
            let cm = m.as_ref()?;
            match cm.cast::<IContextMenu3>() { Ok(cm3) => {
                let mut r = LRESULT(0);
                if cm3.HandleMenuMsg2(msg, wp, lp, Some(&mut r)).is_ok() {
                    return Some(r);
                }
            } _ => { match cm.cast::<IContextMenu2>() { Ok(cm2) => {
                if cm2.HandleMenuMsg(msg, wp, lp).is_ok() {
                    return Some(LRESULT(0));
                }
            } _ => {}}}}
            None
        });
        if let Some(r) = res {
            return r;
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}}

unsafe fn helper_window() -> Option<HWND> { unsafe {
    if let Some(h) = HELPER.with(|h| *h.borrow()) {
        return Some(h);
    }
    let hinst = GetModuleHandleW(None).ok()?;
    let cls = w!("DalerisMenuHelper");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(helper_proc),
        hInstance: hinst.into(),
        lpszClassName: cls,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let h = CreateWindowExW(WINDOW_EX_STYLE(0), cls, w!(""), WS_POPUP, 0, 0, 0, 0, Some(GetActiveWindow()), None, Some(hinst.into()), None).ok()?;
    HELPER.with(|x| *x.borrow_mut() = Some(h));
    Some(h)
}}

pub enum MenuOutcome {
    Nothing,
    Invoked,
    /// what Daleris does itself, its own way, rather than Windows
    Rename,
    Cut,
    Copy,
    Paste,
    /// for good, with Shift held
    Delete(bool),
}

/// The Windows context menu handler for some items (or a folder's background),
/// with every shell extension loaded: 7-Zip, Git, VS Code, OneDrive, Defender…
struct ShellCm {
    cm: IContextMenu,
    _pidls: Pidls, // dropped after `cm`
}

struct Pidls(Vec<*mut ITEMIDLIST>);

/// The item ID list of a path, or of a place on a phone or camera. The caller frees it.
pub fn parse_idl(p: &Path) -> Option<*mut ITEMIDLIST> {
    if crate::shellpath::is_shell(p) {
        return crate::shellns::idl(p).map(crate::shellns::Idl::into_raw);
    }
    let w = wide(p.as_os_str());
    let mut pidl = std::ptr::null_mut();
    unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None) }.ok()?;
    Some(pidl)
}

impl Drop for Pidls {
    fn drop(&mut self) {
        for p in &self.0 {
            unsafe { ILFree(Some(*p as *const _)) };
        }
    }
}

/// Hands files being dragged out of the window to Windows, so other apps (a browser's upload area, a mail, the
/// desktop) can take them as they would from Explorer. Returns once they're dropped somewhere or the drag is called
/// off; true if something took them. Items from more than one folder go with the first one's.
pub fn drag_out(items: &[PathBuf]) -> bool {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
    unsafe {
        let mut pidls = Pidls(Vec::new());
        let mut folder: Option<IShellFolder> = None;
        let mut children: Vec<*const ITEMIDLIST> = Vec::new();
        let parent0 = items.first().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        for p in items {
            if p.parent().map(|x| x.to_path_buf()) != parent0 {
                continue; // one data object holds items of one folder
            }
            let Some(pidl) = parse_idl(p) else { continue };
            pidls.0.push(pidl);
            let mut last = std::ptr::null_mut();
            let Ok(f) = SHBindToParent::<IShellFolder>(pidl, Some(&mut last)) else { continue };
            if folder.is_none() {
                folder = Some(f);
            }
            children.push(last as *const _);
        }
        let Some(folder) = folder else { return false };
        let Ok(data) = folder.GetUIObjectOf::<IDataObject>(main_hwnd(), &children, None) else { return false };
        // the shell's own drag image and drop feedback come with it
        let done = SHDoDragDrop(Some(main_hwnd()), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        log::info!("dragged {} item(s) out of the window: {done:?}", children.len());
        matches!(done, Ok(e) if e != DROPEFFECT(0))
    }
}

unsafe fn context_menu_for(items: &[PathBuf], dir: &Path, owner: HWND) -> windows::core::Result<ShellCm> { unsafe {
    let mut pidls = Pidls(Vec::new());
    let cm: IContextMenu = if items.is_empty() {
        let pidl = parse_idl(dir).ok_or_else(windows::core::Error::from_thread)?;
        pidls.0.push(pidl);
        let desktop = SHGetDesktopFolder()?;
        let folder: IShellFolder = desktop.BindToObject(pidl, None)?;
        folder.CreateViewObject(owner)?
    } else {
        let mut folder: Option<IShellFolder> = None;
        let mut children: Vec<*const ITEMIDLIST> = Vec::new();
        let parent0 = items[0].parent().map(|p| p.to_path_buf());
        for p in items {
            if p.parent().map(|x| x.to_path_buf()) != parent0 {
                continue; // shell menus need one shared parent folder
            }
            let Some(pidl) = parse_idl(p) else { continue };
            pidls.0.push(pidl);
            let mut last = std::ptr::null_mut();
            let f: IShellFolder = SHBindToParent(pidl, Some(&mut last))?;
            if folder.is_none() {
                folder = Some(f);
            }
            children.push(last as *const _);
        }
        let Some(folder) = folder else {
            return Err(windows::core::Error::from_thread());
        };
        folder.GetUIObjectOf(owner, &children, None)?
    };
    Ok(ShellCm { cm, _pidls: pidls })
}}

unsafe fn invoke_id(cm: &IContextMenu, id: usize, dir: &Path) -> windows::core::Result<MenuOutcome> { unsafe {
    let mut verb = [0u8; 64];
    if cm.GetCommandString(id, GCS_VERBA, None, PSTR(verb.as_mut_ptr()), verb.len() as u32).is_ok() {
        let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
        match verb[..end].to_ascii_lowercase().as_slice() {
            b"rename" => return Ok(MenuOutcome::Rename),
            b"cut" => return Ok(MenuOutcome::Cut),
            b"copy" => return Ok(MenuOutcome::Copy),
            b"paste" => return Ok(MenuOutcome::Paste),
            // the key as it is now: this thread hears of no key presses
            b"delete" => return Ok(MenuOutcome::Delete(GetAsyncKeyState(VK_SHIFT.0 as i32) < 0)),
            _ => {}
        }
    }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let wdir = wide(dir.as_os_str());
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: 0x4000 /* CMIC_MASK_UNICODE */ | CMIC_MASK_PTINVOKE,
        hwnd: main_hwnd(),
        lpVerb: PCSTR(id as *const u8),
        lpVerbW: PCWSTR(id as *const u16),
        lpDirectoryW: PCWSTR(wdir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: pt,
        ..Default::default()
    };
    cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO)?;
    Ok(MenuOutcome::Invoked)
}}

/// Show the full Windows context menu as a native popup ("Show more options"), at a place in the window, in pixels, or
/// where the pointer is.
pub fn native_menu(items: &[PathBuf], dir: &Path, at: Option<(i32, i32)>) -> MenuOutcome {
    unsafe { native_menu_inner(items, dir, at) }.unwrap_or(MenuOutcome::Nothing)
}

unsafe fn native_menu_inner(items: &[PathBuf], dir: &Path, at: Option<(i32, i32)>) -> windows::core::Result<MenuOutcome> { unsafe {
    let owner = helper_window().ok_or_else(windows::core::Error::from_thread)?;
    let scm = context_menu_for(items, dir, owner)?;
    let menu = CreatePopupMenu()?;
    let r = (|| -> windows::core::Result<MenuOutcome> {
        scm.cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE).ok()?;
        ACTIVE_MENU.with(|m| *m.borrow_mut() = Some(scm.cm.clone()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        if let Some((x, y)) = at {
            let mut p = POINT { x, y };
            if ClientToScreen(main_hwnd(), &mut p).as_bool() {
                pt = p;
            }
        }
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        ACTIVE_MENU.with(|m| *m.borrow_mut() = None);
        if cmd.0 <= 0 {
            return Ok(MenuOutcome::Nothing);
        }
        invoke_id(&scm.cm, (cmd.0 - 1) as usize, dir)
    })();
    let _ = DestroyMenu(menu);
    r
}}

/// One item of the Windows menu, read out so we can draw it in our own menu.
#[derive(Clone)]
pub struct ShellEntry {
    /// command id (offset + 1); 0 for separators and submenus
    pub id: u32,
    pub label: String,
    /// stable key used for customisation ("v:verb" or "l:label")
    pub key: String,
    pub icon: Option<RawImg>,
    pub children: Vec<ShellEntry>,
    pub separator: bool,
    pub disabled: bool,
    pub default: bool,
}

/// A Windows context menu whose items are shown inside our menu. The menu itself, and with it every program that adds
/// something to it, lives on a thread of its own until this is dropped, so that a click can still invoke a command.
pub struct ShellMenu {
    /// what the menu is for; none for the folder itself
    pub items: Vec<PathBuf>,
    pub entries: Vec<ShellEntry>,
    pub built: std::time::Instant,
    late: std::sync::mpsc::Receiver<(u32, RawImg)>,
    ask: Option<std::sync::mpsc::Sender<Invoke>>,
    thread: u32,
}

/// A command someone chose, and who hears what came of it.
type Invoke = (u32, Box<dyn FnOnce(MenuOutcome) + Send>);

impl ShellMenu {
    /// `extended` = Shift was held: include the extended verbs, as Explorer does. `done` gets it, or None, on the thread
    /// it lives on.
    pub fn build(items: Vec<PathBuf>, dir: PathBuf, extended: bool, done: impl FnOnce(Option<ShellMenu>) + Send + 'static) {
        crate::bg::spawn("menu", move || {
            init_com();
            // Windows would sit in it for as long as a dead server takes
            if crate::fsx::is_network_path(&dir) {
                let d = dir.clone();
                if crate::bg::within(&dir, std::time::Duration::from_millis(400), move || crate::fsx::check_folder(&d)).is_none_or(|r| r.is_err()) {
                    log::info!("no Windows menu: {} isn't answering", crate::logging::private(&dir));
                    return done(None);
                }
            }
            let Some((live, entries)) = LiveMenu::build(&items, &dir, extended) else { return done(None) };
            let mut bare = Vec::new();
            without_icon(&entries, &mut bare);
            let (late_tx, late) = std::sync::mpsc::channel();
            let (ask, asked) = std::sync::mpsc::channel();
            let built = std::time::Instant::now();
            let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
            done(Some(ShellMenu { items, entries, built, late, ask: Some(ask), thread }));
            live.serve(&dir, bare, &late_tx, &asked);
        });
    }

    /// One with what's remembered from the last time, which can't carry anything out itself.
    pub fn remembered(items: Vec<PathBuf>, entries: Vec<ShellEntry>) -> ShellMenu {
        ShellMenu { items, entries, built: std::time::Instant::now(), late: std::sync::mpsc::channel().1, ask: None, thread: 0 }
    }

    pub fn is_live(&self) -> bool {
        self.ask.is_some()
    }

    /// Icons Windows attached a moment after the menu was built, as (command id, image).
    pub fn late_icons(&self) -> Vec<(u32, RawImg)> {
        self.late.try_iter().collect()
    }

    pub fn invoke(&self, id: u32, done: impl FnOnce(MenuOutcome) + Send + 'static) {
        if let Some(ask) = self.ask.as_ref().filter(|_| id != 0) {
            let _ = ask.send((id, Box::new(done)));
            self.wake();
        }
    }

    fn wake(&self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for ShellMenu {
    fn drop(&mut self) {
        if self.ask.take().is_some() {
            self.wake();
        }
    }
}

fn without_icon(es: &[ShellEntry], out: &mut Vec<u32>) {
    for e in es {
        if e.id > 0 && e.id < crate::sharing::FIRST && e.icon.is_none() {
            out.push(e.id);
        }
        without_icon(&e.children, out);
    }
}

/// The menu as Windows has it, for the thread it was made on.
struct LiveMenu {
    scm: ShellCm,
    menu: HMENU,
}

impl Drop for LiveMenu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.menu);
        }
    }
}

impl LiveMenu {
    fn build(items: &[PathBuf], dir: &Path, extended: bool) -> Option<(LiveMenu, Vec<ShellEntry>)> {
        unsafe {
            let owner = helper_window()?;
            let scm = context_menu_for(items, dir, owner).ok()?;
            let live = LiveMenu { scm, menu: CreatePopupMenu().ok()? };
            let mut flags = CMF_NORMAL | CMF_EXPLORE;
            if extended {
                flags |= CMF_EXTENDEDVERBS;
            }
            live.scm.cm.QueryContextMenu(live.menu, 0, 1, 0x7FFF, flags).ok().ok()?;
            let cm3 = live.scm.cm.cast::<IContextMenu3>().ok();
            let cm2 = live.scm.cm.cast::<IContextMenu2>().ok();
            let mut entries = read_menu(&live.scm.cm, cm3.as_ref(), cm2.as_ref(), live.menu, 0);
            if let [item] = items {
                bare_app_icons(item, &mut entries);
            }
            entries.extend(crate::sharing::menu(items, icon_px()));
            Some((live, entries))
        }
    }

    /// Keeps the menu going until nobody has it any more: passes on the messages its programs send themselves, looks
    /// for icons of the items in `bare` for two seconds, and invokes what's asked for.
    fn serve(self, dir: &Path, mut bare: Vec<u32>, late: &std::sync::mpsc::Sender<(u32, RawImg)>, asked: &std::sync::mpsc::Receiver<Invoke>) {
        use std::sync::mpsc::TryRecvError;
        use std::time::{Duration, Instant};
        let icons_until = Instant::now() + Duration::from_secs(2);
        let mut invoked: Option<Instant> = None;
        loop {
            match asked.try_recv() {
                Ok((id, done)) => {
                    done(unsafe { invoke_id(&self.scm.cm, (id - 1) as usize, dir) }.unwrap_or(MenuOutcome::Nothing));
                    invoked = Some(Instant::now());
                }
                // a command can go on after it said it's done, and then needs this thread a little longer
                Err(TryRecvError::Disconnected) if invoked.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) => return,
                _ => {}
            }
            let looks = !bare.is_empty() && Instant::now() < icons_until;
            if looks {
                let before = bare.len();
                bare.retain(|&id| match self.icon(id) {
                    Some(img) => late.send((id, img)).is_err(),
                    None => true,
                });
                if let Some(ctx) = WAKE.get().filter(|_| bare.len() < before) {
                    ctx.request_repaint();
                }
            }
            unsafe {
                MsgWaitForMultipleObjectsEx(None, if looks { 120 } else { 1000 }, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
    }

    fn icon(&self, id: u32) -> Option<RawImg> {
        unsafe {
            let mut mii = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, ..Default::default() };
            GetMenuItemInfoW(self.menu, id, false, &mut mii).ok()?;
            menu_bitmap(mii.hbmpItem)
        }
    }
}

pub fn menu_key(verb: &str, label: &str) -> String {
    if !verb.is_empty() {
        return format!("v:{}", verb.to_lowercase());
    }
    // German Windows has a space that doesn't break in some, which nobody sees or would write in a policy
    format!("l:{}", clean_label(label).replace('\u{a0}', " ").to_lowercase().trim_end_matches("...").trim_end_matches('…').trim())
}

/// "Open &with" becomes "Open with", "A && B" becomes "A & B", drop "\tCtrl+X" accelerators.
pub fn clean_label(s: &str) -> String {
    let s = s.split('\t').next().unwrap_or("");
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    // Windows/app menu text is shown without dashes
    crate::fscommon::undash_text(out.trim())
}

unsafe fn read_menu(cm: &IContextMenu, cm3: Option<&IContextMenu3>, cm2: Option<&IContextMenu2>, menu: HMENU, depth: u32) -> Vec<ShellEntry> { unsafe {
    let mut out = Vec::new();
    let n = GetMenuItemCount(Some(menu));
    for i in 0..n.max(0) {
        let mut text = [0u16; 260];
        let mut mii = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP,
            dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
            cch: (text.len() - 1) as u32,
            ..Default::default()
        };
        if GetMenuItemInfoW(menu, i as u32, true, &mut mii).is_err() {
            continue;
        }
        if mii.fType.0 & MFT_SEPARATOR.0 != 0 {
            out.push(ShellEntry { id: 0, label: String::new(), key: String::new(), icon: None, children: Vec::new(), separator: true, disabled: false, default: false });
            continue;
        }
        let label = clean_label(&from_wide(&text));
        if label.is_empty() {
            continue; // owner-drawn items carry no text we could show
        }
        let mut children = Vec::new();
        let id;
        let mut verb = String::new();
        if !mii.hSubMenu.is_invalid() {
            // submenus have no command id; give each its own (never invoked) so icons don't collide
            static NEXT_SUB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4000_0000);
            id = NEXT_SUB.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if depth < 3 {
                // lazily filled submenus ("Send to", "Open with", "New") fill themselves on this message
                let (wp, lp) = (WPARAM(mii.hSubMenu.0 as usize), LPARAM(i as isize));
                if let Some(c3) = cm3 {
                    let mut r = LRESULT(0);
                    let _ = c3.HandleMenuMsg2(WM_INITMENUPOPUP, wp, lp, Some(&mut r));
                } else if let Some(c2) = cm2 {
                    let _ = c2.HandleMenuMsg(WM_INITMENUPOPUP, wp, lp);
                }
                children = read_menu(cm, cm3, cm2, mii.hSubMenu, depth + 1);
            }
            if children.iter().all(|c| c.separator) {
                continue;
            }
        } else {
            id = mii.wID;
            if (1..=0x7FFF).contains(&id) {
                let mut buf = [0u16; 128];
                if cm.GetCommandString((id - 1) as usize, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as *mut u8), buf.len() as u32).is_ok() {
                    verb = from_wide(&buf);
                }
            } else {
                continue;
            }
        }
        let bmp = mii.hbmpItem;
        let icon = menu_bitmap(bmp);
        out.push(ShellEntry {
            key: menu_key(&verb, &label),
            id,
            label,
            icon,
            children,
            separator: false,
            disabled: mii.fState.0 & MFS_DISABLED.0 != 0,
            default: mii.fState.0 & MFS_DEFAULT.0 != 0,
        });
    }
    out
}}

/// How large an icon in a menu is on this screen.
fn icon_px() -> u32 {
    WAKE.get().map_or(16, |c| (16.0 * c.pixels_per_point()).round() as u32)
}

/// Gives the apps in "Open with" the icons File Explorer shows. The ones that come with the menu stand on a tile in the
/// accent colour, for apps from the store.
unsafe fn bare_app_icons(item: &Path, entries: &mut [ShellEntry]) { unsafe {
    use windows::Win32::UI::Shell::{IObjectWithAppUserModelID, SHAssocEnumHandlers, ASSOC_FILTER_NONE};
    // an app's name and its icon, and the size they're all for
    static KNOWN: std::sync::Mutex<(i32, Vec<(String, Option<RawImg>)>)> = std::sync::Mutex::new((0, Vec::new()));
    let ext = crate::util::ext_of(&item.file_name().unwrap_or_default().to_string_lossy(), false);
    let Some(menu) = entries.iter_mut().find(|e| e.children.iter().any(|c| c.icon.is_some()) && is_open_with(&e.key, &e.label)).filter(|_| !ext.is_empty()) else { return };
    // as large as it's drawn: the ones in the menu are for a screen without scaling
    let px = icon_px() as i32;
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if known.0 != px {
        *known = (px, Vec::new());
    }
    let known = &mut known.1;
    if menu.children.iter().any(|c| c.icon.is_some() && !known.iter().any(|k| k.0 == c.label)) {
        let w = wide(format!(".{ext}"));
        let Ok(all) = SHAssocEnumHandlers(PCWSTR(w.as_ptr()), ASSOC_FILTER_NONE) else { return };
        loop {
            let mut next = [None];
            if all.Next(&mut next, None).is_err() {
                break;
            }
            let Some(app) = next[0].take() else { break };
            let own = |s: windows::core::Result<windows::core::PWSTR>| s.ok().map(|p| {
                let text = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                text
            });
            let Some(name) = own(app.GetUIName()) else { continue };
            if known.iter().any(|k| k.0 == name) {
                continue;
            }
            let id = app.cast::<IObjectWithAppUserModelID>().ok().and_then(|a| own(a.GetAppID())).filter(|a| a.contains('!'));
            let img = match id {
                Some(id) => store_app_icon(&id, px),
                None => own(app.GetName()).filter(|exe| exe.contains('\\')).and_then(|exe| file_icon(&exe, false, false, px as u32).0),
            };
            known.push((name, img));
        }
    }
    for c in &mut menu.children {
        if let Some((_, Some(img))) = known.iter().find(|k| k.0 == c.label) {
            c.icon = Some(img.clone());
        }
    }
}}

fn is_open_with(key: &str, label: &str) -> bool {
    let l = menu_key("", label);
    ["l:open with", "v:openas", "l:öffnen mit", "l:apri con"].iter().any(|k| *k == key || *k == l) // i18n-ignore: keys of Windows's menu items
}

unsafe fn menu_bitmap(bmp: HBITMAP) -> Option<RawImg> { unsafe {
    // the first few numbers stand for pictures of Windows's own. Any other is a handle, and half of those are negative.
    if bmp.is_invalid() || (0..=16).contains(&(bmp.0 as isize)) {
        return None;
    }
    bitmap_bgra(bmp).map(|(w, h, mut px)| {
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            if !has_alpha {
                p[3] = 255;
            }
        }
        RawImg { w, h, rgba: px, premultiplied: true }
    })
}}

/// The program's icons, as build.rs numbers them, in the order of `theme::LOGOS`.
const ICON_IDS: [u16; 2] = [1, 2];

/// Gives a window one of the program's own icons: each size as it was drawn, where a single picture would be scaled.
pub fn set_window_icon(hwnd: isize, which: usize) {
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    let (hwnd, name) = (HWND(hwnd as *mut _), PCWSTR(ICON_IDS[which] as usize as *const u16));
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let Ok(module) = GetModuleHandleW(None) else { return };
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let side = GetSystemMetricsForDpi(metric, dpi);
            // shared: Windows keeps one of each and takes care of it
            if let Ok(icon) = LoadImageW(Some(module.into()), name, IMAGE_ICON, side, side, LR_SHARED) {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

/// The person's own shortcuts to this program get the icon chosen: on the taskbar, in Start and on the desktop. Those an
/// installation put there for everyone are left as they are.
pub fn set_shortcut_icons(which: usize) {
    init_com();
    let Ok(exe) = std::env::current_exe() else { return };
    let env = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let mut links = Vec::new();
    let pinned = env("APPDATA").map(|a| a.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    let start = env("APPDATA").map(|a| a.join(r"Microsoft\Windows\Start Menu\Programs"));
    let desktop = crate::fsx::known_folders().into_iter().find(|p| p.name == "Desktop").map(|p| p.path); // i18n-ignore: a place name the code compares
    for dir in [pinned, start.clone(), start.map(|s| s.join(daleris_integration::app::NAME)), desktop].into_iter().flatten() { // i18n-ignore: a folder name
        links.extend(std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))));
    }
    for lnk in links {
        if shortcut_target(&lnk).is_some_and(|t| crate::fsx::same_path(&t, &exe)) {
            if let Err(e) = set_shortcut_icon(&lnk, &exe, which) {
                log::warn!("a shortcut kept its icon: {e}");
            }
        }
    }
}

fn set_shortcut_icon(lnk: &Path, exe: &Path, which: usize) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let pf: IPersistFile = link.cast()?;
        let (path, exe) = (wide(lnk.as_os_str()), wide(exe.as_os_str()));
        pf.Load(PCWSTR(path.as_ptr()), STGM_READWRITE)?;
        // a negative number is the icon's own, not its place in the file
        let id = -(ICON_IDS[which] as i32);
        let (mut now, mut at) = ([0u16; 1024], 0);
        if link.GetIconLocation(&mut now, &mut at).is_ok() && at == id {
            return Ok(());
        }
        link.SetIconLocation(PCWSTR(exe.as_ptr()), id)?;
        pf.Save(PCWSTR(path.as_ptr()), true)?;
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr() as *const _), None);
    }
    Ok(())
}

/// Where a .lnk shortcut points.
pub fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        let w = wide(lnk.as_os_str());
        pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let s = from_wide(&buf);
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// The icon at `index` of the system image list, from the smallest of Windows's sets (small, large, extra large, jumbo)
/// at least `px` big; the biggest when none is.
unsafe fn sized_icon(index: i32, px: u32) -> Option<RawImg> { unsafe {
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    let mut best: Option<(i32, IImageList)> = None;
    for list in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
        let Ok(il) = SHGetImageList::<IImageList>(list as i32) else { continue };
        let (mut cx, mut cy) = (0, 0);
        if il.GetIconSize(&mut cx, &mut cy).is_err() {
            continue;
        }
        let fits = cx >= px as i32;
        let better = match &best {
            None => true,
            Some((have, _)) => (fits && (*have < px as i32 || cx < *have)) || (!fits && *have < px as i32 && cx > *have),
        };
        if better {
            best = Some((cx, il));
        }
    }
    let (_, il) = best?;
    let h = il.GetIcon(index, ILD_TRANSPARENT.0).ok()?;
    let img = icon_to_rgba(h);
    let _ = DestroyIcon(h);
    img
}}

/// Fits a picture into `px` by averaging each square of pixels it covers, which keeps edges sharp where a GPU stretch
/// blurs them. Smaller pictures are left as they are.
pub fn shrink(img: RawImg, px: u32) -> RawImg {
    let px = px.max(1) as usize;
    if img.w <= px && img.h <= px {
        return img;
    }
    let scale = img.w.max(img.h) as f32 / px as f32;
    // how much of a pixel is under the new one, from `a` to `b`: with all of each counted, neighbours run into each other
    let part = |i: usize, a: f32, b: f32| (((i + 1) as f32).min(b) - (i as f32).max(a)).clamp(0.0, 1.0);
    let (w, h) = (((img.w as f32 / scale).round() as usize).max(1), ((img.h as f32 / scale).round() as usize).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let (y0, y1) = ((y as f32 * scale) as usize, (((y + 1) as f32 * scale).ceil() as usize).min(img.h));
        for x in 0..w {
            let (x0, x1) = ((x as f32 * scale) as usize, (((x + 1) as f32 * scale).ceil() as usize).min(img.w));
            let (mut sum, mut all) = ([0f32; 4], 0f32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * img.w + sx) * 4;
                    let p = part(sy, y as f32 * scale, (y + 1) as f32 * scale) * part(sx, x as f32 * scale, (x + 1) as f32 * scale);
                    all += p;
                    for c in 0..4 {
                        sum[c] += img.rgba[i + c] as f32 * p;
                    }
                }
            }
            for c in 0..4 {
                out[(y * w + x) * 4 + c] = (sum[c] / all.max(f32::EPSILON)).round() as u8;
            }
        }
    }
    RawImg { w, h, rgba: out, premultiplied: img.premultiplied }
}/// How to draw: OpenGL starts faster and takes less memory, so it's the first choice. DALERIS_RENDERER=direct3d, which
/// `start_with_direct3d` sets, takes Direct3D 12: on the graphics card or, without a driver for one, on the processor.
const RENDERER: (&str, &str) = ("DALERIS_RENDERER", "direct3d");

fn with_direct3d() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| std::env::var(RENDERER.0).as_deref() == Ok(RENDERER.1))
}

/// Starts the program again with Direct3D, for a PC without a graphics driver that knows OpenGL. A program can only make
/// one try at a window, so it takes a second process, and what that ended with is given back. None if this already is it.
pub fn start_with_direct3d() -> Option<i32> {
    if with_direct3d() {
        return None;
    }
    log::warn!("OpenGL doesn't work here, trying Direct3D");
    let ended = std::process::Command::new(std::env::current_exe().ok()?).args(std::env::args_os().skip(1)).env(RENDERER.0, RENDERER.1).status().ok()?;
    Some(ended.code().unwrap_or(1))
}

pub fn choose_renderer(options: &mut eframe::NativeOptions) {
    if !with_direct3d() {
        return;
    }
    use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    // the card that's awake already
    setup.power_preference = wgpu::PowerPreference::LowPower;
    // the only one that lets Mica through
    setup.instance_descriptor.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    // it would set aside 256 MB at once for what takes a few
    let usual = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |a| wgpu::DeviceDescriptor { memory_hints: wgpu::MemoryHints::MemoryUsage, ..usual(a) });
    options.renderer = eframe::Renderer::Wgpu;
    // paced by `pace_frame`, as with OpenGL
    options.wgpu_options = WgpuConfiguration { surface: SurfaceConfig { present_mode: wgpu::PresentMode::AutoNoVsync, desired_maximum_frame_latency: Some(1) }, wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() };
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    #[test]
    fn a_long_list_of_files_is_read_in_one_go() {
        use std::os::windows::ffi::OsStringExt;
        let mut files: Vec<PathBuf> = (0..50_000).map(|i| PathBuf::from(format!(r"C:\a folder\ä {i}.txt"))).collect();
        // half a character, which Windows allows in a name
        files.push(PathBuf::from(std::ffi::OsString::from_wide(&[0x43, 0x3A, 0x5C, 0xD800])));
        let mut block = vec![0u8; std::mem::size_of::<DROPFILES>()];
        (block[0], block[16]) = (block.len() as u8, 1);
        block.extend(multi_sz(&files).iter().flat_map(|c| c.to_le_bytes()));
        block.extend([7; 9]);
        let begun = std::time::Instant::now();
        assert!(listed_files(&block).unwrap() == files);
        assert!(begun.elapsed().as_millis() < 500, "{:?}", begun.elapsed());
        block[16] = 0;
        assert_eq!((listed_files(&block), listed_files(&[]), listed_files(&[255; 20])), (None, None, None));
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn an_apps_icon_is_told_from_windowss() {
        let apps = |i: &str| is_an_apps(i, r"C:\WINDOWS");
        for i in [r"C:\Program Files\Microsoft Office\Root\VFS\Windows\Installer\{90160000}\wordicon.exe,13", r#""C:\Program Files\VideoLAN\VLC\vlc.exe",0"#, "@{SpotifyAB.SpotifyMusic_1.2_x64__zp?ms-resource://x/Files/a.png}", r"D:\Tools\7-Zip\7z.dll,1"] {
            assert!(apps(i), "{i}");
        }
        for i in [r"%SystemRoot%\system32\imageres.dll,-102", r"C:\Windows\System32\shell32.dll,-152", "shell32.dll,-3", "%1", "", "@{Microsoft.Windows.Photos_2026_x64__8wekyb3d8bbwe?ms-resource://x}", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe,11"] {
            assert!(!apps(i), "{i}");
        }
    }

    #[test]
    fn a_program_brings_its_icon_and_a_text_doesnt() {
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(brings_icon(&format!(r"{windows}\explorer.exe")));
        assert!(!brings_icon(&format!(r"{windows}\win.ini")) && !brings_icon(r"C:\nothing\here.exe"));
        assert!(!app_gives_icon("x.dll") && !app_gives_icon("x.daleris-nobody-has-this"));
    }
}
