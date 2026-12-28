//! Search: a parallel crawler builds a compact in-memory index (names in one arena,
//! parent links instead of full paths) and queries scan it on all cores. The first
//! search of a folder streams matches while crawling; every later keystroke re-queries
//! the finished index in milliseconds. A search for what's written inside files (see `inside`) opens those the index
//! leaves in question, a few at a time, and forgets what it read.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::fsx::{for_each_raw, A_DIR, A_HIDDEN, A_REPARSE, A_SYSTEM};
use crate::i18n::{tr, tx};
use crate::inside::{self, Find, Found, Want};
use crate::listing::{folder_key, parse_size};
use crate::util::*;

pub const NO_PARENT: u32 = u32::MAX;

#[derive(Clone, Copy)]
pub struct Item {
    pub name_off: u32,
    pub lower_off: u32,
    pub name_len: u16,
    pub lower_len: u16,
    pub parent: u32,
    pub attrs: u32,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Default)]
pub struct Data {
    pub names: String,
    pub lower: String,
    pub items: Vec<Item>,
    /// the few names that aren't valid Unicode, as the disk has them: `names` holds them with stand-ins
    pub raw: std::collections::HashMap<u32, std::ffi::OsString>,
    /// what was deleted or moved away since it was read, without what's in it
    gone: HashSet<u32>,
}

impl Data {
    pub fn name(&self, i: u32) -> &str {
        let it = &self.items[i as usize];
        &self.names[it.name_off as usize..it.name_off as usize + it.name_len as usize]
    }
    fn lower(&self, it: &Item) -> &[u8] {
        &self.lower.as_bytes()[it.lower_off as usize..it.lower_off as usize + it.lower_len as usize]
    }
    /// The name in lower case, as it's sorted by.
    pub fn lower_name(&self, i: u32) -> &str {
        let it = &self.items[i as usize];
        &self.lower[it.lower_off as usize..it.lower_off as usize + it.lower_len as usize]
    }

    /// Is it, or a folder it's in, gone from the disk?
    fn is_gone(&self, i: u32) -> bool {
        let mut cur = i;
        while cur != NO_PARENT {
            if self.gone.contains(&cur) {
                return true;
            }
            cur = self.items[cur as usize].parent;
        }
        false
    }

    fn rename(&mut self, i: u32, name: &std::ffi::OsStr) {
        let it = self.items[i as usize];
        self.push(&name.to_string_lossy(), it.parent, it.attrs, it.size, it.mtime);
        self.items.swap_remove(i as usize);
        match name.to_str() {
            Some(_) => self.raw.remove(&i),
            None => self.raw.insert(i, name.into()),
        };
    }

    /// Is it somewhere inside a folder whose name starts with a dot? The roots of a search don't count: if that's
    /// where the search was started, that's where the person wants to look.
    pub fn under_dot_folder(&self, i: u32) -> bool {
        let mut cur = self.items[i as usize].parent;
        while cur != NO_PARENT {
            let it = &self.items[cur as usize];
            if it.parent != NO_PARENT && self.lower(it).first() == Some(&b'.') {
                return true;
            }
            cur = it.parent;
        }
        false
    }

    /// Which of the search's roots it's below.
    fn root_of(&self, i: u32) -> u32 {
        let mut cur = i;
        while self.items[cur as usize].parent != NO_PARENT {
            cur = self.items[cur as usize].parent;
        }
        cur
    }

    pub fn full_path(&self, i: u32) -> PathBuf {
        let mut chain = Vec::with_capacity(16);
        let mut cur = i;
        while cur != NO_PARENT {
            chain.push(cur);
            cur = self.items[cur as usize].parent;
        }
        let mut p = PathBuf::new();
        for &c in chain.iter().rev() {
            match self.raw.get(&c) {
                Some(os) => p.push(os),
                None => p.push(self.name(c)),
            }
        }
        p
    }
    fn push(&mut self, name: &str, parent: u32, attrs: u32, size: u64, mtime: u64) -> u32 {
        let name_off = self.names.len() as u32;
        self.names.push_str(name);
        let lower_off = self.lower.len() as u32;
        let before = self.lower.len();
        for c in name.chars() {
            if c.is_ascii() {
                self.lower.push(c.to_ascii_lowercase());
            } else {
                self.lower.extend(c.to_lowercase());
            }
        }
        let idx = self.items.len() as u32;
        self.items.push(Item {
            name_off,
            lower_off,
            name_len: name.len().min(u16::MAX as usize) as u16,
            lower_len: (self.lower.len() - before).min(u16::MAX as usize) as u16,
            parent,
            attrs,
            size,
            mtime,
        });
        idx
    }
}

pub struct Index {
    pub roots: Vec<PathBuf>,
    /// how hard each of them may be read
    lanes: Vec<Lanes>,
    /// what this index leaves out
    pub skip: Skip,
    pub data: RwLock<Data>,
    pub len: AtomicUsize,
    pub done: AtomicBool,
    pub cancel: AtomicBool,
    /// something was made, deleted, moved or renamed here since: the next search reads anew
    pub stale: AtomicBool,
    pub started: Instant,
    pub took: Mutex<Option<Duration>>,
    pub dirs: AtomicUsize,
}

/// How hard a crawl may read one root: hammering a hard disk, a USB stick or a file server with parallel listings
/// wears it, slows everything else on it, and on a server looks like ransomware scouting the network.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lanes {
    pub threads: usize,
    /// the least time between two folder listings, or two files looked into, for servers
    pub pace: Option<Duration>,
}

impl Lanes {
    /// A file server: one folder at a time, at most 20 a second.
    pub const NETWORK: Lanes = Lanes { threads: 1, pace: Some(Duration::from_millis(50)) };
    /// A USB stick or a hard disk, where reading in parallel only makes the head jump around.
    pub const ONE: Lanes = Lanes { threads: 1, pace: None };

    /// A fixed drive: one thread if it's a hard disk, a few if it's an SSD (or nobody could tell).
    pub fn local(seek_penalty: Option<bool>) -> Lanes {
        if seek_penalty == Some(true) {
            return Lanes::ONE;
        }
        Lanes { threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 4), pace: None }
    }
}

