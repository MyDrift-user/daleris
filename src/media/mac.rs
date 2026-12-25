//! AVFoundation's player. It belongs to the program's first thread, the window's, but does its work on threads of its
//! own: here it's only asked how far it is, and for the picture that's due.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput};
use objc2_core_foundation::CFString;
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use super::{Shared, Tell};
use crate::i18n::tr;

pub struct System {
    it: Option<(Retained<AVPlayer>, Retained<AVPlayerItem>)>,
    /// where the film's pictures come from, and their size
    pictures: Option<(Retained<AVPlayerItemVideoOutput>, (u32, u32))>,
    /// until when to keep looking although nothing plays: what was asked for takes a moment to show
    look: Instant,
}

const MOMENT: Duration = Duration::from_secs(1);

fn key(k: &CFString) -> &NSString {
    // SAFETY: the two are the same thing by two names
    unsafe { &*std::ptr::from_ref(k).cast() }
}

impl System {
    pub fn open(path: &Path, volume: f64, shared: Arc<Shared>) -> System {
        let full = std::path::absolute(path).ok().and_then(|p| p.to_str().map(NSString::from_str));
        let (Some(here), Some(name)) = (MainThreadMarker::new(), full) else {
            shared.fail(tr("The file is damaged, or can't be read"));
            return System { it: None, pictures: None, look: Instant::now() };
        };
        unsafe {
            let item = AVPlayerItem::playerItemWithURL(&NSURL::fileURLWithPath(&name), here);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), here);
            player.setVolume(volume.clamp(0.0, 1.0) as f32);
            player.play();
            System { it: Some((player, item)), pictures: None, look: Instant::now() + MOMENT }
        }
    }

    pub fn tell(&mut self, t: Tell) {
        self.look = Instant::now() + MOMENT;
        let Some((player, item)) = &self.it else { return };
        unsafe {
            // to the very place, not the nearest whole picture
            let seek = |to: CMTime| player.seekToTime_toleranceBefore_toleranceAfter(to, kCMTimeZero, kCMTimeZero);
            match t {
                Tell::Play => {
                    if ended(player, item) {
                        seek(kCMTimeZero);
                    }
                    player.play();
                }
                Tell::Pause => player.pause(),
                Tell::Seek(to) => seek(CMTime::with_seconds(to.max(0.0), 600)),
                Tell::Volume(v) => player.setVolume(v.clamp(0.0, 1.0) as f32),
            }
        }
    }

    pub fn tick(&mut self, shared: &Shared) {
        let Some((player, item)) = &self.it else { return };
        unsafe {
            match item.status() {
                AVPlayerItemStatus::Failed => {
                    shared.fail(item.error().map_or_else(|| tr("The file is damaged, or can't be read").to_string(), |e| e.localizedDescription().to_string()));
                    self.it = None;
                    return;
                }
                AVPlayerItemStatus::ReadyToPlay => {}
                _ => return shared.ctx.request_repaint_after(Duration::from_millis(30)),
            }
            let size = item.presentationSize();
            let film = (size.width >= 1.0 && size.height >= 1.0).then_some((size.width as u32, size.height as u32));
            let (at, length) = (player.currentTime().seconds(), item.duration().seconds());
            shared.state(|s| {
                (s.ready, s.picture) = (true, film);
                s.at = if at.is_finite() { at } else { 0.0 };
                s.length = if length.is_finite() { length } else { 0.0 };
                s.ended = ended(player, item);
                s.playing = player.rate() != 0.0;
            });
            // the next picture, or how far the music is
            let moving = player.rate() != 0.0;
            let Some(want) = film.map(|f| shared.fit(f)) else {
                if moving {
                    shared.ctx.request_repaint_after(Duration::from_millis(100));
                }
                return;
            };
            if self.pictures.as_ref().is_none_or(|(_, s)| *s != want) {
                if let Some((old, _)) = self.pictures.take() {
                    item.removeOutput(&old);
                }
                let number = |n: u32| NSNumber::new_u32(n);
                let (format, w, h) = (number(kCVPixelFormatType_32BGRA), number(want.0), number(want.1));
                let values: [&AnyObject; 3] = [&format, &w, &h];
                let how = NSDictionary::from_slices(&[key(kCVPixelBufferPixelFormatTypeKey), key(kCVPixelBufferWidthKey), key(kCVPixelBufferHeightKey)], &values);
                let out = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&how));
                item.addOutput(&out);
                self.pictures = Some((out, want));
                self.look = Instant::now() + MOMENT;
            }
            if moving || Instant::now() < self.look {
                shared.ctx.request_repaint_after(Duration::from_millis(8));
            }
            let Some((out, _)) = &self.pictures else { return };
            let now = item.currentTime();
            if !out.hasNewPixelBufferForItemTime(now) {
                return;
            }
            let Some(p) = out.copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut()) else { return };
            if CVPixelBufferLockBaseAddress(&p, CVPixelBufferLockFlags::ReadOnly) != 0 {
                return;
            }
            let (w, h, row, start) = (CVPixelBufferGetWidth(&p), CVPixelBufferGetHeight(&p), CVPixelBufferGetBytesPerRow(&p), CVPixelBufferGetBaseAddress(&p));
            if !start.is_null() && row >= w * 4 && w > 0 {
                // SAFETY: locked until below, `row` bytes for each of its lines
                shared.show(super::from_bgra(std::slice::from_raw_parts(start.cast(), row * h), row, w, h));
            }
            CVPixelBufferUnlockBaseAddress(&p, CVPixelBufferLockFlags::ReadOnly);
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        if let Some((player, _)) = &self.it {
            unsafe { player.pause() };
        }
    }
}

fn ended(player: &AVPlayer, item: &AVPlayerItem) -> bool {
    let (at, length) = unsafe { (player.currentTime().seconds(), item.duration().seconds()) };
    unsafe { player.rate() == 0.0 && length > 0.0 && at >= length - 0.05 }
}
