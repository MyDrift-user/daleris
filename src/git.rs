//! What git says about a folder: asked of the installed `git` program, one short run at a time, never of the network. What
//! goes to a server or changes files is in `sync`, stashes are in `stash`, and where copies of repositories are on this PC in `copies`.
//!
//! A repository's own configuration can name programs that git starts by itself, already for `git status`, so one that
//! somebody else made is not to be trusted. That's kept in check twice:
//!
//! - `Git::command` switches off what can be: the file system monitor, hooks, the pager, signatures, external diffs, every
//!   way to the network (a repository with parts missing would fetch them), and bare repositories nobody asked for.
//! - What can't be switched off without a wrong answer are filters, which change a file's content before it's compared. So
//!   `Git::look` first reads the configuration, which starts nothing, and with a program named in it that status, log or
//!   diff would start, it stops there: `Why::Asks`. It goes on once the person has said yes to exactly those programs.
//!
//! Git's own refusal of repositories that belong to somebody else (safe.directory) holds: git is asked first which
//! repository it is, and everything after that names that one, so no other is found by accident.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

mod copies;
mod stash;
mod sync;
pub use copies::*;
pub use stash::*;
pub use sync::*;

/// How long one run may take. After that it's ended.
const QUICK: Duration = Duration::from_secs(10);
const STATUS: Duration = Duration::from_secs(20);
const HISTORY: Duration = Duration::from_secs(20);
/// The most of an answer that's taken in, and of a configuration file.
const MOST: usize = 256 << 20;
const MOST_CONFIG: u64 = 1 << 20;

/// The git program.
#[derive(Clone, Debug)]
pub struct Git {
    exe: PathBuf,
    /// its version, when that's too old to clone with
    pub old: Option<String>,
    /// in tests: a file in the place of the person's own configuration
    global: Option<PathBuf>,
}

static HERE: RwLock<Option<Option<Git>>> = RwLock::new(None);

/// Git, once it was looked for: Some(None) when it isn't installed.
pub fn here() -> Option<Option<Git>> {
    HERE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Git, without asking which version it is: that takes a run of it.
pub fn at_once() -> Option<Git> {
    // test hook: another one, or none when it isn't there
    let exe = match std::env::var_os("DALERIS_TEST_GIT") {
        Some(p) => Some(PathBuf::from(p)).filter(|p| p.is_file()),
        None => installed(),
    };
    exe.map(|exe| Git { exe, old: None, global: None })
}

/// Looks for git. Asks the disk, so not on the window's thread.
pub fn look_for_it() {
    let git = at_once().map(|git| Git { old: git.out_of_date(), ..git });
    *HERE.write().unwrap_or_else(PoisonError::into_inner) = Some(git);
}

/// In PATH, or where its installer puts it. By its whole path, as Windows would otherwise take a `git.exe` from the
/// folder being shown first.
fn installed() -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // the one macOS brings only offers to install Apple's tools until they're there. With them, it's in their folder
    if cfg!(target_os = "macos") {
        dirs.retain(|d| d != Path::new("/usr/bin"));
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/Library/Developer/CommandLineTools/usr/bin", "/Applications/Xcode.app/Contents/Developer/usr/bin"].map(PathBuf::from)); // i18n-ignore: folders
    }
    if cfg!(windows) {
        let at = |var: &str, rest: &str| std::env::var_os(var).map(|d| PathBuf::from(d).join(rest));
        dirs.extend([at("ProgramFiles", r"Git\cmd"), at("ProgramW6432", r"Git\cmd"), at("LOCALAPPDATA", r"Programs\Git\cmd")].into_iter().flatten());
    }
    dirs.into_iter().filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| can_run(p))
}

fn can_run(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 == 0 {
        return false;
    }
    m.is_file()
}

// ---------------------------------------------------------------- one run

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// nobody needs it any more
    Stopped,
    Late,
    /// it couldn't, in its own words
    Said(String),
}

