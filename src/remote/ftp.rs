//! FTP, with TLS or without. Each file on its way needs a connection of its own.

use std::collections::HashSet;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use suppaftp::list::ListParser;
use suppaftp::types::FileType;
use suppaftp::{Encoding, FtpError, Mode, RustlsConnector, RustlsFtpStream, Status};

use super::{Access, Found, JOIN, Listing, Scheme, Sent, Server, Sink, Site, Source, Trouble, WORD, What, from_unix, hold, lock, lost, name, raw, said, slow, text, tls, unfound, unix_of};

/// The longest list there is; more is no list.
const MOST_LIST: u64 = 128 << 20;

pub struct Link {
    s: RustlsFtpStream,
    used: Instant,
    /// lists that are made for programs, and the same for one thing
    mlsd: bool,
    mfmt: bool,
    /// a file was left in the middle, and what the server says next may be about that
    broken: bool,
    /// it knows how long files are, so a no to that means something
    sizes: bool,
    /// the folder that was listed last, for all the new files that go there one by one
    known: Option<Known>,
}

struct Known {
    dir: String,
    names: HashSet<String>,
    links: HashSet<String>,
    /// how many lines nobody could read
    left: usize,
    at: Instant,
}

/// How long a list is good for beside what the server says about the one name.
const KNOWN: Duration = Duration::from_secs(300);

/// Names as `hold` has them, byte for byte.
#[derive(Debug)]
struct Names;

impl Encoding for Names {
    fn decode(&self, bytes: &[u8]) -> String {
        hold(bytes)
    }

    fn encode(&self, text: &str) -> io::Result<Vec<u8>> {
        // what's at the end of the line is the only line break there is: the library checks that
        Ok(raw(text))
    }
}

fn wrong(e: FtpError) -> io::Error {
    match e {
        FtpError::ConnectionError(e) if e.kind() == ErrorKind::WouldBlock => slow(),
        FtpError::ConnectionError(e) => e,
        FtpError::UnexpectedResponse(r) => {
            let text = String::from_utf8_lossy(&r.body).into_owned();
            let low = text.to_ascii_lowercase();
            let kind = match r.status {
                Status::NotAvailable | Status::CannotOpenDataConnection | Status::TransferAborted => return lost(),
                Status::RequestedActionNotTaken | Status::ExceededStorage => ErrorKind::StorageFull,
                _ if low.contains("denied") || low.contains("not permitted") => ErrorKind::PermissionDenied, // i18n-ignore: what servers say, matched
                // 550 alone can mean anything, and one in the four hundreds is only about right now
                Status::FileUnavailable if low.contains("no such file") || low.contains("no such directory") || low.contains("does not exist") || low.contains("doesn't exist") => ErrorKind::NotFound, // i18n-ignore: what servers say, matched
                _ => ErrorKind::Other,
            };
            said(kind, &text)
        }
        FtpError::SecureError(why) => io::Error::other(why),
        // what a connection that's out of step says
        _ => lost(),
    }
}

/// Is it that the server said no, rather than that it's gone, or can't right now?
fn refused(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if r.status.code() >= 500)
}

/// Is it about the sign-in? "Too many" of those is no reason to wait and try again.
fn about_sign_in(e: &FtpError) -> bool {
    let FtpError::UnexpectedResponse(r) = e else { return false };
    let low = String::from_utf8_lossy(&r.body).to_ascii_lowercase();
    ["login", "password", "attempt"].iter().any(|w| low.contains(w)) // i18n-ignore: what servers say, matched
}

/// Is it that there are too many already? Some servers have the number for that, others the one for a wrong password.
fn full(e: &FtpError) -> bool {
    let FtpError::UnexpectedResponse(r) = e else { return false };
    let low = String::from_utf8_lossy(&r.body).to_ascii_lowercase();
    !about_sign_in(e) && (r.status == Status::NotAvailable || ["too many", "maximum number", "max clients", "connection limit", "limit reached", "connections from"].iter().any(|w| low.contains(w))) // i18n-ignore: what servers say, matched
}

fn wrong_or_full(e: FtpError) -> io::Error {
    if full(&e) { super::busy() } else { wrong(e) }
}

/// Is it an answer at all?
fn answered(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(_))
}

