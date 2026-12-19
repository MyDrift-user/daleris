//! Folder sizes: the total of everything inside a folder, counted in the background.
//! Requests are served newest first (the folders on screen), progress is reported
//! while a big folder is still being counted, and results are remembered for a while.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::fsx::{for_each_raw, is_network_path, A_DIR, A_REPARSE};

/// How long a counted size is trusted before it is counted again.
const FRESH_FOR: Duration = Duration::from_secs(120);
/// How many sizes are kept before the stale ones are let go.
const KEEP: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub enum DirSize {
    /// waiting to be counted
    Queued,
    /// still counting: what has been found so far
    Counting(u64),
    Done(u64),
}

/// How long after the list last asked a size is still wanted: a folder scrolled away, or left, isn't counted on.
const WANTED_FOR: Duration = Duration::from_secs(10);

struct Slot {
    size: DirSize,
    at: Instant,
    /// when the list last asked for it
    asked: Instant,
    /// which request this is: a count that was forgotten and asked for again doesn't write over the new one
    turn: u64,
}

impl Slot {
    fn new(turn: u64) -> Slot {
        let now = Instant::now();
        Slot { size: DirSize::Queued, at: now, asked: now, turn }
    }

    fn wanted(&self) -> bool {
        self.asked.elapsed() < WANTED_FOR
    }
}

struct Inner {
    cache: Mutex<HashMap<String, Slot>>,
    queue: Mutex<Vec<PathBuf>>,
    wake: Condvar,
    /// network folders have a worker of their own, so that a dead server can't hold up the others
    net_queue: Mutex<Vec<PathBuf>>,
    net_wake: Condvar,
    /// set when any size changed, so the list can re-sort
    changed: AtomicBool,
    /// the last `Slot::turn` given out
    turns: AtomicU64,
    ctx: eframe::egui::Context,
}

#[derive(Clone)]
pub struct DirSizer {
    inner: Arc<Inner>,
}

fn key(p: &Path) -> String {
    let s = p.to_string_lossy().trim_end_matches(std::path::MAIN_SEPARATOR).to_string();
    if cfg!(any(windows, target_os = "macos")) {
        s.to_lowercase()
    } else {
        s
    }
}

impl DirSizer {
    pub fn new(ctx: eframe::egui::Context) -> DirSizer {
        let inner = Arc::new(Inner::new(ctx));
        for i in 0..4 {
            let inner = inner.clone();
            crate::bg::spawn(&format!("dirsize{i}"), move || worker(&inner, i == 3));
        }
        DirSizer { inner }
    }

    /// The size of `dir` if known (or being counted); asks for it to be counted otherwise.
    pub fn get(&self, dir: &Path) -> DirSize {
        let k = key(dir);
        {
            let mut cache = self.inner.cache.lock().unwrap();
            if let Some(s) = cache.get_mut(&k) {
                let stale = matches!(s.size, DirSize::Done(_)) && s.at.elapsed() > FRESH_FOR;
                if !stale {
                    s.asked = Instant::now();
                    return s.size;
                }
            }
            // every folder ever shown would stay otherwise: what would be counted again anyway goes
            if cache.len() >= KEEP {
                cache.retain(|_, s| !(matches!(s.size, DirSize::Done(_)) && s.at.elapsed() > FRESH_FOR));
            }
            cache.insert(k, Slot::new(self.inner.turns.fetch_add(1, Ordering::Relaxed) + 1));
        }
        if is_network_path(dir) {
            self.inner.net_queue.lock().unwrap().push(dir.to_path_buf());
            self.inner.net_wake.notify_one();
        } else {
            self.inner.queue.lock().unwrap().push(dir.to_path_buf());
            self.inner.wake.notify_one();
        }
        DirSize::Queued
    }

    /// The finished size, without asking for a count (for sorting and totals).
    pub fn known(&self, dir: &Path) -> Option<u64> {
        match self.inner.cache.lock().unwrap().get(&key(dir))?.size {
            DirSize::Done(b) => Some(b),
            _ => None,
        }
    }

    /// Forget sizes at or inside `dir` (after a refresh or a file operation).
    pub fn invalidate_under(&self, dir: &Path) {
        let k = key(dir);
        let sep = std::path::MAIN_SEPARATOR;
        // a count under way goes too: it stops, and the next look counts again from what's there now
        self.inner.cache.lock().unwrap().retain(|p, _| !(*p == k || p.starts_with(&format!("{k}{sep}")) || k.starts_with(&format!("{p}{sep}"))));
    }

    /// Forget everything, counts under way too.
    pub fn clear(&self) {
        self.inner.cache.lock().unwrap().clear();
    }

    /// Remember that something changed (to be picked up later).
    pub fn mark_changed(&self) {
        self.inner.changed.store(true, Ordering::Release);
    }

    /// True once after any size changed.
    pub fn take_changed(&self) -> bool {
        self.inner.changed.swap(false, Ordering::AcqRel)
    }
}

