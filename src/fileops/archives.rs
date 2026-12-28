//! Taking things out of archives, and packing a ZIP; `packing` has the other formats. Like the other jobs these can be
//! paused, stopped and taken back.

use super::*;
use crate::archive::{self, Archive, Format, Found, Out, Problem};
use std::collections::{BTreeMap, HashSet};
use crate::i18n::tx;
use std::io::Write;

/// Where an item goes.
struct Target {
    dst: PathBuf,
    /// which of the items the person chose it belongs to
    item: usize,
    replace: bool,
}

/// What everyone who takes things out of an archive shares.
struct Unpacking<'a> {
    job: &'a Job,
    archive: &'a Archive,
    targets: &'a BTreeMap<usize, Target>,
    zone: Option<Vec<u8>>,
    /// over with, whether it worked or not
    done: Mutex<HashSet<usize>>,
}

/// Writes what's read. Each reader has one.
struct Writer<'a> {
    all: &'a Unpacking<'a>,
    now: Option<Now>,
}

struct Now {
    i: usize,
    file: std::fs::File,
    path: PathBuf,
    written: u64,
}

/// The error that ends the reading, for a job that was stopped.
fn stop() -> std::io::Error {
    std::io::ErrorKind::Interrupted.into()
}

impl Job {
    /// False once it was stopped. Waits while it's paused.
    pub(super) fn goes_on(&self) -> bool {
        while self.paused() && !self.cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.cancelled()
    }

    fn all_over(&self) {
        self.items.iter().for_each(|i| i.over.store(true, Ordering::Relaxed));
    }

    /// Asks for the password of an archive. False if there's none to be had.
    fn asks_password(&self, file: &Path, wrong: bool, ask: &dyn Fn(Question) -> Answer) -> bool {
        match ask(Question::Password { file: file.to_path_buf(), wrong }) {
            Answer::Password(p) => {
                archive::set_password(file, &p);
                true
            }
            _ => {
                self.cancel();
                false
            }
        }
    }

    /// Copies out of archives.
    pub(super) fn unpack(&self, ask: &dyn Fn(Question) -> Answer) {
        let Some(dest) = self.dest.clone() else { return };
        let mut by_archive: BTreeMap<PathBuf, Vec<(usize, String)>> = BTreeMap::new();
        for (i, src) in self.sources.iter().enumerate() {
            match archive::of(src) {
                Some((file, inside)) => by_archive.entry(file).or_default().push((i, inside)),
                None => self.fail(src, &reason(src, &std::io::ErrorKind::NotFound.into())),
            }
        }
        // a new folder for them is made too, and goes again when it's all taken back
        let new = std::fs::create_dir(&dest);
        if let Err(e) = &new && !dest.is_dir() {
            self.fail(&dest, &reason(&dest, e));
            return self.all_over();
        }
        if let (Ok(()), Some(up), Some(name)) = (new, dest.parent(), dest.file_name()) {
            let dir = Folder { src: up.to_path_buf(), dst: up.to_path_buf(), fresh: false, elsewhere: AtomicBool::new(true), parent: None, left: AtomicUsize::new(0), kept: AtomicBool::new(false), item: 0, one: OnceLock::new() };
            self.made.lock().unwrap().push(Made { dir: Arc::new(dir), name: name.into(), as_name: None, len: 0, how: How::Folder });
        }
        let mut rule = None;
        for (file, parts) in by_archive {
            if self.cancelled() {
                break;
            }
            self.unpack_one(&file, &parts, &dest, &mut rule, ask);
        }
        self.all_over();
    }

    fn unpack_one(&self, file: &Path, parts: &[(usize, String)], dest: &Path, rule: &mut Option<Choice>, ask: &dyn Fn(Question) -> Answer) {
        let mut a = loop {
            match archive::open(file) {
                Ok(a) => break a,
                Err(Problem::Password { wrong }) => {
                    if !self.asks_password(file, wrong, ask) {
                        return;
                    }
                }
                Err(p) => return self.fail(file, &p.say()),
            }
        };
        let listed = a.clone();
        let Some((targets, links)) = self.plan(&listed, file, parts, dest, rule, ask) else { return };
        self.counted.store(true, Ordering::Relaxed);
        let zone = archive::from_elsewhere(file);
        let mut done = HashSet::new();
        loop {
            let left: HashSet<usize> = targets.keys().copied().filter(|i| !done.contains(i)).collect();
            if left.is_empty() || self.cancelled() {
                break;
            }
            let all = Unpacking { job: self, archive: &a, targets: &targets, zone: zone.clone(), done: Mutex::new(done) };
            let read = a.check(&left.iter().copied().collect::<Vec<_>>()).and_then(|()| all.run(&left));
            done = all.done.into_inner().unwrap();
            match read {
                Ok(()) => {
                    // an archive that's cut short can end without a word
                    for i in left.iter().filter(|i| !done.contains(i)) {
                        self.fail(&targets[i].dst, tr("The archive ends before it"));
                    }
                    break;
                }
                Err(Problem::Password { wrong }) => {
                    if !self.asks_password(file, wrong, ask) {
                        return;
                    }
                    match archive::open(file) {
                        Ok(b) => a = b,
                        Err(p) => return self.fail(file, &p.say()),
                    }
                }
                Err(Problem::Stopped(_)) if self.cancelled() => break,
                Err(p) => {
                    for i in left.iter().filter(|i| !done.contains(i)) {
                        self.fail(&targets[i].dst, &p.say());
                    }
                    break;
                }
            }
        }
        if !self.cancelled() {
            for (link, t) in links {
                match make_link(link, &t) {
                    Ok(()) => self.unpacked(link, &a, &t, 0),
                    Err(e) => self.fail(&t.dst, &reason(&t.dst, &e)),
                }
            }
            if a.damaged {
                self.fail(file, tr(archive::DAMAGED));
            }
        }
    }