impl Index {
    /// Crawls `roots`, each read as its `lanes` allow (one each, in the same order).
    pub fn build(roots: Vec<PathBuf>, lanes: Vec<Lanes>, skip: Skip, ctx: eframe::egui::Context) -> Arc<Index> {
        let idx = Arc::new(Index {
            roots: roots.clone(),
            lanes: lanes.clone(),
            skip,
            data: RwLock::new(Data::default()),
            len: AtomicUsize::new(0),
            done: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            stale: AtomicBool::new(false),
            started: Instant::now(),
            took: Mutex::new(None),
            dirs: AtomicUsize::new(0),
        });
        // each root has a queue and threads of its own, so a slow disk or server never gets more than it allows
        let mut pools = Vec::new();
        {
            let mut d = idx.data.write().unwrap();
            for (r, l) in roots.iter().zip(lanes.iter().chain(std::iter::repeat(&Lanes::ONE))) {
                let mut name = r.to_string_lossy().to_string();
                // elsewhere both are part of a name
                if cfg!(windows) {
                    name.truncate(name.trim_end_matches('\\').len());
                    if name.ends_with(':') {
                        name.push('\\');
                    }
                }
                let i = d.push(&name, NO_PARENT, A_DIR, 0, 0);
                if r.to_str().is_none() {
                    d.raw.insert(i, r.clone().into_os_string());
                }
                // started somewhere search never finds anything: nothing to crawl
                if !idx.skip.skips_start(r) {
                    pools.push((vec![(i, r.clone())], *l));
                }
            }
            idx.len.store(d.items.len(), Ordering::Release);
        }
        let threads: usize = pools.iter().map(|(_, l)| l.threads.max(1)).sum();
        if threads == 0 {
            *idx.took.lock().unwrap() = Some(Duration::ZERO);
            idx.done.store(true, Ordering::Release);
            return idx;
        }
        let finished = Arc::new(AtomicUsize::new(0));
        let mut n = 0;
        for (queue, lanes) in pools {
            let shared = Arc::new((Mutex::new((queue, 0usize)), Condvar::new()));
            for _ in 0..lanes.threads.max(1) {
                let (idx2, shared, finished2, ctx2) = (idx.clone(), shared.clone(), finished.clone(), ctx.clone());
                // the last thread to stop says the index is done
                let finish = move |idx: &Index, finished: &AtomicUsize, ctx: &eframe::egui::Context| {
                    if finished.fetch_add(1, Ordering::AcqRel) + 1 == threads {
                        *idx.took.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(idx.started.elapsed());
                        idx.done.store(true, Ordering::Release);
                        ctx.request_repaint();
                    }
                };
                let started = std::thread::Builder::new().name(format!("crawl{n}")).spawn(move || {
                    // low disk priority: whatever else reads the disk goes first
                    crate::fsx::background_io();
                    crawl_worker(&idx2, &shared, lanes.pace);
                    finish(&idx2, &finished2, &ctx2);
                });
                // a thread the system wouldn't give still counts as stopped, or the index is never done
                if started.is_err() {
                    finish(&idx, &finished, &ctx);
                }
                n += 1;
            }
        }
        idx
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
    pub fn count(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    /// How long ago it was read to the end.
    pub fn age(&self) -> Duration {
        self.started.elapsed().saturating_sub(self.took.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or_default())
    }

    /// Is it good for a search? One that `goes_on` stays with what it began with. One that starts in an empty box reads
    /// anew what may have changed, the sooner the less time that takes.
    pub fn serves(&self, goes_on: bool) -> bool {
        let longest = if self.skip.shallow { SHALLOW_LASTS } else { INDEX_LASTS };
        let took = self.took.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or_default();
        !self.is_done() || (self.age() < longest && (goes_on || (!self.stale.load(Ordering::Relaxed) && self.age() < took * 10)))
    }

    /// Something was deleted, moved, made or put back at `touched`, and renamed as `renamed` says, in that order. Asks
    /// the disk what's gone, as some may have been left where it was. Gives back where things were and where they are
    /// now, None for those that are gone. Takes its time: not for the window's thread.
    pub fn follow(&self, touched: &[PathBuf], renamed: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, Option<PathBuf>)> {
        let is_gone = |p: &Path| if crate::fsx::is_remote(p) { crate::fsx::stat(p).is_none() } else { matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound) };
        let read = || self.data.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        // several steps can lead to a name, as when two change places
        let mut from: HashMap<&Path, &Path> = HashMap::new();
        for (was, is) in renamed {
            let first = from.remove(was.as_path()).unwrap_or(was);
            from.insert(is, first);
        }
        let before: Vec<(u32, PathBuf)> = { let d = read(); d.gone.iter().map(|&i| (i, d.full_path(i))).collect() };
        let back: Vec<u32> = before.iter().filter(|(_, p)| !from.contains_key(p.as_path()) && !is_gone(p)).map(|(i, _)| *i).collect();
        let mut to: HashMap<String, Option<&Path>> = touched.iter().filter(|p| is_gone(p)).map(|p| (folder_key(p), None)).collect();
        to.extend(from.into_iter().map(|(is, was)| (folder_key(was), Some(is))));
        let names: HashSet<String> = touched.iter().chain(renamed.iter().map(|r| &r.0)).filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
        let hits: Vec<(u32, PathBuf, Option<&Path>)> = {
            let d = read();
            let named = (0..d.items.len() as u32).filter(|&i| names.contains(d.name(i)) && !d.gone.contains(&i));
            named.filter_map(|i| { let p = d.full_path(i); to.get(&folder_key(&p)).map(|to| (i, p, *to)) }).collect()
        };
        let mut d = self.data.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        back.iter().for_each(|i| _ = d.gone.remove(i));
        for (i, was, is) in &hits {
            match is.and_then(Path::file_name) {
                Some(name) => {
                    // one that's gone had that name: it takes the old one, or it would seem to be back
                    if let Some((other, _)) = before.iter().find(|(o, p)| d.gone.contains(o) && Some(p.as_path()) == *is) {
                        d.rename(*other, was.file_name().unwrap_or_default());
                    }
                    d.rename(*i, name);
                }
                None => _ = d.gone.insert(*i),
            }
        }
        hits.into_iter().map(|(i, was, is)| (was, is.map(|_| d.full_path(i)))).collect()
    }
}

/// How long an index is of use: once read, and of one folder, which is listed again in no time.
pub const INDEX_LASTS: Duration = Duration::from_secs(600);
const SHALLOW_LASTS: Duration = Duration::from_secs(10);

type Shared = Arc<(Mutex<(Vec<(u32, PathBuf)>, usize)>, Condvar)>;

fn crawl_worker(idx: &Index, shared: &Shared, pace: Option<Duration>) {
    struct Raw {
        name: String,
        /// the name as the disk has it, when `name` can't say it exactly
        os: Option<std::ffi::OsString>,
        attrs: u32,
        size: u64,
        mtime: u64,
    }
    let mut local: Vec<Raw> = Vec::with_capacity(256);
    loop {
        let job = {
            let (lock, cv) = &**shared;
            let mut g = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if idx.cancel.load(Ordering::Relaxed) {
                    g.0.clear();
                }
                if let Some(j) = g.0.pop() {
                    g.1 += 1;
                    break Some(j);
                }
                if g.1 == 0 {
                    cv.notify_all();
                    break None;
                }
                g = cv.wait(g).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let Some((dir_idx, path)) = job else { return };
        local.clear();
        let listed = Instant::now();
        // a folder whose listing panics is left out; the folder is still marked done below, or the other threads
        // would wait for it forever
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            if path.file_name().is_some_and(|n| n == "daleris-panic-here") {
                panic!("a test of a listing that panics"); // i18n-ignore: a test's own panic
            }
            for_each_raw(&path, |d| {
                local.push(Raw { name: d.name.into_owned(), os: d.raw, attrs: d.attrs, size: d.size, mtime: d.mtime });
            });
            // what search never finds stays out of the index, and a folder it skips isn't crawled. Nor are Daleris's own
            // notes on shares for anybody to find
            local.retain(|r| !idx.skip.skips(&path, &r.name, r.attrs) && !crate::marks::is_mark(&r.name));
        }));
        if read.is_err() {
            local.clear();
        }
        if let Some(pace) = pace {
            std::thread::sleep(pace.saturating_sub(listed.elapsed()));
        }
        idx.dirs.fetch_add(1, Ordering::Relaxed);
        let mut subdirs = Vec::new();
        if !local.is_empty() {
            let mut d = idx.data.write().unwrap();
            for r in &local {
                let i = d.push(&r.name, dir_idx, r.attrs, r.size, r.mtime);
                if let Some(os) = &r.os {
                    d.raw.insert(i, os.clone());
                }
                // don't follow junctions/symlinks (loops, duplicate trees)
                if r.attrs & A_DIR != 0 && r.attrs & A_REPARSE == 0 && !idx.skip.shallow {
                    subdirs.push((i, path.join(r.os.as_deref().unwrap_or(std::ffi::OsStr::new(&r.name)))));
                }
            }
            idx.len.store(d.items.len(), Ordering::Release);
        }
        let (lock, cv) = &**shared;
        let mut g = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.0.extend(subdirs);
        g.1 -= 1;
        cv.notify_all();
    }
}

// ---------------------------------------------------------------- what search never finds

/// The ready-made groups in Settings: settings file key, name (marked with `tx`, shown with `tr`), folder names, file
/// types.
pub const SKIP_GROUPS: [(&str, &str, &[&str], &[&str]); 6] = [
    ("search_skip_appdata", tx("App data"), &["AppData"], &[]),
    (
        "search_skip_windows",
        tx("Windows and installed programs"),
        &["Windows", "Program Files", "Program Files (x86)", "ProgramData", "$Recycle.Bin", "System Volume Information", "$WinREAgent", "Recovery"], // i18n-ignore: folder names on disk
        &[],
    ),
    (
        "search_skip_dev",
        tx("Developer clutter"),
        &["node_modules", ".git", ".svn", "target", "__pycache__", ".cache", ".cargo", ".rustup", ".npm", ".gradle", ".venv", "venv"],
        &[],
    ),
    ("search_skip_cloud", tx("Cloud folders"), &["OneDrive", "Dropbox", "Google Drive", "iCloudDrive"], &[]), // i18n-ignore: folder names on disk
    ("search_skip_temp", tx("Temporary and log files"), &[], &[".tmp", ".temp", ".log", ".bak", ".dmp"]),
    ("search_skip_parts", tx("Program parts"), &[], &[".dll", ".sys", ".mui", ".cat", ".pdb", ".obj", ".lib"]),
];

/// What search never finds: the switches and lists in Settings, with what the administrator adds.
/// A folder it skips isn't crawled, so nothing inside it is found either.
#[derive(Default)]
pub struct Skip {
    /// full paths, as `path_key` writes them
    folders: Vec<String>,
    /// folder names in lower case
    names: Vec<String>,
    /// `.iso`, in lower case
    types: Vec<String>,
    patterns: Vec<regex::Regex>,
    hidden: bool,
    system: bool,
    /// what's in the folders below the one searched
    pub shallow: bool,
    /// all of it as text, to tell whether an index left out the same things
    pub key: String,
}

