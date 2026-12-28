//! WebDAV, over HTTP with TLS or without. The sign-in only ever goes to the server it's for: an answer that sends on to
//! another one isn't followed.

use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use quick_xml::NsReader;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use reqwest::header::{CONTENT_RANGE, ETAG, HeaderMap, IF_MATCH, HeaderValue, LOCATION, RANGE};
use reqwest::{Body, Client, Method, RequestBuilder, Response, StatusCode, Url};

use super::{Access, Found, JOIN, Listing, Scheme, Sent, Server, Sink, Site, Source, Trouble, WORD, What, lock, lost, name, raw, rt, said, tls};
use crate::i18n::tr;

/// The longest answer about a folder; more is no folder.
const MOST_LIST: usize = 128 << 20;
/// What stands for itself in the path of an address.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'/');
const ASK: &str = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><resourcetype/><getcontentlength/><getlastmodified/><getetag/></prop></propfind>"#; // i18n-ignore: what the server is asked

/// How long a server may take over something that's all with it: putting a big file together, or moving one.
const LATE: Duration = Duration::from_secs(300);

/// What's known about the sign-in. WebDAV sends it along with every question, and what doesn't need one is answered
/// whatever it is.
const UNKNOWN: u8 = 0;
const FINE: u8 = 1;
/// it was asked for a few times, and never needed
const NEEDLESS: u8 = 2;
const REFUSED: u8 = 3;

#[derive(Default)]
struct Proof {
    state: AtomicU8,
    tries: AtomicUsize,
    /// that it's needed to change something, where everybody may look, has been tried
    wrote: AtomicBool,
    /// one question at a time until it's known, or a wrong password goes there eight times at once
    gate: Mutex<()>,
}

#[derive(Clone)]
pub struct Link {
    proof: Arc<Proof>,
    /// whether it's a Nextcloud or ownCloud, once that was asked
    cloud: Arc<OnceLock<bool>>,
    client: Client,
    base: Url,
    user: String,
    word: Option<String>,
    /// the certificate it showed
    found: Arc<tls::Shown>,
}

pub fn join(site: &Site, a: &Access) -> io::Result<Link> {
    let (config, found) = tls::config(a.pin.clone(), false)?;
    let bad = |e: reqwest::Error| io::Error::other(e.to_string());
    let host = if site.host.contains(':') { format!("[{}]", site.host) } else { site.host.clone() };
    let base = format!("{}://{host}:{}/", if site.scheme == Scheme::Dav { "https" } else { "http" }, site.port);
    let client = Client::builder()
        .tls_backend_preconfigured(config)
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .connect_timeout(JOIN)
        .pool_idle_timeout(Duration::from_secs(60))
        .user_agent("Daleris") // i18n-ignore: the app's name
        .build()
        .map_err(bad)?;
    let mut l = Link { client, base: Url::parse(&base).map_err(|e| io::Error::other(e.to_string()))?, user: site.user.clone(), word: a.word.clone(), found, proof: Arc::default(), cloud: Arc::default() };
    // nothing is connected yet. A server that has nothing at its top, as Nextcloud, says no to this without a look at the
    // sign-in, so that is only proven by a later question
    if let Err(e) = l.ask("/", "0")
        && (super::trouble_in(&e).is_some() || super::is_cut(&e) || matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable))
    {
        return Err(e);
    }
    l.found.settle(site);
    Ok(l)
}

/// What went wrong on the way, before there was an answer.
fn on_the_way(e: &reqwest::Error) -> io::Error {
    if e.is_timeout() {
        return super::slow();
    }
    let mut at: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(x) = at {
        if let Some(i) = x.downcast_ref::<io::Error>().filter(|i| i.raw_os_error().is_some() || matches!(i.kind(), ErrorKind::ConnectionRefused | ErrorKind::UnexpectedEof)) {
            return i.raw_os_error().map_or_else(lost, |n| super::plain(io::Error::from_raw_os_error(n)));
        }
        at = x.source();
    }
    // the address stays out of it: it's shown beside it anyway
    if e.is_connect() { super::unfound() } else { lost() }
}

