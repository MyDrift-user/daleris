//! Media Foundation's engine, the one browsers use: it plays the sound itself and has each picture of a film drawn into
//! a surface of ours, with the graphics card's help where there's one.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::{BSTR, Interface, PCWSTR, implement};

use super::{Shared, Tell};
use crate::i18n::tr;

pub struct System(Sender<Tell>);

impl System {
    pub fn open(path: &Path, volume: f64, shared: Arc<Shared>) -> System {
        let (tx, rx) = channel();
        let path = path.to_path_buf();
        crate::bg::spawn("player", move || {
            if let Err(e) = play(&path, volume, &shared, &rx) {
                // the N editions of Windows come without Media Foundation
                let missing = matches!(e.code().0 as u32, 0x8007_007E | 0x8004_0154 | 0x8007_045A);
                shared.fail(if missing { tr("This Windows has no media player built in. The Media Feature Pack adds it").to_string() } else { e.message() });
            }
        });
        System(tx)
    }

    pub fn tell(&mut self, t: Tell) {
        let _ = self.0.send(t);
    }

    pub fn tick(&mut self, _: &Shared) {}
}

/// What the engine says happened, as bits, for the thread that looks after it.
#[implement(IMFMediaEngineNotify)]
struct Notify(Arc<AtomicU32>);

const READY: u32 = 1;
const FAILED: u32 = 2;

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> windows::core::Result<()> {
        let bit = match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => READY,
            MF_MEDIA_ENGINE_EVENT_ERROR => FAILED,
            _ => 0,
        };
        self.0.fetch_or(bit, Ordering::SeqCst);
        Ok(())
    }
}

/// A surface the size the film is shown at, and one the processor can read it from.
struct Surface {
    size: (u32, u32),
    drawn: ID3D11Texture2D,
    read: ID3D11Texture2D,
}

impl Surface {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> windows::core::Result<Surface> {
        let mut d = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let (mut drawn, mut read) = (None, None);
        unsafe {
            device.CreateTexture2D(&d, None, Some(&mut drawn))?;
            (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            device.CreateTexture2D(&d, None, Some(&mut read))?;
        }
        let none = || windows::core::Error::from(windows::Win32::Foundation::E_POINTER);
        Ok(Surface { size, drawn: drawn.ok_or_else(none)?, read: read.ok_or_else(none)? })
    }
}

fn device() -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let make = |kind, flags| {
        let (mut device, mut context) = (None, None);
        unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)) }?;
        device.zip(context).ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))
    };
    let bgra = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    make(D3D_DRIVER_TYPE_HARDWARE, bgra | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
        .or_else(|_| make(D3D_DRIVER_TYPE_WARP, bgra | D3D11_CREATE_DEVICE_VIDEO_SUPPORT))
        .or_else(|_| make(D3D_DRIVER_TYPE_WARP, bgra))
}

/// Shuts the engine down whichever way the thread ends.
struct Engine(IMFMediaEngine);

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}

fn play(path: &Path, volume: f64, shared: &Shared, told: &Receiver<Tell>) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let (device, context) = device()?;
        // the engine draws from threads of its own
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        manager.ResetDevice(&device, token)?;
        let news = Arc::new(AtomicU32::new(0));
        let notify: IMFMediaEngineNotify = Notify(news.clone()).into();
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes: IMFAttributes = attributes.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = Engine(factory.CreateInstance(0, &attributes)?);
        let e = &engine.0;
        // by the open file, as a name can hold what means something else in an address. The name still says which kind it is.
        let long = crate::fsx::long_path(path);
        let bytes = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, PCWSTR(long.as_ptr()))?;
        let name = path.extension().map(|x| format!("file.{}", x.to_string_lossy())).unwrap_or_default();
        e.SetVolume(volume.clamp(0.0, 1.0))?;
        e.cast::<IMFMediaEngineEx>()?.SetSourceFromByteStream(&bytes, &BSTR::from(name))?;
        e.Play()?;
        let mut surface: Option<Surface> = None;
        let mut film = None;
        // what's shown stands still, and has to be drawn again when there's more room for it
        let mut stale = false;
        loop {
            let running = !e.IsPaused().as_bool() && !e.IsEnded().as_bool();
            // about as often as a fast screen shows something new; at rest just often enough for a change of size
            match told.recv_timeout(Duration::from_millis(if running && film.is_some() { 6 } else { 60 })) {
                Ok(Tell::Play) => {
                    if e.IsEnded().as_bool() {
                        e.SetCurrentTime(0.0)?;
                    }
                    e.Play()?;
                }
                Ok(Tell::Pause) => e.Pause()?,
                Ok(Tell::Seek(to)) => {
                    // only the last of many counts, as while the handle is dragged
                    let mut to = to;
                    let mut after = None;
                    while let Ok(next) = told.try_recv() {
                        match next {
                            Tell::Seek(t) => to = t,
                            other => {
                                after = Some(other);
                                break;
                            }
                        }
                    }
                    e.SetCurrentTime(to)?;
                    match after {
                        Some(Tell::Play) => e.Play()?,
                        Some(Tell::Pause) => e.Pause()?,
                        Some(Tell::Volume(v)) => e.SetVolume(v.clamp(0.0, 1.0))?,
                        _ => {}
                    }
                    stale = true;
                }
                Ok(Tell::Volume(v)) => e.SetVolume(v.clamp(0.0, 1.0))?,
                Err(RecvTimeoutError::Timeout) => {}
                // the preview was closed
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            let said = news.swap(0, Ordering::SeqCst);
            if said & FAILED != 0 {
                let code = e.GetError().map(|x| x.GetErrorCode()).unwrap_or(0);
                // what the engine calls "source not supported"
                shared.fail(if code == 4 { tr("Windows has nothing to play this kind of file with").to_string() } else { tr("The file is damaged, or can't be read").to_string() });
                return Ok(());
            }
            if said & READY != 0 {
                let (mut w, mut h) = (0, 0);
                if e.HasVideo().as_bool() && e.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_ok() && w > 0 && h > 0 {
                    film = Some((w, h));
                }
            }
            let (at, length, ended) = (e.GetCurrentTime(), e.GetDuration(), e.IsEnded().as_bool());
            shared.state(|s| {
                if said & READY != 0 {
                    s.ready = true;
                    s.picture = film;
                }
                s.length = if length.is_finite() { length } else { 0.0 };
                s.at = if at.is_finite() { at } else { 0.0 };
                s.ended = ended;
                s.playing = !e.IsPaused().as_bool() && !ended;
            });
            let Some(film) = film else { continue };
            let size = shared.fit(film);
            if surface.as_ref().is_none_or(|s| s.size != size) {
                stale = surface.is_some();
                surface = Some(Surface::new(&device, size)?);
            }
            let Some(s) = &surface else { continue };
            // S_OK for a new picture, S_FALSE for none, which `Result` can't tell apart
            let mut time = 0i64;
            let new = (Interface::vtable(e).OnVideoStreamTick)(Interface::as_raw(e), &mut time).0 == 0;
            if !new && !stale {
                continue;
            }
            let all = RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
            if e.TransferVideoFrame(&s.drawn, None, &all, None).is_err() {
                continue;
            }
            stale = false;
            context.CopyResource(&s.read, &s.drawn);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&s.read, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let row = map.RowPitch as usize;
            // SAFETY: the surface is mapped until `Unmap`, `row` bytes for each of its lines
            let bytes = std::slice::from_raw_parts(map.pData as *const u8, row * size.1 as usize);
            shared.show(super::from_bgra(bytes, row, size.0 as usize, size.1 as usize));
            context.Unmap(&s.read, 0);
        }
    }
}