/// The items of a ready-made group, folder names first, then file types.
pub fn group_items(group: usize) -> Vec<&'static str> {
    let (_, _, names, types) = SKIP_GROUPS[group];
    names.iter().chain(types).copied().collect()
}

/// A group as the settings file keeps it: 1 when every item is left out, 0 when none is, otherwise the items that are.
pub fn group_value(group: usize, ticked: &[bool]) -> String {
    match ticked.iter().filter(|t| **t).count() {
        0 => "0".into(),
        n if n == ticked.len() => "1".into(),
        _ => group_items(group).into_iter().zip(ticked).filter(|(_, t)| **t).map(|(i, _)| i).collect::<Vec<_>>().join("|"),
    }
}

/// Reads what `group_value` writes, one tick per item of the group.
pub fn group_ticks(group: usize, value: &str) -> Vec<bool> {
    let items = group_items(group);
    match value.trim() {
        "1" => vec![true; items.len()],
        "0" | "" => vec![false; items.len()],
        v => {
            let chosen: Vec<&str> = v.split('|').map(str::trim).collect();
            items.iter().map(|i| chosen.iter().any(|c| c.eq_ignore_ascii_case(i))).collect()
        }
    }
}

impl Skip {
    /// `groups` hold a tick per item for each of `SKIP_GROUPS`. Patterns that aren't valid are left out.
    pub fn new(groups: &[Vec<bool>], hidden: bool, system: bool, folders: &[String], names: &[String], types: &[String], patterns: &[String]) -> Skip {
        // Linux and macOS have no system attribute: there it marks trees Daleris never crawls anyway
        let mut s = Skip { hidden, system: system && cfg!(windows), ..Default::default() };
        for ((_, _, group_names, group_types), ticks) in SKIP_GROUPS.iter().zip(groups) {
            let ticked = |i: usize| ticks.get(i).copied().unwrap_or(false);
            s.names.extend(group_names.iter().enumerate().filter(|(i, _)| ticked(*i)).map(|(_, n)| n.to_lowercase()));
            s.types.extend(group_types.iter().enumerate().filter(|(i, _)| ticked(group_names.len() + i)).map(|(_, t)| t.to_string()));
        }
        s.folders.extend(folders.iter().map(|f| path_key(&crate::policy::expand(f))).filter(|f| !f.is_empty()));
        s.names.extend(names.iter().map(|n| n.trim().to_lowercase()));
        s.types.extend(types.iter().filter_map(|t| file_type(t)));
        s.patterns.extend(patterns.iter().filter_map(|p| pattern(p).ok()));
        s.write_key();
        s
    }

    fn write_key(&mut self) {
        let patterns: Vec<&str> = self.patterns.iter().map(|p| p.as_str()).collect();
        self.key = format!("{:?} {:?} {:?} {patterns:?} {} {} {}", self.folders, self.names, self.types, self.hidden, self.system, self.shallow);
    }

    /// The same without the rules someone went past on purpose: a search started in a folder that's left out, or in one
    /// below it, looks there. The other rules go on counting. A search over several drives starts nowhere in particular.
    pub fn from(mut self, roots: &[PathBuf]) -> Skip {
        let [start] = roots else { return self };
        let key = path_key(&start.to_string_lossy());
        self.folders.retain(|f| !is_in(&key, f));
        self.names.retain(|n| !has_part(start, n));
        self.patterns.retain(|p| !start.ancestors().any(|a| p.is_match(&folder_text(a))));
        self.write_key();
        self
    }

    /// Is this item, in folder `dir`, never found?
    pub fn skips(&self, dir: &Path, name: &str, attrs: u32) -> bool {
        if (self.hidden && attrs & A_HIDDEN != 0) || (self.system && attrs & A_SYSTEM != 0) {
            return true;
        }
        if attrs & A_DIR != 0 {
            if self.names.contains(&name.to_lowercase()) || (!self.folders.is_empty() && self.folders.contains(&path_key(&dir.join(name).to_string_lossy()))) {
                return true;
            }
        } else if let Some(dot) = name.rfind('.') {
            if self.types.contains(&name[dot..].to_lowercase()) {
                return true;
            }
        }
        !self.patterns.is_empty() && self.pattern_matches(&dir.join(name), attrs & A_DIR != 0)
    }

    /// Is a search that starts in `dir` already inside something search never finds? Only the
    /// folders, names and patterns count: a search started inside a hidden folder still looks there.
    pub fn skips_start(&self, dir: &Path) -> bool {
        let key = path_key(&dir.to_string_lossy());
        self.folders.iter().any(|f| is_in(&key, f))
            || self.names.iter().any(|n| has_part(dir, n))
            || self.pattern_matches(dir, true)
    }

    /// A folder's path ends in a separator here, so `\\Payroll\\` covers the Payroll folder as well as what's in it.
    fn pattern_matches(&self, path: &Path, is_dir: bool) -> bool {
        let path = if is_dir { folder_text(path) } else { path.to_string_lossy().into_owned() };
        self.patterns.iter().any(|r| r.is_match(&path))
    }
}

/// A folder's path as the patterns see it, with a separator at its end.
fn folder_text(path: &Path) -> String {
    let mut path = path.to_string_lossy().into_owned();
    if !path.ends_with(std::path::MAIN_SEPARATOR) {
        path.push(std::path::MAIN_SEPARATOR);
    }
    path
}

/// Is `key` the folder `of` or one below it? Both as `path_key` writes them.
fn is_in(key: &str, of: &str) -> bool {
    key.strip_prefix(of).is_some_and(|rest| rest.is_empty() || rest.starts_with(std::path::MAIN_SEPARATOR))
}

/// Is `dir`, or a folder above it, called `name`, given in lower case?
fn has_part(dir: &Path, name: &str) -> bool {
    dir.components().any(|c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().to_lowercase() == name))
}

/// A folder as the folder rules compare it: lower case, without a separator at the end, and on Windows with `\` only.
fn path_key(p: &str) -> String {
    let p = if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() };
    p.trim_end_matches(std::path::MAIN_SEPARATOR).to_lowercase()
}

/// `.iso`, `iso` and `*.iso` all mean the type `.iso`. None if there's no type in it.
pub fn file_type(t: &str) -> Option<String> {
    let t = t.trim().trim_start_matches('*').trim_start_matches('.');
    (!t.is_empty() && !t.contains(['|', '/', '\\', '*'])).then(|| format!(".{}", t.to_lowercase()))
}

/// A pattern as search uses it, matched against the whole path without regard to case, or why it can't be used.
pub fn pattern(p: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(p).case_insensitive(true).size_limit(1 << 22).build().map_err(|e| short_error(&e))
}

/// The line of a regex error that says what's wrong.
fn short_error(e: &regex::Error) -> String {
    let msg = e.to_string();
    msg.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or(tr("invalid pattern")).trim().trim_start_matches("error: ").to_string()
}

// ---------------------------------------------------------------- query language

#[derive(Clone, Debug)]
enum Term {
    /// something in the text of a file, or as well in its name when there's a `name` to match
    Text { find: Find, neg: bool, name: Option<Box<Term>> },
    Sub(Vec<u8>, bool),
    Glob(Vec<u8>, bool),
    Exact(Vec<u8>),
    Ext(Vec<String>),
    Kind(Kind),
    SizeMin(u64),
    SizeMax(u64),
    After(u64),
    Before(u64),
    Hidden(bool),
    Regex(regex::bytes::Regex, bool),
    /// not all of these, as a date can be two
    Not(Vec<Term>),
    /// an invalid regex: matches nothing (the error is shown to the person)
    Never,
}

/// Parsed query.
///
/// `report final`: names containing both words, `*.rs` / `img_??.png`: wildcards,
/// `"exact name.txt"`, `-draft`: exclude (as does a minus before anything else here), `ext:pdf,docx`, `kind:image|video|audio|doc|code|archive|app|folder`,
/// `size:>10mb` `size:<1k` `size:1mb..1gb`, `modified:today|yesterday|week|month|year|>2026-01-01|2025`,
/// `hidden:no`, `re:^img_\d+` or `/^img_\d+/`: regular expression (case-insensitive),
/// `content:word` `content:"two words"`: written inside the file
#[derive(Clone, Debug, Default)]
pub struct Query {
    terms: Vec<Term>,
    pub highlight: Vec<String>,
    /// why a regular expression couldn't be used
    pub error: Option<String>,
    /// leave out names that start with a dot, and what's inside folders that do
    pub hide_dots: bool,
    /// what the filter panel asks for
    pub extra: Option<crate::listing::CompiledFilter>,
}

/// What a file's name, type, size and date say about whether a query finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    No,
    Yes,
    /// its text has to be looked at
    Look,
}

