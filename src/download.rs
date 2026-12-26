//! Downloads: what the windows ask for and what the process that does them, `daleris --downloads`, says about it.
//!
//! Each download is two small files in a folder of the person's own. `<id>.want` has what's to be done and is written
//! by a window or the browser's extension. `<id>.now` has how far it is and is only written by that process. So no
//! two write the same file, any window sees all downloads, and they go on after a restart where they were.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::util::{esc, unesc};

/// What's asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    pub id: String,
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
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Go {
    #[default]
    Run,
    Pause,
    /// out of the list; what was fetched so far is deleted, a finished file stays
    Remove,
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
}

const GO: [(Go, &str); 3] = [(Go::Run, "run"), (Go::Pause, "pause"), (Go::Remove, "remove")];
const STATES: [(State, &str); 6] = [(State::Queued, "queued"), (State::Running, "running"), (State::Paused, "paused"), (State::Checking, "checking"), (State::Done, "done"), (State::Failed, "failed")];

fn text(s: &str) -> String {
    esc(Path::new(s))
}

fn plain(s: &str) -> String {
    unesc(s).to_string_lossy().into_owned()
}

impl Want {
    fn lines(&self) -> String {
        let go = GO.iter().find(|g| g.0 == self.go).map_or("run", |g| g.1);
        format!(
            "url={}\nreferrer={}\ncookies={}\nagent={}\nfolder={}\nname={}\nsum={}\nprivate={}\ngo={go}\ntries={}\n",
            text(&self.url), text(&self.referrer), text(&self.cookies), text(&self.agent), esc(&self.folder), text(&self.name), text(&self.sum), u8::from(self.private), self.tries
        )
    }

    fn read(id: &str, s: &str) -> Option<Want> {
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
                _ => {}
            }
        }
        is_web(&w.url).then_some(w)
    }
}

impl Now {
    pub(crate) fn lines(&self) -> String {
        let state = STATES.iter().find(|s| s.0 == self.state).map_or("queued", |s| s.1);
        let rest: Vec<String> = self.rest.iter().map(|(a, b)| format!("{a}-{b}")).collect();
        format!(
            "state={state}\nfile={}\npart={}\nsize={}\ngot={}\nspeed={}\nconnections={}\nresumes={}\nerror={}\ntries={}\nended={}\nrest={}\ntag={}\n",
            esc(&self.file), esc(&self.part), self.size, self.got, self.speed, self.connections, u8::from(self.resumes), text(&self.error), self.tries, self.ended, rest.join(","), text(&self.tag)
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

/// Where the list is. DALERIS_TEST_DOWNLOADS_DIR is a test hook.
pub fn list_dir() -> Option<PathBuf> {
    match std::env::var_os("DALERIS_TEST_DOWNLOADS_DIR") {
        Some(d) => Some(d.into()),
        None => Some(crate::util::log_dir()?.join("downloads")),
    }
}

/// Written whole and only then given its name, so nobody ever reads half of it. Only for the person's own eyes, as
/// there can be cookies in it.
pub(crate) fn write(file: &Path, lines: &str) -> std::io::Result<()> {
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
    o.open(&part)?.write_all(lines.as_bytes())?;
    std::fs::rename(&part, file)
}

/// Adds a download, or changes what's wanted of one that's there, and sees to it that somebody does it. Touches the
/// disk, so not for the window's own thread.
pub fn put(w: &Want) -> std::io::Result<()> {
    let refused = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    if !is_web(&w.url) || w.id.is_empty() || !w.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(refused());
    }
    write(&list_dir().ok_or_else(refused)?.join(format!("{}.want", w.id)), &w.lines())?;
    crate::fetch::see_to_it()
}

/// An id nobody else has, and later ones sort after earlier ones.
pub fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{:013}-{}-{}", crate::history::now(), std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// All downloads, the newest first. Touches the disk.
pub fn list() -> Vec<(Want, Now)> {
    let Some(files) = list_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut all: Vec<(Want, Now)> = files
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".want")?.to_string();
            let w = Want::read(&id, &std::fs::read_to_string(&p).ok()?)?;
            let n = std::fs::read_to_string(p.with_extension("now")).ok().and_then(|s| Now::read(&s)).unwrap_or_default();
            Some((w, n))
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
        let w = Want { id: "1-2".into(), url: "https://example.org/a%20b?x=1&y=2".into(), cookies: "a=b; c=\"d\"\\".into(), folder: "/tmp/ä b".into(), name: "x\ty.zip".into(), private: true, go: Go::Pause, tries: 3, ..Default::default() };
        assert_eq!(Want::read("1-2", &w.lines()), Some(w));
        let n = Now { state: State::Failed, file: "/tmp/a=b.zip".into(), size: 10, got: 4, resumes: true, error: "no\nanswer".into(), rest: vec![(4, 7), (9, 10)], tag: "\"abc\"".into(), ..Default::default() };
        assert_eq!(Now::read(&n.lines()), Some(n));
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
