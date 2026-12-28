//! Finds files with the same contents. The folders are crawled as search does it, and of files as large as another one,
//! first the two ends are read, then, of those still alike, all of it. Each group is there as soon as it's certain.
//!
//! What's thrown away is up to `app/duplicates_page.rs`. `last_look` is what stands between that and a file nobody has a
//! second one of.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use sha2::{Digest, Sha256};

use crate::fsx::{self, A_DIR, A_HIDDEN, A_OFFLINE, A_RECALL_ON_DATA, A_RECALL_ON_OPEN, A_REPARSE, A_SYSTEM};
use crate::search::{Index, Lanes, Skip, NO_PARENT};

/// Not on this PC: reading it would download it.
const CLOUD: u32 = A_OFFLINE | A_RECALL_ON_OPEN | A_RECALL_ON_DATA;

/// How much is read at either end of a file before all of it. One no longer than both is read whole right away.
const END: u64 = 16 << 10;

/// A folder to look through.
pub struct Place {
    pub path: PathBuf,
    pub lanes: Lanes,
    pub skip: Skip,
}

/// A file as it was when it was read.
#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub size: u64,
    /// as a FILETIME
    pub mtime: u64,
    /// the volume, and the file's number on it
    id: (u64, u64),
}

/// Copies of one file, all the same, two at least.
pub type Group = Vec<Found>;

/// For each group: the copies that stay, and those that go.
pub type Plan = Vec<(Vec<Found>, Vec<Found>)>;

/// Which copies stay.
#[derive(Clone, PartialEq, Debug)]
pub enum Keep {
    Newest,
    Oldest,
    In(PathBuf),
}

/// Which copies of a group go, so that one stays at least. Where none is in the folder to keep, none goes.
pub fn to_go(files: &[Found], keep: &Keep) -> Vec<bool> {
    let all = || files.iter().enumerate();
    let one = match keep {
        Keep::Newest => all().min_by_key(|(_, f)| std::cmp::Reverse(f.mtime)),
        Keep::Oldest => all().min_by_key(|(_, f)| f.mtime),
        Keep::In(dir) => {
            let stays: Vec<bool> = files.iter().map(|f| fsx::is_under(&f.path, dir)).collect();
            let any = stays.contains(&true);
            return stays.into_iter().map(|s| any && !s).collect();
        }
    };
    let one = one.map(|(i, _)| i);
    (0..files.len()).map(|i| Some(i) != one).collect()
}

/// The part of a plan that's about these files.
pub fn only(plan: &Plan, paths: &[PathBuf]) -> Plan {
    let paths: HashSet<&PathBuf> = paths.iter().collect();
    let part = |(stay, go): &(Vec<Found>, Vec<Found>)| (stay.clone(), go.iter().filter(|f| paths.contains(&f.path)).cloned().collect::<Vec<_>>());
    plan.iter().map(part).filter(|(_, go)| !go.is_empty()).collect()
}

/// Right before files go: which of them may, and which are left alone. One may while it and a copy that stays are both
/// there, and as they were when they were read. Reads the disk, so not for the window's thread.
pub fn last_look(plan: &Plan) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut may, mut left) = (Vec::new(), Vec::new());
    for (stay, go) in plan {
        let kept = stay.iter().find_map(unchanged);
        for f in go {
            let fine = kept.as_ref().is_some_and(|k| unchanged(f).is_some_and(|now| !one_file(k, &now)));
            if fine { may.push(f.path.clone()) } else { left.push(f.path.clone()) }
        }
    }
    (may, left)
}

/// The file as it is now, if that's how it was.
fn unchanged(f: &Found) -> Option<Found> {
    open(&f.path).ok().map(|(_, now)| now).filter(|now| (now.size, now.mtime) == (f.size, f.mtime))
}

/// Two names of the same file: hard links, or two ways to it. On a share, also one connected twice, which looks like two
/// drives: the server's number for the file and its time are the same then.
fn one_file(a: &Found, b: &Found) -> bool {
    a.id.1 == b.id.1 && (a.id.0 == b.id.0 || (a.mtime == b.mtime && (fsx::is_network_path(&a.path) || fsx::is_network_path(&b.path))))
}

enum Left {
    Cloud,
    Unread,
}

