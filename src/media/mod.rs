//! Films and music, played by what the system has for it: Media Foundation on Windows, AVFoundation on macOS and mpv's
//! library on Linux, where it's installed. The sound goes straight to the speakers; of a film each picture comes here,
//! at the size it's shown, for the window to draw like any other.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui;

#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod system;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "mpv.rs"]
mod system;

/// Files the player is for, by their ending. What a system can't play after all, it says.
pub fn is_playable(ext: &str) -> bool {
    use crate::util::{Kind, kind_of};
    matches!(kind_of(ext, false), Kind::Video | Kind::Audio) && !matches!(ext, "mid" | "midi" | "m3u" | "m3u8" | "pls" | "srt" | "sub" | "vtt")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// it's known what there is to play
    pub ready: bool,
    pub playing: bool,
    pub ended: bool,
    /// in seconds
    pub at: f64,
    pub length: f64,
    /// a film's own size in pixels; none for music
    pub picture: Option<(u32, u32)>,
    /// why it doesn't play
    pub trouble: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Tell {
    Play,
    Pause,
    /// to a place, in seconds
    Seek(f64),
    /// from 0 to 1
    Volume(f64),
}

struct Shared {
    state: Mutex<State>,
    /// the newest picture the window hasn't taken yet
    frame: Mutex<Option<egui::ColorImage>>,
    /// the pixels there are to show it in
    room: Mutex<(u32, u32)>,
    ctx: egui::Context,
    opened: std::time::Instant,
}

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Changes the state, and has the window drawn if that shows.
    fn state(&self, f: impl FnOnce(&mut State)) {
        let mut s = hold(&self.state);
        let was = s.clone();
        f(&mut s);
        if s.ready && !was.ready {
            log::debug!("ready to play after {:?}", self.opened.elapsed());
        }
        // how far it is shows ten times a second; a film's pictures ask for themselves
        if *s != (State { at: s.at, ..was.clone() }) || (s.at * 10.0) as i64 != (was.at * 10.0) as i64 {
            self.ctx.request_repaint();
        }
    }

    fn fail(&self, why: impl Into<String>) {
        let why = why.into();
        log::info!("can't play it: {why}");
        self.state(|s| (s.trouble, s.playing) = (Some(why), false));
    }

    fn show(&self, image: egui::ColorImage) {
        *hold(&self.frame) = Some(image);
        self.ctx.request_repaint();
    }

    /// The size to draw a picture of this size at: no larger than there's room for, nor than it is.
    fn fit(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let (rw, rh) = *hold(&self.room);
        let by = (f64::from(rw) / f64::from(w.max(1))).min(f64::from(rh) / f64::from(h.max(1))).min(1.0);
        let to = |n: u32| ((f64::from(n) * by).round() as u32).max(2);
        (to(w), to(h))
    }
}

