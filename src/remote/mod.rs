//! Folders on servers Daleris speaks to itself: SFTP, FTP and WebDAV, the same on every system.
//!
//! Such a place has a path like any other, its address: `sftp://me@host/home/me/notes.txt`. So `join`, `file_name` and
//! `parent` work on it, and `of` says which server it's on and where there. No system call understands it: whatever
//! touches files asks `is_remote` first and comes here. Everything in here waits for the network, so none of it is for
//! the window's thread.
//!
//! The names in it come from the server and aren't trusted. `name` lets none through that would lead anywhere else, and
//! `local_name` makes one fit for this PC's disk.

mod dav;
mod ftp;
pub mod hosts;
pub mod opened;
mod sftp;
pub mod store;
mod tls;

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::fscommon::{A_DIR, A_HIDDEN, A_REPARSE, Entry, FailKind, FolderError, RawEntry, lower_of};
use crate::i18n::tr;

/// How long to wait for a server to take a connection, and for the next word from it afterwards.
const JOIN: Duration = Duration::from_secs(15);
const WORD: Duration = Duration::from_secs(45);
/// A connection nobody needed for this long is closed.
const IDLE: Duration = Duration::from_secs(300);
/// With FTP each is one of the few a server allows, for the window and for the process that copies.
const IDLE_FTP: Duration = Duration::from_secs(20);
/// How long to try again with a server that takes no more connections, for a look and for a file.
const PATIENCE: (Duration, Duration) = (Duration::from_secs(20), Duration::from_secs(120));
/// The most of a file that's said to be empty and isn't, such as those the system makes up as they're read.
const MOST_UNSAID: u64 = 64 << 20;

/// Waits, in the tests only for show.
fn rest(ms: u64) {
    std::thread::sleep(Duration::from_millis(if cfg!(test) { ms / 100 + 1 } else { ms }));
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------- where

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scheme {
    Sftp,
    /// TLS from the start of the talk on, asked for with AUTH TLS
    FtpExplicit,
    /// TLS from the first byte, on a port of its own
    FtpImplicit,
    /// nothing is encrypted
    FtpPlain,
    Dav,
    DavPlain,
}

impl Scheme {
    pub const ALL: [Scheme; 6] = [Scheme::Sftp, Scheme::FtpExplicit, Scheme::FtpImplicit, Scheme::FtpPlain, Scheme::Dav, Scheme::DavPlain];

    pub fn word(self) -> &'static str {
        match self {
            Scheme::Sftp => "sftp",
            Scheme::FtpExplicit => "ftpes",
            Scheme::FtpImplicit => "ftps",
            Scheme::FtpPlain => "ftp",
            Scheme::Dav => "davs",
            Scheme::DavPlain => "dav",
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Scheme::Sftp => 22,
            Scheme::FtpExplicit | Scheme::FtpPlain => 21,
            Scheme::FtpImplicit => 990,
            Scheme::Dav => 443,
            Scheme::DavPlain => 80,
        }
    }

    /// How many connections to one server at most. FTP takes one for each file on its way, and many servers allow few.
    fn most(self) -> usize {
        if self.is_ftp() { 3 } else { 8 }
    }

    fn is_ftp(self) -> bool {
        matches!(self, Scheme::FtpExplicit | Scheme::FtpImplicit | Scheme::FtpPlain)
    }
}

/// A server, and who is signed in to it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Site {
    pub scheme: Scheme,
    /// empty for the usual one
    pub user: String,
    pub host: String,
    pub port: u16,
}

/// What may not stand for itself in the part of an address before the path.
const IN_USER: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'+');

impl Site {
    /// Its address, without a path.
    pub fn address(&self) -> String {
        let user = if self.user.is_empty() { String::new() } else { format!("{}@", percent_encoding::utf8_percent_encode(&self.user, IN_USER)) };
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let port = if self.port == self.scheme.port() { String::new() } else { format!(":{}", self.port) };
        format!("{}://{user}{host}{port}", self.scheme.word())
    }

    /// The path of `at` on it, which starts with a slash.
    pub fn path(&self, at: &str) -> PathBuf {
        PathBuf::from(format!("{}{}", self.address(), if at == "/" { "" } else { at }))
    }

    /// `me@host`, for a title.
    pub fn says(&self) -> String {
        if self.user.is_empty() { self.host.clone() } else { format!("{}@{}", self.user, self.host) }
    }
}

fn is_sep(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

fn scheme_of(s: &str) -> Option<(Scheme, &str)> {
    let colon = s.find(':')?;
    let scheme = Scheme::ALL.into_iter().find(|x| x.word().eq_ignore_ascii_case(&s[..colon]))?;
    // putting a path together from its parts leaves one slash of the two
    s[colon + 1..].starts_with(is_sep).then(|| (scheme, s[colon + 1..].trim_start_matches(is_sep)))
}

/// Is it on such a server? Doesn't touch anything.
pub fn is_remote(p: &Path) -> bool {
    // asked for every row drawn: most paths are told by their first letter
    let b = p.as_os_str().as_encoded_bytes();
    matches!(b.first(), Some(b's' | b'f' | b'd')) && p.to_str().is_some_and(|s| scheme_of(s).is_some_and(|(_, rest)| !rest.is_empty()))
}

/// The server a path is on, and where there: `/` or `/a/b`.
pub fn of(p: &Path) -> Option<(Site, String)> {
    let (scheme, rest) = scheme_of(p.to_str()?)?;
    let (site, at) = split_host(scheme, rest)?;
    let parts: Vec<&str> = at.split(is_sep).filter(|x| !x.is_empty() && *x != ".").collect();
    if parts.contains(&"..") {
        return None;
    }
    Some((site, format!("/{}", parts.join("/"))))
}

/// The server in front of the path, and the path.
fn split_host(scheme: Scheme, rest: &str) -> Option<(Site, &str)> {
    let end = rest.find(is_sep).unwrap_or(rest.len());
    let (front, at) = rest.split_at(end);
    let (user, host) = front.rsplit_once('@').unwrap_or(("", front));
    // a password in an address isn't taken: it would be shown, and remembered with it
    let user = percent_encoding::percent_decode_str(user.split(':').next().unwrap_or_default()).decode_utf8().ok()?.into_owned();
    let (host, port) = match host.strip_prefix('[') {
        Some(v6) => {
            let (h, after) = v6.split_once(']')?;
            (h, after.strip_prefix(':'))
        }
        None => host.split_once(':').map_or((host, None), |(h, p)| (h, Some(p))),
    };
    let port = match port {
        None | Some("") => scheme.port(),
        Some(p) => p.parse().ok().filter(|p| *p > 0)?,
    };
    let fine = |c: char| c.is_alphanumeric() || "-._:%".contains(c);
    (!host.is_empty() && host.chars().all(fine) && !user.contains(char::is_control)).then(|| (Site { scheme, user, host: host.to_lowercase(), port }, at))
}

/// An address someone pasted, taken apart: the server and the folder, empty when there's none. A web address is taken
/// for a WebDAV server's.
pub fn typed(text: &str) -> Option<(Site, String)> {
    let text = text.trim();
    let (word, rest) = text.split_once("://")?;
    let scheme = match word.to_ascii_lowercase().as_str() {
        "sftp" | "ssh" => Scheme::Sftp,
        // it says nothing about encryption, so it's asked for: see `find`
        "ftp" | "ftpes" => Scheme::FtpExplicit,
        "ftps" => Scheme::FtpImplicit,
        "davs" | "webdavs" | "https" => Scheme::Dav,
        "dav" | "webdav" | "http" => Scheme::DavPlain,
        _ => return None,
    };
    let (site, at) = split_host(scheme, rest)?;
    let at = percent_encoding::percent_decode_str(at.split(['?', '#']).next().unwrap_or_default()).collect::<Vec<u8>>();
    Some((site, folder(&at)?))
}

/// A folder on a server as someone wrote it, empty when it says nothing.
pub fn folder(at: &[u8]) -> Option<String> {
    let mut out = String::new();
    for part in at.split(|b| *b == b'/').filter(|x| !x.is_empty() && *x != b".") {
        out.push('/');
        out += &name(part)?;
    }
    Some(out)
}

/// The place for an address typed into the address bar: on a server that's known when it's one of those, whoever is
/// signed in there. An address of the web is a website there.
pub fn find(text: &str) -> Option<PathBuf> {
    let word = text.trim().split_once("://")?.0.to_ascii_lowercase();
    if ["http", "https"].contains(&word.as_str()) {
        return None;
    }
    let (mut site, _) = typed(text)?;
    // as it stands, as the address bar shows names: a % is a %
    let at = folder(text.trim().split_once("://")?.1.split_once('/').map_or("", |(_, p)| p).as_bytes())?;
    let like = |s: &Site| s.host == site.host && s.port == site.port && (site.user.is_empty() || s.user == site.user);
    let known = lock(&ACCESS);
    let all = || known.iter().flat_map(|m| m.keys()).filter(|s| like(s));
    if let Some(s) = all().find(|s| s.scheme == site.scheme).or_else(|| all().find(|s| word == "ftp" && s.scheme == Scheme::FtpPlain)) {
        site = s.clone();
    }
    Some(site.path(&at))
}

// ---------------------------------------------------------------- names

/// Bytes that can't stand for themselves in a path here are these characters plus the byte, from Unicode's private part.
const HELD: u32 = 0xF700;

/// Whether a character of a name would mean something else in a path, a list or a file of settings.
fn held(c: char) -> bool {
    c.is_control() || (HELD..HELD + 0x100).contains(&(c as u32)) || (cfg!(windows) && matches!(c, '\\' | ':'))
}

/// A name from a server as a part of a path; None for one that's no name but a way to somewhere else.
pub fn name(raw: &[u8]) -> Option<String> {
    if raw.is_empty() || raw == b"." || raw == b".." || raw.iter().any(|b| matches!(b, b'/' | 0)) {
        return None;
    }
    Some(hold(raw))
}

/// Text from a server that a name has to be found in first, such as a line of a list. Only what isn't text is held, so that
/// `raw` gives all of it back: the `:` in the time of a file is none that Windows couldn't have in its name.
fn text(raw: &[u8]) -> String {
    hold_if(raw, |c| (HELD..HELD + 0x100).contains(&(c as u32)))
}

/// A name from a server, with whatever isn't fit for a path held so that `raw` gives it back.
fn hold(raw: &[u8]) -> String {
    hold_if(raw, held)
}

fn hold_if(raw: &[u8], held: fn(char) -> bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let hold = |out: &mut String, bytes: &[u8]| out.extend(bytes.iter().filter_map(|b| char::from_u32(HELD + *b as u32)));
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if held(c) { hold(&mut out, c.encode_utf8(&mut [0; 4]).as_bytes()) } else { out.push(c) }
        }
        hold(&mut out, chunk.invalid());
    }
    out
}