fn refused(s: StatusCode) -> io::Error {
    if matches!(s.as_u16(), 429 | 503) {
        return super::busy();
    }
    let kind = match s.as_u16() {
        403 | 401 | 423 => ErrorKind::PermissionDenied,
        404 | 410 => ErrorKind::NotFound,
        412 => ErrorKind::AlreadyExists,
        413 => return io::Error::new(ErrorKind::FileTooLarge, tr("The server doesn't take files this large")),
        507 => ErrorKind::StorageFull,
        _ => ErrorKind::Other,
    };
    said(kind, &s.to_string())
}

/// "Sun, 06 Nov 1994 08:49:37 GMT", the one form servers may use.
fn time(s: &str) -> u64 {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]; // i18n-ignore: as the protocol writes them
    let at = || {
        let mut f = s.split_once(", ")?.1.split([' ', ':']);
        let mut n = || f.next();
        let (d, m, y) = (n()?.parse().ok()?, n()?, n()?.parse().ok()?);
        let m = MONTHS.iter().position(|x| x.eq_ignore_ascii_case(m))? as i64 + 1;
        let mut n = || f.next()?.parse::<u64>().ok();
        Some(crate::util::filetime_from_ymd(y, m, d)? + (n()? * 3600 + n()? * 60 + n()?) * 10_000_000)
    };
    at().unwrap_or(0)
}

/// What an answer says about one address: its path as `of` has it, and what's there, if it says what that is. An answer
/// that isn't whole is none: what's missing would look as if it weren't there.
fn read_answer(xml: &[u8]) -> io::Result<Vec<(String, Option<Found>)>> {
    let bad = |e: &str| io::Error::new(ErrorKind::InvalidData, trf!("The server's answer can't be read: {error}", error = e));
    let mut r = NsReader::from_reader(xml);
    r.config_mut().trim_text(true);
    let blank = || (String::new(), Found::new("", What::File));
    let (mut all, mut now, mut text, mut fine) = (Vec::new(), blank(), String::new(), true);
    let mut whole = false;
    // whether it says what kind of thing that is: a folder has no length, and a server that keeps the kind to itself may
    // still tell the length of a file
    let (mut kind, mut part_kind) = (false, false);
    // the properties of a part are only good when it says 200
    let mut part = blank().1;
    loop {
        let (ns, event) = r.read_resolved_event().map_err(|e| bad(&e.to_string()))?;
        let ours = matches!(ns, ResolveResult::Bound(n) if n.as_ref() == b"DAV:");
        match event {
            Event::Eof => break,
            // no server needs one, and it could make a small answer into a huge one
            Event::DocType(_) => return Err(bad("DOCTYPE")),
            Event::Start(e) | Event::Empty(e) if ours => {
                text.clear();
                match e.local_name().as_ref() {
                    b"response" => (now, kind) = (blank(), false),
                    b"propstat" => (part, fine, part_kind) = (blank().1, true, false),
                    b"resourcetype" => part_kind = true,
                    b"collection" => part.what = What::Folder,
                    _ => {}
                }
            }
            Event::Text(t) => text += &t.decode().map_err(|e| bad(&e.to_string()))?,
            Event::CData(t) => text += &String::from_utf8_lossy(&t),
            Event::GeneralRef(e) => {
                let c = match e.resolve_char_ref() {
                    Ok(Some(c)) => Some(c),
                    _ => match String::from_utf8_lossy(&e).as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        // one the server made up
                        _ => None,
                    },
                };
                text.push(c.ok_or_else(|| bad("entity"))?);
            }
            Event::End(e) if ours => {
                match e.local_name().as_ref() {
                    b"href" => {
                        // a path, or the whole address
                        let path = text.split_once("://").and_then(|(_, r)| r.find('/').map(|i| &r[i..])).unwrap_or(&text);
                        now.0 = super::folder(&percent_decode_str(path).collect::<Vec<u8>>()).unwrap_or_else(|| "?".into());
                    }
                    b"getcontentlength" => {
                        if let Ok(n) = text.trim().parse() {
                            (part.len, part_kind) = (n, true);
                        }
                    }
                    b"getlastmodified" => part.mtime = time(text.trim()),
                    b"getetag" => part.tag = text.trim().to_string(),
                    b"status" => fine = text.contains(" 200"),
                    b"propstat" if fine => {
                        kind |= part_kind;
                        if part.what == What::Folder {
                            now.1.what = What::Folder;
                        }
                        now.1.len = now.1.len.max(part.len);
                        now.1.mtime = now.1.mtime.max(part.mtime);
                        if !part.tag.is_empty() {
                            now.1.tag.clone_from(&part.tag);
                        }
                    }
                    b"response" => {
                        let (at, f) = std::mem::replace(&mut now, blank());
                        all.push((at, kind.then_some(f)));
                    }
                    b"multistatus" => whole = true,
                    _ => {}
                }
                text.clear();
            }
            _ => {}
        }
    }
    if whole { Ok(all) } else { Err(bad(tr("it ends too early"))) }
}

