//! Files on a server that are open in a program: each as a copy on this PC, which goes back once it's saved.
//!
//! Each has a folder with a note of where it's from and which version that was, and the copy in a folder of its own in
//! there, as it can have any name. The note outlives Daleris, so what was changed after the last window closed is
//! offered again by the next one. A lock on a file beside it says whose it is meanwhile.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use super::{Found, What, lock, local_name, says};
use crate::i18n::tr;
use crate::util::{esc, unesc};

/// Length and time of a copy, to tell when it was saved.
type Stamp = (u64, u128);

#[derive(Clone, PartialEq, Debug)]
pub struct Opened {
    /// where it's from
    pub at: PathBuf,
    /// the copy
    pub copy: PathBuf,
    /// the version it was there
    pub there: Found,
    /// the copy as the server has it
    here: Stamp,
}

struct Watched {
    it: Opened,
    /// what was asked about already
    asked: Stamp,
    /// how it was the last time, as a program can take a while to write it
    seen: Stamp,
    _mine: std::fs::File,
}

/// The folder the copy is in, beside the note.
const INSIDE: &str = "file";

static ALL: Mutex<Vec<Watched>> = Mutex::new(Vec::new());

fn root() -> Option<PathBuf> {
    Some(crate::util::log_dir()?.join("open"))
}

/// Is it one of these copies?
pub fn is_copy(p: &Path) -> bool {
    root().is_some_and(|r| p.starts_with(r))
}

fn stamp(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos())))
}

impl Opened {
    fn line(&self) -> String {
        let f = &self.there;
        format!("{}\t{}\t{}\t{}\t{}\t{}\t{}", esc(&self.at), f.len, f.mtime, esc(Path::new(&f.tag)), self.here.0, self.here.1, esc(Path::new(self.copy.file_name().unwrap_or_default())))
    }

    fn read(dir: &Path, line: &str) -> Option<Opened> {
        let f: Vec<&str> = line.trim_end().split('\t').collect();
        let [at, len, mtime, tag, size, time, called] = f[..] else { return None };
        let at = unesc(at);
        let name = super::of(&at)?.1.rsplit('/').next()?.to_string();
        // a name and nothing else: it's a file in this folder
        let called = unesc(called);
        let copy = dir.join(INSIDE).join(called.file_name()?);
        let there = Found { len: len.parse().ok()?, mtime: mtime.parse().ok()?, tag: unesc(tag).to_string_lossy().into_owned(), ..Found::new(name, What::File) };
        Some(Opened { at, copy, there, here: (size.parse().ok()?, time.parse().ok()?) })
    }

    /// As if `at` had just been opened, with its copy in `dir`.
    #[cfg(test)]
    pub fn for_test(at: PathBuf, dir: &Path) -> Opened {
        let there = super::stat(&at).unwrap();
        Opened { copy: dir.join("copy"), at, there, here: (0, 0) }
    }

    fn dir(&self) -> &Path {
        self.copy.parent().and_then(Path::parent).unwrap_or(&self.copy)
    }

    /// The name a person knows it by.
    pub fn name(&self) -> String {
        says(&self.there.name)
    }
}

/// Looks at the file on the server and makes a folder for its copy. Then the copy is made, by the job that copies.
pub fn begin(at: &Path) -> io::Result<Opened> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let there = super::stat(at)?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let dir = root().ok_or(ErrorKind::NotFound)?.join(format!("{now:x}-{:x}-{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    crate::archive::private_dir(&dir)?;
    let inside = dir.join(INSIDE);
    std::fs::create_dir(&inside)?;
    Ok(Opened { at: at.to_path_buf(), copy: inside.join(local_name(&there.name)), there, here: (0, 0) })
}

/// The copy is there: it's looked after from now on. False when it isn't there after all.
pub fn watch(mut o: Opened) -> bool {
    let Some(here) = stamp(&o.copy) else {
        let _ = std::fs::remove_dir_all(o.dir());
        return false;
    };
    o.here = here;
    keep(o, here)
}

fn keep(o: Opened, seen: Stamp) -> bool {
    let Ok(mine) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(o.dir().join(".lock")) else { return false };
    if mine.try_lock().is_err() || note(&o).is_err() {
        return false;
    }
    lock(&ALL).push(Watched { asked: o.here, seen, it: o, _mine: mine });
    true
}

fn note(o: &Opened) -> io::Result<()> {
    crate::util::write_safely(&o.dir().join(".from"), &o.line())
}

/// Copies nobody looks after any more, from windows that are closed: those that were changed are taken on, the others
/// go after two weeks, as a program can still have one open, and saves to nowhere once it's gone.
pub fn adopt() {
    if let Some(r) = root() {
        adopt_in(&r);
    }
}

fn adopt_in(root: &Path) {
    for d in std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()) {
        let old = |days: u64| std::fs::metadata(&d).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(days * 86_400));
        let free = std::fs::OpenOptions::new().write(true).open(d.join(".lock")).is_ok_and(|f| f.try_lock().is_ok());
        let left = std::fs::read_to_string(d.join(".from")).ok().and_then(|t| Opened::read(&d, &t));
        match left {
            Some(o) if free => match stamp(&o.copy) {
                Some(now) if now != o.here => _ = keep(o, now),
                _ if old(14) => _ = std::fs::remove_dir_all(&d),
                _ => {}
            },
            // one that never got as far
            None if old(1) => _ = std::fs::remove_dir_all(&d),
            _ => {}
        }
    }
}