/// The bytes the server knows a path or name by.
fn raw(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        match (c as u32).checked_sub(HELD).filter(|b| *b < 0x100) {
            Some(b) => out.push(b as u8),
            None => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out
}

/// A name as a person reads it.
pub fn says(s: &str) -> String {
    String::from_utf8_lossy(&raw(s)).chars().map(|c| if c.is_control() { '\u{FFFD}' } else { c }).collect()
}

/// A name from a server as one for this PC's disk, whatever it holds.
pub fn local_name(s: &str) -> String {
    let shown = says(s);
    if cfg!(windows) { crate::archive::for_windows(&shown) } else { shown.replace(['/', '\0'], "_") }
}

/// The path as a person reads it, with slashes however it was put together.
pub fn shown(p: &Path) -> String {
    of(p).map_or_else(|| p.display().to_string(), |(site, at)| format!("{}{}", site.address(), if at == "/" { String::new() } else { says(&at) }))
}

/// What it's called: its name, or the server's for its top.
pub fn title(p: &Path) -> String {
    match of(p) {
        Some((site, at)) if at == "/" => site.host,
        Some((_, at)) => says(at.rsplit('/').next().unwrap_or_default()),
        None => p.display().to_string(),
    }
}

/// The parts of the way to `p`: the server, then each folder.
pub fn crumbs(p: &Path) -> Vec<(String, PathBuf)> {
    let Some((site, at)) = of(p) else { return Vec::new() };
    let mut out = vec![(site.says(), site.path("/"))];
    out.extend(at.match_indices('/').skip(1).map(|(i, _)| i).chain([at.len()]).filter(|i| *i > 1).map(|i| (says(at[..i].rsplit('/').next().unwrap_or_default()), site.path(&at[..i]))));
    out
}

/// The folder it's in; None for the top of a server, which is in This PC.
pub fn parent_of(p: &Path) -> Option<PathBuf> {
    let (site, at) = of(p)?;
    let (up, last) = at.rsplit_once('/')?;
    (!last.is_empty()).then(|| site.path(if up.is_empty() { "/" } else { up }))
}

/// Whether two of them are the same place. Upper and lower case differ on most servers, whatever they do here.
pub fn same(a: &Path, b: &Path) -> bool {
    of(a).is_some_and(|x| of(b) == Some(x))
}

pub fn is_under(p: &Path, root: &Path) -> bool {
    let (Some((a, p)), Some((b, root))) = (of(p), of(root)) else { return false };
    let root = root.trim_end_matches('/');
    a == b && (p == root || p.strip_prefix(root).is_some_and(|r| r.starts_with('/')))
}

/// How many files at once can be on their way to or from the server `p` is on; None when it's on none.
pub fn at_once(p: &Path) -> Option<usize> {
    is_remote(p).then(|| of(p).map(|(s, _)| s.scheme.most()))?
}

/// Are they on one server, so that a move there is only another name?
pub fn one_server(a: &Path, b: &Path) -> bool {
    of(a).zip(of(b)).is_some_and(|((a, _), (b, _))| a == b)
}

// ---------------------------------------------------------------- what's asked before a server is let in

/// Why there's no connection until a person has decided something.
#[derive(Clone, PartialEq, Debug)]
pub enum Trouble {
    /// it wants a sign-in; `wrong` when the one there was isn't it
    SignIn { wrong: bool },
    /// the key file is locked with a password; `wrong` as above
    KeyLocked { wrong: bool },
    /// the key file can't be read
    KeyFile(String),
    /// nobody has seen this server's key before: which it is, and the line for the list of known ones
    NewHost { print: String, line: String },
    /// the server has another key than the one that's known, by the list in this file
    OtherHost { print: String, file: PathBuf },
    /// a list says that nobody may trust this key any more
    Revoked { print: String, file: PathBuf },
    /// a list of known servers is there and can't be read, so nobody can say whether this is the right one
    HostList { file: PathBuf, why: String },
    /// nobody vouches for the certificate: its SHA-256, and why it isn't trusted. `other`: it isn't the one that was
    /// accepted for this server before
    Certificate { print: String, why: String, other: bool },
    /// the server has no encryption for FTP
    NoTls,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Trouble::SignIn { wrong: false } => tr("The server asks for a sign-in").to_string(),
            Trouble::SignIn { wrong: true } => tr("The server didn't accept the sign-in").to_string(),
            Trouble::KeyLocked { wrong: false } => tr("The key file needs its password").to_string(),
            Trouble::KeyLocked { wrong: true } => tr("That isn't the key file's password").to_string(),
            Trouble::KeyFile(why) => trf!("The key file can't be used: {error}", error = why),
            Trouble::NewHost { .. } => tr("Nobody has confirmed yet that this is the right server").to_string(),
            Trouble::OtherHost { .. } => tr("The server isn't the one it was: its key has changed").to_string(),
            Trouble::Revoked { .. } => tr("The server's key has been withdrawn").to_string(),
            Trouble::HostList { file, why } => trf!("The list of known servers can't be read, so nobody can say whether this is the right one: {file} ({error})", file = file.display(), error = why),
            Trouble::Certificate { other: true, .. } => tr("The server isn't the one it was: its certificate has changed").to_string(),
            Trouble::Certificate { why, .. } => trf!("The server's certificate isn't trusted: {error}", error = why),
            Trouble::NoTls => tr("The server offers no encryption").to_string(),
        };
        f.write_str(&s)
    }
}

impl std::error::Error for Trouble {}

impl From<Trouble> for io::Error {
    fn from(t: Trouble) -> io::Error {
        io::Error::new(ErrorKind::PermissionDenied, t)
    }
}

pub fn trouble_in(e: &io::Error) -> Option<&Trouble> {
    e.get_ref()?.downcast_ref()
}

/// What it takes to get in, as far as it's known. Not to be printed: it holds the password.
#[derive(Clone, Default, PartialEq)]
pub struct Access {
    /// the password, of the account or of the key file
    pub word: Option<String>,
    pub key: Option<PathBuf>,
    /// the SHA-256 of the one certificate that's let through although nobody vouches for it
    pub pin: Option<String>,
    /// the password belongs in the system's store, once it has let someone in
    pub keep: bool,
    /// and it's there already
    pub stored: bool,
    /// it has let someone in before, so when it's refused that can be for another reason
    pub good: bool,
}

/// Servers whose password was to be kept, and the system has no store for it.
static NOT_KEPT: Mutex<Vec<Site>> = Mutex::new(Vec::new());

/// Whether there's one more password that will be known only until Daleris closes. Says so once.
pub fn not_kept() -> bool {
    !std::mem::take(&mut *lock(&NOT_KEPT)).is_empty()
}

/// What a password belongs to: the key file it opens, or the server and user. Places that share it share the password.
fn sign_in(site: &Site, key: Option<&Path>) -> String {
    key.map_or_else(|| site.address(), |k| format!("key {}", k.display()))
}

impl Place {
    fn sign_in(&self) -> Option<String> {
        Some(sign_in(&of(&self.at)?.0, self.key.as_deref()))
    }
}

/// A place was removed or changed, and these are all there are now. What was only for that one is forgotten: its password
/// in the store, unless another place keeps the same sign-in, and in here, unless another uses it at all.
pub fn release(old: &Place, now: &[Place]) {
    let (Some(id), Some((site, _))) = (old.sign_in(), of(&old.at)) else { return };
    let same = || now.iter().filter(|p| p.sign_in().as_ref() == Some(&id));
    if !same().any(|p| p.keep) {
        store::remove(&id);
        for a in lock(&ACCESS).iter_mut().flat_map(|m| m.iter_mut()).filter(|(s, a)| sign_in(s, a.key.as_deref()) == id).map(|(_, a)| a) {
            (a.keep, a.stored) = (false, false);
        }
    }
    if !now.iter().any(|p| of(&p.at).is_some_and(|(s, _)| s == site)) {
        if let Some(m) = lock(&ACCESS).as_mut() {
            m.remove(&site);
        }
        again(&site);
    }
}

