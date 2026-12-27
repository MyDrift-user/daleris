//! "Share" and "Share with" of Windows: the commands File Explorer has for them, which Windows brings along for the shell.
//! What a share goes to asks for the files later on.

use std::path::PathBuf;

use windows::core::{implement, w, Interface, GUID, PCWSTR};
use windows::core::IUnknownImpl;
use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, HWND};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IServiceProvider, IServiceProvider_Impl, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::{IObjectWithSite, IOleWindow, IOleWindow_Impl};
use windows::Win32::UI::Shell::PropertiesSystem::PSCreateMemoryPropertyStore;
use windows::Win32::UI::Shell::{Common::ITEMIDLIST, IExplorerCommand, IInitializeCommand, ILFree, IShellItemArray, SHCreateShellItemArrayFromIDLists};

use crate::shell::{clean_label, main_hwnd, picture, shrink, RawImg, ShellEntry};

/// `Windows.ModernShare` and `Windows.ModernShareFlyout` in Explorer's own list of commands, both in ntshrui.dll.
const SHARE: GUID = GUID::from_u128(0xe2bf9676_5f8f_435c_97eb_11607a5bedf7);
const SHARE_WITH: GUID = GUID::from_u128(0x9ad244df_e071_4b65_b741_2a4c5f52bf32);
/// What the menu calls them.
pub const SHARE_KEY: &str = "v:windows.modernshare";
const SHARE_WITH_KEY: &str = "v:windows.modernshareflyout";
/// The numbers of the apps in "Share with", away from those of the menu's own commands.
pub const FIRST: u32 = 0x2000_0000;
const LAST: u32 = 0x4fff_ffff;
const FLYOUT: PCWSTR = w!("Windows.ModernShareFlyout");

/// Tells the command which window it's for. It asks for that by the service below, and does nothing without.
#[implement(IOleWindow, IServiceProvider)]
struct Site(isize);

impl IOleWindow_Impl for Site_Impl {
    fn GetWindow(&self) -> windows::core::Result<HWND> {
        Ok(HWND(self.0 as *mut _))
    }