    /// Notes what came out, for taking it back. The archive goes on being its original.
    fn unpacked(&self, f: &Found, a: &Archive, t: &Target, len: u64) {
        let src = f.path.split('/').fold(a.file().to_path_buf(), |p, part| p.join(part));
        let dir = Folder { src: src.parent().unwrap_or(&src).to_path_buf(), dst: t.dst.parent().unwrap_or(&t.dst).to_path_buf(), fresh: false, elsewhere: AtomicBool::new(true), parent: None, left: AtomicUsize::new(0), kept: AtomicBool::new(false), item: t.item, one: OnceLock::new() };
        self.made.lock().unwrap().push(Made { dir: Arc::new(dir), name: src.file_name().unwrap_or_default().into(), as_name: t.dst.file_name().map(Into::into), len, how: How::Unpacked });
    }

    /// Makes the folders, asks about every name that's taken, and says where each item goes. None when it was stopped.
    #[allow(clippy::type_complexity)]
    fn plan<'a>(&self, a: &'a Archive, file: &Path, parts: &[(usize, String)], dest: &Path, rule: &mut Option<Choice>, ask: &dyn Fn(Question) -> Answer) -> Option<(BTreeMap<usize, Target>, Vec<(&'a Found, Target)>)> {
        let folder = |dst: &Path, src: PathBuf, fresh: bool| Arc::new(Folder { src, dst: dst.to_path_buf(), fresh, elsewhere: AtomicBool::new(true), parent: None, left: AtomicUsize::new(0), kept: AtomicBool::new(false), item: 0, one: OnceLock::new() });
        // by the way from the archive's top: a second one of a name takes the place of the first
        let mut files: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
        let mut dirs: BTreeMap<String, usize> = BTreeMap::new();
        for (item, inside) in parts {
            let cut = inside.rfind('/').map_or(0, |i| i + 1);
            let below = a.below(inside);
            if below.is_empty() {
                self.fail(&file.join(inside), tr("There's no such folder in the archive"));
            }
            for i in below {
                let f = &a.items[i];
                for (at, _) in f.path.match_indices('/').filter(|(at, _)| *at > cut) {
                    dirs.entry(f.path[..at].to_string()).or_insert(cut);
                }
                if f.dir {
                    dirs.insert(f.path.clone(), cut);
                } else {
                    files.insert(f.path.clone(), (i, *item, cut));
                }
            }
        }
        let place = |path: &str, cut: usize| path[cut..].split('/').fold(dest.to_path_buf(), |p, part| p.join(part));
        let mut fresh: HashSet<PathBuf> = HashSet::new();
        // folders that couldn't be made, and why, which goes for everything in them too
        let mut wrong: BTreeMap<PathBuf, String> = BTreeMap::new();
        let mut made = self.made.lock().unwrap();
        for (path, cut) in &dirs {
            let dst = place(path, *cut);
            let (Some(up), Some(name)) = (dst.parent(), dst.file_name()) else { continue };
            let how = match std::fs::create_dir(&dst) {
                Ok(()) => {
                    fresh.insert(dst.clone());
                    How::Folder
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dst.is_dir() => How::Merged,
                Err(e) => {
                    drop(made);
                    let why = wrong.get(up).cloned().unwrap_or_else(|| reason(&dst, &e));
                    self.fail(&dst, &why);
                    wrong.insert(dst, why);
                    made = self.made.lock().unwrap();
                    continue;
                }
            };
            made.push(Made { dir: folder(up, file.join(path).parent().unwrap_or(file).to_path_buf(), false), name: name.into(), as_name: None, len: 0, how });
        }
        drop(made);
        let (mut targets, mut links) = (BTreeMap::new(), Vec::new());
        // names the archive needs itself, which "keep both" can't have; some drives don't tell case apart
        let key = |p: &Path| p.to_string_lossy().to_lowercase();
        let mut spoken: HashSet<String> = files.iter().map(|(path, (_, _, cut))| key(&place(path, *cut))).collect();
        for (path, (i, item, cut)) in files {
            let f = &a.items[i];
            let mut dst = place(&path, cut);
            let cant = dst.parent().and_then(|p| wrong.get(p)).cloned().or_else(|| f.link.as_ref().and_then(|_| cant_link(f)).map(Into::into));
            if let Some(why) = cant {
                self.fail(&dst, &why);
                continue;
            }
            let mut replace = false;
            if let Some(there) = dst.parent().filter(|p| !fresh.contains(*p)).and_then(|_| std::fs::symlink_metadata(&dst).ok()) {
                let there_side = Side { size: if there.is_dir() { 0 } else { there.len() }, modified: there.modified().ok().map(filetime), is_dir: there.is_dir() };
                let by = Taken { from: Side { size: f.size, modified: (f.mtime > 0).then_some(f.mtime), is_dir: false }, there: there_side };
                match self.settle(rule, &dst, &by, ask)? {
                    Some(Then::Replace) => replace = true,
                    Some(_) => {
                        dst = free_name_but(dst.parent().unwrap_or(dest), dst.file_name().unwrap_or_default(), &|p| spoken.contains(&key(p)));
                        spoken.insert(key(&dst));
                    }
                    None => {
                        self.outcome.lock().unwrap().skipped += 1;
                        continue;
                    }
                }
            }
            if f.link.is_some() {
                links.push((f, Target { dst, item, replace }));
                continue;
            }
            self.files_total.fetch_add(1, Ordering::Relaxed);
            self.bytes_total.fetch_add(f.size, Ordering::Relaxed);
            let chosen = &self.items[item];
            chosen.total.fetch_add(f.size, Ordering::Relaxed);
            let _ = chosen.dst.set(path[cut..].split_once('/').map_or_else(|| dst.clone(), |(top, _)| dest.join(top)));
            targets.insert(i, Target { dst, item, replace });
        }
        Some((targets, links))
    }
}

impl Unpacking<'_> {
    fn run(&self, wanted: &HashSet<usize>) -> Result<(), Problem> {
        if !self.archive.in_parallel() || wanted.len() < 2 {
            return self.archive.extract(wanted, &mut Writer { all: self, now: None });
        }
        let mut order: Vec<usize> = wanted.iter().copied().collect();
        order.sort_unstable();
        let next = AtomicUsize::new(0);
        let wrong: Mutex<Option<Problem>> = Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..self.job.lanes().0.min(order.len()) {
                s.spawn(|| {
                    let mut w = Writer { all: self, now: None };
                    while wrong.lock().unwrap().is_none() {
                        let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                        if let Err(p) = self.archive.extract(&HashSet::from([i]), &mut w) {
                            wrong.lock().unwrap().get_or_insert(p);
                        }
                    }
                });
            }
        });
        wrong.into_inner().unwrap().map_or(Ok(()), Err)
    }
}