/// Another way in was tried in vain, and `had` was there before: that counts again, and nothing of the other is kept.
pub fn take_back(site: &Site, had: Access, now: &[Place]) {
    release(&Place { name: String::new(), at: site.path("/"), key: access(site).key, pin: None, keep: false }, now);
    // a certificate someone said yes to meanwhile stays, as the place has it
    let pin = now.iter().filter(|p| of(&p.at).is_some_and(|(s, _)| s == *site)).find_map(|p| p.pin.clone()).or(had.pin);
    set_access(site, Access { pin, ..had });
}

static ACCESS: Mutex<Option<HashMap<Site, Access>>> = Mutex::new(None);

/// Servers whose certificate the system trusts by now, so the one that was accepted for them is of no more use.
static UNPINNED: Mutex<Vec<Site>> = Mutex::new(Vec::new());

fn unpin(site: &Site) {
    if let Some(a) = lock(&ACCESS).as_mut().and_then(|m| m.get_mut(site)).filter(|a| a.pin.is_some()) {
        a.pin = None;
        lock(&UNPINNED).push(site.clone());
    }
}

/// Those since the last time, for the settings to forget theirs too.
pub fn unpinned() -> Vec<Site> {
    std::mem::take(&mut *lock(&UNPINNED))
}

pub fn access(site: &Site) -> Access {
    lock(&ACCESS).as_ref().and_then(|m| m.get(site)).cloned().unwrap_or_default()
}

/// From now on this is how to get in. What was in the way before is forgotten, and the connections with it.
pub fn set_access(site: &Site, a: Access) {
    lock(&ACCESS).get_or_insert_with(HashMap::new).insert(site.clone(), a);
    again(site);
}

/// Tries anew, whatever was in the way the last time.
pub fn again(site: &Site) {
    if let Some(p) = lock(&POOLS).as_ref().and_then(|m| m.get(site)) {
        let mut s = lock(&p.state);
        let old = std::mem::take(&mut *s);
        s.round = old.round + 1;
        drop(s);
        p.wake.notify_all();
    }
}

/// Whether there's a connection to the server `p` is on, so that asking it something makes none.
pub fn is_awake(p: &Path) -> bool {
    let Some((site, _)) = of(p) else { return false };
    let Some(pool) = lock(&POOLS).as_ref().and_then(|m| m.get(&site)).cloned() else { return false };
    let s = lock(&pool.state);
    s.trouble.is_none() && (s.shared.is_some() || !s.idle.is_empty())
}

/// What a person has to decide about the server before there's a connection.
pub fn trouble(site: &Site) -> Option<Trouble> {
    let pool = lock(&POOLS).as_ref()?.get(site)?.clone();
    let t = lock(&pool.state).trouble.clone();
    t
}

/// A server someone added, as the settings keep it.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub name: String,
    /// where it opens
    pub at: PathBuf,
    pub key: Option<PathBuf>,
    pub pin: Option<String>,
    pub keep: bool,
}

impl Place {
    pub fn line(&self) -> String {
        use crate::util::esc;
        let key = self.key.as_deref().map(esc).unwrap_or_default();
        format!("{}\t{}\t{key}\t{}\t{}", esc(Path::new(&self.name)), esc(&self.at), self.pin.as_deref().unwrap_or_default(), self.keep as u8)
    }

    pub fn read(line: &str) -> Option<Place> {
        use crate::util::unesc;
        let f: Vec<&str> = line.trim_end().split('\t').collect();
        let [name, at, key, pin, keep] = f[..] else { return None };
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        let at = unesc(at);
        of(&at)?;
        Some(Place { name: unesc(name).to_string_lossy().into_owned(), at, key: some(key).map(|k| unesc(&k)), pin: some(pin), keep: keep == "1" })
    }
}

/// What the places are called.
static NAMES: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// The name someone gave this place, when it's one of those.
pub fn place_name(p: &Path) -> Option<String> {
    lock(&NAMES).iter().find(|(at, _)| same(at, p)).map(|(_, n)| n.clone())
}

/// What another process of Daleris was told about how to get in.
pub fn receive(site: &Site, a: Access) {
    let old = access(site);
    if old != Access::default() && old.key == a.key && old.pin == a.pin && (a.word.is_none() || a.word == old.word) {
        // the connections there are can stay
        if trouble(site).is_some() {
            again(site);
        }
        return;
    }
    set_access(site, a);
}

/// These are the servers someone added. A password given since stays. Places on one server with one user share the key
/// file and the certificate, and the password is kept when any of them says so.
pub fn learn(places: &[Place]) {
    *lock(&NAMES) = places.iter().map(|p| (p.at.clone(), p.name.clone())).collect();
    let mut all = lock(&ACCESS);
    let all = all.get_or_insert_with(HashMap::new);
    for p in places {
        let Some((site, _)) = of(&p.at) else { continue };
        let keep = places.iter().any(|o| o.keep && o.sign_in() == p.sign_in());
        let a = all.entry(site).or_default();
        if a.key != p.key {
            (a.word, a.stored, a.good) = (None, false, false);
        }
        (a.key, a.pin, a.keep) = (p.key.clone(), p.pin.clone(), keep);
    }
}

// ---------------------------------------------------------------- the servers themselves

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    File,
    Folder,
    /// a link to a folder, or to nothing: gone with the link itself, never what it leads to
    Link,
}

/// Something on a server.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    /// as `name` has it
    pub name: String,
    pub what: What,
    /// a link that opens like a folder
    pub into: bool,
    /// a link, to whatever
    pub link: bool,
    pub len: u64,
    /// as a FILETIME; 0 when the server doesn't say
    pub mtime: u64,
    /// what the server says to tell one version from another (WebDAV)
    pub tag: String,
    /// who may do what with it, as `chmod` writes it, where the server says so
    pub mode: Option<u32>,
    /// whose it is, and which group's, by name or number
    pub owner: Option<(String, String)>,
}

impl Found {
    fn new(name: impl Into<String>, what: What) -> Found {
        Found { name: name.into(), what, into: false, link: false, len: 0, mtime: 0, tag: String::new(), mode: None, owner: None }
    }

    fn entry(&self) -> Entry {
        let shown = says(&self.name);
        let raw = (shown != self.name).then(|| std::ffi::OsString::from(&self.name).into_boxed_os_str());
        let name: Arc<str> = shown.into();
        let is_dir = self.what == What::Folder || self.into;
        let attrs = if is_dir { A_DIR } else { 0 } | if self.link { A_REPARSE } else { 0 } | if name.starts_with('.') && cfg!(not(windows)) { A_HIDDEN } else { 0 };
        Entry { lower: lower_of(&name), name, is_dir, size: if is_dir { 0 } else { self.len }, mtime: self.mtime, ctime: 0, atime: 0, attrs, raw }
    }

    /// Is it still the version `other` was?
    fn same_as(&self, other: &Found) -> bool {
        if !self.tag.is_empty() && !other.tag.is_empty() {
            return self.tag == other.tag;
        }
        self.len == other.len && self.mtime == other.mtime
    }
}

/// What's in a folder, as far as it can be told.
#[derive(Default)]
struct Listing {
    all: Vec<Found>,
    /// how many more there are, whose names or kinds nobody could make out: the folder isn't empty without them
    left: usize,
}

/// Takes what a file holds, piece by piece.
type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> io::Result<()>;
/// Gives what a file is to hold; nothing at its end.
type Source<'a> = &'a mut dyn FnMut(&mut [u8]) -> io::Result<usize>;
/// Hears how many more bytes the server has.
type Sent<'a> = &'a mut dyn FnMut(usize) -> io::Result<()>;

/// A connection. Paths are as `of` gives them.
trait Server: Send {
    fn alive(&mut self) -> bool;
    /// Another one that shares what's below, where one connection does for many.
    fn another(&self) -> Option<Box<dyn Server>> {
        None
    }
    /// Whether the server has looked at the sign-in and let it in. Some only do so with the first question that needs it.
    fn proven(&self) -> bool {
        true
    }
    /// The folder to start in when nobody said, or `hint` when that's one.
    fn home(&mut self, hint: &str) -> io::Result<String>;
    fn list(&mut self, dir: &str) -> io::Result<Listing>;
    /// A look at one thing. NotFound only when it's certain that it isn't there: something new is written on that word.
    fn stat(&mut self, at: &str) -> io::Result<Found>;
    /// `tag` is the version the server says it sends: empty for the first piece, and an error when it's another later on.
    fn fetch(&mut self, at: &str, from: u64, tag: &mut String, sink: Sink) -> io::Result<()>;
    /// Writes a new file, or goes on with one at `from` where `resumes` says so. When it's to take the place of the one at
    /// `instead`, nobody may read it meanwhile who couldn't read that one.
    fn store(&mut self, at: &str, from: u64, len: u64, instead: Option<&str>, source: Source, sent: Sent) -> io::Result<()>;
    fn resumes(&self) -> bool {
        false
    }
    fn set_time(&mut self, _at: &str, _mtime: u64) {}
    /// The file that's written when someone writes to `at`: another one when that's a link.
    fn target(&mut self, at: &str) -> io::Result<String> {
        Ok(at.to_string())
    }
    /// Lets the same people do the same with `part` as with `to`, if that's there.
    fn like(&mut self, _part: &str, _to: &str) -> io::Result<()> {
        Ok(())
    }
    /// Writes straight onto the file at `at` while it's still the version `was`, for servers that take care of the rest
    /// themselves and would lose what belongs to the file if another took its place. False for all others, before
    /// anything is read from `source`. `again`: an earlier go was cut off, and may have made it.
    #[allow(clippy::too_many_arguments)]
    fn put_onto(&mut self, _at: &str, _size: (u64, u64), _was: &Found, _again: bool, _source: Source, _sent: Sent) -> io::Result<bool> {
        Ok(false)
    }
    fn make_dir(&mut self, at: &str) -> io::Result<()>;
    fn remove_file(&mut self, at: &str) -> io::Result<()>;
    /// Only an empty one.
    fn remove_dir(&mut self, at: &str) -> io::Result<()>;
    /// Another name, AlreadyExists when it's taken.
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
    /// Another name, in the place of the file that has it, in one step. False when the server can't do it in one.
    fn put_over(&mut self, from: &str, to: &str) -> io::Result<bool>;
}