fn dial(at: impl ToSocketAddrs) -> io::Result<TcpStream> {
    let mut why = unfound();
    for a in at.to_socket_addrs().map_err(|_| unfound())? {
        match TcpStream::connect_timeout(&a, JOIN) {
            Ok(s) => {
                s.set_read_timeout(Some(WORD))?;
                s.set_write_timeout(Some(WORD))?;
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// The connection as far as the sign-in. None when TLS as it's asked for isn't what the server speaks.
fn open(site: &Site, a: &Access, one_session: bool) -> io::Result<Option<(RustlsFtpStream, bool, Arc<tls::Shown>)>> {
    let socket = dial((site.host.as_str(), site.port))?;
    let v6 = socket.peer_addr()?.is_ipv6();
    let (config, found) = tls::config(a.pin.clone(), one_session)?;
    let connector = RustlsConnector::from(Arc::new(config));
    let s = match site.scheme {
        Scheme::FtpImplicit => RustlsFtpStream::connect_secure_implicit_with_stream(socket, connector, &site.host),
        Scheme::FtpExplicit => RustlsFtpStream::connect_with_stream(socket).map_err(wrong_or_full)?.into_secure(connector, &site.host),
        _ => RustlsFtpStream::connect_with_stream(socket),
    };
    match s {
        Ok(s) => Ok(Some((s, v6, found))),
        Err(e) => match lock(&found.wrong).take() {
            Some(t) => Err(t.into()),
            // never on without it: the password would be there for everyone on the way to read
            None if full(&e) => Err(super::busy()),
            None if refused(&e) && site.scheme == Scheme::FtpExplicit => Err(Trouble::NoTls.into()),
            // a server that hangs up there is cut off like any other, but the other version is worth a try
            None if one_session && site.scheme != Scheme::FtpPlain && !answered(&e) => Ok(None),
            None => Err(wrong(e)),
        },
    }
}

pub fn join(site: &Site, a: &Access) -> io::Result<Link> {
    let opened = match open(site, a, true)? {
        Some(s) => Some(s),
        None => open(site, a, false)?,
    };
    let (mut s, v6, shown) = opened.ok_or_else(lost)?;
    s.set_encoding(Names);
    s = s.passive_stream_builder(|a| dial(a).map_err(FtpError::ConnectionError));
    let (user, word) = if site.user.is_empty() { ("anonymous", a.word.as_deref().unwrap_or("anonymous@")) } else { (site.user.as_str(), a.word.as_deref().unwrap_or_default()) };
    if user.contains(['\r', '\n']) || word.contains(['\r', '\n']) {
        return Err(Trouble::SignIn { wrong: true }.into());
    }
    match s.login(user, word) {
        Ok(()) => {}
        Err(e) if full(&e) => return Err(super::busy()),
        Err(e) if refused(&e) || about_sign_in(&e) || matches!(&e, FtpError::UnexpectedResponse(r) if r.status == Status::InvalidCredentials) => return Err(Trouble::SignIn { wrong: a.word.as_ref().is_some_and(|w| !w.is_empty()) }.into()),
        Err(e) => return Err(wrong(e)),
    }
    if site.scheme == Scheme::FtpImplicit {
        // that the files are encrypted too has to be said here as well, and a no to that ends it
        s.custom_command("PBSZ 0", &[Status::CommandOk]).map_err(wrong)?;
        s.custom_command("PROT P", &[Status::CommandOk]).map_err(wrong)?; // i18n-ignore: a command
    }
    let has = s.feat().unwrap_or_default();
    let has = |f: &str| has.keys().any(|k| k.eq_ignore_ascii_case(f));
    if has("UTF8") {
        let _ = s.opts("UTF8", Some("ON"));
    }
    s.transfer_type(FileType::Binary).map_err(wrong)?;
    // the data comes from the server itself, whatever address it names: behind a router it names the wrong one
    s.set_passive_nat_workaround(true);
    s.set_mode(if v6 || has("EPSV") { Mode::ExtendedPassive } else { Mode::Passive });
    shown.settle(site);
    Ok(Link { s, used: Instant::now(), mlsd: has("MLST") || has("MLSD"), mfmt: has("MFMT"), broken: false, sizes: has("SIZE"), known: None })
}

/// `20261227093000` or with a fraction behind it, in UTC.
fn time(s: &str) -> u64 {
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<u64>().ok());
    let at = || Some(crate::util::filetime_from_ymd(n(0, 4)? as i64, n(4, 6)? as i64, n(6, 8)? as i64)? + (n(8, 10)? * 3600 + n(10, 12)? * 60 + n(12, 14)?) * 10_000_000);
    at().unwrap_or(0)
}

/// A line of MLSD or MLST: `type=file;size=12;modify=20261227093000; a name`. None for the folder itself.
fn facts(line: &str) -> Option<Found> {
    let (facts, called) = line.trim_start().split_once(' ')?;
    let mut f = Found::new(called, What::File);
    let mut typed = false;
    for (k, v) in facts.split(';').filter_map(|x| x.split_once('=')) {
        match k.to_ascii_lowercase().as_str() {
            "type" => {
                typed = true;
                match v.to_ascii_lowercase().as_str() {
                    "file" => {}
                    "dir" => f.what = What::Folder,
                    v if v.contains("link") => (f.what, f.link) = (What::Link, true),
                    _ => return None,
                }
            }
            "unix.owner" => f.owner.get_or_insert_default().0 = v.into(),
            "unix.group" => f.owner.get_or_insert_default().1 = v.into(),
            "unix.mode" => f.mode = u32::from_str_radix(v, 8).ok().map(|m| m & 0o7777),
            "size" => f.len = v.parse().unwrap_or(0),
            "modify" => f.mtime = time(v),
            _ => {}
        }
    }
    typed.then_some(f)
}

/// The answer to MLST: the facts are in a line of their own, between two with the number.
fn told(body: &[u8]) -> Option<Found> {
    body.split(|b| *b == b'\n').find(|l| l.first() == Some(&b' ')).and_then(|l| facts(&text(l.strip_suffix(b"\r").unwrap_or(l))))
}

/// `rwxr-x---` at the front of a line of LIST.
fn mode(line: &str) -> Option<u32> {
    let bits = line.as_bytes().get(1..10)?;
    let mut mode = 0;
    for (i, b) in bits.iter().enumerate() {
        let on = match (i % 3, b) {
            (_, b'-') | (2, b'S' | b'T') => false,
            (0, b'r') | (1, b'w') | (2, b'x' | b's' | b't') => true,
            _ => return None,
        };
        mode |= (on as u32) << (8 - i);
        if matches!(b, b's' | b'S' | b't' | b'T') {
            mode |= 0o4000 >> (i / 3);
        }
    }
    Some(mode)
}

/// The two words after the permissions and the number of links, where the length comes next.
fn owner(line: &str) -> Option<(String, String)> {
    let w: Vec<&str> = line.split_whitespace().take(5).collect();
    let [_, _, owner, group, size] = w[..] else { return None };
    (line.starts_with(['-', 'd', 'l']) && size.bytes().all(|b| b.is_ascii_digit())).then(|| (owner.into(), group.into()))
}

/// What a listing has besides what's in the folder: the folder itself, the one above, and how much it all is.
fn is_about_it(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    ["type=cdir", "type=pdir"].iter().any(|t| low.trim_start().split(' ').next().is_some_and(|f| f.split(';').any(|x| x == *t))) || low.starts_with("total ") // i18n-ignore: what servers say, matched
}

/// A line of LIST, which is made for people and different everywhere.
fn listed(line: &str) -> Option<Found> {
    let l = ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line)).ok()?;
    let mtime = l.modified().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| from_unix(d.as_secs() as i64));
    let what = if l.is_directory() { What::Folder } else if l.is_symlink() { What::Link } else { What::File };
    // one space goes before a name, and any more are part of it
    let front = line.strip_suffix(l.name()).filter(|_| line.starts_with(['-', 'd']) && !l.is_symlink());
    let more = front.map_or(0, |f| f.len() - f.trim_end_matches(' ').len()).saturating_sub(1);
    let len = if what == What::File { l.size() as u64 } else { 0 };
    Some(Found { link: l.is_symlink(), len, mtime, mode: mode(line), owner: owner(line), ..Found::new(format!("{:more$}{}", "", l.name()), what) })
}

