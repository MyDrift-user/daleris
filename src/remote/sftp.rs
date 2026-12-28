//! SFTP, over one SSH connection for everything that goes on with a server at the same time.

use std::io::{self, ErrorKind};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{FuturesOrdered, FuturesUnordered, StreamExt};
use russh::MethodKind;
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse as Asked};
use russh::keys::{Algorithm, HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, agent};
use russh_sftp::client::{RawSftpSession, error::Error as Sftp, rawsession::Limits};
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::net::TcpStream;

use super::{Access, Found, JOIN, Listing, Sent, Server, Sink, Site, Source, Trouble, WORD, What, from_unix, hosts, lock, lost, name, raw, rt, said, slow, unfound, unix_of};

/// How much is asked for in one go, and how many of those are on their way at once: a server far away answers late.
const PIECE: u64 = 128 << 10;
const AT_ONCE: usize = 32;
/// The longest list there is, in bytes; more is no list.
const MOST_LIST: usize = 128 << 20;
/// How long an address may take to answer while the server has another one.
const NEXT: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5_000 });

struct Session {
    raw: RawSftpSession,
    /// how much one read and one write may have
    read: u64,
    write: u64,
    /// renames over what's there, in one step
    posix: bool,
    /// goes with it: nothing is heard any more once this is dropped
    ssh: client::Handle<Door>,
}

#[derive(Clone)]
pub struct Link(Arc<Session>);

/// Looks at who opens.
struct Door {
    host: String,
    port: u16,
    found: Arc<Mutex<Option<Trouble>>>,
    /// it got as far as showing its key
    shown: Arc<AtomicBool>,
}

impl client::Handler for Door {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, russh::Error> {
        self.shown.store(true, Ordering::SeqCst);
        match hosts::check(&self.host, self.port, &key.public_key()) {
            Ok(()) => Ok(true),
            Err(t) => {
                *lock(&self.found) = Some(t);
                Ok(false)
            }
        }
    }
}

fn ssh(e: russh::Error) -> io::Error {
    match e {
        russh::Error::IO(e) => e,
        russh::Error::HUP | russh::Error::Disconnect | russh::Error::SendError | russh::Error::RecvError | russh::Error::KeepaliveTimeout => lost(),
        e => io::Error::other(e.to_string()),
    }
}

fn sftp(e: Sftp) -> io::Error {
    match e {
        Sftp::Status(s) => {
            let kind = match s.status_code {
                StatusCode::NoSuchFile => ErrorKind::NotFound,
                StatusCode::PermissionDenied => ErrorKind::PermissionDenied,
                StatusCode::ConnectionLost | StatusCode::NoConnection => return lost(),
                // what doesn't have a number of its own is in the words, if anywhere
                _ if s.error_message.to_ascii_lowercase().contains("no space") => ErrorKind::StorageFull, // i18n-ignore: what servers say, matched
                _ => ErrorKind::Other,
            };
            said(kind, &s.error_message)
        }
        Sftp::Limited(why) => io::Error::other(why),
        _ => lost(),
    }
}

/// Waits for the server, but not forever.
async fn soon<T>(wait: Duration, f: impl Future<Output = T>) -> io::Result<T> {
    tokio::time::timeout(wait, f).await.map_err(|_| slow())
}

/// One address after the other: a home server's first is often one the router lets nothing through to.
async fn dial(all: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut why = unfound();
    for (i, a) in all.iter().enumerate() {
        match soon(if i + 1 < all.len() { NEXT } else { JOIN }, TcpStream::connect(a)).await.flatten() {
            Ok(s) => return Ok(s),
            Err(e) => why = e,
        }
    }
    Err(why)
}