/// Whether what `got` allows is right for something that was `want`: no more people may get in, and a program has to
/// run still.
fn fits(got: u32, want: u32) -> io::Result<()> {
    if got & !want & 0o077 != 0 || want & 0o111 & !got != 0 {
        let mode = format!("{want:o}"); // i18n-ignore: as chmod has it
        return Err(io::Error::other(trf!("The server doesn't let the new file have the permissions of the old one ({mode}), so that stays", mode = mode)));
    }
    Ok(())
}

/// Whether the old owner and group can do with a new file what they could with the old one. Whoever isn't the owner any
/// more may be in its group or not, which nobody here knows, so what both can do counts.
fn no_less(old: (u32, &(String, String)), new: (u32, &(String, String))) -> io::Result<()> {
    let least = new.0 >> 3 & new.0 & 7;
    let less = |can: u32| can & 7 & !least != 0;
    // root asks nobody
    let owner = old.1.0 != new.1.0 && !matches!(old.1.0.as_str(), "0" | "root") && less(old.0 >> 6);
    if owner || (old.1.1 != new.1.1 && less(old.0 >> 3)) {
        let who = if owner { &old.1.0 } else { &old.1.1 };
        return Err(io::Error::other(trf!("On the server it belongs to {owner}, who could do less with a new file in its place. So it stays as it is", owner = who)));
    }
    Ok(())
}

/// The server has no room for one more right now. `narrow`: it never has as many as something needs at once.
#[derive(Debug)]
struct Busy {
    narrow: bool,
}

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr("The server takes no more connections right now"))
    }
}

impl std::error::Error for Busy {}

fn busy() -> io::Error {
    io::Error::new(ErrorKind::ResourceBusy, Busy { narrow: false })
}

fn is_busy(e: &io::Error) -> Option<&Busy> {
    e.get_ref()?.downcast_ref()
}

/// Once more, and once more, as long as the server only has no room. Nobody holds a connection between two goes.
fn patiently<T>(most: Duration, go_on: &dyn Fn() -> bool, f: &mut dyn FnMut() -> io::Result<T>) -> io::Result<T> {
    let (began, mut wait) = (Instant::now(), 500);
    loop {
        match f() {
            Err(e) if is_busy(&e).is_some_and(|b| !b.narrow) && began.elapsed() < most && go_on() => {
                rest(wait);
                wait = (wait * 2).min(15_000);
            }
            r => return r,
        }
    }
}

/// Somebody else was there since it was looked at. As a name that's taken it's asked about again.
fn changed_there() -> io::Error {
    io::Error::new(ErrorKind::AlreadyExists, tr("It has been changed on the server meanwhile"))
}

fn not_through_a_link() -> io::Error {
    io::Error::other(tr("It's a link on the server, and Daleris can't tell to which file. Replace that one instead"))
}

fn is_there(s: &mut dyn Server, at: &str) -> io::Result<bool> {
    match s.stat(at) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// One go at giving what's at `from` the name `to`. Where the server can't replace in one step the old file steps aside
/// first, and comes back if the new one doesn't make it. `again`: an earlier go was cut off, nobody knows where.
/// `was`: only while the file that has the name is still this one.
fn place(s: &mut dyn Server, (from, to, aside): (&str, &str, &str), over: bool, was: Option<&Found>, again: bool, stepped: &mut bool) -> io::Result<()> {
    if again {
        let (new, taken) = (is_there(s, from)?, is_there(s, to)?);
        let old = *stepped && is_there(s, aside)?;
        match (new, taken, old) {
            // it made it, only nobody heard
            (false, true, _) => {
                if old {
                    let _ = s.remove_file(aside);
                }
                *stepped = false;
                return Ok(());
            }
            (true, false, true) => {
                s.rename(from, to)?;
                let _ = s.remove_file(aside);
                *stepped = false;
                return Ok(());
            }
            (false, false, true) => {
                s.rename(aside, to)?;
                *stepped = false;
                return Err(said(ErrorKind::NotFound, ""));
            }
            // somebody else has put something there meanwhile
            (true, true, true) => return Err(said(ErrorKind::AlreadyExists, "")),
            (false, false, false) => return Err(said(ErrorKind::NotFound, "")),
            // nothing has happened yet
            (true, _, false) => *stepped = false,
        }
    }
    if !over {
        return s.rename(from, to);
    }
    // right before, in each go: between two of them there's time enough for somebody to save
    if let Some(was) = was {
        match s.stat(to) {
            Ok(now) if now.same_as(was) => {}
            Ok(_) => return Err(changed_there()),
            Err(e) if e.kind() == ErrorKind::NotFound => return s.rename(from, to),
            Err(e) => return Err(e),
        }
    }
    if s.put_over(from, to)? {
        return Ok(());
    }
    *stepped = true;
    match s.rename(to, aside) {
        Err(e) if is_cut(&e) => return Err(e),
        // it's gone already
        Err(e) if e.kind() == ErrorKind::NotFound => {
            *stepped = false;
            return s.rename(from, to);
        }
        Err(e) => {
            *stepped = false;
            return Err(e);
        }
        Ok(()) => {}
    }
    match s.rename(from, to) {
        Ok(()) => {
            let _ = s.remove_file(aside);
            *stepped = false;
            Ok(())
        }
        Err(e) if is_cut(&e) => Err(e),
        Err(e) => {
            *stepped = s.rename(aside, to).is_err();
            Err(e)
        }
    }
}

/// Gives what's at `from` the name `to`, `over`: in the place of the file that has it. Goes on over a cut connection until
/// it's known how it ended. When it ends with nothing under the name, it says what the old file is called.
fn into_place(with: &mut dyn FnMut(&mut dyn FnMut(&mut dyn Server) -> io::Result<()>) -> io::Result<()>, from: &str, to: &str, over: bool, was: Option<&Found>) -> io::Result<()> {
    let aside = beside(to);
    let mut stepped = false;
    let mut tries = 0;
    let r = loop {
        match with(&mut |s| place(s, (from, to, &aside), over, was, tries > 0, &mut stepped)) {
            Err(e) if is_cut(&e) && tries < 5 => {
                tries += 1;
                rest(300 * tries);
            }
            r => break r,
        }
    };
    r.map_err(|e| {
        if !stepped {
            return e;
        }
        let called = says(aside.rsplit('/').next().unwrap_or_default());
        io::Error::other(trf!("{error}. The file that was there before is called {name} now, in the same folder", error = e, name = called))
    })
}

/// A name nobody has, in the same folder: where a file is written until all of it is there. Nextcloud lets nobody have
/// one that ends in `.part`.
fn beside(at: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let up = at.rfind('/').map_or("/", |i| &at[..=i]);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    format!("{up}.daleris-{:x}-{:x}-{now:x}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The threads the connections live on.
fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("server").enable_all().build().expect("threads for the servers"))
}

fn lost() -> io::Error {
    io::Error::new(ErrorKind::NotConnected, tr("The connection to the server was lost"))
}

fn slow() -> io::Error {
    io::Error::new(ErrorKind::TimedOut, tr("The server doesn't answer"))
}

fn unfound() -> io::Error {
    io::Error::new(ErrorKind::HostUnreachable, tr("There's no server of this name"))
}

/// The same for what the system says on the way there, which is English and has a number. The kind stays what it is, as
/// others go by it.
fn plain(e: io::Error) -> io::Error {
    let words = match e.kind() {
        // it has words of ours
        _ if e.get_ref().is_some() => return e,
        ErrorKind::ConnectionRefused => tr("The server refuses the connection. Is the port right?"),
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => tr("The server can't be reached from here"),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => return slow(),
        _ if is_cut(&e) => return lost(),
        _ => return e,
    };
    io::Error::new(e.kind(), words)
}

/// The error with words of our own for what a server means by it.
fn said(kind: ErrorKind, answer: &str) -> io::Error {
    let words = match kind {
        ErrorKind::NotFound => tr("It isn't there"),
        ErrorKind::PermissionDenied => tr("The server doesn't allow it"),
        ErrorKind::AlreadyExists => tr("The name is taken"),
        ErrorKind::StorageFull => tr("The server has no room left"),
        ErrorKind::DirectoryNotEmpty => tr("The folder isn't empty"),
        _ => return io::Error::new(kind, trf!("The server says: {answer}", answer = answer.chars().filter(|c| !c.is_control()).take(200).collect::<String>())),
    };
    io::Error::new(kind, words)
}

/// Whether the connection is of no more use after this.
fn is_cut(e: &io::Error) -> bool {
    use ErrorKind as K;
    matches!(e.kind(), K::NotConnected | K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof | K::TimedOut | K::WouldBlock)
}

/// Makes a connection. With it comes what it was let in with.
fn join(site: &Site) -> io::Result<(Box<dyn Server>, Access)> {
    let mut a = access(site);
    if a.word.is_none() && a.keep {
        a.word = store::read(&sign_in(site, a.key.as_deref()));
        a.stored = a.word.is_some();
        // only what let someone in ever got there
        if let (true, Some(there)) = (a.stored, lock(&ACCESS).as_mut().and_then(|m| m.get_mut(site))) {
            there.good = true;
        }
    }
    let began = Instant::now();
    let made: io::Result<Box<dyn Server>> = match site.scheme {
        Scheme::Sftp => sftp::join(site, &a).map(|s| Box::new(s) as _),
        Scheme::Dav | Scheme::DavPlain => dav::join(site, &a).map(|s| Box::new(s) as _),
        _ => ftp::join(site, &a).map(|s| Box::new(s) as _),
    };
    let made = made.map_err(plain);
    let host = crate::logging::private(format!("/{}", site.host));
    match &made {
        Ok(_) => log::info!("connected to {host} by {} in {} ms", site.scheme.word(), began.elapsed().as_millis()),
        Err(e) => log::warn!("no connection to {host} by {}: {:?}", site.scheme.word(), e.kind()),
    }
    made.map(|s| (s, a))
}

/// The server let someone in with this. Only now the password goes to the store, if it's to be kept, in the place of an
/// old one there. And it counts wherever the same sign-in is used, such as a key file for several servers.
fn worked(site: &Site, mut a: Access) {
    let id = sign_in(site, a.key.as_deref());
    let Some(word) = &a.word else { return };
    if a.keep && !a.stored && access(site).keep && store::writes() {
        a.stored = store::write(&id, word);
        if !a.stored {
            lock(&NOT_KEPT).push(site.clone());
        }
    }
    for (s, there) in lock(&ACCESS).iter_mut().flat_map(|m| m.iter_mut()).filter(|(s, there)| sign_in(s, there.key.as_deref()) == id) {
        // unless another was given meanwhile
        if s != site || there.word.is_none() || there.word == a.word {
            (there.word, there.stored, there.good) = (a.word.clone(), a.stored, true);
        }
    }
}

#[derive(Default)]
struct State {
    idle: Vec<Box<dyn Server>>,
    /// the one all others are made of, where one connection does for many
    shared: Option<Box<dyn Server>>,
    /// how many slots are taken, and how many of these by files on their way
    out: usize,
    big: usize,
    /// how many of them have a connection, and how many there can be when the server took no more
    linked: usize,
    limit: Option<usize>,
    used: Option<Instant>,
    /// what a person has to decide first: a wrong password tried again and again locks accounts
    trouble: Option<Trouble>,
    /// what's to be remembered once the server has let it in
    untried: Option<Access>,
    /// goes up when the connections there were don't count any more
    round: u64,
}

struct Pool {
    site: Site,
    state: Mutex<State>,
    wake: Condvar,
    /// one at a time makes a connection, so that a server isn't asked for four at once to list one folder
    joining: Mutex<()>,
}

static POOLS: Mutex<Option<HashMap<Site, Arc<Pool>>>> = Mutex::new(None);

fn pool(site: &Site) -> Arc<Pool> {
    static TIDY: std::sync::Once = std::sync::Once::new();
    TIDY.call_once(|| {
        crate::bg::spawn("servers", || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let all: Vec<Arc<Pool>> = lock(&POOLS).iter().flat_map(|m| m.values().cloned()).collect();
                for p in all {
                    let mut s = lock(&p.state);
                    if s.out == 0 && s.used.is_some_and(|u| u.elapsed() > if p.site.scheme.is_ftp() { IDLE_FTP } else { IDLE }) {
                        let old = (std::mem::take(&mut s.idle), s.shared.take());
                        drop(s);
                        drop(old);
                    }
                }
            }
        });
    });
    lock(&POOLS).get_or_insert_with(HashMap::new).entry(site.clone()).or_insert_with(|| Arc::new(Pool { site: site.clone(), state: Mutex::default(), wake: Condvar::new(), joining: Mutex::new(()) })).clone()
}