/// What's in `dir`, of the addresses an answer names. The folder itself has to be one of them, or nobody knows what the
/// answer is about. A server behind another may call its folders differently: then it's the one that all others are in,
/// with the same name at its end.
fn children(dir: &str, all: Vec<(String, Option<Found>)>) -> io::Result<Listing> {
    let dir = dir.trim_end_matches('/');
    let last = |p: &str| p.rsplit('/').next().unwrap_or_default().to_string();
    let own = if all.iter().any(|(p, _)| p == dir) {
        dir.to_string()
    } else {
        let short = all.iter().map(|(p, _)| p.as_str()).filter(|p| *p != "?").min_by_key(|p| p.len()).unwrap_or_default().to_string();
        let is_it = !dir.is_empty() && last(&short) == last(dir) && !short.starts_with(&format!("{dir}/")) && all.iter().all(|(p, _)| p == "?" || *p == short || p.starts_with(&format!("{short}/")));
        // the top of a server has no name to know it by. Nothing is ever deleted there as a whole
        if !is_it && !(dir.is_empty() && all.iter().any(|(p, f)| *p == short && f.as_ref().is_some_and(|f| f.what == What::Folder))) {
            return Err(io::Error::new(ErrorKind::InvalidData, tr("The server's answer isn't about this folder")));
        }
        short
    };
    let mut out = Listing::default();
    let mut deeper = Vec::new();
    for (p, f) in all {
        if p == own {
            continue;
        }
        let below = p.strip_prefix(own.as_str()).and_then(|r| r.strip_prefix('/')).filter(|r| !r.is_empty());
        match (below.map(|b| b.split_once('/').map_or((b, false), |(b, _)| (b, true))), f) {
            // more than was asked for, which does no harm when the folder it's in is there too
            (Some((b, true)), _) => deeper.push(b.to_string()),
            (Some((b, false)), Some(f)) => match name(&raw(b)) {
                Some(n) => out.all.push(Found { name: n, ..f }),
                None => out.left += 1,
            },
            _ => out.left += 1,
        }
    }
    out.left += deeper.iter().filter(|d| !out.all.iter().any(|f| f.name == **d)).count();
    Ok(out)
}

impl Link {
    fn url(&self, at: &str) -> Url {
        let mut u = self.base.clone();
        // what's encoded already stays as it is
        u.set_path(&percent_encode(&raw(at), PLAIN).to_string());
        u
    }

    fn request(&self, how: &str, at: &str) -> RequestBuilder {
        let r = self.client.request(Method::from_bytes(how.as_bytes()).unwrap_or(Method::GET), self.url(at));
        if self.user.is_empty() && self.word.is_none() { r } else { r.basic_auth(&self.user, self.word.as_ref()) }
    }