pub fn join(site: &Site, a: &Access) -> io::Result<Link> {
    rt().block_on(async {
        let found = Arc::new(Mutex::new(None));
        let mut config = client::Config::default();
        config.window_size = 16 << 20;
        config.keepalive_interval = Some(Duration::from_secs(20));
        // the kind of key it's known by first
        let known = hosts::kinds(&site.host, site.port);
        let is_known = |a: &Algorithm| known.iter().any(|k| k == a || matches!((k, a), (Algorithm::Rsa { .. }, Algorithm::Rsa { .. })));
        let (first, rest): (Vec<_>, Vec<_>) = config.preferred.key.iter().cloned().partition(is_known);
        config.preferred.key = [first, rest].concat().into();
        let shown = Arc::new(AtomicBool::new(false));
        let door = Door { host: site.host.clone(), port: site.port, found: found.clone(), shown: shown.clone() };
        let found_at: Vec<_> = soon(JOIN, tokio::net::lookup_host((site.host.as_str(), site.port))).await?.map_err(|_| unfound())?.collect();
        let socket = dial(&found_at).await?;
        let _ = socket.set_nodelay(true);
        let opened = soon(WORD, client::connect_stream(Arc::new(config), socket, door)).await?;
        let mut ssh_handle = opened.map_err(|e| {
            let e = lock(&found).take().map_or_else(|| ssh(e), Into::into);
            // hung up before a word: as sshd does when too many are at its door
            if super::is_cut(&e) && !shown.load(Ordering::SeqCst) { super::busy() } else { e }
        })?;
        // someone may have to touch a key or say yes to the agent
        soon(Duration::from_secs(120), sign_in(&mut ssh_handle, site, a)).await??;
        let channel = soon(WORD, ssh_handle.channel_open_session()).await?.map_err(|e| match e {
            // so many sessions and no more
            russh::Error::ChannelOpenFailure(_) => super::busy(),
            e => ssh(e),
        })?;
        channel.request_subsystem(true, "sftp").await.map_err(ssh)?;
        let config = russh_sftp::client::Config { max_packet_len: 1 << 20, request_timeout_secs: WORD.as_secs(), ..Default::default() };
        let mut s = RawSftpSession::new_with_config(channel.into_stream(), config);
        // a server without it closes the channel
        let version = s.init().await.map_err(|_| io::Error::other(crate::i18n::tr("The server lets you sign in, but has no SFTP")))?;
        let has = |x: &str| version.extensions.contains_key(x);
        let (mut read, mut write, posix) = (32 << 10, 32 << 10, has("posix-rename@openssh.com"));
        if has("limits@openssh.com")
            && let Ok(l) = s.limits().await
        {
            let l = Limits::from(l);
            (read, write) = (l.read_len.unwrap_or(read).min(PIECE), l.write_len.unwrap_or(write).min(PIECE));
            s.set_limits(l);
        }
        Ok(Link(Arc::new(Session { raw: s, read, write, posix, ssh: ssh_handle })))
    })
}