/// The right to one connection, and that once it's needed. Nobody who has one waits for another, or two could wait for
/// each other forever: who needs two gets both at once, see `two`. The last one of a server is never for a file on its
/// way, so that whatever is only looked at comes through beside any number of them, also when they're paused.
struct Held {
    pool: Arc<Pool>,
    it: Option<Box<dyn Server>>,
    round: u64,
    big: bool,
}

impl Pool {
    /// Waits for `n` of them. `big`: for files on their way, which can take any time, so `go_on` says whether to wait.
    fn room(self: &Arc<Pool>, big: bool, n: usize, go_on: &dyn Fn() -> bool) -> io::Result<Vec<Held>> {
        let since = Instant::now();
        loop {
            let mut s = lock(&self.state);
            if let Some(t) = &s.trouble {
                return Err(t.clone().into());
            }
            let most = s.limit.unwrap_or(self.site.scheme.most());
            let files = (most - 1).max(1);
            if big && n > files {
                return Err(io::Error::new(ErrorKind::ResourceBusy, Busy { narrow: true }));
            }
            if s.out + n <= most && (!big || s.big + n <= files) {
                s.out += n;
                s.big += if big { n } else { 0 };
                let round = s.round;
                return Ok((0..n).map(|_| Held { pool: self.clone(), it: None, round, big }).collect());
            }
            // those that aren't big have a limit of their own, so one comes back
            if !big && since.elapsed() > Duration::from_secs(600) {
                return Err(slow());
            }
            drop(self.wake.wait_timeout(s, Duration::from_millis(200)));
            if !go_on() {
                return Err(stop());
            }
        }
    }

    fn connect(&self, round: u64) -> io::Result<Box<dyn Server>> {
        // somebody else can have made one while this waited, or found out why there can't be one
        let ready = || -> io::Result<Option<Box<dyn Server>>> {
            let mut s = lock(&self.state);
            if let Some(t) = &s.trouble {
                return Err(t.clone().into());
            }
            if let Some(c) = s.shared.as_mut().and_then(|c| if c.alive() { c.another() } else { None }) {
                return Ok(Some(c));
            }
            s.shared = None;
            let old = s.idle.pop();
            drop(s);
            Ok(old.and_then(|mut c| c.alive().then_some(c)))
        };
        if let Some(c) = ready()? {
            return Ok(c);
        }
        let _one = lock(&self.joining);
        if let Some(c) = ready()? {
            return Ok(c);
        }
        let (c, a) = join(&self.site)?;
        let sure = c.proven();
        let mut s = lock(&self.state);
        if s.round == round {
            s.shared = c.another();
            s.untried = (!sure).then(|| a.clone());
        }
        drop(s);
        if sure {
            worked(&self.site, a);
        }
        Ok(c)
    }

    /// The server took no more than there are now, so from now on there are no more. True when the one that was refused is
    /// one too many, and not the only one.
    fn fewer(&self, round: u64, others: usize) -> bool {
        let mut s = lock(&self.state);
        if s.round != round {
            return true;
        }
        s.limit = Some(others.min(s.limit.unwrap_or(usize::MAX)).max(1));
        others > 0
    }

    /// The server doesn't let anybody in like this. Nobody tries again before a person has decided something.
    fn refuse(&self, t: &Trouble, round: u64) {
        let mut s = lock(&self.state);
        if s.round != round {
            return;
        }
        (s.trouble, s.untried) = (Some(t.clone()), None);
        let old = (std::mem::take(&mut s.idle), s.shared.take());
        drop(s);
        drop(old);
        if let (Trouble::SignIn { wrong: true } | Trouble::KeyLocked { wrong: true }, Some(there)) = (t, lock(&ACCESS).as_mut().and_then(|m| m.get_mut(&self.site))) {
            // one that's wrong isn't offered again, unless it was right before
            if !there.good {
                (there.word, there.stored) = (None, false);
            }
        }
        self.wake.notify_all();
    }
}

impl Held {
    fn count(&self, f: impl FnOnce(&mut State)) {
        let mut s = lock(&self.pool.state);
        // `again` starts from nothing: what was out then isn't counted any more
        if s.round == self.round {
            f(&mut s);
        }
    }

    fn link(&mut self, c: Box<dyn Server>) {
        self.it = Some(c);
        self.count(|s| s.linked += 1);
    }

    fn unlink(&mut self) -> Option<Box<dyn Server>> {
        let c = self.it.take()?;
        self.count(|s| s.linked = s.linked.saturating_sub(1));
        Some(c)
    }