    /// The answer, when it isn't a no.
    fn judge(&self, r: Result<Response, reqwest::Error>) -> io::Result<Response> {
        let r = r.map_err(|e| lock(&self.found.wrong).take().map_or_else(|| on_the_way(&e), Into::into))?;
        let s = r.status();
        if s == StatusCode::UNAUTHORIZED {
            self.proof.state.store(REFUSED, Ordering::SeqCst);
            return Err(Trouble::SignIn { wrong: self.word.as_ref().is_some_and(|w| !w.is_empty()) }.into());
        }
        if s.is_redirection() {
            // a folder's address without its slash is the one thing sent on here, and all of them have it
            let to = r.headers().get(LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| self.base.join(l).ok());
            let to = to.and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
            return Err(io::Error::other(trf!("The server sends on to {host}, and Daleris doesn't take the sign-in there", host = to)));
        }
        if s.is_success() { Ok(r) } else { Err(refused(s)) }
    }

    fn has_word(&self) -> bool {
        self.word.as_ref().is_some_and(|w| !w.is_empty())
    }

    /// Held while something is asked, as long as nobody knows whether the sign-in is right. Once it's known to be wrong
    /// nothing is asked any more.
    fn gate(&self) -> io::Result<Option<MutexGuard<'_, ()>>> {
        let state = || self.proof.state.load(Ordering::SeqCst);
        let one = if state() == UNKNOWN && self.has_word() { Some(lock(&self.proof.gate)) } else { None };
        match state() {
            REFUSED => Err(Trouble::SignIn { wrong: self.has_word() }.into()),
            UNKNOWN => Ok(one),
            _ => Ok(None),
        }
    }

    fn go(&self, r: RequestBuilder, wait: Duration) -> io::Result<Response> {
        // it starts its clock when it's made, which only works on the threads that have one
        let r = rt().block_on(async { tokio::time::timeout(wait, r.send()).await }).map_err(|_| super::slow())?;
        self.judge(r)
    }

    fn send(&self, r: RequestBuilder, wait: Duration) -> io::Result<Response> {
        let _one = self.gate()?;
        self.go(r, wait)
    }

    /// For what's done to all of something: an answer with a part for each says that some of it wasn't.
    fn send_all(&self, r: RequestBuilder) -> io::Result<()> {
        let r = self.send(r, LATE)?;
        if r.status() == StatusCode::MULTI_STATUS {
            return Err(io::Error::other(tr("The server did only a part of it")));
        }
        self.prove_by_change();
        Ok(())
    }

    /// Something was changed with the sign-in. Where everybody may look that's the only thing it's for, and that it was
    /// needed shows with a change nobody can mean: of something that isn't there.
    fn prove_by_change(&self) {
        if !self.has_word() || self.proof.state.load(Ordering::SeqCst) == FINE || self.proof.wrote.swap(true, Ordering::SeqCst) {
            return;
        }
        let r = self.client.request(Method::DELETE, self.url(&super::beside("/")));
        let without = rt().block_on(async { tokio::time::timeout(WORD, r.send()).await });
        if matches!(without, Ok(Ok(r)) if matches!(r.status().as_u16(), 401 | 403)) {
            self.proof.state.store(FINE, Ordering::SeqCst);
        }
    }

    /// Whether files at `at` are kept by Nextcloud or ownCloud, by what it says about itself.
    fn is_cloud(&self, at: &str) -> io::Result<bool> {
        let Some(top) = at.find("/remote.php/").map(|i| &at[..i]) else { return Ok(false) };
        if let Some(known) = self.cloud.get() {
            return Ok(*known);
        }
        let mut r = match self.send(self.request("GET", &format!("{top}/status.php")), WORD) {
            Ok(r) => r,
            Err(e) if super::is_cut(&e) || super::is_busy(&e).is_some() || super::trouble_in(&e).is_some() => return Err(e),
            Err(_) => return Ok(*self.cloud.get_or_init(|| false)),
        };
        let mut text = Vec::new();
        while let Some(b) = next(&mut r)? {
            text.extend_from_slice(b.as_ref());
            if text.len() > 64 << 10 {
                break;
            }
        }
        // whatever it's called there: whoever runs it can give it a name of their own
        let text = String::from_utf8_lossy(&text).replace(' ', "");
        Ok(*self.cloud.get_or_init(|| text.contains("\"installed\":true") && text.contains("\"productname\":")))
    }

    /// It answered with the sign-in. That proves something when it doesn't without.
    fn prove(&self, at: &str) {
        let r = self.question(self.client.request(Method::from_bytes(b"PROPFIND").unwrap_or(Method::GET), self.url(at)), "0");
        let without = rt().block_on(async { tokio::time::timeout(WORD, r.send()).await });
        match without {
            Ok(Ok(r)) if matches!(r.status().as_u16(), 401 | 403 | 404) => self.proof.state.store(FINE, Ordering::SeqCst),
            _ if self.proof.tries.fetch_add(1, Ordering::SeqCst) >= 4 => self.proof.state.store(NEEDLESS, Ordering::SeqCst),
            _ => {}
        }
    }

    fn question(&self, r: RequestBuilder, depth: &'static str) -> RequestBuilder {
        r.header("Depth", depth).header("Content-Type", "application/xml; charset=utf-8").body(ASK) // i18n-ignore: headers
    }

    fn ask(&mut self, at: &str, depth: &'static str) -> io::Result<Vec<(String, Option<Found>)>> {
        let one = self.gate()?;
        let mut r = self.go(self.question(self.request("PROPFIND", at), depth), WORD)?;
        if r.status() != StatusCode::MULTI_STATUS {
            return Err(io::Error::new(ErrorKind::Unsupported, tr("There's no WebDAV at this address")));
        }
        if one.is_some() {
            self.prove(at);
        }
        drop(one);
        let mut xml = Vec::new();
        while let Some(b) = next(&mut r)? {
            xml.extend_from_slice(b.as_ref());
            if xml.len() > MOST_LIST {
                return Err(io::Error::new(ErrorKind::InvalidData, tr("The server's answer is too long")));
            }
        }
        read_answer(&xml)
    }

    fn move_to(&self, from: &str, to: &str, over: bool) -> io::Result<()> {
        let to = HeaderValue::from_str(self.url(to).as_str()).map_err(|e| io::Error::other(e.to_string()))?;
        let r = self.request("MOVE", from).header("Destination", to).header("Overwrite", if over { "T" } else { "F" }); // i18n-ignore: headers
        self.send_all(r)
    }
}