impl Link {
    fn lines(&mut self, command: &str) -> Result<Vec<String>, FtpError> {
        let (_, stream) = self.s.custom_data_command(command, &[Status::AboutToSend, Status::AlreadyOpen])?;
        let mut all = Vec::new();
        let mut stream = stream.take(MOST_LIST);
        let read = stream.read_to_end(&mut all);
        stream.into_inner().finish()?;
        if all.len() as u64 >= MOST_LIST {
            return Err(FtpError::ConnectionError(io::Error::new(ErrorKind::InvalidData, crate::i18n::tr("The server's answer is too long"))));
        }
        match read {
            // many servers close without saying goodbye in TLS; that all of it came is what they said just now
            Err(e) if e.kind() != ErrorKind::UnexpectedEof => return Err(FtpError::ConnectionError(e)),
            _ => {}
        }
        Ok(all.split(|b| *b == b'\n').map(|l| text(l.strip_suffix(b"\r").unwrap_or(l))).filter(|l| !l.is_empty()).collect())
    }

    fn is_dir(&mut self, at: &str) -> io::Result<bool> {
        match self.s.cwd(at) {
            Ok(()) => Ok(true),
            Err(e) if refused(&e) => Ok(false),
            Err(e) => Err(wrong(e)),
        }
    }