fn worker(inner: &Inner, net: bool) {
    // low disk priority: whatever else reads the disk goes first
    crate::fsx::background_io();
    // a server gets one folder listing at a time, at most 20 a second, as the search crawler does
    let pace = net.then_some(crate::search::Lanes::NETWORK.pace).flatten();
    let (queue, wake) = if net { (&inner.net_queue, &inner.net_wake) } else { (&inner.queue, &inner.wake) };
    loop {
        let dir = {
            let mut q = queue.lock().unwrap();
            while q.is_empty() {
                q = wake.wait(q).unwrap();
            }
            q.pop().unwrap() // newest first: what is on screen now
        };
        count(inner, dir, pace);
    }
}

/// Counts one folder, unless that's no longer wanted. Stops as soon as nobody is asking for it any more, or it was
/// forgotten, and then stores nothing: a total from before a copy would be wrong.
fn count(inner: &Inner, dir: PathBuf, pace: Option<Duration>) {
    let k = key(&dir);
    let turn = {
        let mut cache = inner.cache.lock().unwrap();
        match cache.get_mut(&k) {
            Some(s) if matches!(s.size, DirSize::Queued) && s.wanted() => {
                s.size = DirSize::Counting(0);
                s.turn
            }
            // scrolled past before its turn came: asked again if it comes back
            Some(s) if matches!(s.size, DirSize::Queued) => {
                cache.remove(&k);
                return;
            }
            // another worker has it, or it was forgotten
            _ => return,
        }
    };
    // still this count's to write, and still wanted; gone from the cache otherwise, so it's asked for again
    let ours = |cache: &mut HashMap<String, Slot>| match cache.get(&k) {
        Some(s) if s.turn == turn && s.wanted() => true,
        Some(s) if s.turn == turn => {
            cache.remove(&k);
            false
        }
        _ => false,
    };
    let mut bytes = 0u64;
    let mut stack = vec![dir];
    let mut last = Instant::now();
    while let Some(d) = stack.pop() {
        let listed = Instant::now();
        for_each_raw(&d, |e| {
            if e.attrs & A_DIR != 0 {
                // never follow links/junctions: no loops, no double counting
                if e.attrs & A_REPARSE == 0 {
                    stack.push(d.join(e.os_name()));
                }
            } else {
                bytes += e.size;
            }
        });
        if let Some(pace) = pace {
            std::thread::sleep(pace.saturating_sub(listed.elapsed()));
        }
        if last.elapsed() > Duration::from_millis(250) {
            last = Instant::now();
            let mut cache = inner.cache.lock().unwrap();
            if !ours(&mut cache) {
                return;
            }
            if let Some(s) = cache.get_mut(&k) {
                s.size = DirSize::Counting(bytes);
            }
            drop(cache);
            inner.ctx.request_repaint();
        }
    }
    {
        let mut cache = inner.cache.lock().unwrap();
        if cache.get(&k).is_none_or(|s| s.turn != turn) {
            return;
        }
        if let Some(s) = cache.get_mut(&k) {
            s.size = DirSize::Done(bytes);
            s.at = Instant::now();
        }
    }
    inner.changed.store(true, Ordering::Release);
    inner.ctx.request_repaint();
}

impl Inner {
    fn new(ctx: eframe::egui::Context) -> Inner {
        Inner {
            cache: Mutex::new(HashMap::new()),
            queue: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            net_queue: Mutex::new(Vec::new()),
            net_wake: Condvar::new(),
            changed: AtomicBool::new(false),
            turns: AtomicU64::new(0),
            ctx,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("daleris-dirsize-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a"), "12345").unwrap();
        std::fs::write(d.join("sub/b"), "123").unwrap();
        d
    }

    #[test]
    fn counts_what_is_wanted_and_stores_nothing_for_what_is_not() {
        let d = folder("wanted");
        let inner = Inner::new(eframe::egui::Context::default());
        let k = key(&d);
        inner.cache.lock().unwrap().insert(k.clone(), Slot::new(1));
        count(&inner, d.clone(), None);
        assert!(matches!(inner.cache.lock().unwrap().get(&k).map(|s| s.size), Some(DirSize::Done(8))));
        // asked for long ago and not since: dropped without a count, so a look later asks again
        let mut old = Slot::new(2);
        old.asked = Instant::now() - WANTED_FOR - Duration::from_secs(1);
        inner.cache.lock().unwrap().insert(k.clone(), old);
        count(&inner, d.clone(), None);
        assert!(inner.cache.lock().unwrap().get(&k).is_none());
        // one another worker is counting is left to it
        inner.cache.lock().unwrap().insert(k.clone(), Slot { size: DirSize::Counting(0), ..Slot::new(4) });
        count(&inner, d.clone(), None);
        assert!(matches!(inner.cache.lock().unwrap().get(&k).map(|s| s.size), Some(DirSize::Counting(0))));
        let _ = std::fs::remove_dir_all(d);
    }
}
