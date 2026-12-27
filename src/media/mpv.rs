//! mpv's library, if it's installed: loaded when something is to be played, so Daleris runs without it too. It plays the
//! sound and draws each picture of a film into memory of ours.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use super::{Shared, Tell};
use crate::i18n::tr;

pub struct System(Sender<Tell>);

/// How many players there are, those still putting things away included.
static PLAYERS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Counted;

impl Counted {
    fn new() -> Counted {
        *super::hold(&PLAYERS.0) += 1;
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        *super::hold(&PLAYERS.0) -= 1;
        PLAYERS.1.notify_all();
    }
}

/// Waits, but not for long, until every player that was let go of has put its things away. One that still does while the
/// program ends uses libraries that are gone by then, and crashes.
pub fn finish() {
    let _ = PLAYERS.1.wait_timeout_while(super::hold(&PLAYERS.0), Duration::from_secs(2), |n| *n > 0);
}

#[cfg(test)]
pub fn none_left() -> bool {
    *super::hold(&PLAYERS.0) == 0
}

impl System {
    pub fn open(path: &Path, volume: f64, shared: Arc<Shared>) -> System {
        let (tx, rx) = channel();
        let path = path.to_path_buf();
        let counted = Counted::new();
        crate::bg::spawn("player", move || {
            let _counted = counted;
            if let Err(why) = play(&path, volume, &shared, &rx) {
                shared.fail(why);
            }
        });
        System(tx)
    }

    pub fn tell(&mut self, t: Tell) {
        let _ = self.0.send(t);
    }

    pub fn tick(&mut self, _: &Shared) {}
}

type Handle = *mut c_void;

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}

/// The start of what `mpv_wait_event` gives; there's more to it, which isn't read.
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    _user: u64,
    data: *mut c_void,
}

/// The start of what comes with the end of a file.
#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}

// from mpv/client.h and mpv/render.h, which promise that these stay as they are
const FLAG: c_int = 3;
const INT: c_int = 4;
const DOUBLE: c_int = 5;
const API_TYPE: c_int = 1;
const SW_SIZE: c_int = 17;
const SW_FORMAT: c_int = 18;
const SW_STRIDE: c_int = 19;
const SW_POINTER: c_int = 20;
const NEW_PICTURE: u64 = 1;
const EVENT_NONE: c_int = 0;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const END_BY_ERROR: c_int = 4;

macro_rules! library {
    ($($name:ident: fn($($t:ty),*) $(-> $r:ty)?;)*) => {
        /// The functions of the library this uses.
        struct Library { $($name: unsafe extern "C" fn($($t),*) $(-> $r)?),* }
        impl Library {
            /// None when it isn't installed, or is something else. Stays loaded.
            fn load() -> Option<Library> {
                let lib = [c"libmpv.so.2", c"libmpv.so"].into_iter().map(|n| unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }).find(|p| !p.is_null())?;
                Some(Library { $($name: {
                    let f = unsafe { libc::dlsym(lib, concat!(stringify!($name), "\0").as_ptr().cast()) };
                    if f.is_null() {
                        return None;
                    }
                    // SAFETY: the function of that name, as the library's header declares it
                    unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($t),*) $(-> $r)?>(f) }
                }),* })
            }
        }
    };
}

library! {
    mpv_create: fn() -> Handle;
    mpv_initialize: fn(Handle) -> c_int;
    mpv_terminate_destroy: fn(Handle);
    mpv_set_option_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    mpv_command: fn(Handle, *const *const c_char) -> c_int;
    mpv_get_property: fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
    mpv_set_property: fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
    mpv_wait_event: fn(Handle, f64) -> *const Event;
    mpv_error_string: fn(c_int) -> *const c_char;
    mpv_render_context_create: fn(*mut Handle, Handle, *mut Param) -> c_int;
    mpv_render_context_update: fn(Handle) -> u64;
    mpv_render_context_render: fn(Handle, *mut Param) -> c_int;
    mpv_render_context_free: fn(Handle);
}