impl Link {
    fn put(&mut self, at: &str, len: u64, more: HeaderMap, source: Source, sent: Sent) -> io::Result<()> {
        // a file isn't sent on the word of a sign-in nobody has looked at
        if self.gate()?.is_some() {
            let dir = at.rfind('/').map_or("/", |i| &at[..=i]).to_string();
            if let Err(e) = self.ask(&dir, "0")
                && super::trouble_in(&e).is_some()
            {
                return Err(e);
            }
        }
        let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Vec<u8>>>(8);
        // when the server last took something. It may take any time as long as it does, and so may whoever sends
        let taken = Arc::new(Mutex::new(Instant::now()));
        let t = taken.clone();
        let body = Body::wrap_stream(futures_util::stream::unfold(rx, move |mut rx| {
            let t = t.clone();
            async move {
                let b = rx.recv().await;
                *lock(&t) = Instant::now();
                b.map(|b| (b, rx))
            }
        }));
        let r = self.request("PUT", at).header("Content-Length", len).headers(more).body(body);
        let mut answer = rt().spawn(async { r.send().await });
        let mut buf = vec![0; 256 << 10];
        let read = loop {
            match source(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    use tokio::sync::mpsc::error::SendTimeoutError as E;
                    match rt().block_on(tx.send_timeout(Ok(buf[..n].to_vec()), WORD)) {
                        Ok(()) => {}
                        Err(E::Timeout(_)) => break Err(super::slow()),
                        // the server answers early when it doesn't want it
                        Err(E::Closed(_)) => break Ok(()),
                    }
                    if let Err(e) = sent(n) {
                        break Err(e);
                    }
                }
                Err(e) => break Err(e),
            }
        };
        if let Err(e) = read {
            answer.abort();
            return Err(e);
        }
        drop(tx);
        let r = loop {
            match rt().block_on(async { tokio::time::timeout(Duration::from_secs(1), &mut answer).await }) {
                Ok(r) => break r,
                Err(_) if lock(&taken).elapsed() > LATE => {
                    answer.abort();
                    return Err(super::slow());
                }
                Err(_) => {}
            }
        };
        self.judge(r.map_err(|_| lost())?)?;
        self.prove_by_change();
        Ok(())
    }
}