/// Ends git with everything it started when dropped.
#[cfg(windows)]
struct Job(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn of(child: &std::process::Child) -> Option<Job> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::JobObjects::*;
        // SAFETY: plain calls on a job of our own and a process that's ours
        unsafe {
            let job = Job(CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &limits as *const _ as *const _, size_of_val(&limits) as u32).ok()?;
            AssignProcessToJobObject(job.0, windows::Win32::Foundation::HANDLE(child.as_raw_handle())).ok()?;
            Some(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Runs it and hands on what it writes, piece by piece, until `each` has had enough. It's ended once it takes longer than
/// `most` or `stop` is set.
fn run(c: Command, input: Option<Vec<u8>>, most: Duration, stop: &AtomicBool, each: impl FnMut(&[u8]) -> bool) -> Result<(), Fail> {
    run_heard(c, input, most, stop, each, |_| {})
}

/// The same, with what it says beside its answer, such as how far it is, going to `heard`.
fn run_heard(mut c: Command, input: Option<Vec<u8>>, most: Duration, stop: &AtomicBool, mut each: impl FnMut(&[u8]) -> bool, mut heard: impl FnMut(&[u8]) + Send + 'static) -> Result<(), Fail> {
    if stop.load(Ordering::Relaxed) {
        return Err(Fail::Stopped);
    }
    let start = Instant::now();
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    // a group of its own, so what it starts can be ended with it
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn().map_err(|e| Fail::Said(e.to_string()))?;
    // dropped at the end of this, whichever way that comes
    #[cfg(windows)]
    let _job = Job::of(&child);
    let (tx, rx) = sync_channel::<Vec<u8>>(16);
    let (say, all_said) = channel::<()>();
    let said = Arc::new(Mutex::new(Vec::new()));
    let mut started = true;
    if let (Some(mut to), Some(text)) = (child.stdin.take(), input) {
        started &= crate::bg::spawn("git-in", move || {
            let _ = to.write_all(&text);
        });
    }
    if let Some(mut from) = child.stdout.take() {
        started &= crate::bg::spawn("git-out", move || {
            let mut buf = vec![0; 64 << 10];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
    }
    if let Some(mut from) = child.stderr.take() {
        let said = said.clone();
        started &= crate::bg::spawn("git-err", move || {
            let mut buf = vec![0; 8 << 10];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                heard(&buf[..n]);
                // why it failed comes last
                let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
                said.extend_from_slice(&buf[..n]);
                let over = said.len().saturating_sub(8 << 10);
                said.drain(..over);
            }
            let _ = say.send(());
        });
    }
    let end = |child: &mut std::process::Child| {
        // SAFETY: the group is the child's own, and the child isn't waited for yet, so its number is still its own
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    if !started {
        end(&mut child);
        return Err(Fail::Said("no thread to read it with".into())); // i18n-ignore: for the log
    }
    let over = || if stop.load(Ordering::Relaxed) { Some(Fail::Stopped) } else { (start.elapsed() > most).then_some(Fail::Late) };
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(part) => {
                if !each(&part) {
                    end(&mut child);
                    return Ok(());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(why) = over() {
            end(&mut child);
            return Err(why);
        }
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(Fail::Said(e.to_string())),
        }
        if let Some(why) = over() {
            end(&mut child);
            return Err(why);
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    if status.success() {
        return Ok(());
    }
    // something it started may still hold on to that pipe
    let _ = all_said.recv_timeout(Duration::from_millis(500));
    let said = said.lock().unwrap_or_else(PoisonError::into_inner);
    Err(Fail::Said(String::from_utf8_lossy(&said).trim().to_string()))
}

/// The same, for all it writes.
fn output(c: Command, input: Option<Vec<u8>>, most: Duration, stop: &AtomicBool) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    run(c, input, most, stop, |part| {
        out.extend_from_slice(part);
        out.len() <= MOST
    })?;
    if out.len() > MOST { Err(Fail::Late) } else { Ok(out) }
}

/// Text from a repository as it can be shown: what would move the rest of the line about is left out.
pub fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect()
}

fn text(bytes: &[u8]) -> String {
    plain(&String::from_utf8_lossy(bytes))
}

// ---------------------------------------------------------------- which repository

/// Where a repository is: its folder, its git folder, and the one it shares with its other work trees.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub top: PathBuf,
    pub dir: PathBuf,
    pub common: PathBuf,
}

/// The nearest folder from `dir` up that has a `.git`, but none of `not`. A `.git` that points at a server doesn't count
/// unless `network`.
pub fn above(dir: &Path, not: &[PathBuf], network: bool) -> Option<PathBuf> {
    // inside of a git folder there's nothing to show
    if dir.components().any(|c| c.as_os_str() == ".git") {
        return None;
    }
    let top = dir.ancestors().find(|p| !not.iter().any(|n| n == p) && std::fs::symlink_metadata(p.join(".git")).is_ok())?;
    (network || !leads_away(top)).then(|| top.to_path_buf())
}

/// Whether the `.git` in `top` has its parts on a server.
fn leads_away(top: &Path) -> bool {
    let words = |p: &Path| read_plain(p).ok().flatten().map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default();
    let mut dir = top.join(".git");
    if let Some(to) = words(&dir).strip_prefix("gitdir:").map(str::trim) {
        if on_server(to) {
            return true;
        }
        dir = top.join(to);
    }
    on_server(&words(&dir.join("commondir")))
}

/// Does this name a place on a server? Windows signs in to one with the person's account just for looking.
fn on_server(path: &str) -> bool {
    (cfg!(windows) && (path.starts_with(r"\\") || path.starts_with("//"))) || crate::fscommon::is_network_path(Path::new(path))
}

/// Why there are no marks.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// the `.git` there isn't a repository's
    NotOne,
    /// git leaves it alone, as it belongs to somebody else
    Owner,
    /// its configuration has these programs run, each with the setting that says so
    Asks(Vec<(String, String)>),
    Git(Fail),
}

impl From<Fail> for Why {
    fn from(f: Fail) -> Why {
        Why::Git(f)
    }
}

/// A repository whose configuration was read.
#[derive(Debug)]
pub struct Known {
    pub place: Place,
    /// each file the configuration came from as it was then, None for one that wasn't there
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// the settings in them, in order
    values: Vec<(String, String)>,
}

impl Place {
    /// The folders in which something changes when git does something: a commit, another branch, a fetch, a push.
    pub fn watch(&self) -> Vec<PathBuf> {
        let mut out = vec![self.dir.clone()];
        if self.common != self.dir {
            out.push(self.common.clone());
        }
        // where the stash is, which nothing else tells of when one is taken off in a terminal
        out.push(self.common.join("refs"));
        out.extend(std::fs::read_dir(self.common.join("refs/remotes")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).take(3));
        out
    }
}

impl Known {
    /// Whether nothing has changed since: only then does what was found out about it still hold.
    fn holds(&self) -> bool {
        self.files.iter().all(|(f, was)| read_plain(f).is_ok_and(|now| now == *was))
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.values.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Whether new files are left alone here. A repository can have good reasons for that, such as one in the home folder.
    fn tracked_only(&self) -> bool {
        self.value("status.showuntrackedfiles").is_some_and(|v| matches!(v, "no" | "false"))
    }
}

/// A file's content, None when there's none. Not of a pipe or a device, which could wait for good.
fn read_plain(p: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::metadata(p) {
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
        // the folder itself stands for `.git` there: that it's one is all there is to know
        Ok(m) if m.is_dir() => Ok(Some(Vec::new())),
        Ok(m) if !m.is_file() || m.len() > MOST_CONFIG => Err(std::io::ErrorKind::InvalidData.into()),
        Ok(_) => std::fs::read(p).map(Some),
    }
}

/// Which of these settings have status, log or diff start a program. What Git LFS sets up doesn't count when it's exactly
/// that.
fn programs(values: &[(String, String)]) -> Vec<(String, String)> {
    let starts = |key: &str, value: &str| {
        let (section, rest) = key.split_once('.').unwrap_or((key, ""));
        let (sub, name) = rest.rsplit_once('.').unwrap_or(("", rest));
        match (section, name) {
            ("filter", "clean" | "smudge" | "process") => !(sub == "lfs" && LFS.contains(&(name, value))),
            // what it runs in turn is set in the same place
            ("lfs", "clean" | "smudge" | "path") => sub.starts_with("extension.") || sub.starts_with("customtransfer."),
            // git's own monitor, with a yes, or a program
            ("core", "fsmonitor") => !matches!(value.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "0" | "1"),
            // starts nothing, but reading these from a server signs in to it
            ("core", "excludesfile" | "attributesfile") | ("mailmap", "file") | ("diff", "orderfile") => on_server(value),
            ("diff", "external" | "command" | "textconv") | ("gpg", "program") | ("hook", "command") | (UNREAD, "") => true,
            _ => false,
        }
    };
    let mut out: Vec<(String, String)> = values.iter().filter(|(k, v)| !v.is_empty() && starts(k, v)).cloned().collect();
    out.sort();
    out.dedup();
    out
}

/// What `git lfs install --local` writes, also with --skip-smudge.
const LFS: [(&str, &str); 5] = [
    ("clean", "git-lfs clean -- %f"), // i18n-ignore: a command
    ("smudge", "git-lfs smudge -- %f"), // i18n-ignore: a command
    ("smudge", "git-lfs smudge --skip -- %f"), // i18n-ignore: a command
    ("process", "git-lfs filter-process"), // i18n-ignore: a command
    ("process", "git-lfs filter-process --skip"), // i18n-ignore: a command
];

/// Stands before a file the configuration includes that couldn't be read, so nobody knows what it sets.
const UNREAD: &str = "include";

impl Git {
    /// Git in `dir`, or in a repository that's known, with everything off that would have it start something.
    fn command(&self, dir: &Path, place: Option<&Place>) -> Command {
        let mut c = crate::update::hidden(&self.exe);
        // what a terminal Daleris was started from says about another repository isn't for this one
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("GIT_") && !matches!(&*name, "GIT_CONFIG_GLOBAL" | "GIT_CONFIG_SYSTEM" | "GIT_CONFIG_NOSYSTEM" | "GIT_EXEC_PATH") {
                c.env_remove(&k);
            }
        }
        if let Some(g) = &self.global {
            // and nothing of what's set for the whole PC, as in the tests' own runs of git
            c.env("GIT_CONFIG_GLOBAL", g).env("GIT_CONFIG_NOSYSTEM", "1");
        }
        c.current_dir(dir).envs([
            // never in the way of git in a terminal, and the index stays as it is
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_TERMINAL_PROMPT", "0"),
            // objects that aren't here aren't fetched, nor could they be
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_ALLOW_PROTOCOL", "none"),
            ("GIT_LITERAL_PATHSPECS", "1"),
            ("LC_ALL", "C"),
        ]);
        c.args(["--no-pager", "-c", "core.fsmonitor=false", "-c", "safe.bareRepository=explicit", "-c", "log.showSignature=false"]);
        // a file is no folder, so there are no hooks in it
        let mut hooks = std::ffi::OsString::from("core.hooksPath=");
        hooks.push(&self.exe);
        c.arg("-c").arg(hooks);
        if let Some(p) = place {
            let with = |name: &str, p: &Path| {
                let mut a = std::ffi::OsString::from(name);
                a.push(p);
                a
            };
            // named, so that it's this one and none that git would come across
            c.arg(with("--git-dir=", &p.dir)).arg(with("--work-tree=", &p.top));
        }
        c
    }

    /// Whether `top` is the folder of a repository git would work with, and where its parts are.
    fn place(&self, top: &Path, stop: &AtomicBool) -> Result<Place, Why> {
        let mut c = self.command(top, None);
        c.args(["rev-parse", "--is-inside-work-tree", "--absolute-git-dir", "--git-common-dir", "--show-cdup"]);
        let out = match output(c, None, QUICK, stop) {
            Ok(out) => out,
            Err(Fail::Said(s)) if s.contains("dubious ownership") => return Err(Why::Owner), // i18n-ignore: git's words
            Err(Fail::Said(s)) if s.contains("not a git repository") => return Err(Why::NotOne), // i18n-ignore: git's words
            Err(f) => return Err(f.into()),
        };
        let lines: Vec<&[u8]> = out.split(|b| *b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).collect();
        // the last one says how far up its folder is: not at all, or it's a repository around this one that was found
        let [b"true", dir, common, b"", b""] = lines[..] else { return Err(Why::NotOne) };
        Ok(Place { top: top.to_path_buf(), dir: top.join(os(dir)), common: top.join(os(common)) })
    }

    /// Reads the configuration of the repository in `top`. Starts nothing that's named in it.
    fn know(&self, top: &Path, stop: &AtomicBool) -> Result<Known, Why> {
        let place = self.place(top, stop)?;
        let mut files = vec![(top.join(".git"), read_plain(&top.join(".git")).unwrap_or_default())];
        let mut values = Vec::new();
        let mut todo = VecDeque::from([place.common.join("config"), place.common.join("config.worktree"), place.dir.join("config.worktree")]);
        // the objects of another repository, which may be on a server
        for l in read_plain(&place.common.join("objects/info/alternates")).ok().flatten().unwrap_or_default().split(|b| *b == b'\n') {
            if on_server(&String::from_utf8_lossy(l)) {
                values.push((UNREAD.to_string(), text(l)));
            }
        }
        while let Some(f) = todo.pop_front() {
            if files.iter().any(|(p, _)| *p == f) {
                continue;
            }
            let unread = (UNREAD.to_string(), f.display().to_string());
            if files.len() > 24 || on_server(&f.to_string_lossy()) {
                values.push(unread);
                continue;
            }
            let Ok(bytes) = read_plain(&f) else {
                values.push(unread);
                continue;
            };
            files.push((f.clone(), bytes.clone()));
            let Some(bytes) = bytes else { continue };
            let here = self.config(&bytes, &["--list"], stop)?;
            if here.iter().any(|(k, _)| k.starts_with("include")) {
                // with ~ and the like filled in as git does it. All of them, whatever condition they're under
                for (_, to) in self.config(&bytes, &["--type=path", "--get-regexp", r"^include(if)?\..*path$"], stop)? {
                    todo.push_back(f.parent().unwrap_or(&f).join(os(to.as_bytes())));
                }
            }
            values.extend(here);
        }
        Ok(Known { place, files, values })
    }

    /// The settings in a configuration file's bytes: git reads exactly those, whatever happens to the file.
    fn config(&self, bytes: &[u8], ask: &[&str], stop: &AtomicBool) -> Result<Vec<(String, String)>, Fail> {
        // from where git itself is, which is in no repository
        let mut c = self.command(self.exe.parent().unwrap_or(&self.exe), None);
        c.args(["config", "--file", "-", "--no-includes", "-z"]).args(ask);
        Ok(settings(&output(c, Some(bytes.to_vec()), QUICK, stop)?))
    }
}

/// `key\nvalue\0` pairs. A key alone stands for a yes.
fn settings(out: &[u8]) -> Vec<(String, String)> {
    let one = |p: &[u8]| {
        let p = String::from_utf8_lossy(p);
        p.split_once('\n').map_or_else(|| (p.to_string(), "true".to_string()), |(k, v)| (k.to_string(), v.to_string()))
    };
    out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(one).collect()
}

/// A path as git writes it.
fn os(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    return PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes));
    #[cfg(not(unix))]
    PathBuf::from(String::from_utf8_lossy(bytes).replace('/', "\\"))
}

/// Where `path` is in the repository, as git writes it.
pub fn within(top: &Path, path: &Path) -> Option<Vec<u8>> {
    let p = path.strip_prefix(top).ok()?;
    #[cfg(unix)]
    return Some(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec());
    #[cfg(not(unix))]
    Some(p.to_string_lossy().replace('\\', "/").into_bytes())
}

// ---------------------------------------------------------------- status

pub const STAGED: u8 = 1;
pub const CHANGED: u8 = 2;
pub const NEW: u8 = 4;
pub const RENAMED: u8 = 8;
pub const CONFLICT: u8 = 16;
pub const IGNORED: u8 = 32;
/// a folder with something in it that has changed
pub const INSIDE: u8 = 64;
/// a folder that git names as a whole: what's said of it goes for everything in it
const WHOLE: u8 = 128;
/// everything that makes a change
pub const ANY_CHANGE: u8 = STAGED | CHANGED | NEW | RENAMED | CONFLICT | INSIDE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Doing {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Head {
    /// None when a commit is checked out and no branch
    pub branch: Option<String>,
    /// None before the first one
    pub commit: Option<String>,
    /// None too when the server hasn't got it
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub doing: Option<Doing>,
}

impl Head {
    /// The branch's name, or the commit's first letters.
    pub fn name(&self) -> String {
        self.branch.as_deref().map(plain).unwrap_or_else(|| self.commit.as_deref().unwrap_or_default().chars().take(8).collect())
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub head: Head,
    marks: HashMap<Box<[u8]>, u8>,
    /// what renamed ones were called
    from: HashMap<Box<[u8]>, String>,
    /// how many items have changed, also those that are gone
    pub changes: usize,
    /// something is staged
    staged: bool,
    /// the latest first
    pub stashes: Vec<Stash>,
}

/// Windows and macOS take names in upper and lower case for the same.
fn key(path: &[u8]) -> Box<[u8]> {
    if cfg!(any(windows, target_os = "macos")) { String::from_utf8_lossy(path).to_lowercase().into_bytes().into() } else { path.into() }
}

fn parent(path: &[u8]) -> Option<&[u8]> {
    path.iter().rposition(|b| *b == b'/').map(|i| &path[..i])
}

impl Status {
    /// What's to say about the item at `path`, as `within` gives it.
    pub fn mark(&self, path: &[u8]) -> u8 {
        let path = key(path);
        if let Some(m) = self.marks.get(&path) {
            return m & !WHOLE;
        }
        let mut up = parent(&path);
        while let Some(p) = up {
            if let Some(m) = self.marks.get(p).filter(|m| **m & WHOLE != 0) {
                return m & (NEW | IGNORED);
            }
            up = parent(p);
        }
        0
    }

    pub fn was(&self, path: &[u8]) -> Option<&str> {
        self.from.get(&key(path)).map(String::as_str)
    }

    fn add(&mut self, path: &[u8], bits: u8) {
        let whole = path.strip_suffix(b"/");
        let path = key(whole.unwrap_or(path));
        if bits != 0 {
            *self.marks.entry(path.clone()).or_default() |= bits | if whole.is_some() { WHOLE } else { 0 };
        }
        if bits == IGNORED {
            return;
        }
        let mut up = parent(&path);
        while let Some(p) = up {
            let m = self.marks.entry(p.into()).or_default();
            if *m & INSIDE != 0 {
                return;
            }
            *m |= INSIDE;
            up = parent(p);
        }
    }

    /// Reads `status --porcelain=v2 --branch -z`. What it doesn't know it leaves out.
    fn read(out: &[u8]) -> Status {
        let mut s = Status::default();
        let mut compared = false;
        let mut parts = out.split(|b| *b == 0);
        while let Some(p) = parts.next() {
            let nth = |n: usize| p.splitn(n + 1, |b| *b == b' ').nth(n);
            let xy = p.get(2..4).map_or((b'.', b'.'), |xy| (xy[0], xy[1]));
            if matches!(p.first(), Some(b'1' | b'2' | b'u')) {
                s.staged |= xy.0 != b'.';
                // another commit in a submodule is none of a stash's business
                s.changes += usize::from(xy.0 != b'.' || !nth(2).is_some_and(|sub| sub.starts_with(b"S")));
            }
            match p.first() {
                Some(b'#') => {
                    compared |= p.starts_with(b"# branch.ab ");
                    s.head.read(&String::from_utf8_lossy(p));
                }
                Some(b'1') => {
                    if let Some(path) = nth(8) {
                        s.add(path, bits(xy));
                    }
                }
                Some(b'2') => {
                    let was = parts.next().unwrap_or_default();
                    if let Some(path) = nth(9) {
                        s.add(path, bits(xy));
                        s.add(was, 0);
                        s.from.insert(key(path), text(was));
                    }
                }
                Some(b'u') => {
                    if let Some(path) = nth(10) {
                        s.add(path, CONFLICT);
                    }
                }
                Some(b'?') => {
                    s.changes += 1;
                    s.add(p.get(2..).unwrap_or_default(), NEW);
                }
                Some(b'!') => s.add(p.get(2..).unwrap_or_default(), IGNORED),
                _ => {}
            }
        }
        // git names the branch that's followed also when the server hasn't got it, and only doesn't compare the two.
        // Before the first commit it never does
        if !compared && s.head.commit.is_some() {
            s.head.upstream = None;
        }
        s
    }
}

/// From git's two letters: what's staged, and what's changed since. One that's gone has no mark, only its folders do.
fn bits((x, y): (u8, u8)) -> u8 {
    if y == b'D' || (x == b'D' && y == b'.') {
        return 0;
    }
    let staged = match x {
        b'M' | b'T' => STAGED,
        b'A' | b'C' => STAGED | NEW,
        b'R' => STAGED | RENAMED,
        _ => 0,
    };
    staged
        | match y {
            b'M' | b'T' => CHANGED,
            b'A' => NEW,
            b'R' => RENAMED,
            _ => 0,
        }
}

impl Head {
    fn read(&mut self, line: &str) {
        let Some((name, value)) = line.strip_prefix("# branch.").and_then(|l| l.split_once(' ')) else { return };
        let some = |not: &str| (value != not).then(|| value.to_string());
        match name {
            "oid" => self.commit = some("(initial)"),
            "head" => self.branch = some("(detached)"),
            "upstream" => self.upstream = some(""),
            "ab" => {
                let mut n = value.split(' ').map(|n| n.trim_start_matches(['+', '-']).parse().unwrap_or(0));
                (self.ahead, self.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            }
            _ => {}
        }
    }

    /// Whether something was begun that isn't finished.
    fn doing(&mut self, dir: &Path) {
        let there = |f: &str| std::fs::symlink_metadata(dir.join(f)).is_ok();
        self.doing = if there("rebase-merge") || there("rebase-apply") {
            // the branch that's being moved, which isn't checked out meanwhile
            let name = ["rebase-merge/head-name", "rebase-apply/head-name"].iter().find_map(|f| read_plain(&dir.join(f)).ok().flatten());
            if let Some(b) = name.as_deref().and_then(|n| n.strip_prefix(b"refs/heads/")).filter(|_| self.branch.is_none()) {
                self.branch = Some(String::from_utf8_lossy(b).trim().to_string());
            }
            Some(Doing::Rebase)
        } else if there("MERGE_HEAD") {
            Some(Doing::Merge)
        } else if there("CHERRY_PICK_HEAD") {
            Some(Doing::CherryPick)
        } else if there("REVERT_HEAD") {
            Some(Doing::Revert)
        } else {
            there("BISECT_LOG").then_some(Doing::Bisect)
        };
    }
}

/// What a look at a repository found.
pub struct Look {
    pub known: Option<Arc<Known>>,
    pub status: Result<Status, Why>,
    pub web: Option<Web>,
    pub took: Duration,
}

impl Git {
    /// The state of the repository in `top`. `before` and `web` are from the last look, `trusted` the programs the person
    /// said yes to there, and with `all` untracked and ignored files are looked for too, which has to read every folder.
    pub fn look(&self, top: &Path, before: Option<Arc<Known>>, trusted: Option<&str>, all: bool, web: Option<Web>, stop: &AtomicBool) -> Look {
        let start = Instant::now();
        let mut known = before.filter(|k| k.holds());
        let kept = known.is_some();
        let mut now = None;
        let status = (|| {
            let k = match &known {
                Some(k) => k.clone(),
                None => known.insert(Arc::new(self.know(top, stop)?)).clone(),
            };
            let asks = programs(&k.values);
            if !asks.is_empty() && trusted != Some(&trust(&asks)) {
                return Err(Why::Asks(asks));
            }
            let mut status = self.status(&k, all, stop)?;
            // the marks are there without them
            status.stashes = self.stashes(&k, stop).or_else(|f| if f == Fail::Stopped { Err(f) } else { Ok(Vec::new()) })?;
            now = self.web(&k, &status.head, web.filter(|_| kept), stop);
            Ok(status)
        })();
        Look { known, status, web: now, took: start.elapsed() }
    }

    fn status(&self, k: &Known, all: bool, stop: &AtomicBool) -> Result<Status, Fail> {
        let mut c = self.command(&k.place.top, Some(&k.place));
        // Not into submodules: a git of its own would run there, by a configuration nobody has looked at. Whether another
        // commit is checked out there is seen without.
        c.args(["status", "--porcelain=v2", "--branch", "-z", "--ignore-submodules=dirty"]);
        c.args(if all && !k.tracked_only() { &["--untracked-files=normal", "--ignored=matching"][..] } else { &["--untracked-files=no"] });
        let mut s = Status::read(&output(c, None, STATUS, stop)?);
        s.head.doing(&k.place.dir);
        Ok(s)
    }
}

/// What a yes is remembered by: every one of the programs, exactly as written.
pub fn trust(asks: &[(String, String)]) -> String {
    asks.iter().map(|(k, v)| format!("{k}\0{v}\0")).collect()
}

// ---------------------------------------------------------------- on the web

/// What runs on a server, which decides how a link to a file looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    GitHub,
    GitLab,
    Forgejo,
    Other,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 4] = [(Kind::GitHub, "github"), (Kind::GitLab, "gitlab"), (Kind::Forgejo, "forgejo"), (Kind::Other, "other")];

    pub fn from_word(w: &str) -> Option<Kind> {
        Kind::ALL.iter().find(|k| k.1 == w).map(|k| k.0)
    }

    pub fn word(self) -> &'static str {
        Kind::ALL.iter().find(|k| k.0 == self).map_or("other", |k| k.1)
    }

    /// As far as its name tells.
    pub fn of(host: &str) -> Kind {
        match host.split(':').next().unwrap_or(host) {
            "github.com" => Kind::GitHub,
            "codeberg.org" => Kind::Forgejo,
            h if h.starts_with("gitlab.") => Kind::GitLab,
            h if h.starts_with("forgejo.") || h.starts_with("gitea.") => Kind::Forgejo,
            _ => Kind::Other,
        }
    }

    /// What it's called, None when nobody knows.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Kind::GitHub => Some("GitHub"), // i18n-ignore: a name
            Kind::GitLab => Some("GitLab"), // i18n-ignore: a name
            Kind::Forgejo => Some("Forgejo"), // i18n-ignore: a name
            Kind::Other => None,
        }
    }
}