impl Query {
    /// With `inside`, words, exact names and regular expressions find files with them in their text too.
    pub fn parse(q: &str, inside: bool) -> Query {
        let mut out = Query::default();
        for tok in tokenize(q) {
            let (neg, t) = match tok.strip_prefix('-') {
                Some(r) if !r.is_empty() => (true, r.to_string()),
                _ => (false, tok.clone()),
            };
            if let Some(p) = regex_token(&t) {
                out.push_regex(p, neg, inside);
                continue;
            }
            if let Some((k, v)) = t.split_once(':')
                && k.eq_ignore_ascii_case("content")
            {
                out.push_text(v, neg, None);
                continue;
            }
            let lower = t.to_lowercase();
            if let Some((k, v)) = lower.split_once(':') {
                if let Some(terms) = parse_filter(k, v) {
                    if neg {
                        out.terms.push(Term::Not(terms));
                    } else {
                        out.terms.extend(terms);
                    }
                    continue;
                }
            }
            if t.starts_with('"') {
                let inner = lower.trim_matches('"').to_string();
                if !neg {
                    out.highlight.push(inner.clone());
                }
                let name = Term::Exact(inner.into_bytes());
                if inside {
                    out.push_text(&t, neg, Some(name));
                } else {
                    out.terms.push(if neg { Term::Not(vec![name]) } else { name });
                }
            } else if lower.contains('*') || lower.contains('?') {
                out.terms.push(Term::Glob(lower.into_bytes(), neg));
            } else if !lower.is_empty() {
                if !neg {
                    out.highlight.push(lower.clone());
                }
                if inside {
                    out.push_text(&t, neg, Some(Term::Sub(lower.into_bytes(), false)));
                } else {
                    out.terms.push(Term::Sub(lower.into_bytes(), neg));
                }
            }
        }
        out
    }

    /// Something in the text: quotes hold words together, and nothing yet, as in `content:`, finds nothing.
    fn push_text(&mut self, text: &str, neg: bool, name: Option<Term>) {
        let text = text.trim_matches('"').trim();
        self.terms.push(match Find::words(text) {
            Ok(find) if !text.is_empty() => Term::Text { find, neg, name: name.map(Box::new) },
            _ => Term::Never,
        });
    }

    /// Does it take a look inside files?
    pub fn reads(&self) -> bool {
        self.terms.iter().any(|t| matches!(t, Term::Text { .. }))
    }

    /// What's left to look for in the text of a file with this name.
    fn wants(&self, lower_name: &[u8], attrs: u32, size: u64, mtime: u64) -> Vec<Want<'_>> {
        let left = |t| match t {
            &Term::Text { ref find, neg, ref name } => {
                let named = name.as_deref().is_some_and(|n| n.hit(lower_name, attrs, size, mtime));
                (!named).then_some(Want { find, not: neg, text_only: name.is_none() })
            }
            _ => None,
        };
        self.terms.iter().filter_map(left).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Regex mode: the whole search text is one regular expression.
    pub fn regex_whole(q: &str, inside: bool) -> Query {
        let mut out = Query::default();
        let p = q.trim();
        if !p.is_empty() {
            out.push_regex(p, false, inside);
        }
        out
    }

    fn push_regex(&mut self, pattern: &str, neg: bool, inside: bool) {
        match regex::bytes::RegexBuilder::new(pattern).case_insensitive(true).size_limit(1 << 22).build() {
            Ok(r) if inside => self.terms.push(Term::Text { find: Find::lines(r.clone()), neg, name: Some(Box::new(Term::Regex(r, false))) }),
            Ok(r) => self.terms.push(Term::Regex(r, neg)),
            Err(e) => {
                self.error = Some(short_error(&e));
                self.terms.push(Term::Never);
            }
        }
    }

    /// Does it fit without a look inside?
    pub fn matches(&self, lower_name: &[u8], attrs: u32, size: u64, mtime: u64) -> bool {
        self.judge(lower_name, attrs, size, mtime) == Verdict::Yes
    }

    fn judge(&self, lower_name: &[u8], attrs: u32, size: u64, mtime: u64) -> Verdict {
        let mut look = false;
        for t in &self.terms {
            let ok = match t {
                Term::Text { neg, name, .. } => match name {
                    Some(n) if n.hit(lower_name, attrs, size, mtime) => !*neg,
                    _ if inside::may_open(attrs) => {
                        look = true;
                        true
                    }
                    // there's no text to look at: its name has to do, where that counts
                    _ => name.is_some() && *neg,
                },
                t => t.hit(lower_name, attrs, size, mtime),
            };
            if !ok {
                return Verdict::No;
            }
        }
        if self.hide_dots && lower_name.first() == Some(&b'.') {
            return Verdict::No;
        }
        if let Some(f) = &self.extra {
            let is_dir = attrs & A_DIR != 0;
            let name = std::str::from_utf8(lower_name).unwrap_or("");
            let ext = if is_dir { "" } else { name.rsplit_once('.').map_or("", |(_, e)| e) };
            if !f.matches(name, ext, is_dir, size, mtime) {
                return Verdict::No;
            }
        }
        if look { Verdict::Look } else { Verdict::Yes }
    }
}

impl Term {
    fn hit(&self, lower_name: &[u8], attrs: u32, size: u64, mtime: u64) -> bool {
        let is_dir = attrs & A_DIR != 0;
        match self {
            Term::Sub(s, neg) => contains(lower_name, s) != *neg,
            Term::Glob(g, neg) => glob_match(g, lower_name) != *neg,
            Term::Exact(s) => lower_name == s.as_slice(),
            Term::Ext(list) => {
                !is_dir
                    && match lower_name.iter().rposition(|&c| c == b'.') {
                        Some(p) => list.iter().any(|e| e.as_bytes() == &lower_name[p + 1..]),
                        None => false,
                    }
            }
            Term::Kind(k) => {
                let ext = match lower_name.iter().rposition(|&c| c == b'.') {
                    Some(p) if !is_dir => std::str::from_utf8(&lower_name[p + 1..]).unwrap_or(""),
                    _ => "",
                };
                kind_of(ext, is_dir) == *k
            }
            Term::SizeMin(n) => !is_dir && size >= *n,
            Term::SizeMax(n) => !is_dir && size <= *n,
            Term::After(t) => mtime >= *t,
            Term::Before(t) => mtime < *t,
            Term::Hidden(want) => (attrs & (A_HIDDEN | A_SYSTEM) != 0) == *want,
            Term::Regex(r, neg) => r.is_match(lower_name) != *neg,
            Term::Not(terms) => !terms.iter().all(|t| t.hit(lower_name, attrs, size, mtime)),
            Term::Text { .. } | Term::Never => false,
        }
    }
}

/// `re:pattern`, `regex:pattern` (quotes allowed) or `/pattern/`.
fn regex_token(t: &str) -> Option<&str> {
    let lower = t.to_ascii_lowercase();
    for p in ["re:", "regex:"] {
        if lower.starts_with(p) {
            return Some(t[p.len()..].trim_matches('"')).filter(|s| !s.is_empty());
        }
    }
    (t.len() >= 3 && t.starts_with('/') && t.ends_with('/')).then(|| &t[1..t.len() - 1])
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    if needle.len() == 1 {
        return hay.contains(&needle[0]);
    }
    let first = needle[0];
    let last = hay.len() - needle.len();
    let mut i = 0;
    while i <= last {
        match hay[i..=last].iter().position(|&c| c == first) {
            None => return false,
            Some(p) => {
                i += p;
                if &hay[i..i + needle.len()] == needle {
                    return true;
                }
                i += 1;
            }
        }
    }
    false
}