    /// Gets a connection. A server that takes no more says so in many ways. With FTP it can be the same as for a wrong
    /// password: one that was right before is doubted last there, and nowhere else is one sent twice.
    fn reach(&mut self) -> io::Result<()> {
        let mut tries = 0;
        loop {
            let e = match self.pool.connect(self.round) {
                Ok(c) => {
                    self.link(c);
                    return Ok(());
                }
                Err(e) => e,
            };
            let doubt = matches!(trouble_in(&e), Some(Trouble::SignIn { wrong: true })) && self.pool.site.scheme.is_ftp() && access(&self.pool.site).good;
            if !doubt && is_busy(&e).is_none() {
                if let Some(t) = trouble_in(&e) {
                    self.pool.refuse(t, self.round);
                }
                return Err(e);
            }
            // while others of ours are in, it's one too many: this one waits until one of them is done
            let mut others = 0;
            self.count(|s| others = s.linked);
            if self.pool.fewer(self.round, others) {
                return Err(busy());
            }
            // those that are in are somebody else's, such as the window's when files are copied. Not often with a
            // password that may have been changed after all: that could lock the account
            if tries == if doubt { 1 } else { 3 } {
                if let Some(t) = trouble_in(&e) {
                    self.pool.refuse(t, self.round);
                }
                return Err(e);
            }
            tries += 1;
            // the window lets go of what it doesn't use after a while, and somebody waits in front of it for an answer
            rest(match (doubt, store::writes()) {
                (false, _) => 2_000 << tries,
                (true, true) => 4_000,
                (true, false) => IDLE_FTP.as_millis() as u64 + 6_000,
            });
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let c = self.unlink();
        let big = self.big as usize;
        self.count(|s| {
            s.out = s.out.saturating_sub(1);
            s.big = s.big.saturating_sub(big);
            s.used = Some(Instant::now());
            match c {
                Some(c) if s.shared.is_none() && s.trouble.is_none() => s.idle.push(c),
                _ => {}
            }
        });
        self.pool.wake.notify_all();
    }
}

/// Two at once, for a file that goes from one server to another, or to another place on the same.
fn two(a: &Site, b: &Site, go_on: &dyn Fn() -> bool) -> io::Result<(Held, Held)> {
    let one = |s: &Site| pool(s).room(true, 1, go_on).map(|mut h| h.remove(0));
    if a == b {
        let mut both = pool(a).room(true, 2, go_on)?;
        return Ok((both.remove(0), both.remove(0)));
    }
    // everybody in the same order, or two going opposite ways could each have what the other waits for
    if a.address() < b.address() {
        let first = one(a)?;
        Ok((first, one(b)?))
    } else {
        let first = one(b)?;
        Ok((one(a)?, first))
    }
}

/// Does something on a connection. One that broke isn't used again, and what a person has to decide is for all of them.
fn on<T>(held: &mut Held, f: &mut dyn FnMut(&mut dyn Server) -> io::Result<T>) -> io::Result<T> {
    if held.it.is_none() {
        held.reach()?;
    }
    let Some(c) = held.it.as_mut() else { return Err(lost()) };
    let r = f(&mut **c);
    let sure = c.proven();
    match r.as_ref().err() {
        Some(e) if trouble_in(e).is_some() => {
            if let Some(t) = trouble_in(e) {
                held.pool.refuse(t, held.round);
            }
            held.unlink();
        }
        Some(e) if is_busy(e).is_some() => {
            // a web server says so to a question, and hangs up on nobody
            let mut now = 1;
            held.count(|s| now = s.linked);
            held.pool.fewer(held.round, now.saturating_sub(1));
        }
        Some(e) if is_cut(e) => {
            let mut old = None;
            held.count(|s| old = s.shared.take());
            drop(old);
            held.unlink();
        }
        Some(e) if e.kind() == ErrorKind::Interrupted => _ = held.unlink(),
        _ if sure => {
            let mut a = None;
            held.count(|s| a = s.untried.take());
            if let Some(a) = a {
                worked(&held.pool.site, a);
            }
        }
        _ => {}
    }
    r
}

fn with<T>(site: &Site, f: &mut dyn FnMut(&mut dyn Server) -> io::Result<T>) -> io::Result<T> {
    patiently(PATIENCE.0, &|| true, &mut || on(&mut pool(site).room(false, 1, &|| true)?.remove(0), f))
}

/// The same for what can be done twice: once more on a new connection when the old one turns out to be gone.
fn look<T>(site: &Site, f: &mut dyn FnMut(&mut dyn Server) -> io::Result<T>) -> io::Result<T> {
    match with(site, f) {
        Err(e) if is_cut(&e) => with(site, f),
        r => r,
    }
}

fn no_place() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, tr("This isn't an address Daleris knows"))
}

/// Signs in and says where to start: the folder in the address when it's there, else the one the server gives.
pub fn try_out(site: &Site, hint: &str) -> io::Result<String> {
    again(site);
    look(site, &mut |s| s.home(hint))
}

pub fn list(p: &Path) -> io::Result<Vec<Found>> {
    list_all(p).map(|l| l.0)
}

/// The same, and how many more there are that can't be named here: what's done with "all of it" isn't done with those.
pub fn list_all(p: &Path) -> io::Result<(Vec<Found>, usize)> {
    let (site, at) = of(p).ok_or_else(no_place)?;
    let Listing { mut all, left } = look(&site, &mut |s| s.list(&at))?;
    // a server that says the same name twice would have two rows that are one
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.name.clone()));
    Ok((all, left))
}

pub fn stat(p: &Path) -> io::Result<Found> {
    let (site, at) = of(p).ok_or_else(no_place)?;
    if at == "/" {
        return Ok(Found::new("/", What::Folder));
    }
    look(&site, &mut |s| s.stat(&at))
}

pub fn entry(p: &Path) -> Option<Entry> {
    let mut e = stat(p).ok()?.entry();
    if e.name.as_ref() == "/" {
        e.name = title(p).into();
        e.lower = lower_of(&e.name);
        e.raw = None;
    }
    Some(e)
}

/// What a list needs to know about a failure.
fn failure(e: io::Error) -> FolderError {
    let kind = match (trouble_in(&e), e.kind()) {
        (Some(Trouble::SignIn { .. } | Trouble::KeyLocked { .. } | Trouble::KeyFile(_)), _) => FailKind::SignIn,
        (Some(_), _) => FailKind::Unproven,
        (None, ErrorKind::NotFound | ErrorKind::NotADirectory) => FailKind::NotFound,
        (None, ErrorKind::PermissionDenied) => FailKind::AccessDenied,
        (None, _) if is_cut(&e) || matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable) => FailKind::Unreachable,
        _ => FailKind::Other,
    };
    FolderError::new(kind, e.to_string())
}

pub fn entries(p: &Path) -> Result<Vec<Entry>, FolderError> {
    list(p).map(|all| all.iter().map(Found::entry).collect()).map_err(failure)
}

pub fn check_folder(p: &Path) -> Result<(), FolderError> {
    match stat(p) {
        Ok(f) if f.what == What::Folder || f.into => Ok(()),
        Ok(_) => Err(FolderError::new(FailKind::NotFound, tr("It isn't a folder"))),
        Err(e) => Err(failure(e)),
    }
}

pub fn each(p: &Path, mut f: impl FnMut(RawEntry)) -> bool {
    let Ok(all) = list(p) else { return false };
    for x in &all {
        let e = x.entry();
        f(RawEntry { name: e.name.to_string().into(), attrs: e.attrs, size: e.size, mtime: e.mtime, raw: e.raw.map(Into::into) });
    }
    true
}

/// A folder with all it's in that isn't there.
pub fn make_all(p: &Path) -> io::Result<()> {
    match stat(p) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        r => return r.map(|_| ()),
    }
    make_all(&parent_of(p).ok_or_else(no_place)?)?;
    match make_dir(p) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        r => r,
    }
}

pub fn make_dir(p: &Path) -> io::Result<()> {
    let (site, at) = of(p).ok_or_else(no_place)?;
    with(&site, &mut |s| s.make_dir(&at))
}

/// A new file that holds `bytes`, AlreadyExists when the name is taken.
pub fn make_file(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let (site, at) = of(p).ok_or_else(no_place)?;
    let part = beside(&at);
    let made = with(&site, &mut |s| {
        let mut rest = bytes;
        s.store(&part, 0, bytes.len() as u64, None, &mut |buf| io::Read::read(&mut rest, buf), &mut |_| Ok(()))
    });
    made.and_then(|()| into_place(&mut |f| with(&site, f), &part, &at, false, None)).inspect_err(|_| _ = with(&site, &mut |s| s.remove_file(&part)))
}

pub fn remove(p: &Path, what: What) -> io::Result<()> {
    let (site, at) = of(p).ok_or_else(no_place)?;
    if at == "/" {
        return Err(said(ErrorKind::PermissionDenied, ""));
    }
    with(&site, &mut |s| if what == What::Folder { s.remove_dir(&at) } else { s.remove_file(&at) })
}

/// Another name on the same server; CrossesDevices for another one.
pub fn rename(from: &Path, to: &Path, over: bool) -> io::Result<()> {
    let (Some((a, from)), Some((b, to))) = (of(from), of(to)) else { return Err(ErrorKind::CrossesDevices.into()) };
    if a != b {
        return Err(ErrorKind::CrossesDevices.into());
    }
    let to = if over { look(&a, &mut |s| s.target(&to))? } else { to };
    let was = if over { look(&a, &mut |s| s.stat(&to)).ok() } else { None };
    into_place(&mut |f| with(&a, f), &from, &to, over, was.as_ref())
}

// ---------------------------------------------------------------- copies

/// Files that are about to be written over, and the version they have to be still: see `put_back`.
static EXPECTED: Mutex<Vec<(PathBuf, u64, u64, String)>> = Mutex::new(Vec::new());

/// The next copy onto `p` only goes ahead while it's this version.
pub fn expect(p: &Path, len: u64, mtime: u64, tag: &str) {
    let mut all = lock(&EXPECTED);
    all.retain(|e| !same(&e.0, p));
    all.push((p.to_path_buf(), len, mtime, tag.to_string()));
}