/// Tries what there is, the surest first. Servers hang up after a few wrong tries, so it doesn't go through everything.
async fn sign_in(h: &mut client::Handle<Door>, site: &Site, a: &Access) -> io::Result<()> {
    let user = if site.user.is_empty() { own_name() } else { site.user.clone() };
    let rsa = |best: Option<Option<HashAlg>>| best.flatten().or(Some(HashAlg::Sha256));
    if let Some(file) = &a.key {
        use russh::keys::Error as K;
        let word = a.word.as_deref().filter(|w| !w.is_empty());
        let key = match russh::keys::load_secret_key(file, None) {
            Err(K::KeyIsEncrypted) => match word {
                None => return Err(Trouble::KeyLocked { wrong: false }.into()),
                Some(w) => russh::keys::load_secret_key(file, Some(w)).map_err(|_| Trouble::KeyLocked { wrong: true })?,
            },
            r => r.map_err(|e| Trouble::KeyFile(e.to_string()))?,
        };
        let hash = rsa(h.best_supported_rsa_hash().await.map_err(ssh)?);
        if h.authenticate_publickey(&user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(ssh)?.success() {
            return Ok(());
        }
        // the password there is the key file's, which is nobody else's business
        return Err(Trouble::SignIn { wrong: true }.into());
    }
    if let Some(word) = a.word.as_ref().filter(|w| !w.is_empty()) {
        // the ways there are first, as ssh does it: a password is given once, by one of them
        let ways = match h.authenticate_none(&user).await.map_err(ssh)? {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure { remaining_methods, .. } => remaining_methods,
        };
        let asks = !ways.contains(&MethodKind::Password) && ways.contains(&MethodKind::KeyboardInteractive);
        let fine = if asks { by_questions(h, &user, word).await? } else { h.authenticate_password(&user, word).await.map_err(ssh)?.success() };
        return if fine { Ok(()) } else { Err(Trouble::SignIn { wrong: true }.into()) };
    }
    let mut tries = 5;
    if by_agent(h, &user, &mut tries).await {
        return Ok(());
    }
    for file in ["id_ed25519", "id_ecdsa", "id_rsa"] {
        let Some(path) = std::env::home_dir().map(|d| d.join(".ssh").join(file)).filter(|p: &PathBuf| p.is_file() && tries > 0) else { continue };
        // one that's locked is for the agent, or to be chosen by hand
        let Ok(key) = russh::keys::load_secret_key(&path, None) else { continue };
        tries -= 1;
        let hash = rsa(h.best_supported_rsa_hash().await.map_err(ssh)?);
        if h.authenticate_publickey(&user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(ssh)?.success() {
            return Ok(());
        }
    }
    Err(Trouble::SignIn { wrong: false }.into())
}

fn own_name() -> String {
    std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default()
}

/// Some servers take the password only as the answer to a question.
async fn by_questions(h: &mut client::Handle<Door>, user: &str, word: &str) -> io::Result<bool> {
    let mut r = h.authenticate_keyboard_interactive_start(user, None).await.map_err(ssh)?;
    let mut given = false;
    for _ in 0..4 {
        match r {
            Asked::Success => return Ok(true),
            Asked::Failure { .. } => return Ok(false),
            Asked::InfoRequest { prompts, .. } => {
                // the password once, and nothing to what else is asked, such as a code
                if prompts.len() > 1 || (given && !prompts.is_empty()) {
                    return Ok(false);
                }
                given |= !prompts.is_empty();
                r = h.authenticate_keyboard_interactive_respond(prompts.iter().map(|_| word.to_string()).collect()).await.map_err(ssh)?;
            }
        }
    }
    Ok(false)
}

/// With the keys the SSH agent has.
async fn by_agent(h: &mut client::Handle<Door>, user: &str, tries: &mut usize) -> bool {
    #[cfg(unix)]
    let agents = [agent::client::AgentClient::connect_env().await.ok().map(|a| a.dynamic())];
    // Windows's own, then PuTTY's
    #[cfg(windows)]
    let agents = [
        agent::client::AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await.ok().map(|a| a.dynamic()),
        agent::client::AgentClient::connect_pageant().await.ok().map(|a| a.dynamic()),
    ];
    for mut a in agents.into_iter().flatten() {
        let Ok(keys) = a.request_identities().await else { continue };
        for k in keys {
            let agent::AgentIdentity::PublicKey { key, .. } = k else { continue };
            if *tries == 0 {
                return false;
            }
            *tries -= 1;
            let hash = if key.algorithm().is_rsa() { h.best_supported_rsa_hash().await.ok().flatten().flatten().or(Some(HashAlg::Sha256)) } else { None };
            if matches!(h.authenticate_publickey_with(user, key, hash, &mut a).await, Ok(AuthResult::Success)) {
                return true;
            }
        }
    }
    false
}

fn found(name: String, a: &FileAttributes) -> Found {
    let what = if a.is_dir() { What::Folder } else if a.is_symlink() { What::Link } else { What::File };
    let len = if what == What::File { a.len() } else { 0 };
    Found { link: a.is_symlink(), len, mtime: a.mtime.map_or(0, |t| from_unix(t as i64)), mode: a.permissions.map(|p| p & 0o7777), owner: a.uid.zip(a.gid).map(|(u, g)| (u.to_string(), g.to_string())), ..Found::new(name, what) }
}

impl Link {
    /// What a link leads to: a file counts as that file, a folder is one to look into.
    async fn follow(&self, at: &str, mut f: Found) -> Found {
        if f.what == What::Link
            && let Ok(t) = self.0.raw.stat(raw(at)).await
        {
            if t.attrs.is_dir() {
                f.into = true;
            } else {
                f = Found { link: true, ..found(f.name, &t.attrs) };
            }
        }
        f
    }
}

/// A link at `at` that leads to `to`.
#[cfg(test)]
pub fn make_link(site: &Site, to: &str, at: &str) -> io::Result<()> {
    let l = join(site, &super::access(site))?;
    // OpenSSH takes them the other way round than it's written, and the library follows the paper
    rt().block_on(l.0.raw.symlink(raw(to), raw(at))).map(|_| ()).map_err(sftp)
}

#[cfg(test)]
pub fn chmod(site: &Site, at: &str, mode: u32) -> io::Result<()> {
    let l = join(site, &super::access(site))?;
    rt().block_on(l.0.raw.setstat(raw(at), FileAttributes { permissions: Some(mode), ..FileAttributes::empty() })).map(|_| ()).map_err(sftp)
}

impl Server for Link {
    fn alive(&mut self) -> bool {
        !self.0.ssh.is_closed()
    }

    fn another(&self) -> Option<Box<dyn Server>> {
        Some(Box::new(self.clone()))
    }

    fn resumes(&self) -> bool {
        true
    }

    fn home(&mut self, hint: &str) -> io::Result<String> {
        if !hint.is_empty() {
            let f = self.stat(hint)?;
            return if f.what == What::Folder || f.into { Ok(hint.to_string()) } else { Err(said(ErrorKind::NotFound, "")) };
        }
        let r = rt().block_on(self.0.raw.realpath(".")).map_err(sftp)?;
        let at = r.files.first().map(|f| f.filename.as_bytes().to_vec()).unwrap_or_default();
        Ok(super::folder(&at).filter(|f| !f.is_empty()).unwrap_or_else(|| "/".into()))
    }

    fn list(&mut self, dir: &str) -> io::Result<Listing> {
        rt().block_on(async {
            let me = &*self;
            let s = &me.0.raw;
            let handle = s.opendir(raw(dir)).await.map_err(sftp)?.handle;
            let (mut all, mut left, mut size) = (Vec::new(), 0, 0);
            let end = loop {
                match s.readdir(handle.clone()).await {
                    Ok(n) if n.files.is_empty() => break Ok(()),
                    Ok(n) => {
                        for f in n.files.iter().filter(|f| !matches!(f.filename.as_bytes(), b"." | b"..")) {
                            size += f.filename.as_bytes().len() + 64;
                            match name(f.filename.as_bytes()) {
                                Some(n) => all.push(found(n, &f.attrs)),
                                None => left += 1,
                            }
                        }
                        if size > MOST_LIST {
                            break Err(io::Error::new(ErrorKind::InvalidData, crate::i18n::tr("The server's answer is too long")));
                        }
                    }
                    Err(Sftp::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
                    Err(e) => break Err(sftp(e)),
                }
            };
            let _ = s.close(handle).await;
            end?;
            let base = dir.trim_end_matches('/');
            let links: Vec<usize> = (0..all.len()).filter(|&i| all[i].link).collect();
            for some in links.chunks(AT_ONCE) {
                let mut asked: FuturesUnordered<_> = some.iter().map(|&i| (i, all[i].clone())).map(|(i, f)| async move {
                    let at = format!("{base}/{}", f.name);
                    (i, me.follow(&at, f).await)
                }).collect();
                while let Some((i, f)) = asked.next().await {
                    all[i] = f;
                }
            }
            Ok(Listing { all, left })
        })
    }

    fn stat(&mut self, at: &str) -> io::Result<Found> {
        rt().block_on(async {
            let a = self.0.raw.lstat(raw(at)).await.map_err(sftp)?;
            Ok(self.follow(at, found(at.rsplit('/').next().unwrap_or_default().into(), &a.attrs)).await)
        })
    }

    fn fetch(&mut self, at: &str, from: u64, _tag: &mut String, sink: Sink) -> io::Result<()> {
        rt().block_on(async {
            let s = &self.0.raw;
            let handle = s.open(raw(at), OpenFlags::READ, FileAttributes::empty()).await.map_err(sftp)?.handle;
            // nothing is what the system's own files say, however much there is
            let len = s.fstat(handle.clone()).await.ok().and_then(|a| a.attrs.size).filter(|l| *l > 0);
            // a piece can come back shorter than asked for: what's missing is asked for next, before the others
            let ask = |at: u64, n: u64| {
                let handle = handle.clone();
                async move { (at, n, s.read(handle, at, n as u32).await) }
            };
            let mut next = from;
            let mut asked = FuturesOrdered::new();
            let end = loop {
                // one past the end, to see that it is
                while asked.len() < AT_ONCE && len.is_none_or(|l| next <= l) {
                    asked.push_back(ask(next, self.0.read));
                    next += self.0.read;
                }
                let Some((at, n, r)) = asked.next().await else { break Ok(()) };
                match r {
                    Ok(d) if d.data.is_empty() => break Ok(()),
                    Ok(d) => {
                        let got = d.data.len() as u64;
                        if got < n {
                            asked.push_front(ask(at + got, n - got));
                        }
                        if let Err(e) = sink(&d.data) {
                            break Err(e);
                        }
                    }
                    Err(Sftp::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
                    Err(e) => break Err(sftp(e)),
                }
            };
            drop(asked);
            let _ = s.close(handle.clone()).await;
            end
        })
    }

    fn store(&mut self, at: &str, from: u64, _len: u64, instead: Option<&str>, source: Source, sent: Sent) -> io::Result<()> {
        rt().block_on(async {
            let s = &self.0.raw;
            // a new one never takes the place of another; one that's gone on with is ours
            let how = if from == 0 { OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE } else { OpenFlags::WRITE };
            // for its owner alone, until `like` gives it what the old one has
            let mode = FileAttributes { permissions: instead.map(|_| 0o600), ..FileAttributes::empty() };
            let handle = match s.open(raw(at), how, mode.clone()).await {
                // cut off before anything of it was confirmed
                Err(Sftp::Status(_)) if from == 0 => s.open(raw(at), OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE, mode).await,
                r => r,
            };
            let handle = handle.map_err(sftp)?.handle;
            let mut asked = FuturesOrdered::new();
            let mut buf = vec![0; self.0.write as usize];
            let (mut next, mut ended) = (from, false);
            let end = loop {
                while asked.len() < AT_ONCE && !ended {
                    let n = match source(&mut buf) {
                        Ok(n) => n,
                        Err(e) => return Err(e),
                    };
                    ended = n == 0;
                    if n > 0 {
                        match s.write_nowait(&handle, next, &buf[..n]) {
                            Ok(w) => asked.push_back(async move { (n, w.await) }),
                            Err(e) => return Err(sftp(e)),
                        }
                        next += n as u64;
                    }
                }
                match asked.next().await {
                    None => break Ok(()),
                    Some((n, Ok(_))) => {
                        if let Err(e) = sent(n) {
                            break Err(e);
                        }
                    }
                    Some((_, Err(e))) => break Err(sftp(e)),
                }
            };
            drop(asked);
            let closed = s.close(handle).await.map_err(sftp);
            end.and(closed.map(|_| ()))
        })
    }

    fn set_time(&mut self, at: &str, mtime: u64) {
        let t = u32::try_from(unix_of(mtime)).ok();
        let _ = rt().block_on(self.0.raw.setstat(raw(at), FileAttributes { atime: t, mtime: t, ..FileAttributes::empty() }));
    }

    fn target(&mut self, at: &str) -> io::Result<String> {
        rt().block_on(async {
            let s = &self.0.raw;
            match s.lstat(raw(at)).await {
                Ok(a) if a.attrs.is_symlink() => {}
                Ok(_) => return Ok(at.to_string()),
                Err(Sftp::Status(e)) if e.status_code == StatusCode::NoSuchFile => return Ok(at.to_string()),
                Err(e) => return Err(sftp(e)),
            }
            let to = s.realpath(raw(at)).await.map_err(sftp)?;
            let to = to.files.first().and_then(|f| super::folder(f.filename.as_bytes())).filter(|t| !t.is_empty() && t != at).ok_or_else(super::not_through_a_link)?;
            // of a link to nowhere some servers give the way as well
            let a = s.lstat(raw(&to)).await.map_err(|_| super::not_through_a_link())?.attrs;
            if a.is_dir() || a.is_symlink() { Err(super::not_through_a_link()) } else { Ok(to) }
        })
    }

    fn like(&mut self, part: &str, to: &str) -> io::Result<()> {
        rt().block_on(async {
            let s = &self.0.raw;
            let old = match s.stat(raw(to)).await {
                Ok(a) => a.attrs,
                Err(Sftp::Status(e)) if e.status_code == StatusCode::NoSuchFile => return Ok(()),
                Err(e) => return Err(sftp(e)),
            };
            let new = s.stat(raw(part)).await.map_err(sftp)?.attrs;
            let Some(mut want) = old.permissions.map(|p| p & 0o7777) else { return Ok(()) };
            let set = |a: FileAttributes| s.setstat(raw(part), a);
            if (old.uid, old.gid) != (new.uid, new.gid) && set(FileAttributes { uid: old.uid, gid: old.gid, ..FileAttributes::empty() }).await.is_err() {
                // only root can give a file away, but often the group can stay
                if old.uid != new.uid {
                    want &= !0o4000;
                }
                if old.gid != new.gid && set(FileAttributes { uid: new.uid, gid: old.gid, ..FileAttributes::empty() }).await.is_err() {
                    // another group gets no more than everybody
                    want = want & !0o2070 | (want >> 3 & want & 7) << 3;
                }
            }
            let _ = set(FileAttributes { permissions: Some(want), ..FileAttributes::empty() }).await;
            let now = found(String::new(), &s.stat(raw(part)).await.map_err(sftp)?.attrs);
            super::fits(now.mode.unwrap_or(want), want)?;
            match (found(String::new(), &old), now) {
                (Found { mode: Some(m), owner: Some(o), .. }, Found { mode: Some(n), owner: Some(p), .. }) => super::no_less((m, &o), (n, &p)),
                _ => Ok(()),
            }
        })
    }

    fn make_dir(&mut self, at: &str) -> io::Result<()> {
        match rt().block_on(self.0.raw.mkdir(raw(at), FileAttributes::empty())) {
            Ok(_) => Ok(()),
            // it only says "Failure" when the name is taken
            Err(e) => Err(if self.stat(at).is_ok() { said(ErrorKind::AlreadyExists, "") } else { sftp(e) }),
        }
    }

    fn remove_file(&mut self, at: &str) -> io::Result<()> {
        rt().block_on(self.0.raw.remove(raw(at))).map(|_| ()).map_err(sftp)
    }

    fn remove_dir(&mut self, at: &str) -> io::Result<()> {
        let l = self.list(at)?;
        if !l.all.is_empty() || l.left > 0 {
            return Err(said(ErrorKind::DirectoryNotEmpty, ""));
        }
        match rt().block_on(self.0.raw.rmdir(raw(at))) {
            Ok(_) => Ok(()),
            Err(e) => Err(if self.list(at).is_ok_and(|l| !l.all.is_empty()) { said(ErrorKind::DirectoryNotEmpty, "") } else { sftp(e) }),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        // most servers refuse a name that's taken, but not all
        match self.stat(to) {
            Ok(_) => return Err(said(ErrorKind::AlreadyExists, "")),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
        rt().block_on(self.0.raw.rename(raw(from), raw(to))).map(|_| ()).map_err(sftp)
    }

    fn put_over(&mut self, from: &str, to: &str) -> io::Result<bool> {
        if !self.0.posix {
            return Ok(false);
        }
        rt().block_on(self.0.raw.posix_rename(raw(from), raw(to))).map(|_| true).map_err(sftp)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_second_address_is_tried_when_the_first_is_silent() {
        rt().block_on(async {
            // one whose queue is full: it answers nobody any more
            let full = tokio::net::TcpSocket::new_v4().unwrap();
            full.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let full = full.listen(0).unwrap();
            let silent = full.local_addr().unwrap();
            let mut waiting = Vec::new();
            while let Ok(Ok(s)) = tokio::time::timeout(Duration::from_millis(100), TcpStream::connect(silent)).await {
                waiting.push(s);
            }
            let works = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let works = works.local_addr().map(|a| (a, works)).unwrap();
            assert_eq!(dial(&[silent, works.0]).await.unwrap().peer_addr().unwrap(), works.0);
        });
    }
}