fn tokenize(q: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for c in q.chars() {
        match c {
            '"' => {
                cur.push(c);
                in_q = !in_q;
            }
            c if c.is_whitespace() && !in_q => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_filter(k: &str, v: &str) -> Option<Vec<Term>> {
    Some(match k {
        "ext" | "type" => vec![Term::Ext(
            v.split([',', '|', ';']).map(|s| s.trim_start_matches('.').to_string()).filter(|s| !s.is_empty()).collect(),
        )],
        "kind" | "is" => vec![Term::Kind(kind_from_word(v)?)],
        "hidden" => vec![Term::Hidden(matches!(v, "yes" | "true" | "1"))],
        "size" => {
            if let Some((a, b)) = v.split_once("..") {
                vec![Term::SizeMin(parse_size(a)?), Term::SizeMax(parse_size(b)?)]
            } else if let Some(r) = v.strip_prefix(">=").or_else(|| v.strip_prefix('>')) {
                vec![Term::SizeMin(parse_size(r)?)]
            } else if let Some(r) = v.strip_prefix("<=").or_else(|| v.strip_prefix('<')) {
                vec![Term::SizeMax(parse_size(r)?)]
            } else {
                vec![Term::SizeMin(parse_size(v)?)]
            }
        }
        "modified" | "date" | "dm" | "mod" => parse_date(v)?,
        _ => return None,
    })
}

impl Query {
    /// Hide hidden/system items unless the query asks about them explicitly.
    pub fn without_hidden(mut self) -> Query {
        let asks = |t: &Term| matches!(t, Term::Hidden(_));
        if !self.terms.iter().any(|t| asks(t) || matches!(t, Term::Not(terms) if terms.iter().any(asks))) {
            self.terms.push(Term::Hidden(false));
        }
        self
    }
}

fn parse_date(v: &str) -> Option<Vec<Term>> {
    let now = now_filetime();
    let st = filetime_local(now);
    let day = |days: i64| local_day(st.year as i64, st.month as i64, st.day as i64, days);
    Some(match v {
        "today" => vec![Term::After(day(0)?)],
        "yesterday" => vec![Term::After(day(-1)?), Term::Before(day(0)?)],
        "week" | "thisweek" => vec![Term::After(now - 7 * FT_DAY)],
        "month" | "thismonth" => vec![Term::After(now - 30 * FT_DAY)],
        "year" | "thisyear" => vec![Term::After(now - 365 * FT_DAY)],
        _ => {
            if let Some(r) = v.strip_prefix('>') {
                vec![Term::After(parse_ymd(r, 0)?)]
            } else if let Some(r) = v.strip_prefix('<') {
                vec![Term::Before(parse_ymd(r, 0)?)]
            } else if v.len() == 4 {
                let y: i64 = v.parse().ok()?;
                vec![Term::After(local_day(y, 1, 1, 0)?), Term::Before(local_day(y + 1, 1, 1, 0).unwrap_or(u64::MAX))]
            } else {
                vec![Term::After(parse_ymd(v, 0)?), Term::Before(parse_ymd(v, 1)?)]
            }
        }
    })
}

/// The start of a day, or of the one `days` after it.
fn parse_ymd(s: &str, days: i64) -> Option<u64> {
    let mut it = s.trim_start_matches('=').split(['-', '.', '/']);
    let y = it.next()?.parse().ok()?;
    let m = it.next().map(|x| x.parse().ok()).unwrap_or(Some(1))?;
    let d = it.next().map(|x| x.parse().ok()).unwrap_or(Some(1))?;
    local_day(y, m, d, days)
}

// ---------------------------------------------------------------- running a query

pub const MAX_RESULTS: usize = 250_000;

/// What a scan of the index found, and the files it couldn't tell about, each with the root it's below.
struct Scanned {
    found: Vec<u32>,
    look: Vec<(u32, u32)>,
}

pub struct Search {
    pub index: Arc<Index>,
    pub text: String,
    query: Arc<Query>,
    pub results: Vec<u32>,
    /// results that aren't shown, as they're gone from the disk
    gone: Vec<u32>,
    /// where in their text the results were found that weren't by their name
    found: HashMap<u32, Found>,
    reading: Reading,
    began: Instant,
    scanned: usize,
    rx: Option<Receiver<(Scanned, usize, Duration)>>,
    pub query_time: Duration,
    pub sorted: bool,
}

/// Somebody still typing has the next letter in by then: no file is opened for half a word.
const TYPING: Duration = Duration::from_millis(250);

/// The files a search looks into: a queue for each root, read by as many threads as its lane allows.
struct Reading {
    stop: Arc<AtomicBool>,
    /// what's waiting, and how many threads are at it
    queues: HashMap<u32, Arc<Mutex<(VecDeque<u32>, usize)>>>,
    tx: Sender<(u32, Option<Option<Found>>)>,
    rx: Receiver<(u32, Option<Option<Found>>)>,
    asked: usize,
    done: usize,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Reading {
    fn new() -> Reading {
        let (tx, rx) = channel();
        Reading { stop: Arc::default(), queues: HashMap::new(), tx, rx, asked: 0, done: 0 }
    }

    fn add(&mut self, index: &Arc<Index>, query: &Arc<Query>, began: Instant, files: Vec<(u32, u32)>) {
        self.asked += files.len();
        let mut by_root: HashMap<u32, Vec<u32>> = HashMap::new();
        files.into_iter().for_each(|(root, i)| by_root.entry(root).or_default().push(i));
        for (root, files) in by_root {
            let lane = index.lanes.get(root as usize).copied().unwrap_or(Lanes::ONE);
            let queue = self.queues.entry(root).or_default();
            let mut q = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            q.0.extend(files);
            while q.1 < lane.threads.max(1).min(q.0.len()) {
                let (index, query, queue, stop, tx) = (index.clone(), query.clone(), queue.clone(), self.stop.clone(), self.tx.clone());
                if !crate::bg::spawn("look-inside", move || read_worker(&index, &query, &queue, &stop, &tx, began, lane.pace)) {
                    break;
                }
                q.1 += 1;
            }
            // not one thread to be had: these stay unread, or the search would never end
            if q.1 == 0 {
                self.done += q.0.len();
                q.0.clear();
            }
        }
    }
}

fn read_worker(index: &Index, query: &Query, queue: &Mutex<(VecDeque<u32>, usize)>, stop: &AtomicBool, tx: &Sender<(u32, Option<Option<Found>>)>, began: Instant, pace: Option<Duration>) {
    crate::fsx::background_io();
    std::thread::sleep(TYPING.saturating_sub(began.elapsed()));
    loop {
        let next = {
            let mut q = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let next = if stop.load(Ordering::Relaxed) { None } else { q.0.pop_front() };
            if next.is_none() {
                q.1 -= 1;
            }
            next
        };
        let Some(i) = next else { return };
        let opened = Instant::now();
        // a file whose reading panics isn't found, and holds up nothing else
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (path, name, it) = {
                let data = index.data.read().unwrap_or_else(std::sync::PoisonError::into_inner);
                let it = data.items[i as usize];
                (data.full_path(i), data.lower(&it).to_vec(), it)
            };
            inside::look(&path, &query.wants(&name, it.attrs, it.size, it.mtime), stop)
        }));
        let _ = tx.send((i, found.unwrap_or(None)));
        if let Some(pace) = pace {
            std::thread::sleep(pace.saturating_sub(opened.elapsed()));
        }
    }
}

impl Search {
    pub fn new(index: Arc<Index>, text: &str, query: Query, show_hidden: bool, hide_dots: bool, extra: Option<crate::listing::CompiledFilter>) -> Search {
        let mut q = if show_hidden { query } else { query.without_hidden() };
        q.hide_dots = hide_dots;
        q.extra = extra;
        Search {
            index,
            text: text.to_string(),
            query: Arc::new(q),
            results: Vec::new(),
            gone: Vec::new(),
            found: HashMap::new(),
            reading: Reading::new(),
            began: Instant::now(),
            scanned: 0,
            rx: None,
            query_time: Duration::ZERO,
            sorted: false,
        }
    }

    pub fn highlight(&self) -> &[String] {
        &self.query.highlight
    }

    /// Does it look inside files?
    pub fn reads(&self) -> bool {
        self.query.reads()
    }

    /// Where in its text the result in row `i` was found, unless it was by its name.
    pub fn found(&self, i: usize) -> Option<&Found> {
        self.found.get(self.results.get(i)?)
    }

    /// How many files have been looked into, of how many, while that goes on.
    pub fn looking(&self) -> Option<(usize, usize)> {
        let r = &self.reading;
        (r.done < r.asked).then_some((r.done, r.asked))
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some() || !self.index.is_done() || self.looking().is_some() || (self.scanned < self.index.count() && self.results.len() < MAX_RESULTS)
    }

    /// What has been read since the last time.
    fn collect(&mut self) -> bool {
        let mut changed = false;
        while let Ok((i, fits)) = self.reading.rx.try_recv() {
            self.reading.done += 1;
            if let Some(found) = fits.filter(|_| self.results.len() < MAX_RESULTS) {
                self.results.push(i);
                self.found.extend(found.map(|f| (i, f)));
                changed = true;
            }
            if self.reading.done == self.reading.asked {
                self.query_time = self.began.elapsed().saturating_sub(TYPING);
            }
        }
        if self.results.len() >= MAX_RESULTS {
            self.reading.stop.store(true, Ordering::Relaxed);
            self.reading.asked = self.reading.done;
        }
        changed
    }

    /// Advance: collect finished scans and what was read, start a scan over newly indexed items.
    pub fn pump(&mut self) -> bool {
        let mut changed = self.collect();
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((Scanned { mut found, look }, upto, took)) => {
                    let room = MAX_RESULTS.saturating_sub(self.results.len());
                    found.truncate(room);
                    self.results.extend(found);
                    self.reading.add(&self.index, &self.query, self.began, look);
                    self.scanned = upto;
                    self.rx = None;
                    // time spent matching only (not crawling)
                    self.query_time += took;
                    changed = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return changed,
                Err(_) => self.rx = None,
            }
        }
        let total = self.index.count();
        if self.rx.is_none() && self.scanned < total && self.results.len() < MAX_RESULTS {
            let (tx, rx) = channel();
            let idx = self.index.clone();
            let q = self.query.clone();
            let from = self.scanned;
            crate::bg::spawn("scan", move || {
                let t0 = Instant::now();
                let r = scan(&idx, &q, from, total);
                let _ = tx.send((r, total, t0.elapsed()));
            });
            self.rx = Some(rx);
        }
        changed
    }

    /// Leaves out the results that are gone from the disk, and has those again that came back.
    pub fn leave_out_gone(&mut self) {
        let data = self.index.data.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        if data.gone.is_empty() && self.gone.is_empty() {
            return;
        }
        let (mut gone, back): (Vec<u32>, Vec<u32>) = self.gone.drain(..).partition(|&i| data.is_gone(i));
        self.results.extend(back);
        self.results.retain(|&i| {
            let left = data.is_gone(i);
            if left {
                gone.push(i);
            }
            !left
        });
        self.gone = gone;
    }
}