/// Opens a file for reading, unless that would download it or it's no plain file: a link leads elsewhere, and a pipe or
/// a device may never end.
fn open(path: &Path) -> Result<(File, Found), Left> {
    // before anything else, as opening some is enough to download them. Linux doesn't know such files.
    if !cfg!(target_os = "linux") && fsx::stat(path).is_some_and(|e| e.attrs & CLOUD != 0) {
        return Err(Left::Cloud);
    }
    let plain = |md: std::io::Result<Metadata>| md.ok().filter(Metadata::is_file).ok_or(Left::Unread);
    plain(std::fs::symlink_metadata(path))?;
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    {
        // it may have become a link or a pipe just now
        use std::os::unix::fs::OpenOptionsExt;
        how.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = how.open(path).map_err(|_| Left::Unread)?;
    let md = plain(f.metadata())?;
    // without its number nobody can tell a copy from the same file under another name
    let id = id_of(&f, &md).ok_or(Left::Unread)?;
    let found = Found { path: path.to_path_buf(), size: md.len(), mtime: time_of(&md), id };
    Ok((f, found))
}

fn time_of(md: &Metadata) -> u64 {
    md.modified().map_or(0, crate::fileops::filetime)
}

#[cfg(unix)]
fn id_of(_f: &File, md: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((md.dev(), md.ino()))
}

#[cfg(windows)]
fn id_of(f: &File, _md: &Metadata) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open as long as `f` is, and `i` is where the answer goes.
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut i) }.ok()?;
    let number = (u64::from(i.nFileIndexHigh) << 32) | u64::from(i.nFileIndexLow);
    // a server that doesn't number its files says one of these for all of them
    (number != 0 && number != u64::MAX).then_some((i.dwVolumeSerialNumber.into(), number))
}

type Sum = [u8; 32];

/// Of both ends, or of all of it when it's no longer than those.
fn sum_of_ends(f: &mut File, size: u64) -> std::io::Result<Sum> {
    let mut buf = vec![0; size.min(2 * END) as usize];
    if size <= 2 * END {
        f.read_exact(&mut buf)?;
    } else {
        let (first, last) = buf.split_at_mut(END as usize);
        f.read_exact(first)?;
        f.seek(SeekFrom::End(-(END as i64)))?;
        f.read_exact(last)?;
    }
    Ok(Sha256::digest(&buf).into())
}

// ---------------------------------------------------------------- the search

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Looking,
    Comparing,
    Over,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub stage: Stage,
    /// seen so far
    pub files: usize,
    /// bytes that are settled, and all there are to settle
    pub done: u64,
    pub total: u64,
    /// files that couldn't be read, or changed meanwhile
    pub unread: usize,
    /// files that are only in the cloud
    pub cloud: usize,
}

struct Shared {
    cancel: AtomicBool,
    comparing: AtomicBool,
    over: AtomicBool,
    files: AtomicUsize,
    done: AtomicU64,
    total: AtomicU64,
    unread: AtomicUsize,
    cloud: AtomicUsize,
    found: Mutex<Vec<Group>>,
    ctx: egui::Context,
}

