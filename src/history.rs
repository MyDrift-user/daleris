//! What was done to files, for Settings > History: renames, copies, moves, deletes, new items, and what other programs
//! saved through Daleris's file dialog. One line each in a file on this PC, written by whichever process did it, and
//! only while the person wants one kept. A browser's downloads aren't written down: the files in the Downloads
//! folder say themselves where they're from.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::util::{esc, unesc};

/// What was done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deed {
    Rename,
    Copy,
    Move,
    /// to the Recycle Bin or Trash
    Recycle,
    /// for good
    Erase,
    Pack,
    New,
    /// another program's, through the file dialog or dropped or pasted from it
    Save,
    /// taken back
    Undo,
    /// back from the Recycle Bin
    Restore,
    /// fetched by Daleris, or by a browser and then read from the file, never written
    Download,
}

const WORDS: [(Deed, &str); 11] = [
    (Deed::Rename, "rename"),
    (Deed::Copy, "copy"),
    (Deed::Move, "move"),
    (Deed::Recycle, "recycle"),
    (Deed::Erase, "erase"),
    (Deed::Pack, "pack"),
    (Deed::New, "new"),
    (Deed::Save, "save"),
    (Deed::Undo, "undo"),
    (Deed::Restore, "restore"),
    (Deed::Download, "download"),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// milliseconds since 1970
    pub at: u64,
    pub deed: Deed,
    /// how many items it was, of which `from` holds the first `MOST`
    pub count: usize,
    pub from: Vec<PathBuf>,
    /// for a rename, what each is called now; else the folder they went to, and after it, for a copy or move where
    /// that's known, what each is called there
    pub to: Vec<PathBuf>,
    /// the program that saved it, or for a download the address it's from
    pub by: String,
}

/// As many items of one action are kept by name.
const MOST: usize = 200;
/// The file is cut down to its newer half beyond this.
const LARGEST: u64 = 8 << 20;

/// Whether a history is kept. Off until the settings were read, so nothing that runs without them writes one.
static ON: AtomicBool = AtomicBool::new(false);