    /// What the server lists in `dir`, links as links. Also whether names that start with a dot would be there.
    fn look_in(&mut self, dir: &str) -> io::Result<(Listing, bool)> {
        self.used = Instant::now();
        match self.s.cwd(dir) {
            Ok(()) => {}
            Err(e) if refused(&e) => {
                let e = wrong(e);
                if e.kind() == ErrorKind::NotFound || dir == "/" {
                    return Err(e);
                }
                // many only say that it didn't work: the folder it's in knows more
                let f = self.in_parent(dir)?;
                return Err(if f.what == What::File { said(ErrorKind::NotADirectory, "") } else { said(ErrorKind::PermissionDenied, "") });
            }
            Err(e) => return Err(wrong(e)),
        }
        let read = if self.mlsd { facts } else { listed };
        let lines = if self.mlsd {
            self.lines("MLSD").map_err(wrong)?
        } else {
            // with -a names that start with a dot are there too, where the server knows that
            match self.lines("LIST -a") {
                Err(e) if answered(&e) => self.lines("LIST").map_err(wrong)?,
                // it may have looked for something called -a
                Ok(l) if l.is_empty() => self.lines("LIST").map_err(wrong)?,
                r => r.map_err(wrong)?,
            }
        };
        let mut out = Listing::default();
        let mut dots = self.mlsd;
        for l in lines.iter().filter(|l| !is_about_it(l)) {
            match read(l) {
                Some(f) if matches!(f.name.as_str(), "." | "..") => dots = true,
                Some(f) => match name(&raw(&f.name)) {
                    Some(n) => {
                        dots |= n.starts_with('.');
                        out.all.push(Found { name: n, ..f });
                    }
                    None => out.left += 1,
                },
                None => out.left += 1,
            }
        }
        self.known = Some(Known { dir: dir.to_string(), names: out.all.iter().map(|f| f.name.clone()).collect(), links: out.all.iter().filter(|f| f.link).map(|f| f.name.clone()).collect(), left: out.left, at: Instant::now() });
        Ok((out, dots))
    }

    /// What can be told about a name without the list, and without anything a server could take for a change: a file has a
    /// length, and a folder can be gone into. The other is whether it was a clear no to both.
    fn alike(&mut self, at: &str) -> io::Result<(Option<What>, bool)> {
        let no = match self.s.size(at) {
            Ok(_) => return Ok((Some(What::File), false)),
            Err(FtpError::UnexpectedResponse(r)) => r.status == Status::FileUnavailable && wrong(FtpError::UnexpectedResponse(r)).kind() != ErrorKind::PermissionDenied,
            Err(e) => return Err(wrong(e)),
        };
        Ok(if self.is_dir(at)? { (Some(What::Folder), false) } else { (None, no && self.sizes) })
    }

    /// Whether the list doesn't have it either, for a name the server said no to just now: the list is only to be sure that
    /// this is true, so the whole folder isn't listed for each name. Those with a dot at the start aren't in every list, and
    /// then the server's word has to do.
    fn unlisted(&mut self, at: &str) -> io::Result<bool> {
        let (dir, called) = at.rsplit_once('/').unwrap_or(("", at));
        let dir = if dir.is_empty() { "/" } else { dir };
        if self.known.as_ref().is_none_or(|k| k.dir != dir || k.at.elapsed() > KNOWN) {
            self.look_in(dir)?;
        }
        Ok(self.known.as_ref().is_some_and(|k| k.left == 0 && !k.names.contains(called)))
    }

