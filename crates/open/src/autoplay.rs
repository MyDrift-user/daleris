//! What AutoPlay runs when a phone or camera is plugged in, once "Open folders in Daleris" is on: Daleris instead of
//! File Explorer.
//!
//! A device without a drive letter, connected over MTP, is opened by AutoPlay through a COM object of the
//! `IHWEventHandler` kind, never through a command line as a drive or folder is. So this program is that object's
//! server: Windows starts it with `--autoplay`, it hands Windows the object, the object is told which device arrived,
//! and the device opens in Daleris like any folder. Then this program ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use daleris_integration::reg::AUTOPLAY_CLSID;
use daleris_integration::Feature;
use windows::core::{implement, IUnknown, Interface, BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{IHWEventHandler, IHWEventHandler_Impl};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A device was handed over, or the class was asked for and let go.
static DONE: AtomicBool = AtomicBool::new(false);

pub fn serve() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let factory: IClassFactory = Factory.into();
        let Ok(cookie) = CoRegisterClassObject(&AUTOPLAY_CLSID, &factory, CLSCTX_LOCAL_SERVER, REGCLS_SINGLEUSE) else { return };
        // Windows asks within moments of starting this; the window it opens takes its time on its own thread
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_secs(60) && !DONE.load(Ordering::SeqCst) {
            MsgWaitForMultipleObjects(None, false, 200, QS_ALLINPUT);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        let _ = CoRevokeClassObject(cookie);
        // the launch that opens the device runs on, and the process ends with it
        if let Some(t) = OPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            let _ = t.join();
        }
    }
}

static OPENING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Opens the device AutoPlay named, as a folder would open.
fn open_device(device: &PCWSTR) {
    let id = unsafe { device.to_string() }.unwrap_or_default();
    let name = daleris_integration::target::device_name(&id);
    let t = std::thread::spawn(move || {
        match name {
            Some(name) => crate::open(&[name.into()], Feature::Folders),
            // something named some other way: This PC, where it shows
            None => crate::open(&["::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()], Feature::Folders),
        };
    });
    *OPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(t);
    DONE.store(true, Ordering::SeqCst);
}

#[implement(IHWEventHandler)]
struct Handler;

impl IHWEventHandler_Impl for Handler_Impl {
    fn Initialize(&self, _params: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn HandleEvent(&self, device: &PCWSTR, _alt: &PCWSTR, _event: &PCWSTR) -> windows::core::Result<()> {
        open_device(device);
        Ok(())
    }

    fn HandleEventWithContent(&self, device: &PCWSTR, _alt: &PCWSTR, _event: &PCWSTR, _handler: &PCWSTR, _data: windows::core::Ref<IDataObject>) -> windows::core::Result<()> {
        open_device(device);
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: windows::core::Ref<'_, IUnknown>, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {
        if outer.as_ref().is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let handler: IUnknown = Handler.into();
        unsafe { handler.query(iid, out) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}
