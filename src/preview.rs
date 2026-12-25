//! Explorer's preview handlers: what Office and other programs install to show their files in Explorer's preview pane.
//! Each runs in a process of Windows' own (prevhost) and draws into a window it's given: here one without a frame that
//! belongs to ours and lies over it, where the quick preview shows things. A child of our window would be the usual way,
//! but with some graphics drivers OpenGL draws over that. A thread per preview looks after it, as it may take long to start.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CLSIDFromString, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ, STGM_SHARE_DENY_NONE};
use windows::Win32::System::Ole::IObjectWithSite;
use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, implement, w};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Starting,
    Shown,
    Failed,
}

struct Shared {
    state: Mutex<State>,
    /// where the window has to be, in pixels of the window it's in
    at: Mutex<RECT>,
    window: AtomicIsize,
    over: AtomicBool,
    escape: AtomicBool,
    ctx: eframe::egui::Context,
}

pub struct Preview {
    shared: Arc<Shared>,
    parent: isize,
}

/// The handler for files with this ending, if one is installed.
pub fn handler(ext: &str) -> Option<GUID> {
    if ext.is_empty() {
        return None;
    }
    let mut buf = [0u16; 64];
    let mut n = buf.len() as u32;
    // what a file of no known kind would open with isn't asked for
    let flags = ASSOCF_NOTRUNCATE | ASSOCF_INIT_IGNOREUNKNOWN;
    unsafe {
        AssocQueryStringW(flags, ASSOCSTR_SHELLEXTENSION, &HSTRING::from(format!(".{ext}")), w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}"), Some(PWSTR(buf.as_mut_ptr())), &mut n).ok().ok()?;
        CLSIDFromString(PCWSTR(buf.as_ptr())).ok()
    }
}

/// Whether the handler may have this file. One that came from the internet it may not, as in Explorer since October
/// 2025: a prepared one can make it hand over the person's password hash. Windows notes the handlers this is no danger with.
pub fn may_have(path: &Path, with: &GUID) -> bool {
    !crate::archive::from_elsewhere(path).is_some_and(|z| marked(&z)) || trusted(with)
}