/// Asks a server something of its own, for the tests: the number and the text of the answer.
#[cfg(test)]
pub fn ask_it(site: &Site, how: &str, at: &str, more: &[(&str, &str)], body: &str) -> (u16, String) {
    let l = join(site, &super::access(site)).unwrap();
    let mut u = l.base.clone();
    let (path, query) = at.split_once('?').map_or((at, None), |(p, q)| (p, Some(q)));
    u.set_path(path);
    u.set_query(query);
    let mut r = l.client.request(Method::from_bytes(how.as_bytes()).unwrap(), u).header("OCS-APIRequest", "true").body(body.to_string());
    if !more.iter().any(|(k, _)| *k == "nobody") {
        r = r.basic_auth(&l.user, l.word.as_ref());
    }
    for (k, v) in more.iter().filter(|(k, _)| *k != "nobody") {
        r = r.header(*k, *v);
    }
    rt().block_on(async {
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    })
}

/// The next piece of an answer.
fn next(r: &mut Response) -> io::Result<Option<impl AsRef<[u8]> + use<>>> {
    rt().block_on(async { tokio::time::timeout(WORD, r.chunk()).await }).map_err(|_| super::slow())?.map_err(|e| on_the_way(&e))
}

/// A version as the server names it, without how sure it is of that.
fn version(h: &HeaderMap) -> String {
    h.get(ETAG).and_then(|t| t.to_str().ok()).map(|t| t.trim().trim_start_matches("W/").to_string()).unwrap_or_default()
}

fn as_dir(at: &str) -> String {
    if at.ends_with('/') { at.into() } else { format!("{at}/") }
}

impl Server for Link {
    fn alive(&mut self) -> bool {
        // each question looks after its own connection
        true
    }

    fn another(&self) -> Option<Box<dyn Server>> {
        Some(Box::new(self.clone()))
    }

    fn proven(&self) -> bool {
        !self.has_word() || self.proof.state.load(Ordering::SeqCst) == FINE
    }

    fn home(&mut self, hint: &str) -> io::Result<String> {
        let first = if hint.is_empty() { "/" } else { hint };
        let why = match self.ask(&as_dir(first), "0") {
            Ok(_) => return Ok(first.into()),
            Err(e) if super::trouble_in(&e).is_some() || super::is_cut(&e) => return Err(e),
            Err(e) => e,
        };
        // where Nextcloud and ownCloud have it
        let user = name(self.user.as_bytes()).unwrap_or_default();
        for at in [format!("/remote.php/dav/files/{user}"), "/remote.php/webdav".to_string()] {
            let at = format!("{}{at}", first.trim_end_matches('/'));
            match self.ask(&as_dir(&at), "0") {
                Ok(_) => return Ok(at),
                Err(e) if super::trouble_in(&e).is_some() || super::is_cut(&e) => return Err(e),
                Err(_) => {}
            }
        }
        Err(why)
    }

    fn list(&mut self, dir: &str) -> io::Result<Listing> {
        let all = self.ask(&as_dir(dir), "1")?;
        if let [(_, Some(f))] = &all[..]
            && f.what == What::File
        {
            return Err(io::Error::new(ErrorKind::NotADirectory, trf!("{name} is a file", name = super::says(dir.rsplit('/').next().unwrap_or_default()))));
        }
        children(dir, all)
    }

    fn stat(&mut self, at: &str) -> io::Result<Found> {
        let mut all = self.ask(at, "0").or_else(|e| {
            // Apache sends a folder's address on to the one with a slash
            if e.kind() == ErrorKind::Other && super::trouble_in(&e).is_none() { self.ask(&as_dir(at), "0") } else { Err(e) }
        })?;
        let i = all.iter().position(|(p, _)| p == at.trim_end_matches('/')).unwrap_or(0);
        let f = if all.is_empty() { None } else { all.swap_remove(i).1 };
        // it answered, so something is there
        let f = f.ok_or_else(|| io::Error::new(ErrorKind::InvalidData, tr("The server doesn't say whether it's a file or a folder")))?;
        Ok(Found { name: at.rsplit('/').next().unwrap_or_default().into(), ..f })
    }