/// Copies one file to, from or between servers, with its time where the server takes one. It's written under another
/// name until all of it is there, so what's cut short never has the real one. `over`: in the place of the one there.
pub fn copy(src: &Path, dst: &Path, over: bool, tick: &dyn Fn(u64) -> bool) -> io::Result<()> {
    carry(src, dst, over, false, tick)
}

/// `moving`: the original goes afterwards, so it mustn't be the very file that's replaced, and all of it has to be here.
pub fn carry(src: &Path, dst: &Path, over: bool, moving: bool, tick: &dyn Fn(u64) -> bool) -> io::Result<()> {
    let alone = |part: &str| if over && moving { not_itself(src, part) } else { Ok(()) };
    let how = How { over, moving, alone: &alone, tick };
    let r = patiently(PATIENCE.1, &|| tick(0), &mut || match (of(src), of(dst)) {
        (Some(s), None) => down(&s.0, &s.1, dst, &how),
        (None, Some(d)) => up(src, &d.0, &d.1, dst, &how),
        (Some(s), Some(d)) => match across(&s, &d, dst, &how) {
            // the server doesn't have as many connections as that takes: one after the other then
            Err(e) if is_busy(&e).is_some_and(|b| b.narrow) => by_here(&s, &d, dst, &how),
            r => r,
        },
        (None, None) => Err(no_place()),
    });
    if r.is_ok() {
        lock(&EXPECTED).retain(|e| !same(&e.0, dst));
    }
    r
}

/// How a file goes from one place to the other.
struct How<'a> {
    over: bool,
    moving: bool,
    /// with the name of the file it's written as: that the original isn't the one it replaces
    alone: &'a dyn Fn(&str) -> io::Result<()>,
    tick: &'a dyn Fn(u64) -> bool,
}

/// Whether a move from one to the other could meet the same file at both ends, unseen.
pub fn may_meet(src: &Path, dst: &Path) -> bool {
    (is_remote(src) || is_remote(dst)) && (!one_server(src, dst) || of(src).is_some_and(|(s, _)| matches!(s.scheme, Scheme::Dav | Scheme::DavPlain)))
}

/// Whether two folders are one, reached by two addresses, such as `\\nas\x` and `sftp://nas/x`. Lengths and times of
/// what's in them can't tell. So something with a name nobody else has is put into `dest`, where something is to be put
/// anyway, and looked for in `src`, which may be only for reading. An error when that can't be done, and then nobody knows.
pub fn one_folder(src: &Path, dest: &Path) -> io::Result<bool> {
    let called = beside("/").trim_start_matches('/').to_string();
    let (there, seen) = (dest.join(&called), src.join(&called));
    if is_remote(&there) { make_file(&there, &[])? } else { std::fs::File::create_new(&there).map(|_| ())? }
    let r = stands(&seen);
    let gone = if is_remote(&there) { remove(&there, What::File) } else { std::fs::remove_file(&there) };
    if let Err(e) = gone {
        log::warn!("{} can't be removed: {e}", crate::logging::private(&there));
    }
    r
}