    /// How the folder `at` is in lists it: the only way to tell a link from what it leads to, and "it isn't there" from
    /// "it didn't work" with a server that says the same for both.
    fn in_parent(&mut self, at: &str) -> io::Result<Found> {
        let (dir, called) = at.rsplit_once('/').unwrap_or(("", at));
        if called.is_empty() {
            return Ok(Found::new("", What::Folder));
        }
        let (l, dots) = self.look_in(if dir.is_empty() { "/" } else { dir })?;
        match l.all.into_iter().find(|f| f.name == called) {
            Some(f) => Ok(f),
            None if l.left > 0 || (called.starts_with('.') && !dots) => Err(io::Error::other(crate::i18n::tr("The server doesn't say whether there's something of this name already"))),
            None => Err(said(ErrorKind::NotFound, "")),
        }
    }

    /// The same without the list, where the server tells about one thing alone.
    fn exactly(&mut self, at: &str) -> io::Result<Found> {
        match self.alone(at)? {
            Some(f) => Ok(f),
            None => self.in_parent(at),
        }
    }

    /// What the server says about one thing alone; None when it doesn't, or not clearly.
    fn alone(&mut self, at: &str) -> io::Result<Option<Found>> {
        if !self.mlsd {
            return Ok(None);
        }
        // not by the library's own: with names as they're held here it sees no line's end in the answer
        match self.s.custom_command(format!("MLST {at}"), &[Status::RequestedFileActionOk]) {
            // of a link it tells what that leads to: a folder can be one, which only the list says
            Ok(r) => Ok(told(&r.body).filter(|f| f.what == What::File)),
            Err(e) => {
                let vague = refused(&e);
                let e = wrong(e);
                if vague && !matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::NotFound) { Ok(None) } else { Err(e) }
            }
        }
    }

    fn exactly_or_absent(&mut self, at: &str) -> io::Result<Option<Found>> {
        match self.alone(at) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Ok(None) => {}
            r => return r,
        }
        let (what, no) = self.alike(at)?;
        if no && self.unlisted(at)? {
            return Ok(None);
        }
        match self.in_parent(at) {
            Ok(f) => Ok(Some(f)),
            // not in the list, which can leave some out, but the server says that it's there
            Err(e) if super::is_cut(&e) => Err(e),
            Err(e) => match what {
                Some(what) => Ok(Some(Found::new("", what))),
                None if e.kind() == ErrorKind::NotFound => Ok(None),
                None => Err(e),
            },
        }
    }

    /// Whether a link leads to a folder is only seen by going there.
    fn follow(&mut self, at: &str, mut f: Found) -> io::Result<Found> {
        if f.what == What::Link {
            f.into = self.is_dir(at)?;
            if !f.into
                && let Ok(n) = self.s.size(at)
            {
                (f.what, f.len) = (What::File, n as u64);
            }
        }
        Ok(f)
    }

    fn write(&mut self, at: &str, source: Source, sent: Sent) -> io::Result<()> {
        let mut stream = self.s.put_with_stream(at).map_err(wrong)?;
        let mut buf = vec![0; 256 << 10];
        let wrote = loop {
            match source(&mut buf) {
                Ok(0) => break stream.flush(),
                Ok(n) => {
                    if let Err(e) = stream.write_all(&buf[..n]).and_then(|()| sent(n)) {
                        break Err(if e.kind() == ErrorKind::WouldBlock { slow() } else { e });
                    }
                }
                Err(e) => break Err(e),
            }
        };
        let finished = stream.finish().map_err(wrong);
        self.used = Instant::now();
        self.broken |= wrote.is_err();
        wrote.and(finished)
    }

    /// The folder `store` writes in for `at`, from a try that was cut off.
    fn clear_room(&mut self, at: &str) {
        let _ = self.s.cwd("/");
        let _ = self.s.rm(format!("{at}.d/new"));
        let _ = self.s.rmdir(format!("{at}.d"));
    }

    fn chmod(&mut self, at: &str, mode: u32) -> io::Result<bool> {
        match self.s.site(format!("CHMOD {mode:03o} {at}")) { // i18n-ignore: a command
            Ok(_) => Ok(true),
            Err(e) if answered(&e) => Ok(false),
            Err(e) => Err(wrong(e)),
        }
    }
}