/// A reader can end in the middle of a file without a word to the writer: a damaged RAR, or a disk that fails.
impl Drop for Writer<'_> {
    fn drop(&mut self) {
        self.throw_away();
    }
}

impl Writer<'_> {
    /// The file that's begun and won't be finished.
    fn throw_away(&mut self) {
        if let Some(Now { file, path, .. }) = self.now.take() {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }

    fn over(&self, i: usize) {
        self.all.job.files_done.fetch_add(1, Ordering::Relaxed);
        self.all.done.lock().unwrap().insert(i);
    }

    /// One item couldn't be written. A full disk ends it all, as every other would fail too.
    fn give_up(&mut self, i: usize, e: std::io::Error) -> std::io::Result<()> {
        self.throw_away();
        if e.kind() == std::io::ErrorKind::StorageFull {
            return Err(e);
        }
        let dst = &self.all.targets[&i].dst;
        self.all.job.fail(dst, &reason(dst, &e));
        self.over(i);
        Ok(())
    }

    fn finish(&self, n: &Now) -> std::io::Result<()> {
        let (t, f) = (&self.all.targets[&n.i], &self.all.archive.items[n.i]);
        #[cfg(unix)]
        if let Some(mode) = f.mode.filter(|m| *m != 0) {
            // whatever it says, this person can read and change it
            n.file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode | 0o600))?;
        }
        if let Some(z) = &self.all.zone {
            archive::mark(&n.path, z);
        }
        if f.mtime > 0 {
            let since = Duration::from_nanos(f.mtime.saturating_sub(crate::fscommon::UNIX_EPOCH_AS_FILETIME_SECS * 10_000_000).saturating_mul(100));
            let _ = n.file.set_times(std::fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + since));
        }
        if t.replace {
            rename_over(&n.path, &t.dst)?;
        }
        Ok(())
    }
}

impl Out for Writer<'_> {
    fn begin(&mut self, i: usize) -> std::io::Result<bool> {
        let (job, Some(t)) = (self.all.job, self.all.targets.get(&i)) else { return Ok(false) };
        if !job.goes_on() {
            return Err(stop());
        }
        job.items[t.item].begun.store(true, Ordering::Relaxed);
        let name = t.dst.file_name().unwrap_or_default();
        *job.current.lock().unwrap() = name.to_os_string();
        let path = if t.replace { part_beside(&t.dst) } else { t.dst.clone() };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => {
                self.now = Some(Now { i, file, path, written: 0 });
                Ok(true)
            }
            Err(e) => self.give_up(i, e).map(|()| false),
        }
    }

    fn data(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let job = self.all.job;
        if !job.goes_on() {
            self.throw_away();
            return Err(stop());
        }
        let Some(n) = &mut self.now else { return Ok(()) };
        let i = n.i;
        n.written += bytes.len() as u64;
        // one that goes on and on would fill the disk
        let done = if n.written > self.all.archive.items[i].size.max(1 << 20) { Err(std::io::Error::other(tr("There's more in it than the archive says"))) } else { n.file.write_all(bytes) };
        if let Err(e) = done {
            return self.give_up(i, e);
        }
        job.bytes_done.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        job.items[self.all.targets[&i].item].done.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        job.sample();
        Ok(())
    }

    fn end(&mut self) -> std::io::Result<()> {
        let Some(n) = self.now.take() else { return Ok(()) };
        let i = n.i;
        if let Err(e) = self.finish(&n) {
            self.now = Some(n);
            return self.give_up(i, e);
        }
        let (t, f) = (&self.all.targets[&i], &self.all.archive.items[i]);
        drop(n.file);
        self.all.job.unpacked(f, self.all.archive, t, n.written);
        self.over(i);
        Ok(())
    }

    fn failed(&mut self, i: usize, why: &str) -> std::io::Result<()> {
        self.give_up(i, std::io::Error::other(why.to_string()))
    }
}

/// Why a link stays in the archive, if it does. Only one that leads to something beside it or further down comes out:
/// another could have the next file written through it end up anywhere.
fn cant_link(f: &Found) -> Option<&'static str> {
    let to = f.link.as_deref().unwrap_or_default();
    let mut depth = f.path.matches('/').count() as i64;
    let inside = !to.is_empty() && !to.starts_with('/') && to.split('/').all(|p| {
        depth += match p {
            "" | "." => 0,
            ".." => -1,
            _ => 1,
        };
        depth >= 0
    });
    if to.is_empty() || cfg!(windows) {
        return Some(tr("It's a link, which can't be taken out of the archive"));
    }
    (!inside).then(|| tr("It's a link that leads out of the archive"))
}