pub fn keep(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

fn file() -> Option<PathBuf> {
    Some(crate::util::log_dir()?.join("history.txt"))
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Entry {
    fn new(deed: Deed, from: &[PathBuf], to: &[PathBuf], by: &str) -> Entry {
        let first = |v: &[PathBuf], n: usize| v.iter().take(n).cloned().collect();
        // one more there, as the folder can come first
        Entry { at: now(), deed, count: from.len(), from: first(from, MOST), to: first(to, MOST + 1), by: by.to_string() }
    }

    fn line(&self) -> String {
        let word = WORDS.iter().find(|w| w.0 == self.deed).map_or("", |w| w.1);
        let paths = |v: &[PathBuf]| v.iter().map(|p| esc(p)).collect::<Vec<_>>().join("|");
        format!("{}\t{word}\t{}\t{}\t{}\t{}\n", self.at, self.count, esc(Path::new(&self.by)), paths(&self.from), paths(&self.to))
    }

    fn read(line: &str) -> Option<Entry> {
        let f: Vec<&str> = line.split('\t').collect();
        let [at, word, count, by, from, to] = f[..] else { return None };
        let paths = |s: &str| s.split('|').filter(|p| !p.is_empty()).map(unesc).collect();
        Some(Entry { at: at.parse().ok()?, deed: WORDS.iter().find(|w| w.1 == word)?.0, count: count.parse().ok()?, by: unesc(by).to_string_lossy().into_owned(), from: paths(from), to: paths(to) })
    }

    /// What it left behind, where that's one thing: the item under its new name, or in the folder it went to.
    pub fn result(&self) -> Option<PathBuf> {
        let first = self.from.first();
        match self.deed {
            Deed::Rename | Deed::Pack => self.to.first().cloned(),
            Deed::Copy | Deed::Move if self.to.len() > 1 => self.to.get(1).cloned(),
            Deed::Copy | Deed::Move => Some(self.to.first()?.join(first?.file_name()?)),
            Deed::New | Deed::Save | Deed::Restore | Deed::Download | Deed::Undo => first.cloned(),
            Deed::Recycle | Deed::Erase => None,
        }
    }

    /// The folder it's about.
    pub fn folder(&self) -> Option<PathBuf> {
        match self.deed {
            Deed::Copy | Deed::Move => self.to.first().cloned(),
            Deed::Rename | Deed::Pack => self.to.first()?.parent().map(Path::to_path_buf),
            _ => self.from.first()?.parent().map(Path::to_path_buf),
        }
    }
}

/// Writes down that something was done. At once: for the window's thread there's `note_aside`.
pub fn note(deed: Deed, from: &[PathBuf], to: &[PathBuf], by: &str) {
    // what's on a server can't be shown or taken back from here later
    if !ON.load(Ordering::Relaxed) || from.is_empty() || from.iter().chain(to).any(|p| crate::remote::is_remote(p) || crate::remote::opened::is_copy(p)) {
        return;
    }
    if let Some(f) = file() {
        if let Err(e) = append(&f, &Entry::new(deed, from, to, by)) {
            log::warn!("the history can't be written: {e}");
        }
    }
}

pub fn note_aside(deed: Deed, from: Vec<PathBuf>, to: Vec<PathBuf>) {
    if ON.load(Ordering::Relaxed) {
        crate::bg::spawn("history", move || note(deed, &from, &to, ""));
    }
}

fn append(file: &Path, e: &Entry) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.append(true).create(true);
    // the names of someone's files are nobody else's business
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    // one write, so two processes at once don't mix their lines
    o.open(file)?.write_all(e.line().as_bytes())
}

/// The history, newest first, of the last `days`, or all of it with 0. What's older is dropped from the file too.
pub fn read(days: u32) -> Vec<Entry> {
    let Some(f) = file() else { return Vec::new() };
    read_from(&f, days, now())
}

fn read_from(file: &Path, days: u32, now: u64) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let since = if days == 0 { 0 } else { now.saturating_sub(u64::from(days) * 86_400_000) };
    let all: Vec<Entry> = text.lines().filter_map(Entry::read).collect();
    let mut kept: Vec<Entry> = all.iter().filter(|e| e.at >= since).cloned().collect();
    if text.len() as u64 > LARGEST {
        kept.drain(..kept.len() / 2);
    }
    if kept.len() < all.len() {
        let lines: String = kept.iter().map(Entry::line).collect();
        let _ = rewrite(file, &lines);
    }
    kept.reverse();
    kept
}

/// Puts `text` in the place of what's in `file`, in one go, for nobody else to read.
pub fn rewrite(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    // one per process, as several windows can do this at once
    let part = file.with_extension(format!("{}.part", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&part)?.write_all(text.as_bytes())?;
    std::fs::rename(&part, file)
}

/// When it last changed, to know whether to read it again.
pub fn changed() -> Option<std::time::SystemTime> {
    std::fs::metadata(file()?).and_then(|m| m.modified()).ok()
}

pub fn clear() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

/// The files in `folder` that a browser or another program noted an address in, newest first.
pub fn downloads(folder: &Path) -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out: Vec<Entry> = files
        .flatten()
        .take(5000)
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            let by = origin(&e.path())?;
            // when it came: on Windows files keep the server's date as the one they were changed at
            let at = m.created().or(m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
            Some(Entry { at, deed: Deed::Download, count: 1, from: vec![e.path()], to: Vec::new(), by })
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.at));
    out
}

/// The address a file says it's from.
#[cfg(windows)]
fn origin(file: &Path) -> Option<String> {
    zone_address(&String::from_utf8_lossy(&crate::archive::from_elsewhere(file)?))
}

/// From what Windows keeps beside a downloaded file: where it's from, or else the page that led there.
#[cfg_attr(not(windows), allow(dead_code))]
fn zone_address(zone: &str) -> Option<String> {
    let line = |k: &str| zone.lines().filter_map(|l| l.trim().strip_prefix(k)).find(|a| a.starts_with("http")).map(str::to_string);
    line("HostUrl=").or_else(|| line("ReferrerUrl="))
}