/// A running player, ended whichever way the thread does.
struct Mpv {
    lib: Library,
    it: Handle,
    render: Handle,
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            if !self.render.is_null() {
                (self.lib.mpv_render_context_free)(self.render);
            }
            (self.lib.mpv_terminate_destroy)(self.it);
        }
    }
}

impl Mpv {
    fn said(&self, code: c_int) -> Result<(), String> {
        if code >= 0 {
            return Ok(());
        }
        // SAFETY: a text of the library's own for every code
        Err(unsafe { CStr::from_ptr((self.lib.mpv_error_string)(code)) }.to_string_lossy().into_owned())
    }

    fn number(&self, name: &CStr) -> Option<f64> {
        let mut v = 0f64;
        (unsafe { (self.lib.mpv_get_property)(self.it, name.as_ptr(), DOUBLE, (&raw mut v).cast()) } >= 0).then_some(v)
    }

    fn whole(&self, name: &CStr) -> Option<u32> {
        let mut v = 0i64;
        (unsafe { (self.lib.mpv_get_property)(self.it, name.as_ptr(), INT, (&raw mut v).cast()) } >= 0).then(|| u32::try_from(v).ok()).flatten()
    }

    fn is(&self, name: &CStr) -> bool {
        let mut v: c_int = 0;
        unsafe { (self.lib.mpv_get_property)(self.it, name.as_ptr(), FLAG, (&raw mut v).cast()) >= 0 && v != 0 }
    }

    fn set(&self, name: &CStr, on: bool) {
        let mut v = c_int::from(on);
        unsafe { (self.lib.mpv_set_property)(self.it, name.as_ptr(), FLAG, (&raw mut v).cast()) };
    }

    fn set_number(&self, name: &CStr, mut v: f64) {
        unsafe { (self.lib.mpv_set_property)(self.it, name.as_ptr(), DOUBLE, (&raw mut v).cast()) };
    }

    fn command(&self, words: &[&CStr]) -> Result<(), String> {
        let mut list: Vec<*const c_char> = words.iter().map(|w| w.as_ptr()).collect();
        list.push(std::ptr::null());
        self.said(unsafe { (self.lib.mpv_command)(self.it, list.as_ptr()) })
    }
}