fn scan(idx: &Index, q: &Query, from: usize, to: usize) -> Scanned {
    let mut all = Scanned { found: Vec::new(), look: Vec::new() };
    let data = idx.data.read().unwrap();
    let to = to.min(data.items.len());
    if from >= to || q.is_empty() {
        return all;
    }
    let n = to - from;
    let threads = if n < 50_000 { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16) };
    let chunk = n.div_ceil(threads);
    let data = &*data;
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                s.spawn(move || {
                    let a = from + t * chunk;
                    let b = (a + chunk).min(to);
                    let mut out = Scanned { found: Vec::new(), look: Vec::new() };
                    for i in a..b {
                        let it = &data.items[i];
                        if it.parent == NO_PARENT {
                            continue;
                        }
                        let verdict = q.judge(data.lower(it), it.attrs, it.size, it.mtime);
                        if verdict == Verdict::No || (q.hide_dots && data.under_dot_folder(i as u32)) {
                            continue;
                        }
                        if verdict == Verdict::Look {
                            out.look.push((data.root_of(i as u32), i as u32));
                            continue;
                        }
                        out.found.push(i as u32);
                        if out.found.len() >= MAX_RESULTS {
                            break;
                        }
                    }
                    out
                })
            })
            .collect();
        for h in handles {
            if let Ok(o) = h.join() {
                all.found.extend(o.found);
                all.look.extend(o.look);
            }
        }
    });
    all
}

/// Filter for the current folder only (no index needed).
pub fn matches_entry(q: &Query, e: &crate::fsx::Entry) -> bool {
    q.matches(e.lower.as_bytes(), e.attrs, e.size, e.mtime)
}

pub fn roots_equal(a: &[PathBuf], b: &[PathBuf]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| crate::fsx::same_path(x, y))
}