/// Pixels as most systems give them, blue first, with whatever stands at the end of a row.
#[cfg_attr(all(unix, not(target_os = "macos")), allow(dead_code))]
fn from_bgra(bytes: &[u8], row: usize, w: usize, h: usize) -> egui::ColorImage {
    let mut out = Vec::with_capacity(w * h);
    for line in bytes.chunks(row).take(h) {
        out.extend(line[..w * 4].chunks_exact(4).map(|p| egui::Color32::from_rgb(p[2], p[1], p[0])));
    }
    egui::ColorImage::new([w, h], out)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub use system::finish;

pub struct Player {
    shared: Arc<Shared>,
    system: system::System,
}

impl Player {
    /// Opens a file and starts to play it.
    pub fn open(path: &Path, volume: f64, room: (u32, u32), ctx: egui::Context) -> Player {
        let shared = Arc::new(Shared { state: Mutex::default(), frame: Mutex::default(), room: Mutex::new(room), ctx, opened: std::time::Instant::now() });
        Player { system: system::System::open(path, volume, shared.clone()), shared }
    }

    pub fn tell(&mut self, t: Tell) {
        if let Tell::Seek(to) = t {
            // where it's going to be, so that the handle doesn't jump back until it's there
            hold(&self.shared.state).at = to;
        }
        self.system.tell(t);
    }

    /// Once a frame.
    pub fn state(&mut self, room: (u32, u32)) -> State {
        *hold(&self.shared.room) = room;
        self.system.tick(&self.shared);
        hold(&self.shared.state).clone()
    }

    pub fn frame(&self) -> Option<egui::ColorImage> {
        hold(&self.shared.frame).take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_without_being_blown_up() {
        let s = |room| Shared { state: Mutex::default(), frame: Mutex::default(), room: Mutex::new(room), ctx: egui::Context::default(), opened: std::time::Instant::now() };
        assert_eq!(s((100, 100)).fit((1920, 1080)), (100, 56));
        assert_eq!(s((4000, 4000)).fit((320, 180)), (320, 180));
        assert_eq!(s((0, 0)).fit((0, 0)), (2, 2));
        let i = from_bgra(&[1, 2, 3, 0, 9, 9, 4, 5, 6, 0, 9, 9], 6, 1, 2);
        assert_eq!((i.size, i.pixels[1]), ([1, 2], egui::Color32::from_rgb(6, 5, 4)));
        assert!(is_playable("mp4") && is_playable("mp3") && !is_playable("txt") && !is_playable("srt"));
    }

    /// Not on macOS, whose player only works on the program's first thread, where no test runs.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn plays_a_film() {
        use std::time::{Duration, Instant};
        let p = std::env::temp_dir().join(format!("daleris #100% clip {}.mp4", std::process::id()));
        std::fs::write(&p, include_bytes!("../testdata/clip.mp4")).unwrap();
        let mut player = Player::open(&p, 0.0, (160, 160), egui::Context::default());
        let mut until = |what: &str, ok: &dyn Fn(&State, &Option<egui::ColorImage>) -> bool| {
            let begun = Instant::now();
            loop {
                let (s, f) = (player.state((160, 160)), player.frame());
                if ok(&s, &f) {
                    return Some((s, f));
                }
                // Linux without mpv's library, and a Windows without Media Foundation, as the N editions are
                if s.trouble.is_some() && what == "ready" {
                    eprintln!("not tested: {:?}", s.trouble);
                    return None;
                }
                // Windows loading its player for the first time can take longer than anything after it
                let patience = Duration::from_secs(if what == "ready" { 120 } else { 20 });
                assert!(s.trouble.is_none() && begun.elapsed() < patience, "{what}: {s:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let Some((s, _)) = until("ready", &|s, _| s.ready) else { return };
        assert!((s.length - 3.0).abs() < 0.2 && s.picture == Some((320, 180)), "{s:?}");
        let (_, f) = until("a picture", &|_, f| f.is_some()).unwrap();
        let f = f.unwrap();
        assert_eq!(f.size, [160, 90]);
        let colours: std::collections::HashSet<[u8; 4]> = f.pixels.iter().map(|c| c.to_array().map(|v| v / 64)).collect();
        assert!(colours.len() > 5, "the test picture has bars of many colours, not {}", colours.len());
        until("going on", &|s, _| s.playing && s.at > 0.2);
        player.tell(Tell::Pause);
        let mut until = |ok: &dyn Fn(&State) -> bool| {
            let begun = Instant::now();
            while !ok(&player.state((160, 160))) {
                assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", player.state((160, 160)));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&|s| !s.playing);
        player.tell(Tell::Seek(2.6));
        player.tell(Tell::Play);
        let mut until = |ok: &dyn Fn(&State) -> bool| {
            let begun = Instant::now();
            while !ok(&player.state((160, 160))) {
                assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", player.state((160, 160)));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&|s| s.ended && !s.playing && s.at > 2.4);
        // from the start again
        player.tell(Tell::Play);
        let begun = Instant::now();
        while !(player.state((160, 160)).playing && player.state((160, 160)).at < 2.0) {
            assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", player.state((160, 160)));
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(player);
        #[cfg(target_os = "linux")]
        {
            finish();
            assert!(system::none_left(), "it's gone once it was waited for");
        }
        let _ = std::fs::remove_file(p);
    }
}