    fn ContextSensitiveHelp(&self, _: windows::core::BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// By which File Explorer's window is asked for.
const WINDOW_SERVICE: GUID = GUID::from_u128(0xc3852ed5_c926_4cac_98c4_b7afc5d289d6);

impl IServiceProvider_Impl for Site_Impl {
    fn QueryService(&self, service: *const GUID, what: *const GUID, out: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {
        unsafe {
            *out = std::ptr::null_mut();
            if *service != WINDOW_SERVICE {
                return Err(E_NOINTERFACE.into());
            }
            self.to_interface::<IOleWindow>().query(what, out).ok()
        }
    }
}

unsafe fn command(id: &GUID, name: PCWSTR) -> windows::core::Result<IExplorerCommand> { unsafe {
    let c: IExplorerCommand = CoCreateInstance(id, None, CLSCTX_INPROC_SERVER)?;
    ready(&c, name)?;
    Ok(c)
}}

/// What File Explorer gives a command before anything else.
unsafe fn ready(c: &IExplorerCommand, name: PCWSTR) -> windows::core::Result<()> { unsafe {
    if let Ok(i) = c.cast::<IInitializeCommand>() {
        let mut bag: Option<IPropertyBag> = None;
        PSCreateMemoryPropertyStore(&IPropertyBag::IID, &mut bag as *mut _ as *mut _)?;
        i.Initialize(name, bag.as_ref())?;
    }
    if let Ok(s) = c.cast::<IObjectWithSite>() {
        let site: IOleWindow = Site(main_hwnd().0 as isize).into();
        s.SetSite(&site)?;
    }
    Ok(())
}}

fn text(s: windows::core::Result<windows::core::PWSTR>) -> String {
    let Ok(p) = s else { return String::new() };
    let t = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    t
}

/// For files only: a folder can't be shared.
fn files(items: &[PathBuf]) -> Option<IShellItemArray> {
    if items.is_empty() || items.iter().any(|p| crate::shellpath::is_shell(p) || !p.is_file()) {
        return None;
    }
    let ids: Vec<*mut ITEMIDLIST> = items.iter().filter_map(|p| crate::shell::parse_idl(p)).collect();
    let all: Vec<*const ITEMIDLIST> = ids.iter().map(|p| *p as *const _).collect();
    let files = (ids.len() == items.len()).then(|| unsafe { SHCreateShellItemArrayFromIDLists(&all) }.ok()).flatten();
    ids.into_iter().for_each(|p| unsafe { ILFree(Some(p as *const _)) });
    files
}

/// The apps Windows suggests for these files with their names, and "More options", as File Explorer has them. The
/// first is the submenu's own name.
unsafe fn apps(files: &IShellItemArray) -> windows::core::Result<(String, Vec<(String, IExplorerCommand)>)> { unsafe {
    let with = command(&SHARE_WITH, FLYOUT)?;
    let all = with.EnumSubCommands()?;
    let mut apps = Vec::new();
    loop {
        let mut next = [None];
        if all.Next(&mut next, None).is_err() {
            break;
        }
        let Some(app) = next[0].take() else { break };
        let label = clean_label(&text(app.GetTitle(files)));
        if !label.is_empty() && ready(&app, FLYOUT).is_ok() {
            apps.push((label, app));
        }
    }
    Ok((clean_label(&text(with.GetTitle(files))), apps))
}}

/// The submenu "Share with" for these files.
pub fn menu(items: &[PathBuf], px: u32) -> Option<ShellEntry> {
    let files = files(items)?;
    let (title, apps) = unsafe { apps(&files) }.inspect_err(|e| log::debug!("no \"Share with\" here: {e}")).ok()?;
    let entry = |id, label: String, key, icon, children| ShellEntry { id, label, key, icon, children, separator: false, disabled: false, default: false };
    let children: Vec<ShellEntry> = apps
        .into_iter()
        .enumerate()
        .map(|(n, (label, app))| {
            let key = crate::shell::menu_key("", &label);
            let icon = icon(&text(unsafe { app.GetIcon(&files) }), &label, px);
            entry(FIRST + n as u32, label, key, icon, Vec::new())
        })
        .collect();
    (!title.is_empty() && !children.is_empty()).then(|| entry(LAST, title, SHARE_WITH_KEY.into(), None, children))
}

/// Shares the files, with the app of this name in the submenu, or with none the person chooses. On the window's own
/// thread: Windows takes it from no other.
pub fn start(items: &[PathBuf], app: Option<&str>) -> windows::core::Result<()> {
    thread_local! {
        /// kept until the next one: the files are asked for once the person has chosen somebody
        static LAST_ONE: std::cell::RefCell<Option<IExplorerCommand>> = const { std::cell::RefCell::new(None) };
    }
    let none = || windows::core::Error::from(windows::Win32::Foundation::ERROR_NOT_FOUND);
    let files = files(items).ok_or_else(none)?;
    unsafe {
        let c = match app {
            Some(name) => apps(&files)?.1.into_iter().find(|a| a.0 == name).ok_or_else(none)?.1,
            None => command(&SHARE, w!("Windows.ModernShare"))?,
        };
        let done = c.Invoke(&files, None);
        LAST_ONE.with(|l| *l.borrow_mut() = Some(c));
        done
    }
}

/// How much of a picture is empty around the edge goes: an app's tile has its icon small in the middle.
fn trimmed(i: RawImg) -> RawImg {
    let there = |x: usize, y: usize| i.rgba[(y * i.w + x) * 4 + 3] > 8;
    let edge = (0..i.w.min(i.h) / 2).find(|&e| (e..i.w - e).any(|x| there(x, e) || there(x, i.h - 1 - e)) || (e..i.h - e).any(|y| there(e, y) || there(i.w - 1 - e, y))).unwrap_or(0);
    let (w, h) = (i.w - 2 * edge, i.h - 2 * edge);
    let rgba = (edge..edge + h).flat_map(|y| i.rgba[(y * i.w + edge) * 4..(y * i.w + edge + w) * 4].iter().copied()).collect();
    RawImg { w, h, rgba, premultiplied: i.premultiplied }
}

/// The app a name such as the one below is of, as the folder of all apps knows it: the only one of its package, or the
/// one with this name.
fn app_of(named: &str, label: &str) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::*;
    let package = crate::util::wide(named.strip_prefix("@{")?.split(['?', '}']).next()?);
    let mut ids: Vec<String> = unsafe {
        let mut info = std::ptr::null_mut();
        if OpenPackageInfoByFullName(PCWSTR(package.as_ptr()), None, &mut info).is_err() {
            return None;
        }
        let (mut len, mut n) = (0u32, 0u32);
        let _ = GetPackageApplicationIds(info, &mut len, None, Some(&mut n));
        // the pointers are at the start, so it's laid out for them
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let ok = len > 0 && GetPackageApplicationIds(info, &mut len, Some(buf.as_mut_ptr().cast()), Some(&mut n)).is_ok();
        let ids = if ok { std::slice::from_raw_parts(buf.as_ptr().cast::<PCWSTR>(), n as usize).iter().filter_map(|p| p.to_string().ok()).collect() } else { Vec::new() };
        let _ = ClosePackageInfo(info);
        ids
    };
    if ids.len() > 1 {
        ids.retain(|id| crate::shell::store_app_name(id).is_some_and(|n| n.eq_ignore_ascii_case(label)));
    }
    ids.pop()
}

/// An app's icon, named as something in its package: `@{Name_1.0_x64__id?ms-resource://Name/Files/icon.png}`.
fn icon(named: &str, label: &str, px: u32) -> Option<RawImg> {
    // the app's own at just this size, as in "Open with", comes before the picture for its tile made smaller
    if let Some(i) = app_of(named, label).and_then(|id| crate::shell::store_app_icon(&id, px as i32)) {
        return Some(i);
    }
    let file = crate::fsx::resolve_indirect(named);
    if file.is_empty() || file.starts_with('@') { None } else { Some(shrink(trimmed(picture(std::path::Path::new(&file), 256)?), px)) }
}