/// What a link leads to.
#[derive(Debug, Clone, PartialEq)]
enum At {
    /// the commit that's checked out, which the server has
    Commit(String),
    /// the server hasn't got it, but the branch
    Branch(String),
    Nowhere,
}

/// Where a repository is on the web.
#[derive(Debug, Clone, PartialEq)]
pub struct Web {
    /// `https://` and the server
    base: String,
    /// the server, with its port when it has one of its own
    pub host: String,
    repo: String,
    at: At,
}

/// The server and the repository in a remote's address, without the name and password that may be in there. None for a
/// folder on this PC, and for what isn't one.
fn address(url: &str) -> Option<Web> {
    let url = url.trim();
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, at, repo) = match url.split_once("://") {
        Some((s, rest)) => {
            let (at, repo) = rest.split_once('/')?;
            (s.to_ascii_lowercase(), at, repo)
        }
        // git@example.org:owner/name
        None => {
            let (at, repo) = url.split_once(':')?;
            // C:\ is no server
            if at.contains(['/', '\\']) || at.len() < 2 {
                return None;
            }
            ("ssh".into(), at, repo)
        }
    };
    let host = at.rsplit('@').next()?.to_ascii_lowercase();
    let web = matches!(scheme.as_str(), "https" | "http");
    if !web && !matches!(scheme.as_str(), "ssh" | "git" | "git+ssh" | "ssh+git") {
        return None;
    }
    // the port of ssh isn't the one the pages are on
    let port = host.rfind(':').filter(|i| !host[*i..].contains(']'));
    let host = if web { host.as_str() } else { &host[..port.unwrap_or(host.len())] };
    let host = match host {
        "ssh.github.com" => "github.com",
        "altssh.gitlab.com" => "gitlab.com",
        h => h.strip_suffix(if scheme == "http" { ":80" } else { ":443" }).unwrap_or(h),
    };
    let good = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']');
    let repo = repo.split(['?', '#']).next().unwrap_or_default().trim_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo).trim_end_matches('/');
    if host.is_empty() || !host.chars().all(good) || repo.is_empty() || repo.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return None;
    }
    let base = format!("{}://{host}", if scheme == "http" { "http" } else { "https" });
    // what's written with % already stays
    Some(Web { base, host: host.to_string(), repo: percent(repo.as_bytes(), b"/%~+"), at: At::Nowhere })
}