impl Server for Link {
    fn alive(&mut self) -> bool {
        // after a while without a word it may have hung up
        let fine = !self.broken && (self.used.elapsed() < Duration::from_secs(10) || self.s.noop().is_ok());
        self.used = Instant::now();
        fine
    }

    fn home(&mut self, hint: &str) -> io::Result<String> {
        if !hint.is_empty() {
            return if self.is_dir(hint)? { Ok(hint.into()) } else { Err(said(ErrorKind::NotFound, "")) };
        }
        let at = self.s.pwd().map_err(wrong)?;
        Ok(super::folder(&raw(&at)).filter(|f| !f.is_empty()).unwrap_or_else(|| "/".into()))
    }

    fn list(&mut self, dir: &str) -> io::Result<Listing> {
        let (mut l, _) = self.look_in(dir)?;
        let base = dir.trim_end_matches('/');
        // one by one, so a folder full of them isn't gone through to its end: the rest stay links
        for f in l.all.iter_mut().filter(|f| f.what == What::Link).take(100) {
            *f = self.follow(&format!("{base}/{}", f.name), f.clone())?;
        }
        Ok(l)
    }

    fn stat(&mut self, at: &str) -> io::Result<Found> {
        self.used = Instant::now();
        let called = at.rsplit('/').next().unwrap_or_default().to_string();
        if !self.mlsd {
            // only a file has a size
            match self.s.size(at) {
                Ok(n) => {
                    let mtime = self.s.mdtm(at).ok().map_or(0, |t| time(&t.strftime("%Y%m%d%H%M%S").to_string()));
                    return Ok(Found { len: n as u64, mtime, ..Found::new(called, What::File) });
                }
                Err(e) if refused(&e) => {
                    let e = wrong(e);
                    if e.kind() == ErrorKind::NotFound {
                        return Err(e);
                    }
                }
                Err(e) => return Err(wrong(e)),
            }
        }
        let f = match self.exactly_or_absent(at)? {
            Some(f) => f,
            None => return Err(said(ErrorKind::NotFound, "")),
        };
        Ok(Found { name: called, ..self.follow(at, f)? })
    }

    /// One that takes the place of a link would leave what that leads to as it was, and LIST and MLST don't say for sure
    /// where that is.
    fn target(&mut self, at: &str) -> io::Result<String> {
        let (dir, called) = at.rsplit_once('/').unwrap_or(("", at));
        let dir = if dir.is_empty() { "/" } else { dir };
        if self.known.as_ref().is_none_or(|k| k.dir != dir || k.at.elapsed() > KNOWN || !k.names.contains(called)) {
            self.look_in(dir)?;
        }
        if self.known.as_ref().is_some_and(|k| k.links.contains(called)) { Err(super::not_through_a_link()) } else { Ok(at.to_string()) }
    }

    fn like(&mut self, part: &str, to: &str) -> io::Result<()> {
        let Some(old) = self.exactly_or_absent(to)? else { return Ok(()) };
        // a server that doesn't say what the old one has can't be asked to do the same
        let Some(want) = old.mode.map(|m| m & 0o777) else { return Ok(()) };
        // one that isn't listed, as its name starts with a dot, can't be looked at
        let has = |me: &mut Self| match me.exactly(part) {
            Err(e) if super::is_cut(&e) => Err(e),
            f => Ok(f.ok().and_then(|f| Some((f.mode? & 0o777, f.owner)))),
        };
        let is = |f: &Option<(u32, _)>| f.as_ref().is_none_or(|f| f.0 == want);
        let mut new = has(self)?;
        if !is(&new) && self.chmod(part, want)? {
            new = has(self)?;
        }
        let Some((mode, whose)) = new else { return Ok(()) };
        super::fits(mode, want)?;
        match (old.owner, whose) {
            (Some(o), Some(n)) => super::no_less((want, &o), (mode, &n)),
            _ => Ok(()),
        }
    }