    fn fetch(&mut self, at: &str, from: u64, tag: &mut String, sink: Sink) -> io::Result<()> {
        let mut r = self.request("GET", at);
        if from > 0 {
            r = r.header(RANGE, format!("bytes={from}-"));
        }
        let mut r = self.send(r, WORD)?;
        let now = version(r.headers());
        if from > 0 && !tag.is_empty() && !now.is_empty() && *tag != now {
            return Err(super::changed());
        }
        *tag = now;
        let starts = |h: &HeaderMap| h.get(CONTENT_RANGE)?.to_str().ok()?.strip_prefix("bytes ")?.split('-').next()?.parse::<u64>().ok();
        // a server that can't go on sends all of it again
        let mut skip = match r.status() {
            StatusCode::PARTIAL_CONTENT if starts(r.headers()) == Some(from) => 0,
            StatusCode::PARTIAL_CONTENT => return Err(io::Error::new(ErrorKind::InvalidData, tr("The server sent another part of the file"))),
            _ => from,
        };
        while let Some(b) = next(&mut r)? {
            let b = b.as_ref();
            let jump = skip.min(b.len() as u64);
            skip -= jump;
            if b.len() as u64 > jump {
                sink(&b[jump as usize..])?;
            }
        }
        Ok(())
    }

    fn store(&mut self, at: &str, _from: u64, len: u64, _instead: Option<&str>, source: Source, sent: Sent) -> io::Result<()> {
        self.put(at, len, HeaderMap::new(), source, sent)
    }

    /// Nextcloud and ownCloud write to a file of their own first, and what's shared, said and kept of the old versions
    /// belongs to the file that's there: another one in its place would come without all of that.
    fn put_onto(&mut self, at: &str, (len, mtime): (u64, u64), was: &Found, again: bool, source: Source, sent: Sent) -> io::Result<bool> {
        let Some(tag) = Some(&was.tag).filter(|t| t.starts_with('"')).and_then(|t| HeaderValue::from_str(t).ok()) else { return Ok(false) };
        if !self.is_cloud(at)? {
            return Ok(false);
        }
        let time = super::unix_of(mtime);
        if again {
            let now = self.stat(at)?;
            if !now.same_as(was) {
                // the last go may have made it, only nobody heard
                return if now.len == len && super::unix_of(now.mtime) == time { Ok(true) } else { Err(super::changed_there()) };
            }
        }
        let mut more = HeaderMap::new();
        more.insert(IF_MATCH, tag);
        if mtime > 0 {
            more.insert("X-OC-Mtime", HeaderValue::from(time)); // i18n-ignore: a header
        }
        match self.put(at, len, more, source, sent) {
            // the one thing asked for there was that it's still the same
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(super::changed_there()),
            r => r.map(|()| true),
        }
    }

    fn make_dir(&mut self, at: &str) -> io::Result<()> {
        let r = self.request("MKCOL", &as_dir(at));
        match self.send(r, WORD) {
            Err(e) if e.kind() == ErrorKind::Other && self.stat(at).is_ok() => Err(said(ErrorKind::AlreadyExists, "")),
            r => {
                r?;
                self.prove_by_change();
                Ok(())
            }
        }
    }

    fn remove_file(&mut self, at: &str) -> io::Result<()> {
        // it would take a whole folder without asking
        if self.stat(at)?.what == What::Folder {
            return Err(said(ErrorKind::DirectoryNotEmpty, ""));
        }
        self.send_all(self.request("DELETE", at))
    }

    fn remove_dir(&mut self, at: &str) -> io::Result<()> {
        // it takes everything in there along, also what this list couldn't name
        let l = self.list(at)?;
        if !l.all.is_empty() || l.left > 0 {
            return Err(said(ErrorKind::DirectoryNotEmpty, ""));
        }
        self.send_all(self.request("DELETE", &as_dir(at)))
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        // a folder's address has to end the same way on both sides
        match self.move_to(from, to, false) {
            Err(e) if e.kind() == ErrorKind::Other => self.move_to(&as_dir(from), &as_dir(to), false),
            r => r,
        }
    }