#[cfg(target_os = "linux")]
fn origin(file: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).ok()?;
    let mut buf = vec![0u8; 4096];
    [c"user.xdg.origin.url", c"user.xdg.referrer.url"].iter().find_map(|name| {
        let n = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        let s = String::from_utf8_lossy(buf.get(..usize::try_from(n).ok()?)?).trim_matches('\0').to_string();
        s.starts_with("http").then_some(s)
    })
}

#[cfg(target_os = "macos")]
fn origin(file: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).ok()?;
    let mut buf = vec![0u8; 8192];
    let n = unsafe { libc::getxattr(path.as_ptr(), c"com.apple.metadata:kMDItemWhereFroms".as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
    // ponytail: a binary property list, of which only the first address is wanted; it's in there as it is
    let b = buf.get(..usize::try_from(n).ok()?)?;
    let at = b.windows(4).position(|w| w == b"http")?;
    let end = b[at..].iter().position(|c| !(0x21..0x7f).contains(c)).map_or(b.len(), |e| at + e);
    Some(String::from_utf8_lossy(&b[at..end]).into_owned())
}

/// The site of an address, as people say it.
pub fn site(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |a| a.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |h| h.1);
    host.strip_prefix("www.").unwrap_or(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(at: u64, deed: Deed, from: &str, to: &str) -> Entry {
        Entry { at, count: 1, ..Entry::new(deed, &[PathBuf::from(from)], &[PathBuf::from(to)], "") }
    }

    #[test]
    fn what_was_done_is_read_back_newest_first_and_the_old_goes() {
        let d = std::env::temp_dir().join(format!("daleris-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("history.txt");
        let day = 86_400_000;
        let mut odd = e(10 * day, Deed::Save, "/a|b\tc\nd %7C ü.txt", "/x");
        odd.by = "Word | \"2026\"\t".into();
        let list = [e(day, Deed::Copy, "/a", "/b"), e(9 * day, Deed::Rename, "/a", "/c"), odd];
        list.iter().for_each(|x| append(&f, x).unwrap());
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"rubbish\n12\tcopy\n").unwrap();
        assert_eq!(read_from(&f, 0, 10 * day), [list[2].clone(), list[1].clone(), list[0].clone()]);
        assert_eq!(read_from(&f, 5, 10 * day), [list[2].clone(), list[1].clone()]);
        assert_eq!(read_from(&f, 0, 10 * day).len(), 2, "gone from the file as well");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn it_knows_what_an_action_left_behind() {
        assert_eq!(e(0, Deed::Copy, "/a/x.txt", "/b").result(), Some("/b/x.txt".into()));
        let numbered = Entry { to: vec!["/b".into(), "/b/x (2).txt".into()], ..e(0, Deed::Move, "/a/x.txt", "") };
        assert_eq!((numbered.result(), numbered.folder()), (Some("/b/x (2).txt".into()), Some("/b".into())));
        assert_eq!(e(0, Deed::Rename, "/a/x.txt", "/a/y.txt").result(), Some("/a/y.txt".into()));
        assert_eq!(e(0, Deed::Recycle, "/a/x.txt", "").result(), None);
        assert_eq!(e(0, Deed::Recycle, "/a/x.txt", "").folder(), Some("/a".into()));
    }

    #[test]
    fn the_address_of_a_download() {
        assert_eq!(zone_address("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://a.example/page\r\nHostUrl=https://b.example/f.zip\r\n").as_deref(), Some("https://b.example/f.zip"));
        assert_eq!(zone_address("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://a.example/\r\nHostUrl=about:internet\r\n").as_deref(), Some("https://a.example/"));
        assert_eq!(zone_address("[ZoneTransfer]\r\nZoneId=3\r\n"), None);
        assert_eq!(site("https://user@www.example.org:8080/a?b"), "example.org:8080");
    }
}