pub fn display_folder(p: &Path) -> String {
    p.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod dot_tests {
    use super::*;

    #[test]
    fn hiding_dotfiles_reaches_search() {
        let mut q = Query::parse("env", false);
        assert!(q.matches(b".env", 0, 1, 1));
        q.hide_dots = true;
        assert!(!q.matches(b".env", 0, 1, 1));
        assert!(q.matches(b"my.env", 0, 1, 1));
    }

    #[test]
    fn what_is_inside_a_dot_folder_counts_too() {
        let mut d = Data::default();
        let root = d.push("C:\\", NO_PARENT, A_DIR, 0, 0);
        let dot = d.push(".git", root, A_DIR, 0, 0);
        let inside = d.push("config", dot, 0, 1, 1);
        let plain = d.push("src", root, A_DIR, 0, 0);
        let fine = d.push("main.rs", plain, 0, 1, 1);
        assert!(d.under_dot_folder(inside));
        assert!(!d.under_dot_folder(fine));
        assert!(!d.under_dot_folder(dot), "that one is caught by its own name");
        // searching from inside a dot folder is asking to look there
        let mut e = Data::default();
        let start = e.push("C:\\.config", NO_PARENT, A_DIR, 0, 0);
        let item = e.push("settings", start, 0, 1, 1);
        assert!(!e.under_dot_folder(item));
    }

    #[test]
    fn the_filter_panel_reaches_search() {
        let mut q = Query::parse("a", false);
        let f = crate::listing::ListFilter { kinds: vec![crate::util::Kind::Image], ..Default::default() };
        q.extra = Some(f.compile(1));
        assert!(q.matches(b"a.png", 0, 1, 1));
        assert!(!q.matches(b"a.txt", 0, 1, 1));
    }
}

#[cfg(test)]
mod skip_tests {
    use super::*;

    fn own(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// only the developer clutter group, all of it
    fn dev() -> Vec<Vec<bool>> {
        (0..SKIP_GROUPS.len()).map(|g| group_ticks(g, if g == 2 { "1" } else { "0" })).collect()
    }

    #[test]
    fn a_group_can_be_left_out_in_part() {
        let windows = 1;
        let ticks = group_ticks(windows, "Program Files|program files (x86)");
        assert_eq!(ticks.iter().filter(|t| **t).count(), 2, "names match whatever their case");
        assert_eq!(group_value(windows, &ticks), "Program Files|Program Files (x86)");
        assert_eq!(group_value(windows, &group_ticks(windows, "1")), "1", "all of it is written as before");
        assert_eq!(group_value(windows, &group_ticks(windows, "0")), "0");
        let mut groups: Vec<Vec<bool>> = (0..SKIP_GROUPS.len()).map(|g| group_ticks(g, "0")).collect();
        groups[windows] = ticks;
        let skip = Skip::new(&groups, false, false, &[], &[], &[], &[]);
        let root = if cfg!(windows) { Path::new(r"C:\") } else { Path::new("/") };
        assert!(skip.skips(root, "Program Files", A_DIR));
        assert!(!skip.skips(root, "Windows", A_DIR), "the rest of the group is still found");
    }

    #[test]
    fn folders_names_types_and_patterns_are_never_found() {
        let root = if cfg!(windows) { Path::new(r"C:\Work") } else { Path::new("/work") };
        let sep = std::path::MAIN_SEPARATOR;
        let folders = own(&[&format!("{}{sep}Private{sep}", root.display())]);
        let skip = Skip::new(&dev(), false, false, &folders, &own(&["Payroll"]), &own(&["*.ISO", "bak"]), &own(&[r"\.(key|pem|pfx)$", "([unclosed"]));
        assert!(skip.skips(root, "private", A_DIR), "a folder, whatever its case and however it ends");
        assert!(!skip.skips(root, "private", 0), "a file of that name isn't the folder");
        assert!(skip.skips(&root.join("deep"), "PAYROLL", A_DIR), "a name, wherever it is");
        assert!(skip.skips(root, "node_modules", A_DIR), "from the group");
        assert!(skip.skips(root, "disk.iso", 0) && skip.skips(root, "old.BAK", 0));
        assert!(!skip.skips(root, "iso", 0));
        assert!(skip.skips(root, "server.key", 0) && !skip.skips(root, "keys", A_DIR));
        assert!(!skip.skips(root, "notes.txt", 0));
        assert!(skip.key.contains("key|pem") && !skip.key.contains("unclosed"), "an invalid pattern is left out");
        // a search started inside something skipped finds nothing
        assert!(skip.skips_start(&root.join("Private").join("2026")));
        assert!(skip.skips_start(&root.join("payroll")));
        assert!(!skip.skips_start(&root.join("Private2")));
        assert!(!skip.skips_start(root));
    }

    #[test]
    fn hidden_and_system_items() {
        let skip = Skip::new(&[], true, true, &[], &[], &[], &[]);
        assert!(skip.skips(Path::new("x"), "a", A_HIDDEN));
        assert_eq!(skip.skips(Path::new("x"), "desktop.ini", A_SYSTEM), cfg!(windows), "only Windows has system files");
        assert!(!Skip::default().skips(Path::new("x"), "a", A_HIDDEN | A_SYSTEM));
        assert_eq!(file_type(" *.Iso "), Some(".iso".to_string()));
        assert_eq!(file_type("*."), None);
    }

    #[test]
    fn slow_drives_get_one_lane() {
        assert_eq!(Lanes::local(Some(true)), Lanes::ONE);
        assert!((1..=4).contains(&Lanes::local(Some(false)).threads));
        assert!((1..=4).contains(&Lanes::local(None).threads));
        assert_eq!(Lanes::NETWORK.threads, 1);
        assert_eq!(Lanes::NETWORK.pace, Some(Duration::from_millis(50)));
    }

    #[test]
    fn a_server_is_listed_at_most_twenty_folders_a_second() {
        let dir = std::env::temp_dir().join(format!("daleris-pace-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..9 {
            std::fs::create_dir_all(dir.join(format!("d{i}"))).unwrap();
        }
        let started = Instant::now();
        let idx = Index::build(vec![dir.clone()], vec![Lanes::NETWORK], Skip::default(), eframe::egui::Context::default());
        while !idx.is_done() {
            std::thread::sleep(Duration::from_millis(5));
        }
        // ten folders, the root and nine below it, one at a time and 50 ms apart
        assert_eq!(idx.dirs.load(Ordering::Relaxed), 10);
        assert!(started.elapsed() >= Duration::from_millis(450), "took {:?}", started.elapsed());
        assert_eq!(idx.count(), 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_listing_that_panics_holds_up_nothing_else() {
        let dir = std::env::temp_dir().join(format!("daleris-panic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("daleris-panic-here")).unwrap();
        std::fs::create_dir_all(dir.join("fine")).unwrap();
        std::fs::write(dir.join("fine/found.txt"), "x").unwrap();
        let idx = Index::build(vec![dir.clone()], vec![Lanes { threads: 2, pace: None }], Skip::default(), eframe::egui::Context::default());
        let start = Instant::now();
        while !idx.is_done() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(idx.is_done(), "the crawl finishes");
        let data = idx.data.read().unwrap();
        assert!((0..data.items.len() as u32).any(|i| data.name(i) == "found.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_isnt_unicode_is_found_and_reached() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("daleris-bytes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let odd = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::fs::create_dir_all(&dir).unwrap();
        // APFS, and other file systems that keep names as Unicode, refuse such a name: nothing to test there
        if let Err(e) = std::fs::create_dir(&odd) {
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(e.raw_os_error(), Some(libc::EILSEQ), "only a refused name is a reason to skip: {e}");
            eprintln!("skipped: this file system refuses names that aren't Unicode");
            return;
        }
        std::fs::write(odd.join("inside.txt"), "x").unwrap();
        let idx = Index::build(vec![dir.clone()], vec![Lanes::ONE], Skip::default(), eframe::egui::Context::default());
        let start = Instant::now();
        while !idx.is_done() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = idx.data.read().unwrap();
        let inside = (0..data.items.len() as u32).find(|&i| data.name(i) == "inside.txt").expect("crawled by its real name");
        assert!(data.full_path(inside).is_file(), "and the path found leads to it");
        drop(data);
        // the folder list keeps it too
        let mut listed = Vec::new();
        crate::fsx::list_dir(&dir, &AtomicBool::new(false), |b| listed.extend(b)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(&*listed[0].name, "caf\u{fffd}");
        assert_eq!(dir.join(listed[0].os_name()), odd);
    }

    #[test]
    fn nothing_to_crawl_is_done_at_once() {
        let idx = Index::build(Vec::new(), Vec::new(), Skip::default(), eframe::egui::Context::default());
        assert!(idx.is_done());
    }

    #[test]
    fn a_search_started_in_a_folder_thats_left_out_looks_there() {
        let folders = own(&[if cfg!(windows) { r"D:\Private" } else { "/home/me/Private" }]);
        let root = Path::new(if cfg!(windows) { r"D:\" } else { "/home/me" });
        let skip = |start: &Path| Skip::new(&dev(), false, false, &folders, &own(&["Payroll"]), &own(&["iso"]), &own(&[r"[\\/]Secret[\\/]"])).from(&[start.to_path_buf()]);
        for inside in ["Private", "private/2026", "a/PAYROLL", "Payroll/2026/03", "node_modules/pkg", "x/Secret", "Secret/deep"] {
            let start = root.join(inside);
            assert!(!skip(&start).skips_start(&start), "{inside}");
        }
        // only the rule that was gone past is lifted
        let s = skip(&root.join("Payroll"));
        assert!(!s.skips(&root.join("Payroll"), "payroll", A_DIR) && s.skips(&root.join("Payroll"), "node_modules", A_DIR) && s.skips(&root.join("Payroll"), "a.iso", 0));
        // started above, everything counts, and so it does for all drives at once, even when one of them is left out
        assert!(skip(root).skips(root, "Private", A_DIR) && skip(root).skips(root, "Payroll", A_DIR));
        let drives = [root.join("Private"), root.join("other")];
        assert!(Skip::new(&dev(), false, false, &folders, &[], &[], &[]).from(&drives).skips_start(&drives[0]));
        assert_ne!(skip(root).key, s.key, "an index made with other rules isn't taken");
    }

    #[test]
    fn nothing_inside_a_skipped_folder_is_indexed() {
        let dir = std::env::temp_dir().join(format!("daleris-skip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["node_modules/pkg", "Payroll/2026", "src"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["node_modules/pkg/index.js", "Payroll/2026/march.xlsx", "src/main.rs", "notes.txt", "secret.key"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let skip = Skip::new(&dev(), false, false, &[], &[], &[], &own(&[r"[\\/]Payroll[\\/]", r"\.key$"]));
        let idx = Index::build(vec![dir.clone()], vec![Lanes::local(None)], skip, eframe::egui::Context::default());
        while !idx.is_done() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = idx.data.read().unwrap();
        let mut names: Vec<&str> = (1..data.items.len() as u32).map(|i| data.name(i)).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["main.rs", "notes.txt", "src"]);
    }
}

#[cfg(test)]
mod inside_tests {
    use super::*;

    fn run(s: &mut Search) -> Vec<String> {
        let start = Instant::now();
        while (s.pump() || s.busy()) && start.elapsed() < Duration::from_secs(600) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let data = s.index.data.read().unwrap();
        let mut names: Vec<String> = s.results.iter().map(|&i| data.name(i).to_string()).collect();
        names.sort();
        names
    }

    fn index(dir: &Path, shallow: bool) -> Arc<Index> {
        Index::build(vec![dir.to_path_buf()], vec![Lanes::local(None)], Skip { shallow, ..Default::default() }, eframe::egui::Context::default())
    }

    #[test]
    fn a_query_says_what_has_to_be_read() {
        let judge = |q: &str, inside: bool, name: &str, attrs: u32| Query::parse(q, inside).judge(name.as_bytes(), attrs, 1, 1);
        use Verdict::*;
        assert_eq!(judge("ext:rs content:\"fn main\"", false, "a.rs", 0), Look);
        assert_eq!(judge("ext:rs content:main", false, "a.txt", 0), No, "nothing is opened that can't fit");
        assert_eq!(judge("content:main", false, "main", A_DIR), No);
        assert_eq!(judge("-content:main", false, "main", crate::fsx::A_OFFLINE), No, "nobody knows what's in it");
        assert_eq!(judge("content:", true, "content", 0), No, "still being typed");
        assert_eq!(judge("main", true, "main.rs", 0), Yes, "the name says it already");
        assert_eq!(judge("main", true, "a.rs", 0), Look);
        assert_eq!(judge("main", true, "a.rs", A_DIR), No);
        assert_eq!(judge("a -main", true, "a", A_DIR), Yes);
        assert_eq!((judge("-main", true, "main.rs", 0), judge("-main", true, "a.rs", 0)), (No, Look));
        assert_eq!(judge("main", false, "a.rs", 0), No);
        assert!(!Query::parse("main ext:rs *.rs", false).reads() && !Query::parse("ext:rs *.rs", true).reads());
        assert_eq!(Query::regex_whole("^fn", true).judge(b"a.rs", 0, 1, 1), Look);
        assert!(Query::regex_whole("(", true).error.is_some());
    }

    #[test]
    fn a_minus_leaves_out_whatever_comes_after_it() {
        let old = filetime_from_ymd(2020, 5, 5).unwrap();
        let finds = |q: &str, name: &str| Query::parse(q, false).matches(name.as_bytes(), 0, 5, old);
        for (q, out, fine) in [("-ext:pdf", "a.pdf", "a.txt"), ("-kind:image", "a.png", "a.txt"), ("-\"a b.txt\"", "a b.txt", "a b.txt.bak"), ("-draft", "draft.txt", "a.txt"), ("-*.txt", "a.txt", "a.pdf")] {
            assert!(!finds(q, out) && finds(q, fine), "{q}");
        }
        assert!(finds("-size:>1mb", "a") && !finds("-size:<1mb", "a") && finds("-size:1mb..2mb", "a"));
        assert!(finds("-modified:yesterday", "a") && !finds("-modified:2020", "a") && finds("-modified:2021", "a"));
        assert!(Query::parse("-\"a b\" -c", false).highlight.is_empty());
        let hidden = |q: &str, attrs: u32| Query::parse(q, false).without_hidden().matches(b"a", attrs, 5, old);
        assert!(hidden("-hidden:no", A_HIDDEN) && !hidden("-hidden:no", 0) && !hidden("-hidden:yes", A_HIDDEN) && !hidden("a", A_HIDDEN));
        // a wildcard is a letter, however many bytes it has, and a comma does in a size
        assert!(finds("m?ller.txt", "müller.txt") && finds("*?ller.*", "müller.txt") && !finds("m??ller.txt", "müller.txt") && finds("日?.txt", "日本.txt"));
        assert!(finds("size:<1,5mb", "a") && !finds("size:>1,5kb", "a"));
    }

    #[test]
    fn an_index_follows_what_happens_to_its_files() {
        let dir = std::env::temp_dir().join(format!("daleris-follow-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in/report")).unwrap();
        for f in ["report1.txt", "report2.txt", "in/report/report3.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let idx = index(&dir, false);
        let mut s = Search::new(idx.clone(), "", Query::parse("report", false), true, false, None);
        assert_eq!(run(&mut s), ["report", "report1.txt", "report2.txt", "report3.txt"]);
        let after = |s: &mut Search, touched: &[&str], renamed: &[(&str, &str)]| {
            let went = idx.follow(&touched.iter().map(|p| dir.join(p)).collect::<Vec<_>>(), &renamed.iter().map(|(a, b)| (dir.join(a), dir.join(b))).collect::<Vec<_>>());
            s.leave_out_gone();
            (run(s), went)
        };
        // one deleted, one that couldn't be
        std::fs::remove_file(dir.join("report1.txt")).unwrap();
        let (names, went) = after(&mut s, &["report1.txt", "report2.txt"], &[]);
        assert_eq!((names, went), (own(&["report", "report2.txt", "report3.txt"]), vec![(dir.join("report1.txt"), None)]));
        // a folder takes along what's in it, for the next letter as well, and comes back with it
        std::fs::rename(dir.join("in"), dir.join("out")).unwrap();
        assert_eq!(after(&mut s, &["in"], &[]).0, ["report2.txt"]);
        let mut next = Search::new(idx.clone(), "", Query::parse("report3", false), true, false, None);
        run(&mut next);
        next.leave_out_gone();
        assert!(next.results.is_empty());
        std::fs::rename(dir.join("out"), dir.join("in")).unwrap();
        assert_eq!(after(&mut s, &[], &[]).0, ["report", "report2.txt", "report3.txt"]);
        // renamed to the name of the one that's gone, which doesn't come back by that
        std::fs::rename(dir.join("report2.txt"), dir.join("report1.txt")).unwrap();
        let (names, went) = after(&mut s, &[], &[("report2.txt", "report1.txt")]);
        assert_eq!((names, went), (own(&["report", "report1.txt", "report3.txt"]), vec![(dir.join("report2.txt"), Some(dir.join("report1.txt")))]));
        assert_eq!(after(&mut s, &[], &[]).0, ["report", "report1.txt", "report3.txt"]);
        // two change places
        let steps = [("report1.txt", "for now"), ("in", "report1.txt"), ("for now", "in")];
        after(&mut s, &[], &steps);
        let data = idx.data.read().unwrap();
        let mut paths: Vec<PathBuf> = s.results.iter().map(|&i| data.full_path(i)).collect();
        paths.sort();
        assert_eq!(paths, ["in", "report1.txt/report", "report1.txt/report/report3.txt"].map(|p| dir.join(p)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_search_in_an_empty_box_reads_again_what_may_have_changed() {
        let read = |took: u64, ago: u64, stale: bool, shallow: bool| {
            let mut i = Index::build(Vec::new(), Vec::new(), Skip { shallow, ..Default::default() }, eframe::egui::Context::default());
            let x = Arc::get_mut(&mut i).unwrap();
            x.started = Instant::now() - Duration::from_secs(took + ago);
            (x.took, x.stale) = (Mutex::new(Some(Duration::from_secs(took))), AtomicBool::new(stale));
            (x.serves(true), x.serves(false))
        };
        assert_eq!(read(1, 5, false, false), (true, true));
        assert_eq!(read(1, 5, true, false), (true, false), "something was done in it");
        assert_eq!(read(1, 60, false, false), (true, false), "it's read again in no time");
        assert_eq!(read(90, 599, false, false), (true, true), "that one isn't");
        assert_eq!(read(900, 5, false, false), (true, true), "counted from its end");
        assert_eq!(read(90, 601, false, false), (false, false));
        assert_eq!(read(1, 11, false, true), (false, false), "one folder");
    }

    #[cfg(unix)]
    #[test]
    fn a_search_that_starts_in_an_oddly_named_folder_finds_real_paths() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("daleris-root-test-{}", std::process::id()));
        for name in [&b"plain"[..], b"Notes:", b"back\\", b"caf\xe9"] {
            let root = dir.join(std::ffi::OsStr::from_bytes(name));
            // macOS has no names that aren't Unicode
            if std::fs::create_dir_all(&root).is_err() && name.ends_with(b"\xe9") {
                continue;
            }
            std::fs::write(root.join("a.txt"), "needle").unwrap();
            let mut s = Search::new(index(&root, false), "", Query::parse("content:needle", false), true, false, None);
            assert_eq!(run(&mut s), ["a.txt"], "{root:?}");
            assert_eq!(s.index.data.read().unwrap().full_path(s.results[0]), root.join("a.txt"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn own(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn words_are_found_in_names_and_in_files() {
        let dir = std::env::temp_dir().join(format!("daleris-content-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("below")).unwrap();
        for (name, text) in [("a.rs", "// one\nfn main() {}\n"), ("b.rs", "fn other() {} // draft"), ("main.txt", "nothing"), ("below/c.md", "The fn  MAIN\nis here"), ("below/d.bin", "\0main")] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let find = |q: Query, shallow: bool| {
            let mut s = Search::new(index(&dir, shallow), "", q, true, false, None);
            (run(&mut s), s)
        };
        let names = |q: &str, inside: bool, shallow: bool| find(Query::parse(q, inside), shallow).0;
        assert_eq!(names("content:\"fn main\"", false, false), ["a.rs", "c.md"]);
        assert_eq!(names("content:\"fn main\"", false, true), ["a.rs"], "this folder only");
        assert_eq!(names("ext:rs -content:draft", false, false), ["a.rs"]);
        assert_eq!(names("main", true, false), ["a.rs", "c.md", "main.txt"]);
        assert_eq!(names("main -here", true, false), ["a.rs", "main.txt"]);
        assert_eq!(names("main", false, false), ["main.txt"]);
        assert_eq!(find(Query::regex_whole(r"^fn \w+\(\) \{\}$", true), false).0, ["a.rs"], "a line of its own");
        let (_, s) = find(Query::parse("content:main ext:rs", false), false);
        assert_eq!(s.found(0).unwrap().line, "fn main() {}");
        // one that's no longer wanted stops
        let mut s = Search::new(index(&dir, false), "", Query::parse("content:main", false), true, false, None);
        s.pump();
        let stop = s.reading.stop.clone();
        drop(s);
        assert!(stop.load(Ordering::Relaxed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `cargo test measure_inside -- --ignored --nocapture`: 20 000 small files and one of 2 GB.
    #[test]
    #[ignore]
    fn measure_inside() {
        use std::io::Write;
        let dir = std::env::temp_dir().join("daleris-measure");
        let _ = std::fs::remove_dir_all(&dir);
        let line = "The quick brown fox jumps over the lazy dog, and nobody knows why.\n";
        for i in 0..20_000 {
            let d = dir.join(format!("small/{}", i / 200));
            std::fs::create_dir_all(&d).unwrap();
            let end = if i % 1000 == 7 { "needle" } else { "" };
            std::fs::write(d.join(format!("{i}.txt")), line.repeat(60) + end).unwrap();
        }
        std::fs::create_dir_all(dir.join("big")).unwrap();
        let mut f = std::fs::File::create(dir.join("big/huge.log")).unwrap();
        let block = line.repeat(15_000);
        for _ in 0..(2usize << 30) / block.len() {
            f.write_all(block.as_bytes()).unwrap();
        }
        f.write_all("the needle ends it".as_bytes()).unwrap();
        drop(f);
        let peak = || std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().find(|l| l.starts_with("VmHWM")).unwrap_or_default().to_string();
        eprintln!("before: {}", peak());
        for (what, q, n) in [("small", Query::parse("content:needle", false), 20), ("big", Query::parse("content:needle", false), 1), ("big", Query::regex_whole("needle ends it$", true), 1)] {
            let idx = index(&dir.join(what), false);
            while !idx.is_done() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let start = Instant::now();
            let mut s = Search::new(idx, "", q, true, false, None);
            assert_eq!(run(&mut s).len(), n);
            eprintln!("{what}: {:?}, of which 250 ms are waiting for the next letter, {}", start.elapsed(), peak());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