/// A link as it was packed, once everything else is there.
#[cfg(unix)]
fn make_link(f: &Found, t: &Target) -> std::io::Result<()> {
    let to = f.link.as_deref().unwrap_or_default();
    if !t.replace {
        return std::os::unix::fs::symlink(to, &t.dst);
    }
    let part = part_beside(&t.dst);
    std::os::unix::fs::symlink(to, &part)?;
    rename_over(&part, &t.dst).inspect_err(|_| drop(std::fs::remove_file(&part)))
}

/// `cant_link` lets none through here.
#[cfg(not(unix))]
fn make_link(_: &Found, _: &Target) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Whether `dst` is still as it was when it came out of the archive, so that taking it back loses nothing.
pub(super) fn is_as_unpacked(src: &Path, dst: &Path, md: &std::fs::Metadata, len: u64) -> bool {
    let near = |a: u64, b: u64| a.abs_diff(b) <= 20_000_000;
    let Some(p) = archive::of(src).and_then(|(file, inside)| archive::open(&file).ok()?.found(&inside)) else { return false };
    if p.link.is_some() || md.is_symlink() {
        return p.link.is_some_and(|to| std::fs::read_link(dst).is_ok_and(|l| l == Path::new(&to)));
    }
    md.len() == len && p.size == len && (p.mtime == 0 || md.modified().is_ok_and(|t| near(filetime(t), p.mtime)))
}

// ---------------------------------------------------------------- packing

/// A file up to this size is packed in memory, by one of many; a bigger one straight into the ZIP.
/// ponytail: so big files go one after the other. Packing them in blocks at the same time would use every core for one
/// too, which needs a deflate that can put blocks together.
pub(super) const IN_MEMORY: u64 = 16 << 20;

/// A ZIP doesn't say how its password is written, and each program takes another code page for what isn't ASCII.
pub const ODD_PASSWORD: &str = tx("In a ZIP, programs read letters like ä or é in a password differently, so some couldn't open it. Leave them out, or make a 7z, which takes any letter");

pub(super) struct ToPack {
    pub path: PathBuf,
    /// with `/` between the parts
    pub name: String,
    /// for a tar on Unix, which takes names that aren't Unicode: the name just as it is
    pub raw: Option<PathBuf>,
    pub item: usize,
    pub md: std::fs::Metadata,
}

impl ToPack {
    /// Pictures, films, music and archives are packed already, and only take time.
    pub fn is_packed(&self) -> bool {
        use crate::util::Kind as K;
        let ending = crate::util::ext_of(&self.name, false);
        matches!(crate::util::kind_of(&ending, false), K::Image | K::Video | K::Audio | K::Archive) && !matches!(ending.as_str(), "bmp" | "svg" | "tif" | "tiff" | "wav" | "aiff" | "ico" | "tar")
    }
}

/// `name`, or with a number when something in the archive has it: things from several folders can be called the same, and
/// names that aren't Unicode can become the same.
fn unlike(taken: &mut HashSet<String>, name: String) -> String {
    if taken.insert(name.clone()) {
        return name;
    }
    let cut = name.rfind('/').map_or(0, |i| i + 1);
    let (stem, ending) = name.split_at(name[cut..].rfind('.').filter(|i| *i > 0).map_or(name.len(), |i| cut + i));
    (2..).map(|n| format!("{stem} ({n}){ending}")).find(|n| taken.insert(n.clone())).unwrap()
}