fn play(path: &Path, volume: f64, shared: &Shared, told: &Receiver<Tell>) -> Result<(), String> {
    let lib = Library::load().ok_or_else(|| tr("Playing films and music needs mpv's library (libmpv)").to_string())?;
    let it = unsafe { (lib.mpv_create)() };
    if it.is_null() {
        // it insists on a point as the decimal sign, which some languages' settings change
        return Err(tr("mpv didn't start").into());
    }
    let mut m = Mpv { lib, it, render: std::ptr::null_mut() };
    // a song's cover is its picture, and without a sound card it plays silently. Nothing of the person's mpv, no looking anything up on the web, no files that name other files, and at the end it
    // stays at the last picture
    let options = [(c"config", c"no"), (c"vo", c"libmpv"), (c"ytdl", c"no"), (c"load-scripts", c"no"), (c"access-references", c"no"), (c"sub-auto", c"no"), (c"audio-file-auto", c"no"), (c"audio-display", c"embedded-first"), (c"cover-art-auto", c"no"), (c"audio-fallback-to-null", c"yes"), (c"keep-open", c"yes"), (c"idle", c"yes"), (c"hwdec", c"auto-copy-safe"), (c"terminal", c"no"), (c"audio-client-name", c"Daleris")]; // i18n-ignore: mpv's own words
    for (k, v) in options {
        // one an older mpv doesn't know is no reason not to play
        unsafe { (m.lib.mpv_set_option_string)(m.it, k.as_ptr(), v.as_ptr()) };
    }
    m.said(unsafe { (m.lib.mpv_initialize)(m.it) })?;
    let mut params = [Param { kind: API_TYPE, data: c"sw".as_ptr().cast_mut().cast() }, Param { kind: 0, data: std::ptr::null_mut() }];
    let mut render = std::ptr::null_mut();
    m.said(unsafe { (m.lib.mpv_render_context_create)(&mut render, m.it, params.as_mut_ptr()) })?;
    m.render = render;
    m.set_number(c"volume", volume.clamp(0.0, 1.0) * 100.0);
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    let name = CString::new(full.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    m.command(&[c"loadfile", &name])?;
    let mut film: Option<(u32, u32)> = None;
    let mut ready = false;
    let mut drawn = (0, 0);
    let mut pixels: Vec<u8> = Vec::new();
    loop {
        let rest = m.is(c"pause") || m.is(c"eof-reached");
        match told.recv_timeout(Duration::from_millis(if rest || film.is_none() { 40 } else { 6 })) {
            Ok(Tell::Play) => {
                if m.is(c"eof-reached") {
                    m.command(&[c"seek", c"0", c"absolute"])?;
                }
                m.set(c"pause", false);
            }
            Ok(Tell::Pause) => m.set(c"pause", true),
            Ok(Tell::Seek(to)) => m.set_number(c"time-pos", to.max(0.0)),
            Ok(Tell::Volume(v)) => m.set_number(c"volume", v.clamp(0.0, 1.0) * 100.0),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        loop {
            // SAFETY: never null, and good until the next call
            let e = unsafe { &*(m.lib.mpv_wait_event)(m.it, 0.0) };
            match e.id {
                EVENT_NONE => break,
                EVENT_FILE_LOADED => ready = true,
                EVENT_END_FILE if !e.data.is_null() => {
                    let end = unsafe { &*e.data.cast::<EndFile>() };
                    if end.reason == END_BY_ERROR {
                        m.said(end.error)?;
                    }
                }
                _ => {}
            }
        }
        if film.is_none() {
            film = m.whole(c"dwidth").zip(m.whole(c"dheight")).filter(|(w, h)| *w > 0 && *h > 0);
        }
        let ended = m.is(c"eof-reached");
        // a film is ready once its size is known too
        let has_film = m.is(c"current-tracks/video/selected");
        let (at, length) = (m.number(c"time-pos").unwrap_or(0.0), m.number(c"duration").unwrap_or(0.0));
        let paused = m.is(c"pause");
        shared.state(|s| {
            s.ready = ready && (film.is_some() || !has_film);
            s.picture = film;
            (s.at, s.length, s.ended) = (if ended { length } else { at }, length, ended);
            s.playing = s.ready && !paused && !ended;
        });
        let new = unsafe { (m.lib.mpv_render_context_update)(m.render) } & NEW_PICTURE != 0;
        let Some(size) = film.map(|f| shared.fit(f)).filter(|s| new || *s != drawn) else { continue };
        drawn = size;
        let (w, h) = (size.0 as usize, size.1 as usize);
        let mut row = w * 4;
        pixels.resize(row * h, 0);
        let mut size = [size.0 as c_int, size.1 as c_int];
        let mut params = [
            Param { kind: SW_SIZE, data: size.as_mut_ptr().cast() },
            Param { kind: SW_FORMAT, data: c"rgb0".as_ptr().cast_mut().cast() },
            Param { kind: SW_STRIDE, data: (&raw mut row).cast() },
            Param { kind: SW_POINTER, data: pixels.as_mut_ptr().cast() },
            Param { kind: 0, data: std::ptr::null_mut() },
        ];
        // SAFETY: `pixels` holds `h` rows of `row` bytes, as the parameters say
        if unsafe { (m.lib.mpv_render_context_render)(m.render, params.as_mut_ptr()) } >= 0 {
            shared.show(eframe::egui::ColorImage::new([w, h], pixels.chunks_exact(4).map(|p| eframe::egui::Color32::from_rgb(p[0], p[1], p[2])).collect()));
        }
    }
}