    fn put_over(&mut self, from: &str, to: &str) -> io::Result<bool> {
        self.move_to(from, to, true).map(|()| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:" xmlns:x="urn:x">
<D:response><D:href>/files/me/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/files/me/a%20b%25%23%C3%BC.txt</D:href><D:propstat><D:prop><D:getcontentlength>12</D:getcontentlength><D:getlastmodified>Sun, 27 Dec 2026 09:30:01 GMT</D:getlastmodified><D:getetag>"x"</D:getetag><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat><D:propstat><D:prop><x:collection/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat></D:response>
<D:response><D:href>https://other/files/me/R&amp;D/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/files/me/../../etc/passwd</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/files/me/%2E%2E%2Fx</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/elsewhere/y</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#;

    #[test]
    fn reads_an_answer_and_stays_in_the_folder() {
        let l = children("/files/me", read_answer(ANSWER.as_bytes()).unwrap()).unwrap();
        let seen: Vec<_> = l.all.iter().map(|f| (f.name.as_str(), f.what, f.len)).collect();
        assert_eq!(seen, [("a b%#ü.txt", What::File, 12), ("R&D", What::Folder, 0)]);
        assert_eq!((super::super::unix_of(l.all[0].mtime), l.all[0].tag.as_str()), (1_798_363_801, "\"x\""));
        assert_eq!(l.left, 3, "what leads elsewhere isn't there, but it isn't forgotten either");
        // under another name than it was asked by, which has to end the same
        let one = |h: &str| format!("<D:response><D:href>{h}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
        let n = |dir: &str, parts: &[&str]| {
            let xml = format!("<D:multistatus xmlns:D=\"DAV:\">{}</D:multistatus>", parts.iter().map(|p| one(p)).collect::<String>());
            children(dir, read_answer(xml.as_bytes())?).map(|l| (l.all.into_iter().map(|f| f.name).collect::<Vec<_>>(), l.left))
        };
        assert_eq!(n("/x/me", &["/dav/x/me/", "/dav/x/me/a"]).unwrap(), (vec!["a".to_string()], 0));
        assert_eq!(n("/", &["/dav/", "/dav/a"]).unwrap(), (vec!["a".to_string()], 0));
        // answers that say too little to call the folder empty
        assert!(n("/d", &["/d/aa/", "/d/b/"]).is_err() && n("/d", &["/d/d/"]).is_err() && n("/d", &[]).is_err(), "the folder itself isn't in it");
        assert_eq!(n("/d", &["/d/", "/d/a%2Fb"]).unwrap(), (vec![], 1), "a name that's no name");
        assert_eq!(n("/d", &["/d/", "/d/a/b"]).unwrap().1, 1, "something in a folder that isn't there");
        assert_eq!(n("/d", &["/d/", "/d/a/", "/d/a/b"]).unwrap(), (vec!["a".to_string()], 0));
        for cut in [ANSWER.len() / 2, ANSWER.rfind("</D:multistatus>").unwrap(), 30] {
            assert!(read_answer(&ANSWER.as_bytes()[..cut]).is_err(), "cut off");
        }
        // nobody says what it is
        let odd = "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/d/</D:href></D:response><D:response><D:href>/d/x</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 403 No</D:status></D:propstat></D:response></D:multistatus>";
        assert_eq!(children("/d", read_answer(odd.as_bytes()).unwrap()).unwrap().left, 1);
    }

    #[test]
    fn nothing_is_expanded() {
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a SYSTEM "file:///etc/passwd">]><D:multistatus xmlns:D="DAV:"><D:response><D:href>/&a;</D:href></D:response></D:multistatus>"#;
        assert!(read_answer(bomb.as_bytes()).is_err());
        assert!(read_answer(br#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/&a;</D:href></D:response></D:multistatus>"#).is_err());
        assert!(read_answer(b"<html><body>Sign in").is_ok_and(|a| a.is_empty()) || read_answer(b"<html><body>Sign in").is_err());
    }
}
