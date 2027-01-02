//! Downloads: what the windows ask for and what the process that does them, `daleris --downloads`, says about it.
//!
//! Each download is two small files in a folder of the person's own. `<id>.want` has what's to be done and is written
//! by a window or the browser's extension. `<id>.now` has how far it is and is only written by that process. So no
//! two write the same file, any window sees all downloads, and they go on after a restart where they were.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::util::{esc, unesc};

/// What's asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    pub id: String,
    /// a web address, or a magnet link
    pub url: String,
    /// the page it was on
    pub referrer: String,
    /// the browser's cookies for the address, as in its `Cookie` header, so what's behind a login can be fetched
    pub cookies: String,
    /// the browser's name for itself, as some sites only serve the one that was logged in
    pub agent: String,
    /// where to; the Downloads folder when empty
    pub folder: PathBuf,
    /// what to call it; what the server says when empty
    pub name: String,
    /// the SHA-256 or SHA-512 it has to have, as hexadecimal digits
    pub sum: String,
    /// from a private window: not into the history, and the file isn't marked with its address
    pub private: bool,
    pub go: Go,
    /// raised to try again after a failure
    pub tries: u32,
    /// of a torrent, the files wanted by their place in it, as "0,3,5-9"; all of them when empty
    pub pick: String,
    /// a .torrent file that was given: `put` lays it beside the rest as `<id>.torrent`
    pub torrent: Option<Arc<Vec<u8>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Go {
    #[default]
    Run,
    Pause,
    /// out of the list; what was fetched so far is deleted, a finished file stays
    Remove,
    /// only find out what's in a torrent, for the person who's about to choose from it. Not in the list yet
    Look,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// waits for others to finish
    #[default]
    Queued,
    Running,
    Paused,
    /// everything is there, its checksum is being checked
    Checking,
    Done,
    Failed,
    /// a torrent that's finished and goes on giving to others
    Sharing,
}

/// How it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub state: State,
    /// the finished file, or what it will be called; empty until the server said
    pub file: PathBuf,
    /// what's fetched so far, beside where the file goes
    pub part: PathBuf,
    /// 0 when the server doesn't say
    pub size: u64,
    pub got: u64,
    /// bytes a second
    pub speed: u64,
    pub connections: u32,
    /// it can go on where it was after a pause
    pub resumes: bool,
    /// what went wrong, in the person's language
    pub error: String,
    /// the `tries` it failed at
    pub tries: u32,
    /// milliseconds since 1970
    pub ended: u64,
    /// the pieces still to fetch, from the first byte to the one after the last
    pub rest: Vec<(u64, u64)>,
    /// what the server calls this version of the file, so a changed one is never glued to an old piece
    pub tag: String,
    /// where the address led to, empty when it's there itself: the other pieces are asked for there
    pub from: String,
    /// it's a torrent, also where a web address led to one
    pub torrent: bool,
    /// bytes given to others
    pub up: u64,
    /// `file` is a folder with several in it
    pub folder: bool,
    /// Defender looked at it and found nothing (ok), or couldn't look (no). Empty when it wasn't asked
    pub checked: String,
}

const GO: [(Go, &str); 4] = [(Go::Run, "run"), (Go::Pause, "pause"), (Go::Remove, "remove"), (Go::Look, "look")];
const STATES: [(State, &str); 7] = [(State::Queued, "queued"), (State::Running, "running"), (State::Paused, "paused"), (State::Checking, "checking"), (State::Done, "done"), (State::Failed, "failed"), (State::Sharing, "sharing")];

fn text(s: &str) -> String {
    esc(Path::new(s))
}

fn plain(s: &str) -> String {
    unesc(s).to_string_lossy().into_owned()
}

impl Want {
    pub(crate) fn lines(&self) -> String {
        let go = GO.iter().find(|g| g.0 == self.go).map_or("run", |g| g.1);
        format!(
            "url={}\nreferrer={}\ncookies={}\nagent={}\nfolder={}\nname={}\nsum={}\nprivate={}\ngo={go}\ntries={}\npick={}\n",
            text(&self.url), text(&self.referrer), text(&self.cookies), text(&self.agent), esc(&self.folder), text(&self.name), text(&self.sum), u8::from(self.private), self.tries, self.pick
        )
    }