impl Job {
    /// Packs the items into the archive `dest`, which only gets its name once it's whole.
    pub(super) fn pack(&self) {
        let Some(dest) = self.dest.clone() else { return };
        let part = part_beside(&dest);
        match self.pack_into(&part, &dest) {
            Ok(()) => {}
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                if !self.cancelled() {
                    self.fail(&dest, &reason(&dest, &e));
                }
            }
        }
        self.all_over();
    }

    fn pack_into(&self, part: &Path, dest: &Path) -> std::io::Result<()> {
        let format = archive::format(&dest.file_name().unwrap_or_default().to_string_lossy());
        if format == Some(Format::Zip) && self.packing.password.as_ref().is_some_and(|w| !w.is_ascii()) {
            return Err(std::io::Error::other(tr(ODD_PASSWORD)));
        }
        let list = self.to_pack(cfg!(unix) && matches!(format, Some(Format::Tar(_))));
        let left_out = self.outcome.lock().unwrap().failed.len();
        self.counted.store(true, Ordering::Relaxed);
        for i in &self.items {
            let _ = i.dst.set(dest.to_path_buf());
        }
        if list.is_empty() && left_out == 0 && !self.cancelled() {
            return Err(std::io::Error::other(tr("There's nothing in it to compress")));
        }
        let out = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(part)?;
        let file = match format {
            Some(Format::SevenZ) => self.pack_7z(out, &list)?,
            // nobody may take one for locked that can't be
            Some(Format::Tar(_) | Format::Rar) if self.packing.password.is_some() => return Err(std::io::ErrorKind::Unsupported.into()),
            Some(Format::Tar(packed)) => self.pack_tar(out, &list, packed)?,
            Some(Format::Zip) => self.pack_zip(out, &list)?,
            Some(Format::Rar) | None => return Err(std::io::ErrorKind::Unsupported.into()),
        };
        if self.cancelled() {
            return Err(stop());
        }
        let len = file.metadata()?.len();
        drop(file);
        if self.outcome.lock().unwrap().failed.len() - left_out >= list.len() {
            // nothing got in, which has been said
            return std::fs::remove_file(part);
        }
        rename_no_replace(part, dest)?;
        let up = dest.parent().unwrap_or(dest).to_path_buf();
        let dir = Folder { src: up.clone(), dst: up, fresh: false, elsewhere: AtomicBool::new(true), parent: None, left: AtomicUsize::new(0), kept: AtomicBool::new(false), item: 0, one: OnceLock::new() };
        self.made.lock().unwrap().push(Made { dir: Arc::new(dir), name: dest.file_name().unwrap_or_default().into(), as_name: None, len, how: How::Packed });
        Ok(())
    }

    fn pack_zip(&self, out: std::fs::File, list: &[ToPack]) -> std::io::Result<std::fs::File> {
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::with_capacity(1 << 20, out));
        let small: Vec<&ToPack> = list.iter().filter(|f| f.md.is_dir() || f.md.len() <= IN_MEMORY).collect();
        let next = AtomicUsize::new(0);
        // a few at a time are kept waiting, so a slow disk doesn't fill the memory
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<Vec<u8>>>(16);
        std::thread::scope(|s| -> std::io::Result<()> {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(small.len()) {
                let (tx, small, next) = (tx.clone(), &small, &next);
                s.spawn(move || {
                    while let Some(f) = small.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let mut one = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                        let packed = self.pack_file(f, &mut one).and_then(|()| Ok(one.finish().map_err(std::io::Error::other)?.into_inner()));
                        if self.cancelled() || tx.send(self.or_failed(f, packed)).is_err() {
                            return;
                        }
                    }
                });
            }
            drop(tx);
            for bytes in rx.iter().flatten() {
                let mut one = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(std::io::Error::other)?;
                zip.raw_copy_file(one.by_index_raw(0).map_err(std::io::Error::other)?).map_err(zip_io)?;
            }
            drop(rx);
            Ok(())
        })?;
        for f in list.iter().filter(|f| !f.md.is_dir() && f.md.len() > IN_MEMORY) {
            let packed = match self.pack_file(f, &mut zip) {
                Err(e) if e.kind() == std::io::ErrorKind::StorageFull => return Err(e),
                packed => packed,
            };
            if self.cancelled() {
                return Err(stop());
            }
            if self.or_failed(f, packed).is_none() {
                let _ = zip.abort_file();
            }
        }
        if self.cancelled() {
            return Err(stop());
        }
        zip.finish().map_err(zip_io)?.into_inner().map_err(|e| e.into_error())
    }

    /// Everything there is to pack, counted. `links`: as links, instead of what they lead to.
    fn to_pack(&self, links: bool) -> Vec<ToPack> {
        let mut out = Vec::new();
        let (mut taken, mut raws) = (HashSet::new(), HashSet::new());
        for (item, src) in self.sources.iter().enumerate() {
            let own = src.file_name().unwrap_or_default();
            let name = own.to_string_lossy().into_owned();
            // a number is never put after a name that isn't Unicode as it is, so no two become the same
            let as_it_is = links && raws.insert(own) && (taken.insert(name.clone()) || own.to_str().is_none());
            let mut open = vec![if as_it_is { (src.clone(), name, Some(PathBuf::from(own))) } else { (src.clone(), unlike(&mut taken, name), None) }];
            while let Some((path, name, raw)) = open.pop() {
                if !self.goes_on() {
                    return out;
                }
                // what a link leads to is packed, except a folder, which could lead round in a circle
                let md = match std::fs::symlink_metadata(&path).and_then(|m| if m.file_type().is_symlink() && !links { std::fs::metadata(&path).map(|t| (t, true)) } else { Ok((m, false)) }) {
                    Ok((m, true)) if m.is_dir() => {
                        self.fail(&path, tr("It's a link to a folder, and what it leads to isn't packed"));
                        continue;
                    }
                    Ok((m, _)) => m,
                    Err(e) => {
                        self.fail(&path, &reason(&path, &e));
                        continue;
                    }
                };
                if md.is_dir() {
                    match std::fs::read_dir(&path) {
                        Ok(rd) => open.extend(rd.filter_map(|e| e.map_err(|e| self.fail(&path, &reason(&path, &e))).ok()).map(|e| {
                            let own = e.file_name();
                            let in_archive = format!("{name}/{}", own.to_string_lossy());
                            let raw = raw.as_ref().map(|r| r.join(&own));
                            (e.path(), if own.to_str().is_some() || raw.is_some() { in_archive } else { unlike(&mut taken, in_archive) }, raw)
                        })),
                        Err(e) => self.fail(&path, &reason(&path, &e)),
                    }
                } else if md.is_file() || md.is_symlink() {
                    self.files_total.fetch_add(1, Ordering::Relaxed);
                    self.bytes_total.fetch_add(md.len(), Ordering::Relaxed);
                    self.items[item].total.fetch_add(md.len(), Ordering::Relaxed);
                } else {
                    self.fail(&path, tr("It's neither a file nor a folder, so it can't be packed"));
                    continue;
                }
                out.push(ToPack { path, name, raw, item, md });
            }
        }
        out
    }

    pub(super) fn or_failed<T>(&self, f: &ToPack, packed: std::io::Result<T>) -> Option<T> {
        if !f.md.is_dir() {
            self.files_done.fetch_add(1, Ordering::Relaxed);
        }
        packed.map_err(|e| if !self.cancelled() { self.fail(&f.path, &reason(&f.path, &e)) }).ok()
    }

    fn pack_file<W: Write + std::io::Seek>(&self, f: &ToPack, zip: &mut zip::ZipWriter<W>) -> std::io::Result<()> {
        let changed = f.md.modified().ok();
        let mut o = zip::write::FileOptions::<zip::write::ExtendedFileOptions>::default().large_file(f.md.len() >= 0xF000_0000);
        o = if f.is_packed() {
            o.compression_method(zip::CompressionMethod::Stored)
        } else {
            o.compression_method(zip::CompressionMethod::Deflated).compression_level(Some([1, 6, 9][self.packing.strength]))
        };
        if let Some(word) = &self.packing.password {
            o = o.with_aes_encryption(zip::AesMode::Aes256, word);
        }
        #[cfg(unix)]
        {
            o = o.unix_permissions(std::os::unix::fs::PermissionsExt::mode(&f.md.permissions()) & 0o777);
        }
        if let Some(t) = changed {
            let l = crate::util::filetime_local(filetime(t));
            let secs = t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            if let Ok(at) = zip::DateTime::from_date_and_time(l.year.clamp(1980, 2107) as u16, l.month as u8, l.day as u8, l.hour as u8, l.minute as u8, (secs % 60) as u8) {
                o = o.last_modified_time(at);
            }
            // the same in universal time, which is right in any other zone too
            if let Ok(secs) = u32::try_from(secs) {
                o = o.with_extended_timestamp(Some(secs), None, None).map_err(zip_io)?;
            }
        }
        if f.md.is_dir() {
            return zip.add_directory(f.name.as_str(), o).map_err(zip_io);
        }
        self.taking_up(f);
        let mut from = std::fs::File::open(&f.path)?;
        zip.start_file(f.name.as_str(), o).map_err(zip_io)?;
        let mut buf = vec![0u8; 256 << 10];
        loop {
            if !self.goes_on() {
                return Err(stop());
            }
            let n = std::io::Read::read(&mut from, &mut buf)?;
            if n == 0 {
                return Ok(());
            }
            zip.write_all(&buf[..n])?;
            self.packed(f.item, n as u64);
        }
    }

    pub(super) fn taking_up(&self, f: &ToPack) {
        self.items[f.item].begun.store(true, Ordering::Relaxed);
        *self.current.lock().unwrap() = f.path.file_name().unwrap_or_default().to_os_string();
    }

    pub(super) fn packed(&self, item: usize, bytes: u64) {
        self.bytes_done.fetch_add(bytes, Ordering::Relaxed);
        self.items[item].done.fetch_add(bytes, Ordering::Relaxed);
        self.sample();
    }
}