fn percent(bytes: &[u8], keep: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"-._".contains(&b) || keep.contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl Web {
    pub fn page(&self) -> String {
        format!("{}/{}", self.base, self.repo)
    }

    /// The page of the branch that's checked out, or of the repository when the server hasn't got it.
    pub fn branch_page(&self, kind: Kind, head: &Head) -> String {
        let at = match (&self.at, &head.branch, &head.upstream) {
            // the server has the commit, and by that the branch, when it's followed
            (At::Commit(_), Some(b), Some(_)) if head.ahead == 0 && head.behind == 0 => At::Branch(b.clone()),
            (at, ..) => at.clone(),
        };
        Web { at, ..self.clone() }.link(kind, b"", true).unwrap_or_else(|| self.page())
    }

    /// The link to the item at `path`, as `within` gives it. None when the server has neither the commit nor the branch. On
    /// a server of which nobody knows what it is, the repository's page.
    pub fn link(&self, kind: Kind, path: &[u8], is_dir: bool) -> Option<String> {
        let (at, commit) = match &self.at {
            _ if kind == Kind::Other => return Some(self.page()),
            At::Commit(c) => (percent(c.as_bytes(), b"/"), true),
            At::Branch(b) => (percent(b.as_bytes(), b"/"), false),
            At::Nowhere => return None,
        };
        let what = match (kind, is_dir, commit) {
            (Kind::Forgejo, _, true) => "src/commit",
            (Kind::Forgejo, _, false) => "src/branch",
            (Kind::GitLab, true, _) => "-/tree",
            (Kind::GitLab, false, _) => "-/blob",
            (_, true, _) => "tree",
            (_, false, _) => "blob",
        };
        let mut out = format!("{}/{what}/{at}", self.page());
        if !path.is_empty() {
            out.push('/');
            out += &percent(path, b"/~");
        }
        Some(out)
    }
}

impl Git {
    /// Where the repository is on the web, by the address of the remote its branch follows, or else origin, or else the
    /// first. Whether the server has the commit is taken from what was last fetched or pushed: nobody is asked.
    fn web(&self, k: &Known, head: &Head, before: Option<Web>, stop: &AtomicBool) -> Option<Web> {
        // once the server has it, it always has
        if let Some(b) = before.filter(|b| head.commit.as_ref().is_some_and(|c| b.at == At::Commit(c.clone()))) {
            return Some(b);
        }
        let branch = head.branch.as_deref();
        let of = |what: &str| branch.and_then(|b| k.value(&format!("branch.{b}.{what}")));
        let remote = k.remote(branch)?;
        let git = |args: &[&str]| {
            let mut c = self.command(&k.place.top, Some(&k.place));
            c.args(args);
            output(c, None, QUICK, stop).ok().map(|out| String::from_utf8_lossy(&out).trim().to_string())
        };
        // as git would use it: people have short names for servers. It doesn't go there
        let mut web = address(&git(&["ls-remote", "--get-url", "--", remote])?)?;
        let Some(commit) = &head.commit else { return Some(web) };
        let refs = format!("refs/remotes/{remote}/");
        let there = |args: &[&str]| git(args).is_some_and(|out| !out.is_empty());
        if there(&["for-each-ref", "--count=1", "--format=%(refname)", "--contains", commit, "--", &refs]) {
            web.at = At::Commit(commit.clone());
        } else {
            let names = [of("merge").and_then(|m| m.strip_prefix("refs/heads/")), branch];
            if let Some(b) = names.into_iter().flatten().find(|b| there(&["for-each-ref", "--count=1", "--format=%(refname)", "--", &format!("{refs}{b}")])) {
                web.at = At::Branch(b.to_string());
            }
        }
        Some(web)
    }
}

// ---------------------------------------------------------------- the last commit of each item

/// The commit that last changed something.
#[derive(Debug, Clone, PartialEq)]
pub struct Last {
    pub subject: String,
    pub author: String,
    /// in seconds since 1970
    pub at: u64,
}

/// Takes in what `log` writes, whatever pieces it comes in: a commit's fields, then the files it changed, each ending in
/// a zero byte. A commit begins with `mark`, which no file name can foresee.
struct LogReader {
    mark: Vec<u8>,
    rest: Vec<u8>,
    now: Last,
    field: u8,
}

impl LogReader {
    fn take(&mut self, part: &[u8], mut found: impl FnMut(&[u8], &Last)) {
        self.rest.extend_from_slice(part);
        let Some(end) = self.rest.iter().rposition(|b| *b == 0) else { return };
        let done: Vec<u8> = self.rest.drain(..=end).collect();
        for p in done[..end].split(|b| *b == 0) {
            if let Some(subject) = p.strip_prefix(&self.mark[..]) {
                self.now.subject = text(subject);
                self.field = 1;
                continue;
            }
            match self.field {
                0 => {}
                1 => self.now.author = text(p),
                2 => self.now.at = String::from_utf8_lossy(p).parse().unwrap_or(0),
                // a line feed comes before the first
                3 => found(p.strip_prefix(b"\n").unwrap_or(p), &self.now),
                _ => found(p, &self.now),
            }
            self.field = if self.field == 0 { 0 } else { (self.field + 1).min(4) };
        }
    }
}

impl Git {
    /// Goes back from `commit` until it knows which one last changed each of `wanted` (places in the repository, files or
    /// folders), and tells them as they're found. Gives up after a while: a long history can take minutes.
    pub fn last(&self, k: &Known, commit: &str, mut wanted: Vec<Vec<u8>>, stop: &AtomicBool, mut each: impl FnMut(Vec<(Vec<u8>, Last)>)) -> Result<(), Fail> {
        static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let mark = format!("{time:x}.{:x}.{:x}", std::process::id(), RUN.fetch_add(1, Ordering::Relaxed));
        let mut c = self.command(&k.place.top, Some(&k.place));
        c.args(["-c", "log.showRoot=true", "-c", "log.follow=false", "log", "-z", "--name-only", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-relative"]);
        c.args(["--no-show-signature", "--no-decorate", "--no-notes", "--no-color", "--encoding=UTF-8"]);
        c.arg(format!("--format={mark}%s%x00%an%x00%at")).args([commit, "--"]).args(wanted.iter().map(|w| os(w)));
        let mut log = LogReader { mark: mark.into_bytes(), rest: Vec::new(), now: Last { subject: String::new(), author: String::new(), at: 0 }, field: 0 };
        run(c, None, HISTORY, stop, |part| {
            let mut found = Vec::new();
            log.take(part, |file, last| {
                wanted.retain(|w| {
                    let hit = file.strip_prefix(&w[..]).is_some_and(|rest| rest.is_empty() || rest[0] == b'/');
                    if hit {
                        found.push((w.clone(), last.clone()));
                    }
                    !hit
                });
            });
            if !found.is_empty() {
                each(found);
            }
            !wanted.is_empty()
        })
    }
}

// ---------------------------------------------------------------- the person's own settings

/// Name, email and the first branch of a new repository.
pub const OWN: [&str; 3] = ["user.name", "user.email", "init.defaultbranch"];

impl Git {
    /// The person's own git settings, in the order of `OWN`, empty when they aren't set.
    pub fn own(&self) -> [String; 3] {
        let mut c = self.command(self.exe.parent().unwrap_or(&self.exe), None);
        c.args(["config", "--global", "--includes", "--list", "-z"]);
        // git says no when there's no file yet
        let all = settings(&output(c, None, QUICK, &AtomicBool::new(false)).unwrap_or_default());
        OWN.map(|k| all.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default())
    }

    /// Sets one of them, or takes it away when it's empty. What git has to say when it can't.
    pub fn set_own(&self, key: &str, value: &str) -> Result<(), String> {
        let dir = self.exe.parent().unwrap_or(&self.exe);
        let git = |args: &[&str]| {
            let mut c = self.command(dir, None);
            c.args(args);
            output(c, None, QUICK, &AtomicBool::new(false)).map(|_| ())
        };
        let done = if value.is_empty() {
            // one that isn't set is no trouble
            if self.own()[OWN.iter().position(|k| *k == key).unwrap_or(0)].is_empty() { Ok(()) } else { git(&["config", "--global", "--unset-all", "--", key]) }
        } else {
            let fine = if key == OWN[2] { git(&["check-ref-format", "--branch", value]) } else { Ok(()) };
            fine.and_then(|()| git(&["config", "--global", "--replace-all", "--", key, value]))
        };
        done.map_err(|f| match f {
            Fail::Said(s) => plain(&s),
            _ => String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUN: AtomicBool = AtomicBool::new(false);

    /// A folder of its own for a test, gone when it's over.
    pub(super) struct Repo {
        pub(super) git: Git,
        pub(super) base: PathBuf,
        pub(super) top: PathBuf,
        /// git writes files with \r\n and commits them with \n, as it's set up on Windows
        pub(super) crlf: bool,
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    impl Repo {
        /// None, said clearly, where there's no git to test with.
        pub(super) fn new(name: &str) -> Option<Repo> {
            let Some(exe) = installed() else {
                eprintln!("SKIPPED {name}: git isn't installed here");
                return None;
            };
            let base = std::env::temp_dir().join(format!("daleris-git-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(base.join("repo")).unwrap();
            let base = std::fs::canonicalize(&base).unwrap();
            // Windows's long form of it, which git doesn't take
            let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
            std::fs::write(base.join("global"), "[user]\n\tname = T\n\temail = t@example.org\n[init]\n\tdefaultBranch = main\n[protocol \"file\"]\n\tallow = always\n[commit]\n\tgpgSign = false\n").unwrap();
            let r = Repo { git: Git { exe, old: None, global: Some(base.join("global")) }, top: base.join("repo"), base, crlf: false };
            r.git(&["init", "-q"]);
            Some(r)
        }

        /// Runs a test with line ends left alone and with git changing them, on every system.
        pub(super) fn both_ways(name: &str, test: impl Fn(Repo)) {
            for crlf in [false, true] {
                let Some(mut r) = Repo::new(&format!("{name}-{crlf}")) else { return };
                eprintln!("autocrlf {crlf}");
                r.git(&["config", "--global", "core.autocrlf", &crlf.to_string()]);
                r.crlf = crlf;
                test(r);
            }
        }

        /// A text as git writes it into a file.
        pub(super) fn by_git(&self, text: &str) -> String {
            if self.crlf { text.replace('\n', "\r\n") } else { text.into() }
        }

        /// Git as in a terminal.
        pub(super) fn try_git(&self, dir: &Path, args: &[&str]) -> bool {
            let mut c = Command::new(&self.git.exe);
            c.current_dir(dir).env("GIT_CONFIG_GLOBAL", self.base.join("global")).env("GIT_CONFIG_NOSYSTEM", "1").args(args);
            c.stdin(Stdio::null()).output().unwrap().status.success()
        }

        pub(super) fn git(&self, args: &[&str]) {
            assert!(self.try_git(&self.top, args), "git {args:?}");
        }

        pub(super) fn write(&self, name: &str, text: &str) {
            let p = self.top.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        pub(super) fn commit(&self, say: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", say]);
        }

        fn look(&self) -> Look {
            self.git.look(&self.top, None, None, true, None, &RUN)
        }

        fn status(&self) -> Status {
            self.look().status.unwrap()
        }
    }

    #[test]
    fn every_kind_of_change_is_told_apart() {
        let Some(r) = Repo::new("kinds") else { return };
        let long = "one\ntwo\nthree\nfour\nfive\n";
        for f in ["changed", "staged", "both", "deep/down/file", "old name", "gone/file", "same"] {
            r.write(f, &format!("{f}\n{long}"));
        }
        r.write(".gitignore", "*.o\nout/\n");
        r.commit("first");
        r.write("changed", "x");
        r.write("staged", "x");
        r.write("both", "x");
        r.git(&["add", "staged", "both"]);
        r.write("both", "y");
        r.git(&["mv", "old name", "new name"]);
        r.write("deep/down/file", "x");
        std::fs::remove_file(r.top.join("gone/file")).unwrap();
        r.write("gone/ignored.o", "x");
        r.write("added", "x");
        r.git(&["add", "added"]);
        r.write("fresh/in/file", "x");
        r.write("out/in/file", "x");
        r.write("x.o", "x");
        let s = r.status();
        for (path, want) in [
            ("changed", CHANGED),
            ("staged", STAGED),
            ("both", STAGED | CHANGED),
            ("new name", STAGED | RENAMED),
            ("old name", 0),
            ("deep/down/file", CHANGED),
            ("deep/down", INSIDE),
            ("deep", INSIDE),
            ("gone", INSIDE),
            ("added", STAGED | NEW),
            ("fresh", NEW),
            ("fresh/in/file", NEW),
            ("out", IGNORED),
            ("out/in/file", IGNORED),
            ("x.o", IGNORED),
            ("same", 0),
            ("", 0),
        ] {
            assert_eq!(s.mark(path.as_bytes()), want, "{path}");
        }
        assert_eq!(s.was(b"new name"), Some("old name"));
        assert_eq!(s.head.branch.as_deref(), Some("main"));
        // a look that takes too long goes on without the untracked ones
        let quick = r.git.look(&r.top, None, None, false, None, &RUN).status.unwrap();
        assert_eq!((quick.mark(b"changed"), quick.mark(b"fresh")), (CHANGED, 0));
    }

    #[test]
    fn a_conflict_and_what_is_going_on() {
        let Some(r) = Repo::new("conflict") else { return };
        r.write("d/f", "one\n");
        r.commit("one");
        r.git(&["checkout", "-q", "-b", "side"]);
        r.write("d/f", "side\n");
        r.commit("side");
        r.git(&["checkout", "-q", "main"]);
        r.write("d/f", "main\n");
        r.commit("main");
        assert!(!r.try_git(&r.top, &["merge", "side"]));
        let s = r.status();
        assert_eq!((s.mark(b"d/f"), s.mark(b"d"), s.head.doing), (CONFLICT, INSIDE, Some(Doing::Merge)));
        r.git(&["merge", "--abort"]);
        assert!(!r.try_git(&r.top, &["rebase", "side"]));
        let s = r.status();
        assert_eq!((s.head.branch.as_deref(), s.head.doing), (Some("main"), Some(Doing::Rebase)), "the branch being moved is named");
    }

    #[test]
    fn any_name_comes_through() {
        let Some(r) = Repo::new("names") else { return };
        let mut names = vec!["Zürich ä ö.txt", "with  spaces", "it's", "-n", "日本"];
        if cfg!(not(windows)) {
            // Windows has no names like these
            names.extend(["ends in a space ", "a \"quoted\" one", "two\nlines", "tab\there", "back\\slash", "? x", "star*"]);
        }
        for n in &names {
            r.write(n, "x");
        }
        r.commit("names");
        for n in &names {
            r.write(n, "y");
        }
        let look = r.look();
        let s = look.status.unwrap();
        for n in &names {
            assert_eq!(s.mark(&within(&r.top, &r.top.join(n)).unwrap()), CHANGED, "{n:?}");
        }
        let mut got = HashMap::new();
        r.git.last(&look.known.unwrap(), s.head.commit.as_deref().unwrap(), names.iter().map(|n| n.as_bytes().to_vec()).collect(), &RUN, |l| got.extend(l)).unwrap();
        for n in &names {
            assert_eq!(got.get(n.as_bytes()).map(|l| l.subject.as_str()), Some("names"), "{n:?}");
        }
        assert_eq!(plain("a\nb\u{202e}c"), "a bc", "nothing that moves the line about is shown");
    }

    #[test]
    fn heads_of_every_kind() {
        let Some(r) = Repo::new("heads") else { return };
        let s = r.status();
        assert_eq!((s.head.branch.as_deref(), s.head.commit), (Some("main"), None), "before the first commit");
        r.commit("one");
        r.git(&["clone", "-q", ".", "../clone"]);
        r.git(&["remote", "add", "origin", "../clone"]);
        r.git(&["fetch", "-q", "origin"]);
        r.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
        r.commit("two");
        r.commit("three");
        let h = r.status().head;
        assert_eq!((h.ahead, h.behind, h.upstream.as_deref()), (2, 0, Some("origin/main")));
        r.git(&["push", "-q", "origin", "main:other"]);
        r.git(&["branch", "-q", "--set-upstream-to=origin/other"]);
        r.git(&["reset", "-q", "--hard", "HEAD~1"]);
        let h = r.status().head;
        assert_eq!((h.ahead, h.behind), (0, 1));
        r.git(&["checkout", "-q", "--detach"]);
        let h = r.status().head;
        assert_eq!((h.branch.as_deref(), h.name()), (None, h.commit.clone().unwrap()[..8].to_string()));
    }

    #[test]
    fn repositories_in_repositories() {
        let Some(r) = Repo::new("nested") else { return };
        r.write("f", "x");
        r.commit("one");
        // one inside another is its own
        r.write("inner/a", "x");
        assert!(r.try_git(&r.top.join("inner"), &["init", "-q"]));
        let inner = r.top.join("inner");
        assert_eq!(above(&inner.join("deep"), &[], false), Some(inner.clone()));
        assert_eq!(above(&r.top.join("elsewhere"), &[], false), Some(r.top.clone()));
        assert_eq!(r.git.look(&inner, None, None, true, None, &RUN).status.unwrap().mark(b"a"), NEW);
        assert_eq!(r.status().mark(b"inner"), NEW);
        assert_eq!(above(&r.top.join(".git/hooks"), &[], false), None);
        // a .git that's no repository isn't taken for one, and the one around it isn't either
        std::fs::create_dir_all(r.top.join("fake/.git")).unwrap();
        assert_eq!(r.git.look(&r.top.join("fake"), None, None, true, None, &RUN).status, Err(Why::NotOne));
        assert_eq!(above(&r.top.join("fake"), &[r.top.join("fake")], false), Some(r.top.clone()));
        // another work tree, whose .git is a file
        r.git(&["worktree", "add", "-q", "../tree", "-b", "tree"]);
        let tree = r.base.join("tree");
        std::fs::write(tree.join("f"), "y").unwrap();
        assert_eq!(above(&tree, &[], false), Some(tree.clone()));
        let s = r.git.look(&tree, None, None, true, None, &RUN).status.unwrap();
        assert_eq!((s.mark(b"f"), s.head.branch.as_deref()), (CHANGED, Some("tree")));
        // a submodule
        r.git(&["submodule", "--quiet", "add", "../tree", "sub"]);
        let sub = r.top.join("sub");
        std::fs::write(sub.join("f"), "z").unwrap();
        let s = r.git.look(&sub, None, None, true, None, &RUN).status.unwrap();
        assert_eq!(s.mark(b"f"), CHANGED, "the submodule by itself");
        std::fs::remove_dir_all(&inner).unwrap();
        r.commit("sub");
        assert_eq!(r.status().mark(b"sub"), 0, "what's changed in it is its own");
        assert!(r.try_git(&sub, &["commit", "-qam", "more"]));
        assert_eq!(r.status().mark(b"sub"), CHANGED, "another commit is there");
    }

    /// `prog` in a repository's configuration, which would leave the file `ran` behind.
    #[cfg(unix)]
    pub(super) fn trap(r: &Repo) -> (PathBuf, String) {
        let ran = r.base.join("ran");
        let prog = r.base.join("prog");
        std::fs::write(&prog, format!("#!/bin/sh\ntouch '{}'\ncat 2>/dev/null\n", ran.display())).unwrap();
        std::fs::set_permissions(&prog, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        (ran, prog.display().to_string())
    }

    /// Everything Daleris asks git, one after the other.
    #[cfg(unix)]
    fn ask_everything(r: &Repo, trusted: Option<&str>) -> Look {
        let look = r.git.look(&r.top, None, trusted, true, None, &RUN);
        if let (Some(k), Ok(s)) = (&look.known, &look.status) {
            let _ = r.git.last(k, s.head.commit.as_deref().unwrap(), vec![b"f".to_vec(), b"*".to_vec()], &RUN, |_| {});
        }
        look
    }

    #[cfg(unix)]
    #[test]
    fn nothing_a_repository_names_is_run() {
        // (setting, whether the person is asked)
        let settings: [(&str, bool); 27] = [
            ("core.fsmonitor", true),
            ("filter.x.clean", true),
            ("filter.x.process", true),
            ("filter.x.smudge", true),
            ("diff.external", true),
            ("diff.x.command", true),
            ("diff.x.textconv", true),
            ("gpg.program", true),
            ("gpg.ssh.program", true),
            ("hook.x.command", true),
            ("lfs.extension.x.clean", true),
            ("core.sshCommand", false),
            ("core.pager", false),
            ("pager.status", false),
            ("pager.log", false),
            ("core.editor", false),
            ("sequence.editor", false),
            ("core.askPass", false),
            ("core.gitProxy", false),
            ("core.alternateRefsCommand", false),
            ("credential.helper", false),
            ("merge.x.driver", false),
            ("remote.origin.uploadpack", false),
            ("trailer.x.command", false),
            ("trailer.x.cmd", false),
            ("alias.status", false),
            ("interactive.diffFilter", false),
        ];
        for (i, (key, asked)) in settings.iter().enumerate() {
            let Some(r) = Repo::new(&format!("trap{i}")) else { return };
            let (ran, prog) = trap(&r);
            r.write("f", "one\n");
            r.commit("one");
            r.write(".gitattributes", "* filter=x diff=x merge=x\n");
            r.write("f", "two\n");
            r.git(&["config", key, if *key == "alias.status" { "!prog" } else { &prog }]);
            r.git(&["config", "log.showSignature", "true"]);
            r.git(&["config", "hook.x.event", "post-index-change"]);
            r.git(&["config", "remote.origin.url", "ssh://git@example.org/a/b"]);
            let look = ask_everything(&r, None);
            assert!(!ran.exists(), "{key} was run");
            match look.status {
                Err(Why::Asks(asks)) => assert!(*asked && asks.len() == 1 && asks[0].1 == prog, "{key}: {asks:?}"),
                Ok(s) => assert!(!*asked && s.mark(b"f") == CHANGED, "{key} should have been asked about"),
                Err(e) => panic!("{key}: {e:?}"),
            }
            // and what can be switched off is off even with a yes
            if !key.starts_with("filter.") {
                let k = r.git.know(&r.top, &RUN).unwrap();
                assert!(ask_everything(&r, Some(&trust(&programs(&k.values)))).status.is_ok(), "{key}");
                assert!(!ran.exists(), "{key} was run after a yes, though nothing here needs it");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_traps_work() {
        // or the test above would say nothing
        let Some(r) = Repo::new("live") else { return };
        let (ran, prog) = trap(&r);
        r.write("f", "one\n");
        r.commit("one");
        for key in ["core.fsmonitor", "filter.x.clean"] {
            r.write(".gitattributes", "* filter=x\n");
            r.write("f", "two\n");
            r.git(&["config", key, &prog]);
            let _ = std::fs::remove_file(&ran);
            r.try_git(&r.top, &["status"]);
            assert!(ran.exists(), "plain git status runs {key}");
            r.git(&["config", "--unset", key]);
        }
        // a filter that was said yes to does run, and one that's another is asked about again
        r.git(&["config", "filter.x.clean", &prog]);
        let Err(Why::Asks(asks)) = r.look().status else { panic!() };
        std::fs::remove_file(&ran).unwrap();
        let yes = trust(&asks);
        assert!(ask_everything(&r, Some(&yes)).status.is_ok() && ran.exists());
        r.git(&["config", "filter.x.clean", &format!("{prog} -x")]);
        assert!(matches!(ask_everything(&r, Some(&yes)).status, Err(Why::Asks(_))), "the yes was for another one");
    }

    #[cfg(unix)]
    #[test]
    fn no_hook_and_no_hidden_place_gets_through() {
        let Some(r) = Repo::new("hidden") else { return };
        let (ran, prog) = trap(&r);
        r.write("f", "one\n");
        r.commit("one");
        r.write("f", "two\n");
        // hooks in the usual place, and in another one
        for dir in [".git/hooks", "hooks"] {
            for h in ["post-index-change", "fsmonitor-watchman", "pre-commit", "reference-transaction"] {
                std::fs::create_dir_all(r.top.join(dir)).unwrap();
                std::fs::copy(&prog, r.top.join(dir).join(h)).unwrap();
            }
        }
        assert!(ask_everything(&r, None).status.is_ok());
        r.git(&["config", "core.hooksPath", "hooks"]);
        assert!(ask_everything(&r, None).status.is_ok());
        assert!(!ran.exists(), "a hook was run");
        // in an included file, in one that file includes, under a condition, and in the settings of this work tree
        let config = std::fs::read_to_string(r.top.join(".git/config")).unwrap();
        let bad = format!("[filter \"x\"]\n\tclean = {prog}\n");
        std::fs::write(r.top.join("two.inc"), &bad).unwrap();
        std::fs::write(r.top.join(".git/one.inc"), "[include]\n\tpath = ../two.inc\n").unwrap();
        for add in ["[include]\n\tpath = one.inc\n", "[includeIf \"gitdir:/\"]\n\tpath = ../two.inc\n", "[includeIf \"onbranch:main\"]\n\tpath = one.inc\n"] {
            std::fs::write(r.top.join(".git/config"), format!("{config}{add}")).unwrap();
            assert!(matches!(ask_everything(&r, None).status, Err(Why::Asks(_))), "{add}");
        }
        std::fs::write(r.top.join(".git/config"), &config).unwrap();
        std::fs::write(r.top.join(".git/config.worktree"), &bad).unwrap();
        assert!(matches!(ask_everything(&r, None).status, Err(Why::Asks(_))));
        std::fs::remove_file(r.top.join(".git/config.worktree")).unwrap();
        // one that's too large to be read is asked about: nobody knows what's in it
        std::fs::write(r.top.join("large"), "\n".repeat(MOST_CONFIG as usize + 1)).unwrap();
        std::fs::write(r.top.join(".git/config"), format!("{config}[include]\n\tpath = ../large\n")).unwrap();
        assert!(matches!(ask_everything(&r, None).status, Err(Why::Asks(_))));
        assert!(!ran.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_change_since_the_last_look_is_noticed() {
        let Some(r) = Repo::new("since") else { return };
        let (ran, prog) = trap(&r);
        r.write("f", "one\n");
        r.commit("one");
        let known = r.look().known;
        r.write(".gitattributes", "* filter=x\n");
        r.write("f", "two\n");
        r.git(&["config", "filter.x.clean", &prog]);
        assert!(matches!(r.git.look(&r.top, known, None, true, None, &RUN).status, Err(Why::Asks(_))));
        assert!(!ran.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_bare_repository_a_broken_one_and_a_submodule_lead_nowhere() {
        let Some(r) = Repo::new("bare") else { return };
        let (ran, prog) = trap(&r);
        // the outer one is set to run something, and is reached through a .git that isn't one
        r.write("in/f", "one\n");
        r.commit("one");
        r.write(".gitattributes", "* filter=x\n");
        r.write("in/f", "two\n");
        r.git(&["config", "filter.x.clean", &prog]);
        std::fs::create_dir_all(r.top.join("in/.git")).unwrap();
        assert_eq!(r.git.look(&r.top.join("in"), None, None, true, None, &RUN).status, Err(Why::NotOne));
        // a bare one that somebody put into a folder
        r.git(&["init", "-q", "--bare", "../plain/bare.git"]);
        let bare = r.base.join("plain/bare.git");
        std::fs::write(bare.join("config"), format!("[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = ..\n\tfsmonitor = {prog}\n")).unwrap();
        assert_eq!(above(&bare, &[], false).as_deref(), None);
        assert!(r.git.look(&bare, None, None, true, None, &RUN).status.is_err());
        // a submodule has a configuration of its own, which nobody has looked at yet
        r.git(&["config", "--unset", "filter.x.clean"]);
        std::fs::remove_dir_all(r.top.join("in/.git")).unwrap();
        r.git(&["init", "-q", "../sub"]);
        assert!(r.try_git(&r.base.join("sub"), &["commit", "-q", "--allow-empty", "-m", "x"]));
        r.git(&["submodule", "--quiet", "add", "../sub", "sub"]);
        for key in ["core.fsmonitor", "filter.x.clean"] {
            assert!(r.try_git(&r.top.join("sub"), &["config", key, &prog]));
        }
        std::fs::write(r.top.join("sub/new"), "x").unwrap();
        std::fs::write(r.top.join("sub/.gitattributes"), "* filter=x\n").unwrap();
        let _ = std::fs::remove_file(&ran);
        assert!(ask_everything(&r, None).status.is_ok());
        assert!(!ran.exists());
    }

    #[cfg(unix)]
    #[test]
    fn missing_parts_are_not_fetched() {
        let Some(r) = Repo::new("partial") else { return };
        let (ran, prog) = trap(&r);
        r.write("f", "one\n");
        r.commit("one");
        for (k, v) in [("extensions.partialClone", "origin"), ("remote.origin.promisor", "true"), ("core.sshCommand", prog.as_str()), ("protocol.allow", "always"), ("protocol.ext.allow", "always")] {
            r.git(&["config", k, v]);
        }
        r.git(&["config", "core.repositoryFormatVersion", "1"]);
        // the tree of the commit is gone
        let tree = Command::new(&r.git.exe).current_dir(&r.top).args(["rev-parse", "HEAD^{tree}"]).output().unwrap().stdout;
        let tree = String::from_utf8(tree).unwrap();
        std::fs::remove_file(r.top.join(".git/objects").join(&tree[..2]).join(tree[2..].trim())).unwrap();
        for url in ["ssh://example.org/a/b".to_string(), format!("ext::{prog}")] {
            r.git(&["config", "remote.origin.url", &url]);
            let _ = ask_everything(&r, None);
            assert!(!ran.exists(), "{url} was asked for it");
        }
    }

    #[test]
    fn what_git_lfs_sets_up_is_fine() {
        let v = |k: &str, v: &str| (k.to_string(), v.to_string());
        let lfs = [v("filter.lfs.clean", "git-lfs clean -- %f"), v("filter.lfs.smudge", "git-lfs smudge -- %f"), v("filter.lfs.process", "git-lfs filter-process"), v("filter.lfs.required", "true"), v("core.fsmonitor", "true")];
        assert!(programs(&lfs).is_empty());
        for bad in [v("filter.lfs.clean", "git-lfs clean -- %f; x"), v("filter.lfs.smudge", "git-lfs clean -- %f"), v("filter.LFS.process", "git-lfs filter-process"), v("filter.a.b.clean", "x"), v("lfs.customtransfer.x.path", "x")] {
            assert_eq!(programs(&[lfs[0].clone(), bad.clone()]), [bad]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_repository_of_somebody_else_is_left_alone() {
        let Some(r) = Repo::new("owner") else { return };
        r.commit("one");
        // only root can give a folder away
        let top = std::ffi::CString::new(r.top.to_str().unwrap()).unwrap();
        let dir = std::ffi::CString::new(r.top.join(".git").to_str().unwrap()).unwrap();
        if unsafe { libc::geteuid() != 0 || libc::chown(top.as_ptr(), 4321, 4321) != 0 || libc::chown(dir.as_ptr(), 4321, 4321) != 0 } {
            eprintln!("SKIPPED a_repository_of_somebody_else_is_left_alone: not root");
            return;
        }
        assert_eq!(r.look().status, Err(Why::Owner));
    }

    #[test]
    fn a_run_ends_when_nobody_needs_it() {
        let Some(r) = Repo::new("stop") else { return };
        r.commit("one");
        assert_eq!(r.git.look(&r.top, None, None, true, None, &AtomicBool::new(true)).status, Err(Why::Git(Fail::Stopped)));
        #[cfg(unix)]
        {
            // also with something it started that holds on to the pipe
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 60 & sleep 60"]);
            let start = Instant::now();
            assert_eq!(output(c, None, Duration::from_millis(100), &RUN), Err(Fail::Late));
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    fn links_by_address() {
        let commit = At::Commit("abc123".into());
        let page = |url: &str| address(url).map(|w| w.page());
        for (url, want) in [
            ("https://github.com/owner/name.git", "https://github.com/owner/name"),
            ("https://github.com/owner/name/", "https://github.com/owner/name"),
            ("https://user:secret@github.com/owner/name", "https://github.com/owner/name"),
            ("https://ghp_token@github.com/owner/name", "https://github.com/owner/name"),
            ("https://a@b:p@ss@github.com/owner/name", "https://github.com/owner/name"),
            ("git@github.com:owner/name.git", "https://github.com/owner/name"),
            ("github.com:owner/name", "https://github.com/owner/name"),
            ("ssh://git@github.com/owner/name.git", "https://github.com/owner/name"),
            ("ssh://git@ssh.github.com:443/owner/name.git", "https://github.com/owner/name"),
            ("ssh://git@git.example.org:2222/owner/name.git", "https://git.example.org/owner/name"),
            ("https://git.example.org:8443/owner/name.git", "https://git.example.org:8443/owner/name"),
            ("https://git.example.org:443/owner/name", "https://git.example.org/owner/name"),
            ("http://git.example.org:3000/owner/name", "http://git.example.org:3000/owner/name"),
            ("git@gitlab.com:group/sub/name.git", "https://gitlab.com/group/sub/name"),
            ("HTTPS://GitHub.com/Owner/Name", "https://github.com/Owner/Name"),
            ("git://git.example.org/name", "https://git.example.org/name"),
            ("ssh://git@[2001:db8::1]:22/a/b", "https://[2001:db8::1]/a/b"),
            ("https://example.org/a/b?x=1#y", "https://example.org/a/b"),
        ] {
            assert_eq!(page(url).as_deref(), Some(want), "{url}");
        }
        for url in ["/srv/git/name.git", "../name", "file:///srv/name", r"C:\git\name", "C:/git/name", "ext::sh -c x", "https://github.com", "https://github.com/", "https://ex ample.org/a", "https://a/b\nc", "javascript://x/y", "https://example.org/../x", "-oProxy=x:y/z@", ""] {
            assert_eq!(page(url), None, "{url}");
        }
        let link = |url: &str, kind, at: &At, path: &str, dir| Web { at: at.clone(), ..address(url).unwrap() }.link(kind, path.as_bytes(), dir);
        let branch = At::Branch("feature/ü".into());
        for (url, kind, at, path, dir, want) in [
            ("git@github.com:o/n.git", Kind::GitHub, &commit, "src/main.rs", false, "https://github.com/o/n/blob/abc123/src/main.rs"),
            ("git@github.com:o/n.git", Kind::GitHub, &commit, "src", true, "https://github.com/o/n/tree/abc123/src"),
            ("git@github.com:o/n.git", Kind::GitHub, &commit, "", true, "https://github.com/o/n/tree/abc123"),
            ("git@github.com:o/n.git", Kind::GitHub, &branch, "a b#c?.txt", false, "https://github.com/o/n/blob/feature/%C3%BC/a%20b%23c%3F.txt"),
            ("https://gitlab.com/g/s/n", Kind::GitLab, &commit, "Zürich/%.md", false, "https://gitlab.com/g/s/n/-/blob/abc123/Z%C3%BCrich/%25.md"),
            ("https://gitlab.com/g/s/n", Kind::GitLab, &commit, "d", true, "https://gitlab.com/g/s/n/-/tree/abc123/d"),
            ("https://codeberg.org/o/n", Kind::Forgejo, &commit, "f", false, "https://codeberg.org/o/n/src/commit/abc123/f"),
            ("https://codeberg.org/o/n", Kind::Forgejo, &branch, "d", true, "https://codeberg.org/o/n/src/branch/feature/%C3%BC/d"),
            ("https://u:p@git.example.org/o/n", Kind::Other, &commit, "f", false, "https://git.example.org/o/n"),
            ("https://git.example.org/o/n", Kind::Other, &At::Nowhere, "f", false, "https://git.example.org/o/n"),
        ] {
            assert_eq!(link(url, kind, at, path, dir).as_deref(), Some(want));
        }
        assert_eq!(link("git@github.com:o/n", Kind::GitHub, &At::Nowhere, "f", false), None);
        assert_eq!([Kind::of("github.com"), Kind::of("gitlab.example.org"), Kind::of("codeberg.org"), Kind::of("git.example.org:8443"), Kind::of("github.com.example.org")], [Kind::GitHub, Kind::GitLab, Kind::Forgejo, Kind::Other, Kind::Other]);
    }

    #[test]
    fn a_link_leads_to_what_the_server_has() {
        let Some(r) = Repo::new("web") else { return };
        r.write("f", "x");
        r.commit("one");
        r.git(&["clone", "-q", "--bare", ".", "../server"]);
        r.git(&["remote", "add", "origin", "../server"]);
        r.git(&["fetch", "-q", "origin"]);
        // the address isn't asked: what was fetched counts
        r.git(&["remote", "set-url", "origin", "https://me:secret@github.com/o/n.git"]);
        let look = r.look();
        let head = look.status.unwrap().head.commit.unwrap();
        let web = look.web.unwrap();
        assert_eq!((web.host.as_str(), web.link(Kind::GitHub, b"f", false).unwrap()), ("github.com", format!("https://github.com/o/n/blob/{head}/f")));
        r.commit("not there yet");
        assert_eq!(r.look().web.unwrap().link(Kind::GitHub, b"f", false).unwrap(), "https://github.com/o/n/blob/main/f");
        r.git(&["checkout", "-q", "-b", "mine"]);
        assert_eq!(r.look().web.unwrap().link(Kind::GitHub, b"f", false), None, "neither the commit nor the branch");
        // a short name for a server, as people set them for themselves
        std::fs::write(r.base.join("global"), "[url \"https://git.example.org/\"]\n\tinsteadOf = work:\n").unwrap();
        r.git(&["remote", "set-url", "origin", "work:o/n"]);
        assert_eq!(r.look().web.unwrap().page(), "https://git.example.org/o/n");
    }

    #[test]
    fn the_last_commit_of_files_and_folders() {
        let Some(r) = Repo::new("last") else { return };
        r.write("old", "x");
        r.write("dir/a", "x");
        r.write("dir2/a", "x");
        r.commit("one");
        r.write("dir/a", "y");
        r.commit("two\n\nmore about it");
        r.commit("nothing");
        let look = r.look();
        let (k, head) = (look.known.unwrap(), look.status.unwrap().head.commit.unwrap());
        let mut got = HashMap::new();
        r.git.last(&k, &head, ["old", "dir", "dir2", "never"].map(|p| p.as_bytes().to_vec()).to_vec(), &RUN, |l| got.extend(l)).unwrap();
        let of = |p: &str| got.get(p.as_bytes()).map(|l: &Last| (l.subject.as_str(), l.author.as_str(), l.at > 1_000_000_000));
        assert_eq!((of("old"), of("dir"), of("dir2"), of("never")), (Some(("one", "T", true)), Some(("two", "T", true)), Some(("one", "T", true)), None));
        // in pieces of any size
        let all = b"M|two\0Ana\05\0\ndir/a\0old\0M|merge\0Ana\04\0M|one\0B\x1b\03\0\n\nodd\0";
        for n in 1..all.len() {
            let mut log = LogReader { mark: b"M|".to_vec(), rest: Vec::new(), now: Last { subject: String::new(), author: String::new(), at: 0 }, field: 0 };
            let mut seen = Vec::new();
            all.chunks(n).for_each(|c| log.take(c, |f, l| seen.push((String::from_utf8_lossy(f).into_owned(), l.subject.clone(), l.author.clone(), l.at))));
            let row = |f: &str, s: &str, a: &str, at| (f.to_string(), s.to_string(), a.to_string(), at);
            assert_eq!(seen, [row("dir/a", "two", "Ana", 5), row("old", "two", "Ana", 5), row("\nodd", "one", "B ", 3)], "{n}");
        }
    }

    #[test]
    fn the_persons_own_settings() {
        let Some(r) = Repo::new("own") else { return };
        assert_eq!(r.git.own(), ["T", "t@example.org", "main"]);
        r.git.set_own(OWN[0], "-Änn \"x\"").unwrap();
        r.git.set_own(OWN[1], "").unwrap();
        r.git.set_own(OWN[1], "").unwrap();
        assert!(r.git.set_own(OWN[2], "not a branch").is_err());
        r.git.set_own(OWN[2], "trunk").unwrap();
        assert_eq!(r.git.own(), ["-Änn \"x\"", "", "trunk"]);
        std::fs::remove_file(r.base.join("global")).unwrap();
        assert_eq!(r.git.own(), ["", "", ""], "nobody has set any yet");
    }

    /// `cargo test how_long_status_takes -- --ignored --nocapture`
    #[test]
    #[ignore = "a stopwatch, run by hand"]
    fn how_long_status_takes() {
        for n in [100, 10_000, 100_000] {
            let Some(r) = Repo::new(&format!("size{n}")) else { return };
            for i in 0..n {
                r.write(&format!("d{}/e{}/f{i}.txt", i / 1000, i / 100 % 10), &i.to_string());
            }
            r.commit("all");
            r.write("d0/e0/f1.txt", "changed");
            let first = r.look();
            assert!(first.status.is_ok());
            let again = r.git.look(&r.top, first.known.clone(), None, true, first.web, &RUN);
            for i in 0..n {
                r.write(&format!("d{}/e{}/f{i}.txt", i / 1000, i / 100 % 10), &i.to_string());
            }
            let touched = r.git.look(&r.top, first.known.clone(), None, true, None, &RUN);
            r.git(&["rm", "-rq", "--cached", "."]);
            let untracked = r.git.look(&r.top, first.known, None, true, None, &RUN);
            eprintln!("{n} files: first {:?}, again {:?}, all written anew {:?}, none tracked {:?}", first.took, again.took, touched.took, untracked.took);
        }
    }
}