    pub(crate) fn read(id: &str, s: &str) -> Option<Want> {
        let mut w = Want { id: id.into(), ..Default::default() };
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "url" => w.url = plain(v),
                "referrer" => w.referrer = plain(v),
                "cookies" => w.cookies = plain(v),
                "agent" => w.agent = plain(v),
                "folder" => w.folder = unesc(v),
                "name" => w.name = plain(v),
                "sum" => w.sum = plain(v),
                "private" => w.private = v == "1",
                "go" => w.go = GO.iter().find(|g| g.1 == v)?.0,
                "tries" => w.tries = v.parse().ok()?,
                "pick" => w.pick = v.into(),
                _ => {}
            }
        }
        is_address(&w.url).then_some(w)
    }
}

impl Now {
    pub(crate) fn lines(&self) -> String {
        let state = STATES.iter().find(|s| s.0 == self.state).map_or("queued", |s| s.1);
        let rest: Vec<String> = self.rest.iter().map(|(a, b)| format!("{a}-{b}")).collect();
        format!(
            "state={state}\nfile={}\npart={}\nsize={}\ngot={}\nspeed={}\nconnections={}\nresumes={}\nerror={}\ntries={}\nended={}\nrest={}\ntag={}\nfrom={}\ntorrent={}\nup={}\nfolder={}\nchecked={}\n",
            esc(&self.file), esc(&self.part), self.size, self.got, self.speed, self.connections, u8::from(self.resumes), text(&self.error), self.tries, self.ended, rest.join(","), text(&self.tag), text(&self.from), u8::from(self.torrent), self.up, u8::from(self.folder), self.checked
        )
    }

    pub(crate) fn read(s: &str) -> Option<Now> {
        let mut n = Now::default();
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "state" => n.state = STATES.iter().find(|s| s.1 == v)?.0,
                "file" => n.file = unesc(v),
                "part" => n.part = unesc(v),
                "size" => n.size = v.parse().ok()?,
                "got" => n.got = v.parse().ok()?,
                "speed" => n.speed = v.parse().ok()?,
                "connections" => n.connections = v.parse().ok()?,
                "resumes" => n.resumes = v == "1",
                "error" => n.error = plain(v),
                "tries" => n.tries = v.parse().ok()?,
                "ended" => n.ended = v.parse().ok()?,
                "rest" => n.rest = v.split(',').filter(|r| !r.is_empty()).map(|r| r.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).collect::<Option<_>>()?,
                "tag" => n.tag = plain(v),
                "from" => n.from = plain(v),
                "torrent" => n.torrent = v == "1",
                "up" => n.up = v.parse().ok()?,
                "folder" => n.folder = v == "1",
                "checked" => n.checked = v.into(),
                _ => {}
            }
        }
        Some(n)
    }
}

/// Whether an address is one that can be downloaded: http or https, on one line.
pub fn is_web(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    let host = l.strip_prefix("https://").or_else(|| l.strip_prefix("http://"));
    host.is_some_and(|h| !h.is_empty() && !h.starts_with('/')) && !url.chars().any(|c| c.is_control() || c == ' ')
}

/// Whether it's an address this can do something with: a web one, or a magnet link.
pub fn is_address(url: &str) -> bool {
    is_web(url) || crate::torrent::magnet(url).is_some()
}

pub fn is_torrent(w: &Want, n: &Now) -> bool {
    n.torrent || !is_web(&w.url)
}

/// Where the list is. DALERIS_TEST_DOWNLOADS_DIR is a test hook.
pub fn list_dir() -> Option<PathBuf> {
    match std::env::var_os("DALERIS_TEST_DOWNLOADS_DIR") {
        Some(d) => Some(d.into()),
        None => Some(crate::util::log_dir()?.join("downloads")),
    }
}