/// The disk's own error out of the library's, as a full disk has to be told apart.
fn zip_io(e: zip::result::ZipError) -> std::io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        e => std::io::Error::other(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::{scratch, zip_of};

    fn run(job: &Job, answers: &[Answer]) -> Vec<String> {
        let left = Mutex::new(answers.iter().cloned().rev().collect::<Vec<_>>());
        job.run(&|_| left.lock().unwrap().pop().expect("a question nobody expected"));
        job.progress().failed
    }
    fn read(p: PathBuf) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    #[test]
    fn packs_and_takes_out_again_and_takes_both_back() {
        let d = scratch("round");
        std::fs::create_dir_all(d.join("src/deep/empty")).unwrap();
        for i in 0..40 {
            std::fs::write(d.join(format!("src/deep/f{i} ü.txt")), format!("text {i} ").repeat(i * 500)).unwrap();
        }
        std::fs::write(d.join("one.jpg"), "not packed again").unwrap();
        // one past what's packed in memory
        let big: Vec<u8> = (0..IN_MEMORY as u32 / 4 + 9).flat_map(|n| n.to_le_bytes()).collect();
        std::fs::write(d.join("src/big.bin"), &big).unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_001);
        std::fs::File::options().write(true).open(d.join("one.jpg")).unwrap().set_modified(old).unwrap();
        let z = d.join("a.zip");
        let pack = Job::new(Kind::Pack, vec![d.join("src"), d.join("one.jpg")], Some(z.clone()));
        assert_eq!(run(&pack, &[]), Vec::<String>::new());
        let p = pack.progress();
        assert_eq!((p.files_done, p.bytes_done), (42, p.bytes_total));
        std::fs::create_dir(d.join("out")).unwrap();
        let out = Job::new(Kind::Copy, vec![z.join("src"), z.join("one.jpg")], Some(d.join("out")));
        assert_eq!(run(&out, &[]), Vec::<String>::new());
        assert_eq!(read(d.join("out/src/deep/f39 ü.txt")), "text 39 ".repeat(39 * 500));
        assert!(std::fs::read(d.join("out/src/big.bin")).unwrap() == big && d.join("out/src/deep/empty").is_dir());
        assert_eq!(std::fs::metadata(d.join("out/one.jpg")).unwrap().modified().unwrap(), old, "to the second, in any zone");
        // changed since, so it stays when the rest is taken back
        std::fs::write(d.join("out/src/deep/f1 ü.txt"), "mine").unwrap();
        assert_eq!(run(&out.undo(), &[]).len(), 1);
        assert_eq!((read(d.join("out/src/deep/f1 ü.txt")).as_str(), d.join("out/src/big.bin").exists()), ("mine", false));
        assert!(pack.can_undo() && run(&pack.undo(), &[]).is_empty() && !z.exists() && d.join("src/big.bin").exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3, "nothing half done is left lying about");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_part_is_taken_out_and_taken_names_are_asked_about() {
        let d = scratch("part");
        let z = d.join("a.zip");
        zip_of(&z, &[("a/b/x.txt", "new"), ("a/b/y.txt", "y"), ("a/other.txt", "no"), ("../../evil.txt", "no")], None);
        std::fs::create_dir_all(d.join("out/b")).unwrap();
        std::fs::write(d.join("out/b/x.txt"), "old").unwrap();
        let take = |answer: Choice| run(&Job::new(Kind::Copy, vec![z.join("a").join("b")], Some(d.join("out"))), &[Answer::Conflict(answer, true)]);
        assert!(take(Choice::Skip).is_empty());
        assert_eq!((read(d.join("out/b/x.txt")).as_str(), read(d.join("out/b/y.txt")).as_str(), d.join("out/a").exists()), ("old", "y", false));
        assert!(take(Choice::Replace).is_empty());
        assert_eq!(read(d.join("out/b/x.txt")), "new");
        assert!(take(Choice::KeepBoth).is_empty());
        assert_eq!(read(d.join("out/b/x (2).txt")), "new");
        std::fs::write(d.join("out/x.txt"), "old").unwrap();
        let one = Job::new(Kind::Copy, vec![z.join("a").join("b").join("x.txt")], Some(d.join("out")));
        assert!(run(&one, &[Answer::Conflict(Choice::KeepBoth, true)]).is_empty());
        assert_eq!(one.went().1, [d.join("out/x (2).txt")]);
        let all = Job::new(Kind::Copy, vec![z.join("a")], Some(d.join("out")));
        assert!(run(&all, &[]).is_empty() && d.join("out/a/other.txt").exists() && !d.join("evil.txt").exists() && !d.parent().unwrap().join("evil.txt").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_locked_archive_asks_until_its_right() {
        let d = scratch("locked");
        let z = d.join("a.zip");
        zip_of(&z, &[("x.txt", "secret"), ("y.txt", "too")], Some("right"));
        let job = |to: &str| {
            std::fs::create_dir(d.join(to)).unwrap();
            Job::new(Kind::Copy, vec![z.join("x.txt"), z.join("y.txt")], Some(d.join(to)))
        };
        let stopped = job("no");
        run(&stopped, &[Answer::Cancel]);
        assert!(stopped.cancelled() && std::fs::read_dir(d.join("no")).unwrap().next().is_none());
        assert!(run(&job("yes"), &[Answer::Password("wrong".into()), Answer::Password("right".into())]).is_empty());
        assert_eq!((read(d.join("yes/x.txt")).as_str(), read(d.join("yes/y.txt")).as_str()), ("secret", "too"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn links_never_lead_out() {
        let d = scratch("links");
        let mut t = tar::Builder::new(std::fs::File::create(d.join("a.tar")).unwrap());
        for (name, to) in [("d/good", "../x.txt"), ("d/bad", "../../../etc"), ("abs", "/etc/passwd")] {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            h.set_cksum();
            t.append_link(&mut h, name, to).unwrap();
        }
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o4755);
        h.set_cksum();
        t.append_data(&mut h, "x.txt", &b"x"[..]).unwrap();
        t.into_inner().unwrap();
        std::fs::create_dir(d.join("out")).unwrap();
        let z = d.join("a.tar");
        let failed = run(&Job::new(Kind::Copy, vec![z.join("d"), z.join("abs"), z.join("x.txt")], Some(d.join("out"))), &[]);
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert_eq!(read(d.join("out/d/good")), "x");
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(d.join("out/x.txt")).unwrap().permissions()) & 0o7777, 0o755);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_tar_comes_out_and_says_so() {
        let d = scratch("damaged");
        std::fs::write(d.join("x.txt"), "x".repeat(9000)).unwrap();
        for end in ["tar.gz", "tar.bz2", "tar.xz", "tar.zst"] {
            let good = d.join(format!("good.{end}"));
            assert!(run(&Job::new(Kind::Pack, vec![d.join("x.txt")], Some(good.clone())), &[]).is_empty());
            let bytes = std::fs::read(&good).unwrap();
            let mut wrong = bytes.clone();
            let at = bytes.len() - if end == "tar.zst" { 2 } else { 6 };
            wrong[at] ^= 1;
            let take = |name: &str, bytes: &[u8]| {
                let (z, out) = (d.join(format!("{name}.{end}")), d.join(format!("{name}-{end}")));
                std::fs::write(&z, bytes).unwrap();
                let failed = run(&Job::new(Kind::Copy, vec![z.join("x.txt")], Some(out.clone())), &[]);
                assert_eq!(read(out.join("x.txt")).len(), 9000, "{end}: what's there can be saved");
                assert_eq!(archive::is_damaged(&z.join("x.txt")), !failed.is_empty());
                failed
            };
            assert_eq!(take("wrong", &wrong), [format!("wrong.{end}: {}", archive::DAMAGED)]);
            assert_eq!(take("short", &bytes[..bytes.len() - 2]).len(), 1, "{end}");
            assert_eq!(take("zeros", &[&bytes[..], &[0; 512]].concat()), Vec::<String>::new(), "{end}: they do no harm");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_rar_leaves_nothing_wrong_behind() {
        let d = scratch("badrar");
        let bytes = include_bytes!("../testdata/rar5-solid.rar");
        let take = |name: &str, bytes: &[u8]| {
            let (z, out) = (d.join(format!("{name}.rar")), d.join(name));
            std::fs::write(&z, bytes).unwrap();
            std::fs::create_dir(&out).unwrap();
            let top = archive::open(&z).map(|a| a.top()).unwrap_or_default();
            let failed = if top.is_empty() { Vec::new() } else { run(&Job::new(Kind::Copy, top.iter().map(|n| z.join(n)).collect(), Some(out.clone())), &[]) };
            let mut there: Vec<(PathBuf, Vec<u8>)> = Vec::new();
            let mut open = vec![out.clone()];
            while let Some(dir) = open.pop() {
                for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    if p.is_dir() { open.push(p) } else { there.push((p.strip_prefix(&out).unwrap().to_path_buf(), std::fs::read(&p).unwrap())) }
                }
            }
            (failed.len(), there)
        };
        let (_, good) = take("good", bytes);
        let mut failed = 0;
        for at in (0..bytes.len()).step_by(bytes.len() / 40) {
            let mut b = bytes.to_vec();
            b[at] ^= 0x55;
            let (n, there) = take(&at.to_string(), &b);
            failed += n;
            assert!(there.iter().all(|f| good.contains(f)), "damaged at {at}: {:?}", there.iter().map(|f| (&f.0, f.1.len())).collect::<Vec<_>>());
        }
        assert!(failed > 0 && good.len() > 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn whats_left_out_is_said_and_the_rest_is_packed() {
        let d = scratch("left");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir(d.join("docs")).unwrap();
        std::fs::write(d.join("src/a.txt"), "a").unwrap();
        for (name, to) in [("docs", "../docs"), ("dead1", "gone"), ("dead2", "gone"), ("dead3", "gone")] {
            std::os::unix::fs::symlink(to, d.join("src").join(name)).unwrap();
        }
        let _socket = std::os::unix::net::UnixListener::bind(d.join("src/s")).unwrap();
        for (end, left_out, packed) in [("zip", 5, 2), ("7z", 5, 2), ("tar", 1, 6)] {
            let z = d.join(format!("a.{end}"));
            let failed = run(&Job::new(Kind::Pack, vec![d.join("src")], Some(z.clone())), &[]);
            assert_eq!(failed.len(), left_out, "{end}: {failed:?}");
            assert_eq!(archive::open(&z).map(|a| a.items.len()).ok(), Some(packed), "{end}");
        }
        let failed = run(&Job::new(Kind::Pack, vec![d.join("src/docs")], Some(d.join("b.zip"))), &[]);
        assert!(failed.len() == 1 && failed[0].starts_with("docs: It's a link") && !d.join("b.zip").exists(), "{failed:?}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_replaced_and_taken_back() {
        let d = scratch("linked");
        std::fs::create_dir(d.join("d")).unwrap();
        std::fs::write(d.join("d/x.txt"), "x").unwrap();
        std::os::unix::fs::symlink("x.txt", d.join("d/link")).unwrap();
        let z = d.join("a.tar");
        assert!(run(&Job::new(Kind::Pack, vec![d.join("d")], Some(z.clone())), &[]).is_empty());
        let job = || Job::new(Kind::Copy, vec![z.join("d")], Some(d.join("out")));
        let first = job();
        assert!(run(&first, &[]).is_empty() && read(d.join("out/d/link")) == "x");
        assert!(run(&job(), &[Answer::Conflict(Choice::Replace, true)]).is_empty());
        assert_eq!(std::fs::read_link(d.join("out/d/link")).unwrap(), Path::new("x.txt"));
        assert_eq!(std::fs::read_dir(d.join("out/d")).unwrap().count(), 2);
        assert!(run(&first.undo(), &[]).is_empty() && !d.join("out").exists());
        // one that leads elsewhere by now stays
        let again = job();
        assert!(run(&again, &[]).is_empty());
        std::fs::remove_file(d.join("out/d/link")).unwrap();
        std::os::unix::fs::symlink("../mine", d.join("out/d/link")).unwrap();
        assert_eq!(run(&again.undo(), &[]).len(), 1);
        assert_eq!(std::fs::read_link(d.join("out/d/link")).unwrap(), Path::new("../mine"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn keeping_both_leaves_the_archives_own_names_alone() {
        let d = scratch("both");
        let z = d.join("a.zip");
        zip_of(&z, &[("x.txt", "one"), ("X (2).txt", "two")], None);
        std::fs::create_dir(d.join("out")).unwrap();
        std::fs::write(d.join("out/x.txt"), "old").unwrap();
        assert!(run(&Job::new(Kind::Copy, vec![z.join("x.txt"), z.join("X (2).txt")], Some(d.join("out"))), &[Answer::Conflict(Choice::KeepBoth, true)]).is_empty());
        assert_eq!(["x.txt", "X (2).txt", "x (3).txt"].map(|n| read(d.join("out").join(n))), ["old", "two", "one"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_folder_that_cant_be_made_says_why() {
        let d = scratch("why");
        let z = d.join("a.zip");
        zip_of(&z, &[("a/b/x.txt", "1"), ("a/y.txt", "2")], None);
        std::fs::create_dir(d.join("out")).unwrap();
        std::fs::write(d.join("out/a"), "a file").unwrap();
        let take = |to: PathBuf| run(&Job::new(Kind::Copy, vec![z.join("a")], Some(to)), &[]);
        let whys: HashSet<String> = take(d.join("out")).iter().map(|f| f.split_once(": ").unwrap().1.to_string()).collect();
        assert_eq!(whys.len(), 1, "{whys:?}");
        let failed = take(d.join("out/a/new"));
        assert!(failed.len() == 1 && failed[0].starts_with("new: "), "{failed:?}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_stopped_job_leaves_nothing_half_done() {
        let d = scratch("stopped");
        let z = d.join("a.zip");
        zip_of(&z, &[("x.txt", "1")], None);
        std::fs::create_dir(d.join("out")).unwrap();
        for (kind, src, dst) in [(Kind::Copy, z.join("x.txt"), d.join("out")), (Kind::Pack, z.clone(), d.join("b.zip"))] {
            let job = Job::new(kind, vec![src], Some(dst));
            job.cancel();
            job.run(&|_| Answer::Cancel);
        }
        assert_eq!((std::fs::read_dir(d.join("out")).unwrap().count(), std::fs::read_dir(&d).unwrap().count()), (0, 2));
        let _ = std::fs::remove_dir_all(d);
    }
}