impl Shared {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// A search for duplicates. It ends when this is dropped.
pub struct Scan(Arc<Shared>);

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Scan {
    /// `hidden` and `dots`: hidden items and names that start with a dot count too, as they do in the list.
    pub fn start(places: Vec<Place>, hidden: bool, dots: bool, ctx: egui::Context) -> Scan {
        let s = Arc::new(Shared {
            cancel: AtomicBool::new(false),
            comparing: AtomicBool::new(false),
            over: AtomicBool::new(false),
            files: AtomicUsize::new(0),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            unread: AtomicUsize::new(0),
            cloud: AtomicUsize::new(0),
            found: Mutex::new(Vec::new()),
            ctx,
        });
        let shared = s.clone();
        if !crate::bg::spawn("duplicates", move || run(&Over(shared).0, places, hidden, dots)) {
            s.over.store(true, Ordering::Release);
        }
        Scan(s)
    }

    /// It was ended before it was done.
    pub fn stopped(&self) -> bool {
        self.0.cancelled()
    }

    pub fn cancel(&self) {
        self.0.cancel.store(true, Ordering::Relaxed);
    }

    /// What was found since the last time this was asked.
    pub fn take(&self) -> Vec<Group> {
        std::mem::take(&mut self.0.found.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn progress(&self) -> Progress {
        let s = &self.0;
        // stopped is over at once, whatever a thread is still waiting for
        let stage = if s.over.load(Ordering::Acquire) || s.cancelled() {
            Stage::Over
        } else if s.comparing.load(Ordering::Acquire) {
            Stage::Comparing
        } else {
            Stage::Looking
        };
        let n = |a: &AtomicUsize| a.load(Ordering::Relaxed);
        Progress { stage, files: n(&s.files), done: s.done.load(Ordering::Relaxed), total: s.total.load(Ordering::Relaxed), unread: n(&s.unread), cloud: n(&s.cloud) }
    }
}

/// Says it's over, however that came about.
struct Over(Arc<Shared>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Release);
        self.0.ctx.request_repaint();
    }
}

/// A file as large as another one.
struct Item {
    path: PathBuf,
    size: u64,
    disk: usize,
    /// from reading it
    read: Option<(Found, Sum)>,
}

/// Files that are alike as far as anyone knows, to be compared further. When the last one is read, they part ways.
struct Batch {
    whole: bool,
    left: usize,
    items: Vec<Item>,
}

struct Work {
    /// for each disk, the batch and the place in it of what's to be read next
    queues: Vec<VecDeque<(usize, usize)>>,
    batches: Vec<Batch>,
    /// files not read yet, those someone is at included
    open: usize,
}

fn run(s: &Shared, places: Vec<Place>, hidden: bool, dots: bool) {
    let started = Instant::now();
    // folders on the same disk share its threads
    let mut disks: Vec<(String, usize)> = Vec::new();
    let mut indexes = Vec::new();
    for p in places {
        let key = disk_of(&p.path);
        let disk = disks.iter().position(|d| d.0 == key).unwrap_or_else(|| {
            disks.push((key, usize::MAX));
            disks.len() - 1
        });
        disks[disk].1 = disks[disk].1.min(p.lanes.threads.max(1));
        let before = s.files.load(Ordering::Relaxed);
        let index = Index::build(vec![p.path], vec![p.lanes], p.skip, s.ctx.clone());
        loop {
            let done = index.is_done();
            s.files.store(before + index.count().saturating_sub(index.dirs.load(Ordering::Relaxed)), Ordering::Relaxed);
            if s.cancelled() {
                index.cancel.store(true, Ordering::Relaxed);
                return;
            }
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        indexes.push((index, disk));
    }
    let batches = same_size(s, &indexes, hidden, dots);
    drop(indexes);
    let looked = started.elapsed();
    let mut work = Work { queues: disks.iter().map(|_| VecDeque::new()).collect(), batches: Vec::new(), open: 0 };
    let files: usize = batches.iter().map(Vec::len).sum();
    s.total.store(batches.iter().flatten().map(|i| i.size).sum(), Ordering::Relaxed);
    batches.into_iter().for_each(|b| add(&mut work, b, false));
    s.comparing.store(true, Ordering::Release);
    let work = (Mutex::new(work), Condvar::new());
    std::thread::scope(|scope| {
        for (disk, (_, threads)) in disks.iter().enumerate() {
            for _ in 0..*threads {
                let work = &work;
                scope.spawn(move || {
                    // whatever else reads the disk goes first
                    fsx::background_io();
                    reader(s, work, disk);
                });
            }
        }
    });
    log::info!("duplicates: {} files seen in {looked:?}, {files} of them compared in {:?}", s.files.load(Ordering::Relaxed), started.elapsed() - looked);
}

/// What tells apart the disks that are read at the same time.
fn disk_of(p: &Path) -> String {
    #[cfg(unix)]
    if let Ok(md) = std::fs::metadata(p) {
        return std::os::unix::fs::MetadataExt::dev(&md).to_string();
    }
    crate::bg::lane_of(p)
}

/// The files as large as another one, what frees the most first.
fn same_size(s: &Shared, indexes: &[(Arc<Index>, usize)], hidden: bool, dots: bool) -> Vec<Vec<Item>> {
    // size, index, item
    let mut all: Vec<(u64, usize, u32)> = Vec::new();
    for (n, (index, _)) in indexes.iter().enumerate() {
        let data = index.data.read().unwrap_or_else(PoisonError::into_inner);
        // a folder comes before what's in it
        let mut out = vec![false; data.items.len()];
        for (i, it) in data.items.iter().enumerate() {
            if it.parent == NO_PARENT {
                continue;
            }
            let dir = it.attrs & A_DIR != 0;
            let unseen = (!hidden && it.attrs & (A_HIDDEN | A_SYSTEM) != 0) || (!dots && fsx::is_dot_name(data.name(i as u32)));
            // what's in a bin is on its way out, and no copy to rely on
            out[i] = out[it.parent as usize] || unseen || (dir && crate::recycle::is_bin(&data.full_path(i as u32)));
            // off Windows only links have this
            if out[i] || dir || it.size == 0 || (cfg!(unix) && it.attrs & A_REPARSE != 0) {
                continue;
            }
            if it.attrs & CLOUD != 0 {
                s.cloud.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            all.push((it.size, n, i as u32));
        }
    }
    all.sort_unstable();
    let mut batches = Vec::new();
    for same in all.chunk_by(|a, b| a.0 == b.0).filter(|c| c.len() > 1) {
        if s.cancelled() {
            return Vec::new();
        }
        // a folder inside another one that's looked through has its files twice
        let mut seen = HashSet::new();
        let mut items = Vec::with_capacity(same.len());
        for &(size, n, i) in same {
            let (index, disk) = &indexes[n];
            let path = index.data.read().unwrap_or_else(PoisonError::into_inner).full_path(i);
            if indexes.len() == 1 || seen.insert(path.clone()) {
                items.push(Item { path, size, disk: *disk, read: None });
            }
        }
        if items.len() > 1 {
            batches.push(items);
        }
    }
    batches.sort_by_key(|b| std::cmp::Reverse(b[0].size * (b.len() as u64 - 1)));
    batches
}

/// Queues files to be compared with each other: by their ends behind the others, whole before them, so that a group is
/// settled before the next is begun.
fn add(w: &mut Work, items: Vec<Item>, whole: bool) {
    let b = w.batches.len();
    w.open += items.len();
    for (i, it) in items.iter().enumerate() {
        let q = &mut w.queues[it.disk];
        if whole { q.push_front((b, i)) } else { q.push_back((b, i)) }
    }
    w.batches.push(Batch { whole, left: items.len(), items });
}

/// One of a disk's threads.
fn reader(s: &Shared, (work, more): &(Mutex<Work>, Condvar), disk: usize) {
    let lock = || work.lock().unwrap_or_else(PoisonError::into_inner);
    let mut buf = Vec::new();
    loop {
        let (b, i, path, size, whole, before) = {
            let mut w = lock();
            loop {
                if s.cancelled() || w.open == 0 {
                    more.notify_all();
                    return;
                }
                if let Some((b, i)) = w.queues[disk].pop_front() {
                    let batch = &w.batches[b];
                    let it = &batch.items[i];
                    break (b, i, it.path.clone(), it.size, batch.whole, it.read.as_ref().map(|r| r.0.clone()));
                }
                w = more.wait_timeout(w, Duration::from_millis(100)).unwrap_or_else(PoisonError::into_inner).0;
            }
        };
        let read = if whole { before.and_then(|f| read_whole(s, f, &mut buf)) } else { read_ends(s, &path, size) };
        if s.cancelled() {
            return;
        }
        if read.is_none() {
            // what became of it is nothing this search can say
            s.unread.fetch_add(1, Ordering::Relaxed);
        }
        let mut w = lock();
        w.open -= 1;
        let batch = &mut w.batches[b];
        batch.items[i].read = read;
        batch.left -= 1;
        if batch.left == 0 {
            let items = std::mem::take(&mut batch.items);
            for next in part(s, items, whole) {
                add(&mut w, next, true);
            }
        }
        more.notify_all();
    }
}

fn read_ends(s: &Shared, path: &Path, size: u64) -> Option<(Found, Sum)> {
    match open(path) {
        Ok((mut f, found)) if found.size == size => sum_of_ends(&mut f, size).ok().filter(|_| still(&f, &found)).map(|sum| (found, sum)),
        _ => None,
    }
    .or_else(|| {
        s.done.fetch_add(size, Ordering::Relaxed);
        None
    })
}

fn read_whole(s: &Shared, before: Found, buf: &mut Vec<u8>) -> Option<(Found, Sum)> {
    let mut got = 0;
    let mut read = || {
        let (mut f, now) = open(&before.path).ok().filter(|(_, now)| (now.size, now.mtime, now.id) == (before.size, before.mtime, before.id))?;
        buf.resize(1 << 20, 0);
        let mut sum = Sha256::new();
        loop {
            if s.cancelled() {
                return None;
            }
            match f.read(buf) {
                Ok(0) => break,
                Ok(n) => {
                    sum.update(&buf[..n]);
                    // one that grows isn't followed forever
                    if got + n as u64 > before.size {
                        return None;
                    }
                    got += n as u64;
                    s.done.fetch_add(n as u64, Ordering::Relaxed);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        (got == before.size && still(&f, &now)).then(|| (now, sum.finalize().into()))
    };
    let done = read();
    s.done.fetch_add(before.size - got, Ordering::Relaxed);
    done
}

/// Whether a file is as it was when it was opened.
fn still(f: &File, was: &Found) -> bool {
    f.metadata().is_ok_and(|md| (md.len(), time_of(&md)) == (was.size, was.mtime))
}

/// Files that were read, by what's in them. Gives back those to be read whole; the ones that have been are certain.
fn part(s: &Shared, items: Vec<Item>, whole: bool) -> Vec<Vec<Item>> {
    let mut by_sum: HashMap<Sum, Vec<Item>> = HashMap::new();
    for it in items {
        if let Some((_, sum)) = &it.read {
            by_sum.entry(*sum).or_default().push(it);
        }
    }
    let mut next = Vec::new();
    for mut same in by_sum.into_values() {
        same.sort_by(|a, b| a.path.cmp(&b.path));
        // a file with several names counts once, by the first of them
        let mut numbers: HashMap<u64, Vec<Found>> = HashMap::new();
        let mut twice = 0;
        same.retain(|it| {
            let Some((f, _)) = &it.read else { return false };
            let others = numbers.entry(f.id.1).or_default();
            let new = !others.iter().any(|o| one_file(o, f));
            if new { others.push(f.clone()) } else { twice += it.size }
            new
        });
        let certain = whole || same[0].size <= 2 * END;
        if !whole {
            let settled = if certain || same.len() < 2 { same.iter().map(|i| i.size).sum() } else { 0 };
            s.done.fetch_add(settled + twice, Ordering::Relaxed);
        }
        if same.len() < 2 {
            continue;
        }
        if certain {
            let group = same.into_iter().filter_map(|i| i.read.map(|r| r.0)).collect();
            s.found.lock().unwrap_or_else(PoisonError::into_inner).push(group);
            s.ctx.request_repaint();
        } else {
            next.push(same);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("daleris-dup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, bytes).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn start(folders: &[&Path]) -> Scan {
        let places = folders.iter().map(|p| Place { path: p.to_path_buf(), lanes: Lanes { threads: 4, pace: None }, skip: Skip::default() }).collect();
        Scan::start(places, false, false, egui::Context::default())
    }

    fn wait(s: &Scan) -> Progress {
        let begun = Instant::now();
        while s.progress().stage != Stage::Over {
            assert!(begun.elapsed() < Duration::from_secs(120), "it ends");
            std::thread::sleep(Duration::from_millis(2));
        }
        s.progress()
    }

    /// the groups, each as the names in it, in order
    fn names(groups: &[Group], top: &Path) -> Vec<Vec<String>> {
        let name = |f: &Found| f.path.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/");
        let mut v: Vec<Vec<String>> = groups.iter().map(|g| g.iter().map(name).collect()).collect();
        v.sort();
        v
    }

    fn found(folders: &[&Path], top: &Path) -> (Vec<Vec<String>>, Progress) {
        let s = start(folders);
        let p = wait(&s);
        (names(&s.take(), top), p)
    }

    /// 200 KB that differ from each other only at `at`
    fn long(at: usize, with: u8) -> Vec<u8> {
        let mut v: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        v[at] = with;
        v
    }

    #[test]
    fn copies_are_found_wherever_they_are_and_nothing_else() {
        let d = Dir::new("find");
        d.put("a/one.bin", &long(9, 1));
        d.put("b/c/two.bin", &long(9, 1));
        d.put("small 1", b"hello");
        d.put("small 2", b"hello");
        d.put("small 3", b"hellO");
        d.put("empty 1", b"");
        d.put("empty 2", b"");
        // as large, and the same but for one byte in the middle, where only reading all of it tells
        d.put("middle 1", &long(100_000, 1));
        d.put("middle 2", &long(100_000, 2));
        d.put("exact 1", &long(9, 7)[..2 * END as usize]);
        d.put("exact 2", &long(9, 7)[..2 * END as usize]);
        // on its way out, and not shown
        d.put(".Trash-1000/files/one.bin", &long(9, 1));
        d.put(".hidden", b"hello");
        d.put("#recycle/one.bin", &long(9, 1));
        let (g, p) = found(&[&d.0], &d.0);
        assert_eq!(g, [vec!["a/one.bin", "b/c/two.bin"], vec!["exact 1", "exact 2"], vec!["small 1", "small 2"]]);
        assert_eq!((p.unread, p.cloud), (0, 0));
        assert_eq!(p.done, p.total, "all of it is accounted for");
        // a folder that's in another one looked through doesn't have its files twice
        assert_eq!(found(&[&d.0, &d.0.join("a")], &d.0).0, g);
        // from two folders side by side
        assert_eq!(found(&[&d.0.join("a"), &d.0.join("b")], &d.0).0, [vec!["a/one.bin", "b/c/two.bin"]]);
    }

    #[test]
    fn a_file_with_two_names_is_one_file() {
        let d = Dir::new("links");
        for (name, bytes) in [("small", b"hello".to_vec()), ("long", long(9, 1))] {
            let first = d.put(&format!("{name} 1"), &bytes);
            std::fs::hard_link(&first, d.0.join(format!("{name} 2"))).unwrap();
        }
        let (g, p) = found(&[&d.0], &d.0);
        assert!(g.is_empty(), "{g:?}");
        assert_eq!(p.done, p.total);
        d.put("long 3", &long(9, 1));
        assert_eq!(found(&[&d.0], &d.0).0, [vec!["long 1", "long 3"]], "with a real copy, by its first name");
        // and one that turns out to be the same file as what's kept never goes
        let see = |n: &str| open(&d.0.join(n)).ok().unwrap().1;
        let (may, left) = last_look(&vec![(vec![see("small 1")], vec![see("small 2")])]);
        assert_eq!((may.len(), left.len()), (0, 1));
    }

    #[cfg(unix)]
    #[test]
    fn links_and_pipes_are_never_opened() {
        let d = Dir::new("pipes");
        let one = d.put("one", b"hello");
        std::os::unix::fs::symlink(&one, d.0.join("hello")).unwrap();
        std::os::unix::fs::symlink(&d.0, d.0.join("round")).unwrap();
        let pipe = d.0.join("pipe");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: a path that ends in a zero, for as long as the call takes.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // would wait for someone to write into it
        assert!(open(&pipe).is_err() && open(&d.0.join("hello")).is_err() && open(&d.0).is_err() && open(Path::new("/dev/zero")).is_err());
        assert!(found(&[&d.0], &d.0).0.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn one_that_cant_be_read_is_counted() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new("locked");
        for n in ["1", "2", "3"] {
            d.put(n, b"hello");
        }
        std::fs::set_permissions(d.0.join("2"), std::fs::Permissions::from_mode(0)).unwrap();
        // root reads everything, as in a container
        if File::open(d.0.join("2")).is_ok() {
            eprintln!("skipped: this user may read everything");
            return;
        }
        let (g, p) = found(&[&d.0], &d.0);
        assert_eq!((g, p.unread, p.done), (vec![vec!["1".to_string(), "3".to_string()]], 1, p.total));
    }

    #[test]
    fn what_changed_since_is_left_alone_and_the_last_copy_never_goes() {
        let d = Dir::new("last");
        let group = |n: &str| -> Group {
            for c in ["a", "b", "c"] {
                d.put(&format!("{n}/{c}"), b"hello");
            }
            let s = start(&[&d.0.join(n)]);
            wait(&s);
            s.take().remove(0)
        };
        let plan = |g: &Group| vec![(vec![g[0].clone()], g[1..].to_vec())];
        // as they were: all may
        let g = group("same");
        assert_eq!(last_look(&plan(&g)), (vec![g[1].path.clone(), g[2].path.clone()], vec![]));
        assert_eq!(only(&plan(&g), &[g[2].path.clone()])[0].1.len(), 1);
        assert!(only(&plan(&g), &[g[0].path.clone()]).is_empty());
        // one that was written to since, as large as before
        let g = group("written");
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::write(&g[1].path, b"HELLO").unwrap();
        File::options().write(true).open(&g[1].path).unwrap().set_modified(later).unwrap();
        assert_eq!(last_look(&plan(&g)), (vec![g[2].path.clone()], vec![g[1].path.clone()]));
        // the one to keep is gone, or another: nothing goes
        let g = group("gone");
        std::fs::remove_file(&g[0].path).unwrap();
        assert_eq!(last_look(&plan(&g)).0, Vec::<PathBuf>::new());
        std::fs::write(&g[0].path, b"other").unwrap();
        File::options().write(true).open(&g[0].path).unwrap().set_modified(later).unwrap();
        assert_eq!(last_look(&plan(&g)).0, Vec::<PathBuf>::new());
        // with a second one that stays, that one counts
        let two = vec![(g[..2].to_vec(), g[2..].to_vec())];
        assert_eq!(last_look(&two).0, [g[2].path.clone()]);
        assert_eq!(last_look(&vec![(Vec::new(), g.clone())]).0, Vec::<PathBuf>::new(), "without one that stays none goes");
    }

    #[test]
    fn choosing_always_leaves_one() {
        let at = |p: &str| PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR));
        let f = |p: &str, mtime| Found { path: at(p), size: 1, mtime, id: (1, mtime) };
        let g = [f("/a/x", 2), f("/b/x", 3), f("/b/y", 1), f("/bc/x", 3)];
        assert_eq!(to_go(&g, &Keep::Newest), [true, false, true, true], "of two as new, the first");
        assert_eq!(to_go(&g, &Keep::Oldest), [true, true, false, true]);
        assert_eq!(to_go(&g, &Keep::In(at("/b"))), [true, false, false, true]);
        assert_eq!(to_go(&g, &Keep::In(at("/z"))), [false; 4], "none is there, so none goes");
        assert_eq!(to_go(&g[1..3], &Keep::In(at("/b"))), [false; 2]);
    }

    #[test]
    fn it_stops_at_once() {
        let d = Dir::new("stop");
        let big = vec![7u8; 48 << 20];
        for n in 0..4 {
            d.put(&n.to_string(), &big);
        }
        let s = start(&[&d.0]);
        let begun = Instant::now();
        while s.progress().stage == Stage::Looking && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let stopped = Instant::now();
        s.cancel();
        assert_eq!(s.progress().stage, Stage::Over);
        // and the threads let go of the files soon after, without finding anything more
        while Arc::strong_count(&s.0) > 1 && stopped.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(stopped.elapsed() < Duration::from_secs(3), "took {:?}", stopped.elapsed());
        assert!(s.take().is_empty());
    }

    /// Not a test: how long 50 000 files take. `cargo test how_long_50_000 -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_long_50_000_files_take() {
        let d = Dir::new("many");
        // 4 KB to 260 KB, every fifth a copy of another
        for n in 0..50_000u32 {
            let what = if n % 5 == 4 { n - 1 } else { n };
            let mut b = vec![(what % 256) as u8; 4096 + (what as usize % 64) * 4096];
            b[..4].copy_from_slice(&what.to_le_bytes());
            d.put(&format!("{}/{n}.bin", n / 200), &b);
        }
        for round in ["just written", "again"] {
            let begun = Instant::now();
            let s = start(&[&d.0]);
            let p = wait(&s);
            eprintln!("{round}: {} files, {} of the same size, {} groups in {:?}", p.files, crate::util::fmt_size(p.total), s.take().len(), begun.elapsed());
        }
    }
}