fn trusted(with: &GUID) -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let key = HSTRING::from(format!("CLSID\\{{{with:?}}}"));
    let got = unsafe { RegGetValueW(HKEY_CLASSES_ROOT, &key, w!("AutomaticallyPreviewUntrustedFiles"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    got.is_ok() && v == 1
}

fn marked(zone: &[u8]) -> bool {
    String::from_utf8_lossy(zone).lines().filter_map(|l| l.trim().strip_prefix("ZoneId=")).any(|n| n.trim().parse().is_ok_and(|n: u32| n >= 3)) // i18n-ignore: Windows' own word
}

impl Preview {
    /// `colours` are the background's and the text's.
    pub fn open(path: PathBuf, with: GUID, parent: isize, colours: [eframe::egui::Color32; 2], ctx: eframe::egui::Context) -> Preview {
        let shared = Arc::new(Shared { state: Mutex::new(State::Starting), at: Mutex::default(), window: AtomicIsize::new(0), over: AtomicBool::new(false), escape: AtomicBool::new(false), ctx });
        let s = shared.clone();
        let started = crate::bg::spawn("preview", move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            if let Err(e) = run(&path, &with, HWND(parent as _), colours, &s) {
                log::info!("the preview handler {with:?} failed: {e}");
                s.say(State::Failed);
            }
            unsafe { CoUninitialize() };
        });
        if !started {
            shared.say(State::Failed);
        }
        Preview { shared, parent }
    }

    /// Once a frame: where it belongs, in pixels.
    pub fn place(&self, left: i32, top: i32, right: i32, bottom: i32) -> State {
        *self.shared.at.lock().unwrap_or_else(PoisonError::into_inner) = RECT { left, top, right, bottom };
        self.shared.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Esc was pressed while the handler had the keyboard.
    pub fn escaped(&self) -> bool {
        self.shared.escape.swap(false, Ordering::SeqCst)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::SeqCst);
        let window = self.shared.window.load(Ordering::SeqCst);
        if window != 0 {
            unsafe {
                // gone at once, also when the handler takes its time to end
                let _ = ShowWindowAsync(HWND(window as _), SW_HIDE);
                let _ = SetFocus(Some(HWND(self.parent as _)));
            }
        }
    }
}

impl Shared {
    fn say(&self, s: State) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = s;
        self.ctx.request_repaint();
    }

    fn at(&self) -> RECT {
        *self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Hands back the keys the handler has no use for.
#[implement(IPreviewHandlerFrame)]
struct Frame(Arc<Shared>);

impl IPreviewHandlerFrame_Impl for Frame_Impl {
    fn GetWindowContext(&self) -> windows::core::Result<PREVIEWHANDLERFRAMEINFO> {
        Ok(PREVIEWHANDLERFRAMEINFO::default())
    }

    fn TranslateAccelerator(&self, msg: *const MSG) -> windows::core::Result<()> {
        // SAFETY: the caller's message, there until this returns
        if let Some(m) = unsafe { msg.as_ref() }
            && m.message == WM_KEYDOWN
            && m.wParam.0 == usize::from(VK_ESCAPE.0)
        {
            self.0.escape.store(true, Ordering::SeqCst);
            self.0.ctx.request_repaint();
        }
        Ok(())
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Told to let go of the file whichever way this ends.
struct Handler(IPreviewHandler);

impl Drop for Handler {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Unload();
            if let Ok(s) = self.0.cast::<IObjectWithSite>() {
                let _ = s.SetSite(None::<&IUnknown>);
            }
        }
    }
}

fn give_file(it: &IPreviewHandler, path: &Path) -> windows::core::Result<()> {
    let long = crate::fsx::long_path(path);
    let name = PCWSTR(long.as_ptr());
    unsafe {
        // the way a handler can be shut away from everything but this one file, so it's asked for first
        if let Ok(i) = it.cast::<IInitializeWithStream>() {
            let file = SHCreateStreamOnFileEx(name, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)?;
            if i.Initialize(&file, STGM_READ.0).is_ok() {
                return Ok(());
            }
        }
        let plain = HSTRING::from(path.as_os_str());
        if let Ok(i) = it.cast::<IInitializeWithFile>()
            && i.Initialize(&plain, STGM_READ.0).is_ok()
        {
            return Ok(());
        }
        let item: IShellItem = SHCreateItemFromParsingName(&plain, None)?;
        it.cast::<IInitializeWithItem>()?.Initialize(&item, STGM_READ.0)
    }
}

fn run(path: &Path, with: &GUID, parent: HWND, colours: [eframe::egui::Color32; 2], shared: &Arc<Shared>) -> windows::core::Result<()> {
    let whole = |r: &RECT| RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
    // where it belongs on the screen, wherever the window is moved
    let place = || {
        let mut o = POINT::default();
        let _ = unsafe { ClientToScreen(parent, &mut o) };
        let r = shared.at();
        RECT { left: r.left + o.x, top: r.top + o.y, right: r.right + o.x, bottom: r.bottom + o.y }
    };
    unsafe {
        // only in a process of its own: a crash in it is none of ours
        // The process of the preview before may be about to end, and is then asked in vain.
        let start = || CoCreateInstance(with, None, CLSCTX_LOCAL_SERVER);
        let it = Handler(start().or_else(|_| start())?);
        give_file(&it.0, path)?;
        if shared.over.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut at = place();
        let size = whole(&at);
        let window = Window(CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), None, WS_POPUP | WS_CLIPCHILDREN, at.left, at.top, size.right, size.bottom, Some(parent), None, None, None)?);
        shared.window.store(window.0.0 as isize, Ordering::SeqCst);
        if let Ok(s) = it.0.cast::<IObjectWithSite>() {
            let frame: IPreviewHandlerFrame = Frame(shared.clone()).into();
            let _ = s.SetSite(&frame);
        }
        if let Ok(v) = it.0.cast::<IPreviewHandlerVisuals>() {
            let [back, text] = colours.map(|c| COLORREF(u32::from_le_bytes([c.r(), c.g(), c.b(), 0])));
            let _ = v.SetBackgroundColor(back);
            let _ = v.SetTextColor(text);
        }
        it.0.SetWindow(window.0, &size)?;
        it.0.SetRect(&size)?;
        it.0.DoPreview()?;
        if !shared.over.load(Ordering::SeqCst) {
            let _ = ShowWindow(window.0, SW_SHOWNA);
            shared.say(State::Shown);
        }
        let mut given = size;
        while !shared.over.load(Ordering::SeqCst) {
            MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let now = place();
            if now != at {
                at = now;
                let size = whole(&at);
                let _ = SetWindowPos(window.0, None, at.left, at.top, size.right, size.bottom, SWP_NOZORDER | SWP_NOACTIVATE);
                if size != given {
                    given = size;
                    let _ = it.0.SetRect(&size);
                }
            }
        }
        // the handler's window lies in ours: it goes first
        drop(it);
        shared.window.store(0, Ordering::SeqCst);
        drop(window);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_came_from_the_internet() {
        assert!(marked(b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.org\r\n"));
        assert!(!marked(b"[ZoneTransfer]\r\nZoneId=1\r\n") && !marked(b"") && !marked(b"HostUrl=ZoneId=3"));
        assert_eq!(handler("daleris-nothing-has-this"), None);
        assert_eq!(handler(""), None);
    }
}