    fn fetch(&mut self, at: &str, from: u64, _tag: &mut String, sink: Sink) -> io::Result<()> {
        self.used = Instant::now();
        self.s.resume_transfer(from as usize).map_err(wrong)?;
        let mut stream = self.s.retr_as_stream(at).map_err(wrong)?;
        let mut buf = vec![0; 256 << 10];
        let read = loop {
            match stream.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if let Err(e) = sink(&buf[..n]) {
                        self.broken = true;
                        break Err(e);
                    }
                }
                // no goodbye in TLS: whoever asked compares the length
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break Ok(()),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break Err(slow()),
                Err(e) => break Err(e),
            }
        };
        let finished = stream.finish().map_err(wrong);
        self.used = Instant::now();
        read.and(finished)
    }

    fn store(&mut self, at: &str, _from: u64, _len: u64, instead: Option<&str>, source: Source, sent: Sent) -> io::Result<()> {
        self.used = Instant::now();
        let Some(to) = instead else { return self.write(at, source, sent) };
        // what nobody else may read is written in a folder only its owner can enter: a server gives a new file the usual
        // permissions, and doesn't always let one be written that's there already
        let room = format!("{at}.d");
        let inside = format!("{room}/new");
        self.clear_room(at);
        let hidden = match self.s.mkdir(&room) {
            Ok(()) => self.chmod(&room, 0o700)?,
            // some let nobody make any
            Err(e) if refused(&e) => false,
            Err(e) => return Err(wrong(e)),
        };
        if !hidden {
            self.clear_room(at);
            // an empty one shows what a new file gets
            self.write(at, &mut |_| Ok(0), &mut |_| Ok(()))?;
            let mode = |me: &mut Self, at: &str| me.exactly(at).ok().and_then(|f| f.mode);
            let loose = match (mode(self, at), mode(self, to)) {
                // what a program needs to run is given back at the end
                (Some(usual), Some(want)) => super::fits(usual | want & 0o111, want).err(),
                _ => None,
            };
            if loose.is_some() && !self.chmod(at, 0o600)? {
                return Err(loose.unwrap_or_else(lost));
            }
            return match self.write(at, source, sent) {
                // nobody may write over what's there: anew then, unless more people could read that
                Err(e) if e.kind() == ErrorKind::PermissionDenied && loose.is_none() => {
                    self.s.rm(at).map_err(wrong)?;
                    self.write(at, source, sent)
                }
                r => r,
            };
        }
        let r = self.write(&inside, source, sent).and_then(|()| {
            self.chmod(&inside, 0o600)?;
            self.s.rename(inside.as_str(), at).map_err(wrong)
        });
        if !r.as_ref().is_err_and(super::is_cut) {
            self.clear_room(at);
        }
        r
    }

    fn set_time(&mut self, at: &str, mtime: u64) {
        if self.mfmt
            && let Some(t) = at_text(unix_of(mtime))
        {
            let _ = self.s.custom_command(format!("MFMT {t} {at}"), &[Status::File]);
        }
    }

    fn make_dir(&mut self, at: &str) -> io::Result<()> {
        match self.s.mkdir(at) {
            Ok(()) => Ok(()),
            Err(e) if refused(&e) => Err(if self.stat(at).is_ok() { said(ErrorKind::AlreadyExists, "") } else { wrong(e) }),
            Err(e) => Err(wrong(e)),
        }
    }

    fn remove_file(&mut self, at: &str) -> io::Result<()> {
        if at.contains("/.daleris-") {
            self.clear_room(at);
        }
        self.s.rm(at).map_err(wrong)
    }

    fn remove_dir(&mut self, at: &str) -> io::Result<()> {
        let (l, _) = self.look_in(at)?;
        if !l.all.is_empty() || l.left > 0 {
            return Err(said(ErrorKind::DirectoryNotEmpty, ""));
        }
        // some don't let go of the folder one is in
        let _ = self.s.cwd("/");
        self.s.rmdir(at).map_err(wrong)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        // most servers would put it over what's there
        match self.stat(to) {
            Ok(_) => return Err(said(ErrorKind::AlreadyExists, "")),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
        self.s.rename(from, to).map_err(wrong)
    }

    fn put_over(&mut self, from: &str, to: &str) -> io::Result<bool> {
        match self.s.rename(from, to) {
            Ok(()) => Ok(true),
            Err(e) if refused(&e) => Ok(false),
            Err(e) => Err(wrong(e)),
        }
    }
}