/// The copies that were saved since they were last asked about, and that nobody is writing right now. Looks at the disk.
pub fn saved() -> Vec<Opened> {
    let mut out = Vec::new();
    for w in lock(&ALL).iter_mut() {
        // while a program puts a new one in its place there's none for a moment
        let Some(now) = stamp(&w.it.copy) else { continue };
        if now != w.asked && now != w.it.here && now == w.seen {
            w.asked = now;
            out.push(w.it.clone());
        }
        w.seen = now;
    }
    out
}

/// Is any being looked after?
pub fn any() -> bool {
    !lock(&ALL).is_empty()
}

/// How the file on the server stands to the version that was opened.
pub enum Theirs {
    Same,
    /// somebody else changed it
    Changed(Found),
    Gone,
}

pub fn theirs(o: &Opened) -> io::Result<Theirs> {
    match super::stat(&o.at) {
        Ok(now) if now.same_as(&o.there) => Ok(Theirs::Same),
        Ok(now) => Ok(Theirs::Changed(now)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Theirs::Gone),
        Err(e) => Err(e),
    }
}

/// How a copy goes back.
#[derive(Clone)]
pub enum How {
    /// in the place of this version
    Over(Found),
    /// under a name that's free
    Beside,
    /// under its own name, which nothing has any more
    Again,
}

/// Puts the copy back, and says where it is then.
pub fn put_back(o: &Opened, how: &How) -> io::Result<PathBuf> {
    let sent = stamp(&o.copy).ok_or(ErrorKind::NotFound)?;
    let to = match how {
        How::Over(f) => {
            super::expect(&o.at, f.len, f.mtime, &f.tag);
            super::copy(&o.copy, &o.at, true, &|_| true)?;
            o.at.clone()
        }
        How::Again => {
            // its folder can be gone as well
            if let Some(dir) = super::parent_of(&o.at) {
                super::make_all(&dir)?;
            }
            super::copy(&o.copy, &o.at, false, &|_| true)?;
            o.at.clone()
        }
        How::Beside => {
            let (Some(dir), Some(name)) = (o.at.parent(), o.at.file_name()) else { return Err(ErrorKind::NotFound.into()) };
            let to = crate::fileops::free_name(dir, name);
            super::copy(&o.copy, &to, false, &|_| true)?;
            to
        }
    };
    let there = super::stat(&to)?;
    let mut all = lock(&ALL);
    if let Some(w) = all.iter_mut().find(|w| w.it.copy == o.copy) {
        (w.it.at, w.it.there, w.it.here) = (to.clone(), there, sent);
        w.asked = sent;
        let _ = note(&w.it);
    }
    Ok(to)
}

/// A copy just to look at, kept for a while. Fetched while the caller waits, so only up to `most` bytes, whatever the
/// list said before.
pub fn peek(p: &Path, most: u64) -> io::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let f = super::stat(p)?;
    if f.len > most {
        return Err(io::Error::other(tr("Too large to show from a server")));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (p, f.len, f.mtime, &f.tag).hash(&mut h);
    let dir = crate::archive::temp_root().join(format!("{:016x}", h.finish()));
    let to = dir.join(local_name(&f.name));
    if std::fs::metadata(&to).is_ok_and(|m| m.len() == f.len) {
        return Ok(to);
    }
    crate::archive::private_dir(&dir)?;
    match super::copy(p, &to, false, &|n| n <= most) {
        // somebody else was as quick
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(to),
        r => r.map(|()| to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_is_saved_is_noticed_once() {
        let d = std::env::temp_dir().join(format!("daleris-opened-{}", std::process::id()));
        std::fs::create_dir_all(d.join(INSIDE)).unwrap();
        // as the note itself is called, which it must not touch
        let at = PathBuf::from("sftp://me@h/dir/.from");
        let there = Found { len: 3, mtime: 7, tag: "\"x\ty\"".into(), ..Found::new(".from", What::File) };
        let o = Opened { at, copy: d.join(INSIDE).join(".from"), there, here: (0, 0) };
        std::fs::write(&o.copy, "one").unwrap();
        assert!(watch(o.clone()));
        assert_eq!(std::fs::read_to_string(&o.copy).unwrap(), "one");
        let mine = || saved().into_iter().filter(|x| x.copy == o.copy).count();
        assert_eq!((mine(), mine()), (0, 0));
        std::fs::write(&o.copy, "more").unwrap();
        assert_eq!((mine(), mine(), mine()), (0, 1, 0), "once it's still, and once");
        // the note finds it again after the window is gone
        let read = Opened::read(&d, &std::fs::read_to_string(d.join(".from")).unwrap()).unwrap();
        assert_eq!((&read.at, &read.copy, &read.there), (&o.at, &o.copy, &o.there));
        assert!(stamp(&read.copy).unwrap() != read.here);
        // nobody else takes it on meanwhile
        assert!(!keep(read, (0, 0)));
        lock(&ALL).retain(|w| w.it.copy != o.copy);
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_may_still_be_open_stays() {
        let root = std::env::temp_dir().join(format!("daleris-adopt-{}", std::process::id()));
        for (days, noted, stays) in [(3, true, true), (15, true, false), (0, false, true), (3, false, false)] {
            let d = root.join(format!("{days}-{noted}"));
            std::fs::create_dir_all(d.join(INSIDE)).unwrap();
            let copy = d.join(INSIDE).join("report");
            std::fs::write(&copy, "as it came").unwrap();
            if noted {
                let o = Opened { at: "sftp://me@h/report".into(), here: stamp(&copy).unwrap(), copy, there: Found::new("report", What::File) };
                std::fs::write(d.join(".lock"), "").unwrap();
                note(&o).unwrap();
            }
            std::fs::File::open(&d).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 86_400 + 60)).unwrap();
            adopt_in(&root);
            assert_eq!(d.exists(), stays, "{days} days, with a note: {noted}");
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