/// Whether there's something at a path, here or on a server.
fn stands(p: &Path) -> io::Result<bool> {
    match if is_remote(p) { stat(p).map(|_| ()) } else { std::fs::symlink_metadata(p).map(|_| ()) } {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `names` lead from one folder to the next, from `src` on. A file of such a name leads nowhere, and neither does a
/// name this system can't have.
fn leads_on(src: &Path, names: &[std::ffi::OsString]) -> io::Result<bool> {
    let mut at = src.to_path_buf();
    for n in names {
        at.push(n);
        let folder = if is_remote(&at) { stat(&at).map(|f| f.what == What::Folder || f.into) } else { std::fs::metadata(&at).map(|m| m.is_dir()) };
        match folder {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidFilename) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Whether the folder `src` would be put into itself: `dest` is it, or somewhere below it, by another address. The ends
/// of the way to `dest` are gone from `src`, and where that leads somewhere, it's seen whether that's `dest`.
pub fn into_itself(src: &Path, dest: &Path) -> io::Result<bool> {
    let way: Vec<std::ffi::OsString> = match of(dest) {
        Some((_, at)) => at.split('/').filter(|x| !x.is_empty()).map(Into::into).collect(),
        None => dest.components().filter_map(|c| if let std::path::Component::Normal(n) = c { Some(n.to_os_string()) } else { None }).collect(),
    };
    for i in (0..=way.len()).rev() {
        // `src` itself is there for sure, and its name says whether it can be `dest`
        let can = if i == way.len() { way.last().map(|n| n.as_os_str()) == src.file_name() } else { leads_on(src, &way[i..])? };
        if can && one_folder(&way[i..].iter().fold(src.to_path_buf(), |p, n| p.join(n)), dest)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The same for one file that's about to be replaced: the one that was written for it beside it has a name nobody else
/// has, and mustn't show up beside the original.
fn not_itself(src: &Path, part: &str) -> io::Result<()> {
    let folder = if is_remote(src) { parent_of(src) } else { std::fs::canonicalize(src)?.parent().map(Path::to_path_buf) };
    if stands(&folder.ok_or_else(no_place)?.join(part))? {
        return Err(io::Error::other(tr("It's the same file, only reached by another address, so it stays as it is")));
    }
    Ok(())
}

fn stop() -> io::Error {
    ErrorKind::Interrupted.into()
}

fn changed() -> io::Error {
    io::Error::other(tr("The file changed on the server while it was being copied"))
}

/// Fetches a file into `sink`, on a new connection from where it was when the old one breaks. All of it is one version,
/// the one `first` is. What's being written to has more by now: that's taken as far as it was then, unless it has to be
/// `whole`, as when the original goes afterwards.
fn fetch_all(held: &mut Held, at: &str, first: &Found, whole: bool, sink: Sink) -> io::Result<()> {
    // the system's own say nothing about how much there is
    let unsaid = first.len == 0 && !whole;
    let most = if unsaid { MOST_UNSAID } else { first.len };
    let (mut done, mut before, mut tag) = (0u64, None, String::new());
    loop {
        let mut enough = false;
        let r = on(held, &mut |s| {
            if done > 0 && !s.stat(at)?.same_as(first) {
                return Err(changed());
            }
            s.fetch(at, done, &mut tag, &mut |b| {
                let fits = b.len().min((most - done).min(usize::MAX as u64) as usize);
                if fits < b.len() && (whole || unsaid) {
                    return Err(changed());
                }
                sink(&b[..fits])?;
                done += fits as u64;
                enough = fits < b.len();
                if enough { Err(stop()) } else { Ok(()) }
            })
        });
        match r {
            _ if enough => return Ok(()),
            // servers have been seen to end early without a word
            Ok(()) if done < first.len => {}
            Ok(()) => return Ok(()),
            Err(e) if !is_cut(&e) => return Err(e),
            // nobody can say whether that was all
            Err(e) if unsaid && done > 0 => return Err(e),
            Err(_) => {}
        }
        // as long as every connection gets further than the last
        if before == Some(done) {
            return Err(lost());
        }
        before = Some(done);
    }
}

/// On this PC, as far as the system lets anybody do that: whose it was, and no less for them than before.
#[cfg(unix)]
fn as_it_was(file: &std::fs::File, old: &std::fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    let new = file.metadata()?;
    let mut mode = old.mode() & 0o7777;
    if (new.uid(), new.gid()) != (old.uid(), old.gid()) && fchown(file, Some(old.uid()), Some(old.gid())).is_err() {
        let kept = new.gid() == old.gid() || fchown(file, None, Some(old.gid())).is_ok();
        mode &= if old.uid() == new.uid() { !0 } else { !0o4000 };
        mode = if kept { mode } else { mode & !0o2070 | (mode >> 3 & mode & 7) << 3 };
        let who = |u: u32, g: u32| (u.to_string(), g.to_string());
        no_less((old.mode(), &who(old.uid(), old.gid())), (mode, &who(new.uid(), if kept { old.gid() } else { new.gid() })))?;
    }
    // FAT drives and some shares keep none
    let _ = file.set_permissions(std::fs::Permissions::from_mode(mode));
    Ok(())
}

fn down(site: &Site, at: &str, dst: &Path, how: &How) -> io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // through a link, as any program that saves a file does it
    let real = if how.over { std::fs::canonicalize(dst).ok() } else { None };
    let old = real.as_ref().and_then(|p| std::fs::metadata(p).ok()).filter(std::fs::Metadata::is_file);
    let dst = real.as_deref().filter(|_| old.is_some()).unwrap_or(dst);
    let called = format!(".daleris-{:x}-{:x}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let part = dst.with_file_name(&called);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    // nobody may read it meanwhile who couldn't read the one it replaces
    #[cfg(unix)]
    if old.is_some() {
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    }
    let f = look(site, &mut |s| s.stat(at))?;
    let mut held = pool(site).room(true, 1, &|| (how.tick)(0))?.remove(0);
    let mut file = open.open(&part)?;
    let done = (|| {
        let mut n = 0u64;
        fetch_all(&mut held, at, &f, how.moving, &mut |b| {
            io::Write::write_all(&mut file, b)?;
            n += b.len() as u64;
            if (how.tick)(n) { Ok(()) } else { Err(stop()) }
        })?;
        // what's looked at next needs one too, and it may be the only one
        drop(held);
        if f.mtime > 0 {
            let _ = file.set_modified(time_of(f.mtime));
        }
        // a full disk or share can show only now
        file.sync_all()?;
        #[cfg(unix)]
        if let Some(old) = &old {
            as_it_was(&file, old)?;
        }
        drop(file);
        (how.alone)(&called)?;
        if how.over { std::fs::rename(&part, dst) } else { crate::fileops::rename_no_replace(&part, dst) }
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

fn time_of(filetime: u64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::from_nanos(filetime.saturating_sub(crate::fscommon::UNIX_EPOCH_AS_FILETIME_SECS * 10_000_000).saturating_mul(100))
}

fn unix_of(filetime: u64) -> u64 {
    (filetime / 10_000_000).saturating_sub(crate::fscommon::UNIX_EPOCH_AS_FILETIME_SECS)
}

fn from_unix(secs: i64) -> u64 {
    crate::fscommon::unix_secs_to_filetime(secs, 0)
}

/// The version on the server that may be replaced: the one a person opened, or else the one that's there now. None when
/// nothing is there.
fn may_go(site: &Site, at: &str, dst: &Path) -> io::Result<Option<Found>> {
    let now = match look(site, &mut |s| s.stat(at)) {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        r => Some(r?),
    };
    let expected = lock(&EXPECTED).iter().find(|e| same(&e.0, dst)).cloned();
    match (expected, now) {
        (None, now) => Ok(now),
        (Some((_, len, mtime, tag)), Some(now)) => {
            let was = Found { len, mtime, tag, ..now.clone() };
            if now.same_as(&was) { Ok(Some(was)) } else { Err(changed_there()) }
        }
        (Some(_), None) => Err(said(ErrorKind::NotFound, "")),
    }
}

/// A file that's all there at `part`: into its place, unless something else is there by now. The part goes when that fails,
/// but never while nothing has the name: then it's all there is.
fn settle(site: &Site, part: &str, at: &str, (len, mtime): (u64, u64), was: Option<&Found>, how: &How) -> io::Result<()> {
    let ready = look(site, &mut |s| {
        if s.stat(part)?.len != len {
            return Err(io::Error::other(tr("Not all of it arrived on the server")));
        }
        if how.over {
            s.like(part, at)?;
        }
        if mtime > 0 {
            s.set_time(part, mtime);
        }
        Ok(())
    });
    let ready = ready.and_then(|()| (how.alone)(part.rsplit('/').next().unwrap_or_default()));
    let clear = || _ = look(site, &mut |s| s.remove_file(part));
    ready.inspect_err(|_| clear())?;
    into_place(&mut |f| with(site, f), part, at, how.over, was).inspect_err(|_| {
        if !how.over || look(site, &mut |s| is_there(s, at)).is_ok_and(|t| t) {
            clear();
        }
    })
}

fn up(src: &Path, site: &Site, at: &str, dst: &Path, how: &How) -> io::Result<()> {
    let mut file = std::fs::File::open(src)?;
    let md = file.metadata()?;
    let (len, mtime) = (md.len(), md.modified().map_or(0, |t| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| from_unix(d.as_secs() as i64))));
    let at = &if how.over { look(site, &mut |s| s.target(at))? } else { at.to_string() };
    let was = if how.over { may_go(site, at, dst)? } else { None };
    let part = beside(at);
    let mut held = pool(site).room(true, 1, &|| (how.tick)(0))?.remove(0);
    let (mut done, mut before, mut resumes, mut tries) = (0u64, None, false, 0);
    // a server hangs up on a copy that's paused, which says nothing against trying again
    let paused = std::cell::Cell::new(false);
    let mut again = false;
    // what's added to it meanwhile, as to a log, isn't part of it. One that's said to be empty can be more than that
    let all = if len == 0 { u64::MAX } else { len };
    let r = loop {
        let r = on(&mut held, &mut |s| {
            resumes = s.resumes();
            if let Some(was) = &was {
                io::Seek::seek(&mut file, io::SeekFrom::Start(0))?;
                let mut n = 0u64;
                let mut rest = io::Read::take(&mut file, all);
                let onto = s.put_onto(at, (len, mtime), was, again, &mut |buf| io::Read::read(&mut rest, buf), &mut |x| {
                    n += x as u64;
                    if (how.tick)(n) { Ok(()) } else { Err(stop()) }
                });
                again = true;
                if onto? {
                    return Ok(true);
                }
            }
            if done > 0 && !resumes {
                // from the start, over the half that's there
                let _ = s.remove_file(&part);
                done = 0;
            }
            io::Seek::seek(&mut file, io::SeekFrom::Start(done))?;
            let from = done;
            let mut rest = io::Read::take(&mut file, all - from);
            let sent = &mut |n| {
                done += n as u64;
                let since = Instant::now();
                let go_on = (how.tick)(done);
                paused.set(paused.get() || since.elapsed() > Duration::from_secs(3));
                if go_on { Ok(()) } else { Err(stop()) }
            };
            s.store(&part, from, len, how.over.then_some(at.as_str()), &mut |buf| io::Read::read(&mut rest, buf), sent).map(|()| false)
        });
        match r {
            // as long as each gets further where it can go on, else three more: a busy web server hangs up on
            // connections that were just about to be used
            Err(e) if is_cut(&e) && if resumes { before.is_none_or(|b| b < done) } else { tries < 3 } => {
                before = Some(done);
                tries += if paused.replace(false) { 0 } else { 1 };
            }
            r => break r,
        }
    };
    drop(held);
    match r {
        Ok(true) => Ok(()),
        Ok(false) => settle(site, &part, at, (len, mtime), was.as_ref(), how),
        Err(e) => {
            // whether there is one or not
            let _ = with(site, &mut |s| s.remove_file(&part));
            Err(e)
        }
    }
}

/// From one server to another, or on one, by way of a file on this PC, with never more than one connection.
fn by_here(from: &(Site, String), to: &(Site, String), dst: &Path, how: &How) -> io::Result<()> {
    let name = beside("/").trim_start_matches('/').to_string();
    let dir = crate::archive::temp_root().join(&name);
    crate::archive::private_dir(&dir)?;
    let file = dir.join("file");
    let half = std::cell::Cell::new(0);
    let tick = |n: u64| {
        // each byte goes twice
        half.set(n / 2);
        (how.tick)(half.get())
    };
    let r = down(&from.0, &from.1, &file, &How { over: false, moving: how.moving, alone: &|_| Ok(()), tick: &tick }).and_then(|()| {
        let first = half.get();
        up(&file, &to.0, &to.1, dst, &How { over: how.over, moving: how.moving, alone: how.alone, tick: &|n| (how.tick)(first + n / 2) })
    });
    let _ = std::fs::remove_dir_all(dir);
    r
}

fn across(from: &(Site, String), to: &(Site, String), dst: &Path, how: &How) -> io::Result<()> {
    let f = look(&from.0, &mut |s| s.stat(&from.1))?;
    // how much it is has to be known before, and this kind only shows it at its end
    if f.len == 0 && !how.moving {
        return by_here(from, to, dst, how);
    }
    let at = &if how.over { look(&to.0, &mut |s| s.target(&to.1))? } else { to.1.clone() };
    let was = if how.over { may_go(&to.0, at, dst)? } else { None };
    let part = beside(at);
    let (mut a, mut b) = two(&from.0, &to.0, &|| (how.tick)(0))?;
    // what was wrong at the other end says nothing about this one
    let mut why = None;
    let (first, moving) = (&f, how.moving);
    // one thread fetches, this one stores, and a few pieces wait between them
    let r = std::thread::scope(|scope| {
        let (tx, rx) = sync_channel::<io::Result<Vec<u8>>>(16);
        scope.spawn(move || {
            let r = fetch_all(&mut a, &from.1, first, moving, &mut |b| tx.send(Ok(b.to_vec())).map_err(|_| stop()));
            // an empty piece is the end
            let _ = tx.send(r.map(|()| Vec::new()));
        });
        let (mut piece, mut used, mut done, mut ended) = (Vec::new(), 0, 0u64, false);
        let source = &mut |buf: &mut [u8]| {
            if used == piece.len() && !ended {
                piece = rx.recv().unwrap_or_else(|_| Err(lost())).map_err(|e| {
                    why = Some(e);
                    stop()
                })?;
                used = 0;
                ended = piece.is_empty();
            }
            let n = buf.len().min(piece.len() - used);
            buf[..n].copy_from_slice(&piece[used..used + n]);
            used += n;
            Ok(n)
        };
        let sent = &mut |n: usize| {
            done += n as u64;
            if (how.tick)(done) { Ok(()) } else { Err(stop()) }
        };
        on(&mut b, &mut |s| {
            if let Some(was) = &was
                && s.put_onto(at, (f.len, f.mtime), was, false, &mut *source, &mut *sent)?
            {
                return Ok(true);
            }
            s.store(&part, 0, f.len, how.over.then_some(at.as_str()), &mut *source, &mut *sent).map(|()| false)
        })
    });
    drop(b);
    match r {
        Ok(true) => Ok(()),
        Ok(false) => settle(&to.0, &part, at, (f.len, f.mtime), was.as_ref(), how),
        Err(e) => {
            let _ = with(&to.0, &mut |s| s.remove_file(&part));
            Err(why.unwrap_or(e))
        }
    }
}

#[cfg(test)]
mod tests;