/// Written whole and only then given its name, so nobody ever reads half of it. Only for the person's own eyes, as
/// there can be cookies in it.
pub(crate) fn write(file: &Path, lines: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
        #[cfg(unix)]
        std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    let part = file.with_extension(format!("{}-{}.part", file.extension().unwrap_or_default().to_string_lossy(), std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let done = o.open(&part).and_then(|mut f| f.write_all(lines.as_ref())).and_then(|()| std::fs::rename(&part, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// Adds a download, or changes what's wanted of one that's there, and sees to it that somebody does it. Touches the
/// disk, so not for the window's own thread.
pub fn put(w: &Want) -> std::io::Result<()> {
    let refused = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    if !is_address(&w.url) || w.id.is_empty() || !w.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(refused());
    }
    let file = list_dir().ok_or_else(refused)?.join(format!("{}.want", w.id));
    if let Some(t) = &w.torrent {
        write(&file.with_extension("torrent"), &t[..])?;
    }
    write(&file, w.lines())?;
    crate::fetch::see_to_it()
}

/// An id nobody else has, and later ones sort after earlier ones.
pub fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{:013}-{}-{}", crate::history::now(), std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// All downloads, the newest first, without the torrents where those are switched off. Touches the disk.
pub fn list() -> Vec<(Want, Now)> {
    let torrents = !crate::policy::current().no_torrents;
    let Some(files) = list_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut all: Vec<(Want, Now)> = files
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".want")?.to_string();
            let w = Want::read(&id, &std::fs::read_to_string(&p).ok()?)?;
            let n = std::fs::read_to_string(p.with_extension("now")).ok().and_then(|s| Now::read(&s)).unwrap_or_default();
            (torrents || !is_torrent(&w, &n)).then_some((w, n))
        })
        .collect();
    all.sort_by(|a, b| b.0.id.cmp(&a.0.id));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wanted_and_how_it_stands_are_read_back() {
        let w = Want { id: "1-2".into(), url: "https://example.org/a%20b?x=1&y=2".into(), cookies: "a=b; c=\"d\"\\".into(), folder: "/tmp/ä b".into(), name: "x\ty.zip".into(), private: true, go: Go::Pause, tries: 3, pick: "0,2-4".into(), ..Default::default() };
        assert_eq!(Want::read("1-2", &w.lines()), Some(w));
        let n = Now { state: State::Failed, file: "/tmp/a=b.zip".into(), size: 10, got: 4, resumes: true, error: "no\nanswer".into(), rest: vec![(4, 7), (9, 10)], tag: "\"abc\"".into(), from: "https://b.example/a.zip?key=1".into(), ..Default::default() };
        assert_eq!(Now::read(&n.lines()), Some(n));
        let n = Now { state: State::Sharing, torrent: true, up: 7, ..Default::default() };
        assert_eq!(Now::read(&n.lines()), Some(n));
    }

    #[test]
    fn files_from_before_torrents_are_read_and_keys_from_later_skipped() {
        let w = Want::read("1", "url=https://example.org/a.zip\nreferrer=\ncookies=\nagent=\nfolder=/tmp\nname=a.zip\nsum=\nprivate=0\ngo=pause\ntries=2\n").unwrap();
        assert_eq!(w, Want { id: "1".into(), url: "https://example.org/a.zip".into(), folder: "/tmp".into(), name: "a.zip".into(), go: Go::Pause, tries: 2, ..Default::default() });
        let old = "state=paused\nfile=/tmp/a.zip\npart=/tmp/a.zip.part\nsize=10\ngot=4\nspeed=0\nconnections=0\nresumes=1\nerror=\ntries=0\nended=0\nrest=4-10\ntag=x\n";
        let n = Now::read(old).unwrap();
        assert!(!is_torrent(&w, &n) && n.up == 0 && n.rest == [(4, 10)]);
        assert_eq!(Now::read(&format!("{old}colour=blue\n")), Some(n));
        let magnet = "url=magnet:?xt=urn:btih:a621779b5e3d486e127c3efbca9b6f8d135f52e5\ngo=look\n";
        assert!(Want::read("1", magnet).is_some_and(|w| w.go == Go::Look && is_torrent(&w, &Now::default())));
    }

    #[test]
    fn what_cant_be_written_leaves_nothing_behind() {
        let d = std::env::temp_dir().join(format!("daleris-unwritten-{}", std::process::id()));
        // a folder in the file's place
        std::fs::create_dir_all(d.join("1.now/x")).unwrap();
        assert!(write(&d.join("1.now"), "state=done\n").is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_web_addresses() {
        for good in ["https://example.org", "HTTP://a/b?c=d#e", "https://ä.example/ü"] {
            assert!(is_web(good), "{good}");
        }
        for bad in ["file:///etc/passwd", "ftp://a/b", "https://", "http:///x", "https://a/b\nurl = \"file:///x\"", "https://a b", "", "magnet:?xt=1", "-o/x"] {
            assert!(!is_web(bad), "{bad}");
        }
    }
}