/// The time as FTP writes it.
fn at_text(unix: u64) -> Option<String> {
    let t = suppaftp_time(unix)?;
    Some(format!("{:04}{:02}{:02}{:02}{:02}{:02}", t.0, t.1, t.2, unix / 3600 % 24, unix / 60 % 60, unix % 60))
}

/// Year, month and day of a time in UTC (Howard Hinnant's civil from days).
fn suppaftp_time(unix: u64) -> Option<(i64, i64, i64)> {
    let z = i64::try_from(unix / 86_400).ok()? + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    Some((yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_many_passwords_are_not_too_many_connections() {
        let says = |status, text: &str| full(&FtpError::UnexpectedResponse(suppaftp::types::Response::new(status, text.as_bytes().to_vec())));
        for x in ["421 Too many connections from this address", "421 There are too many connected users, please try later."] {
            assert!(says(Status::NotAvailable, x), "{x}");
        }
        assert!(says(Status::NotLoggedIn, "530 Sorry, the maximum number of clients (5) are already connected."));
        assert!(!says(Status::NotLoggedIn, "530 Too many failed login attempts"));
        assert!(!says(Status::NotAvailable, "421 Too many wrong passwords, goodbye"));
        assert!(!says(Status::NotLoggedIn, "530 no"));
    }

    /// On Windows a `:` means something in a path, but not in the time a line has.
    #[test]
    fn only_the_name_of_a_line_is_held() {
        let line = "-rw-r--r--    1 1000     1000            5 Dec 27 16:32 16:32 back\\slash.txt";
        let f = listed(&text(line.as_bytes())).unwrap();
        assert_eq!((f.name.as_str(), f.mtime > 0), ("16:32 back\\slash.txt", true));
        // what isn't text stays what it was, byte for byte
        assert_eq!(raw(&text(b"a:\\b \xfc")), b"a:\\b \xfc");
        assert_eq!(told(b"250-About c:x\r\n type=file;size=4;UNIX.owner=c:x; /a:b\\c\r\n250 End").unwrap().name, "/a:b\\c");
    }

    #[test]
    fn reads_what_servers_list() {
        let f = facts("type=file;size=12;modify=20261227093001.5;UNIX.mode=0644; a; b = c.txt").unwrap();
        assert_eq!((f.name.as_str(), f.what, f.len, unix_of(f.mtime)), ("a; b = c.txt", What::File, 12, 1_798_363_801));
        assert_eq!(at_text(1_798_363_801).unwrap(), "20261227093001");
        assert!(facts("type=cdir;modify=20261227093001; .").is_none());
        assert_eq!(facts("type=OS.unix=slink:/x; y").unwrap().what, What::Link);
        let f = listed("drwxr-xr-x    2 1000     1000         4096 Dec 27 09:30 Neuer Ordner").unwrap();
        assert_eq!((f.name.as_str(), f.what), ("Neuer Ordner", What::Folder));
        assert_eq!(listed("-rw-r--r--    1 1000     1000            5 Dec 27  2025   two before.txt").unwrap().name, "  two before.txt");
        assert_eq!(listed("10-19-20 03:19PM       <DIR>          pub").unwrap().what, What::Folder);
        assert!(listed("total 12").is_none() && is_about_it("total 12") && is_about_it("modify=1;type=cdir; .") && !is_about_it("type=file; type=cdir;"));
        assert_eq!((mode("-rw-r----- 1 me"), mode("drwxr-sr-t 1"), mode("-rwS--x--T 1"), mode("10-19-20 03")), (Some(0o640), Some(0o3755), Some(0o5610), None));
        assert_eq!(facts("type=file;UNIX.mode=0640; x").unwrap().mode, Some(0o640));
        assert!(facts("size=3; nobody said what this is").is_none());
        let f = told("250-Start of list for /x\r\n modify=20261227093001;size=4;type=file;UNIX.mode=0644;UNIX.owner=33;UNIX.group=1000; /x y\r\n250 End of list".as_bytes()).unwrap();
        assert_eq!((f.name.as_str(), f.what, f.len, f.mode, f.owner), ("/x y", What::File, 4, Some(0o644), Some(("33".into(), "1000".into()))));
        assert_eq!(owner("-rw-r--r--    1 33       me            4 Dec 27 09:30 x"), Some(("33".into(), "me".into())));
        assert_eq!(owner("-rw-r--r--    1 me            4 Dec 27 09:30 x"), None, "no group, and the month where the length should be");
    }
}
