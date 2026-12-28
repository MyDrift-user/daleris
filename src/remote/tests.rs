//! What can be tested without a server, against one that's only pretended, and against real ones where a variable names
//! them: `installer/test/servers.sh` starts those.

use super::*;
use std::io::{BufRead, BufReader, Write};

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

#[test]
fn an_address_is_a_path() {
    let (site, at) = of(&p("sftp://me%40dom@host:2222/home/me/a b.txt")).unwrap();
    assert_eq!((site.user.as_str(), site.host.as_str(), site.port, at.as_str()), ("me@dom", "host", 2222, "/home/me/a b.txt"));
    assert_eq!(site.path(&at), p("sftp://me%40dom@host:2222/home/me/a b.txt"));
    // put together from its parts, as the list and the address bar do
    let dir = site.path("/home");
    assert_eq!(of(&dir.join("me")).unwrap().1, "/home/me");
    let again: PathBuf = dir.components().collect();
    assert_eq!(of(&again), of(&dir));
    assert_eq!(parent_of(&dir), Some(site.path("/")));
    assert_eq!(parent_of(&site.path("/")), None);
    assert!(is_remote(&dir) && !is_remote(&p("/home/me")) && !is_remote(&p("sftp")) && !is_remote(&p("sftp://")) && !is_remote(&p("smb://x/y")));
    assert_eq!(of(&p("sftp://host/a/../../b")), None, "nothing leads up");
    assert_eq!(of(&p("davs://[::1]:8443/x")).unwrap().0.address(), "davs://[::1]:8443");
    assert_eq!(crumbs(&dir.join("me")).into_iter().map(|c| c.0).collect::<Vec<_>>(), ["me@dom@host", "home", "me"]);
}

#[test]
fn upper_and_lower_case_are_two_places() {
    let (a, b) = (p("sftp://h/A"), p("sftp://h/a"));
    assert!(!same(&a, &b) && same(&a, &p("sftp://h/A/")));
    assert!(is_under(&p("sftp://h/A/x"), &a) && !is_under(&p("sftp://h/Ab"), &a) && is_under(&a, &p("sftp://h")));
    assert!(!is_under(&p("sftp://other/A/x"), &a));
}

#[test]
fn a_pasted_address_fills_in_the_rest() {
    let t = |s: &str| typed(s).map(|(s, at)| (s.scheme, s.user, s.host, s.port, at)).unwrap();
    assert_eq!(t("sftp://me@Host.example/My%20Files/"), (Scheme::Sftp, "me".into(), "host.example".into(), 22, "/My Files".into()));
    assert_eq!(t("ftp://host").0, Scheme::FtpExplicit, "encrypted unless someone says otherwise");
    assert_eq!(t("https://cloud.example/remote.php/dav/files/me/?x#y"), (Scheme::Dav, String::new(), "cloud.example".into(), 443, "/remote.php/dav/files/me".into()));
    // a password in an address is dropped, not kept somewhere it shows
    assert_eq!(t("sftp://me:secret@host/").1, "me");
    assert!(typed("smb://host/x").is_none() && typed("sftp:///x").is_none() && typed("sftp://a b/").is_none());
    assert_eq!(find("https://example.org/"), None, "a website");
    assert_eq!(find("sftp://nobody-known/a%20b"), Some(p("sftp://nobody-known/a%20b")), "as it stands");
}

#[test]
fn names_that_lead_elsewhere_are_no_names() {
    for bad in [&b""[..], b".", b"..", b"../../x", b"a/b", b"a\0b"] {
        assert_eq!(name(bad), None, "{bad:?}");
    }
    for odd in [&b"C:\\x"[..], b"con", b"a\nsection=x", b"caf\xe9", "\u{F70A}".as_bytes(), "\u{fc} # %.txt".as_bytes()] {
        let n = name(odd).unwrap();
        assert_eq!(raw(&n), odd, "the server gets back what it said");
        assert!(!n.contains(char::is_control));
        // on into a folder and never out of it
        let dir = p("sftp://h/dir");
        assert!(is_under(&dir.join(&n), &dir), "{n}");
        assert_eq!(of(&dir.join(&n)).unwrap().1, format!("/dir/{n}"));
        let here = local_name(&n);
        let made = Path::new("base").join(&here);
        assert!(made.parent() == Some(Path::new("base")) && !here.is_empty() && !here.contains(char::is_control), "{here}");
    }
    if cfg!(windows) {
        assert_eq!((local_name(&name(b"C:\\x").unwrap()), local_name("con")), ("C__x".into(), "_con".into()));
    }
}

#[test]
fn a_place_survives_the_settings() {
    let place = Place { name: "Büro\t1".into(), at: p("sftp://me@h/a b"), key: Some(p("/k")), pin: None, keep: true };
    assert_eq!(Place::read(&place.line()), Some(place.clone()));
    assert!(!place.line().contains('\n'));
    assert_eq!(Place::read("x\ty"), None);
}

// ---------------------------------------------------------------- the store

/// An FTP server that knows one password and nothing else. How often it was tried is counted.
fn pretend(word: &'static str) -> (u16, Arc<AtomicUsize>, Arc<Mutex<&'static str>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tries, word) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(word)));
    let (t, w) = (tries.clone(), word.clone());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (t, w) = (t.clone(), w.clone());
            std::thread::spawn(move || {
                let mut out = s.try_clone().unwrap();
                let mut say = |x: &str| out.write_all(format!("{x}\r\n").as_bytes()).is_ok();
                say("220 hello");
                for line in BufReader::new(s).lines().map_while(Result::ok) {
                    let (c, arg) = line.split_once(' ').unwrap_or((&line, ""));
                    say(match c {
                        "USER" => "331 and the password",
                        "PASS" => {
                            t.fetch_add(1, Ordering::SeqCst);
                            if arg == *lock(&w) { "230 in" } else { "530 no" }
                        }
                        "PWD" => "257 \"/\"",
                        "TYPE" | "NOOP" => "200 fine",
                        _ => "500 what",
                    });
                }
            });
        }
    });
    (port, tries, word)
}

fn at(user: &str, port: u16) -> Site {
    Site { scheme: Scheme::FtpPlain, user: user.into(), host: "127.0.0.1".into(), port }
}

fn place(site: &Site, dir: &str, keep: bool) -> Place {
    Place { name: dir.into(), at: site.path(dir), key: None, pin: None, keep }
}

fn give(site: &Site, word: &str) -> io::Result<String> {
    set_access(site, Access { word: Some(word.into()), stored: false, good: false, ..access(site) });
    try_out(site, "")
}

/// As after a start of the program: nothing is known but the settings and the store.
fn start_again(site: &Site, places: &[Place]) {
    lock(&ACCESS).as_mut().unwrap().remove(site);
    again(site);
    learn(places);
}

#[test]
fn a_password_is_only_kept_once_it_worked() {
    let (port, tries, word) = pretend("right");
    let site = at("me", port);
    let id = site.address();
    let all = [place(&site, "/a", true)];
    learn(&all);
    assert!(matches!(trouble_in(&give(&site, "wrong").unwrap_err()), Some(Trouble::SignIn { wrong: true })));
    assert_eq!(store::read(&id), None, "a wrong one never gets there");
    let n = tries.load(Ordering::SeqCst);
    assert!(list(&all[0].at).is_err() && list(&all[0].at).is_err());
    assert_eq!(tries.load(Ordering::SeqCst), n, "and isn't tried again by itself, which would lock the account");
    assert_eq!(give(&site, "right").unwrap(), "/");
    assert_eq!(store::read(&id).as_deref(), Some("right"));
    start_again(&site, &all);
    assert!(try_out(&site, "").is_ok(), "the next time without asking");
    // the password changed on the server: the old one stays until a new one works, which takes its place
    *lock(&word) = "newer";
    start_again(&site, &all);
    assert!(matches!(trouble_in(&try_out(&site, "").unwrap_err()), Some(Trouble::SignIn { wrong: true })), "asked for again");
    assert!(give(&site, "guess").is_err());
    assert_eq!(store::read(&id).as_deref(), Some("right"));
    give(&site, "newer").unwrap();
    assert_eq!(store::read(&id).as_deref(), Some("newer"));
    // not to be kept
    let other = at("guest", port);
    learn(&[place(&other, "/", false)]);
    give(&other, "newer").unwrap();
    assert_eq!(store::read(&other.address()), None);
}

#[test]
fn places_with_one_sign_in_share_its_password() {
    let (port, ..) = pretend("right");
    let (site, other) = (at("me", port), at("you", port));
    let (a, b, c) = (place(&site, "/a", true), place(&site, "/b", true), place(&other, "/a", true));
    learn(&[a.clone(), b.clone(), c.clone()]);
    give(&site, "right").unwrap();
    give(&other, "right").unwrap();
    // one of two goes: the other still gets in without asking
    let left = [b.clone(), c.clone()];
    release(&a, &left);
    assert!(try_out(&site, "").is_ok());
    start_again(&site, &left);
    assert!(try_out(&site, "").is_ok());
    // kept no longer for one of two, but for the other
    let loose = Place { keep: false, ..a.clone() };
    release(&a, &[loose.clone(), b.clone(), c.clone()]);
    assert!(store::read(&site.address()).is_some());
    // the last one that keeps it goes: out of the store, though one that uses it stays signed in till the end
    release(&b, &[loose.clone(), c.clone()]);
    assert_eq!(store::read(&site.address()), None);
    assert!(try_out(&site, "").is_ok());
    release(&loose, std::slice::from_ref(&c));
    assert!(access(&site) == Access::default(), "nothing is left of it");
    // the same server with another user was never touched
    assert_eq!(store::read(&other.address()).as_deref(), Some("right"));
    assert!(try_out(&other, "").is_ok());
    // and with another port neither
    let (port2, ..) = pretend("right");
    let far = at("you", port2);
    learn(&[place(&far, "/", true)]);
    give(&far, "right").unwrap();
    release(&c, &[place(&far, "/", true)]);
    assert_eq!((store::read(&other.address()), store::read(&far.address()).as_deref()), (None, Some("right")));
}

#[test]
fn a_key_files_password_belongs_to_the_key_file() {
    let key = |n: &str, site: &Site, k: &str| Place { key: Some(p(k)), ..place(site, n, true) };
    let (s, t) = (Site { scheme: Scheme::Sftp, ..at("me", 1) }, Site { scheme: Scheme::Sftp, ..at("you", 2) });
    let (a, b, c) = (key("/a", &s, "/keys/one"), key("/b", &t, "/keys/one"), key("/c", &t, "/keys/two"));
    assert!(a.sign_in() == b.sign_in() && b.sign_in() != c.sign_in());
    store::write(&a.sign_in().unwrap(), "open");
    release(&a, std::slice::from_ref(&b));
    assert!(store::read(&a.sign_in().unwrap()).is_some());
    release(&b, std::slice::from_ref(&c));
    assert!(store::read(&a.sign_in().unwrap()).is_none());
}

// ---------------------------------------------------------------- servers that do what real ones rarely do

/// Files by name, and a connection that breaks after so many renames and removals, before or after the last was done.
struct Fake {
    files: Arc<Mutex<HashMap<String, &'static str>>>,
    left: usize,
    heard: bool,
}

impl Fake {
    fn step(&mut self, f: impl FnOnce(&mut HashMap<String, &'static str>) -> io::Result<()>) -> io::Result<()> {
        if self.left == 0 {
            if self.heard {
                let _ = f(&mut lock(&self.files));
            }
            return Err(lost());
        }
        self.left -= 1;
        f(&mut lock(&self.files))
    }
}

impl Server for Fake {
    fn alive(&mut self) -> bool {
        true
    }
    fn home(&mut self, _: &str) -> io::Result<String> {
        unreachable!()
    }
    fn list(&mut self, _: &str) -> io::Result<Listing> {
        unreachable!()
    }
    fn stat(&mut self, at: &str) -> io::Result<Found> {
        // each text is another version
        match lock(&self.files).get(at) {
            Some(x) => Ok(Found { tag: x.to_string(), len: x.len() as u64, ..Found::new(at, What::File) }),
            None => Err(said(ErrorKind::NotFound, "")),
        }
    }
    fn fetch(&mut self, _: &str, _: u64, _: &mut String, _: Sink) -> io::Result<()> {
        unreachable!()
    }
    fn store(&mut self, at: &str, _: u64, _: u64, _: Option<&str>, source: Source, sent: Sent) -> io::Result<()> {
        let (mut all, mut buf) = (Vec::new(), [0; 4]);
        loop {
            let n = source(&mut buf)?;
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
            sent(n)?;
        }
        lock(&self.files).insert(at.into(), String::from_utf8(all).unwrap().leak());
        Ok(())
    }
    fn make_dir(&mut self, _: &str) -> io::Result<()> {
        unreachable!()
    }
    fn remove_dir(&mut self, _: &str) -> io::Result<()> {
        unreachable!()
    }
    fn remove_file(&mut self, at: &str) -> io::Result<()> {
        self.step(|f| f.remove(at).map(|_| ()).ok_or_else(|| said(ErrorKind::NotFound, "")))
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.step(|f| {
            if f.contains_key(to) {
                return Err(said(ErrorKind::AlreadyExists, ""));
            }
            let x = f.remove(from).ok_or_else(|| said(ErrorKind::NotFound, ""))?;
            f.insert(to.into(), x);
            Ok(())
        })
    }
    fn put_over(&mut self, _: &str, _: &str) -> io::Result<bool> {
        Ok(false)
    }
}

#[test]
fn replacing_never_ends_with_nothing_under_the_name() {
    // each connection breaks after so many steps, or never works again after the first
    for (first, heard, dead) in (0..5).flat_map(|n| [(n, false, false), (n, true, false), (n, false, true), (n, true, true)]) {
        let files = Arc::new(Mutex::new(HashMap::from([("/d/report".to_string(), "old"), ("/d/.new".to_string(), "new")])));
        let goes = std::cell::Cell::new(0);
        let r = into_place(
            &mut |f| {
                let left = if goes.replace(goes.get() + 1) == 0 { first } else if dead { 0 } else { 100 };
                f(&mut Fake { files: files.clone(), left, heard: heard && left == first })
            },
            "/d/.new",
            "/d/report",
            true,
            None,
        );
        let files = lock(&files);
        let case = format!("cut after {first}, heard {heard}, dead {dead}: {r:?} {files:?}");
        match (&r, files.get("/d/report")) {
            (Ok(()), there) => assert!(there == Some(&"new") && !files.contains_key("/d/.new"), "{case}"),
            // told what it's called now
            (Err(e), None) => {
                let (old, _) = files.iter().find(|(_, v)| **v == "old").unwrap_or_else(|| panic!("the old one is gone: {case}"));
                assert!(e.to_string().contains(old.rsplit('/').next().unwrap()) && files.contains_key("/d/.new"), "{case}");
            }
            (Err(_), Some(_)) => assert!(dead, "{case}"),
        }
        assert!(dead || r.is_ok(), "{case}");
    }
    // somebody saves while the connection is away: theirs stays, in each of the goes
    for first in 0..3 {
        let files = Arc::new(Mutex::new(HashMap::from([("/d/report".to_string(), "as opened"), ("/d/.new".to_string(), "mine")])));
        let was = Found { tag: "as opened".into(), ..Found::new("report", What::File) };
        let goes = std::cell::Cell::new(0);
        let r = into_place(
            &mut |f| {
                let go = goes.replace(goes.get() + 1);
                if go == first {
                    lock(&files).insert("/d/report".into(), "theirs");
                }
                f(&mut Fake { files: files.clone(), left: if go < first { 0 } else { 100 }, heard: false })
            },
            "/d/.new",
            "/d/report",
            true,
            Some(&was),
        );
        assert_eq!(r.unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(lock(&files).get("/d/report"), Some(&"theirs"), "in go {first}");
    }
    // a name that's taken stays taken, however often it's asked
    let files = Arc::new(Mutex::new(HashMap::from([("/d/a".to_string(), "a"), ("/d/b".to_string(), "b")])));
    let r = into_place(&mut |f| f(&mut Fake { files: files.clone(), left: 9, heard: false }), "/d/a", "/d/b", false, None);
    assert_eq!((r.unwrap_err().kind(), lock(&files).len()), (ErrorKind::AlreadyExists, 2));
}

#[test]
fn a_log_that_grows_goes_up_as_it_was() {
    let log = std::env::temp_dir().join(format!("daleris-log-{}", std::process::id()));
    std::fs::write(&log, "one line\n").unwrap();
    let site = at("log", 1);
    let files: Arc<Mutex<HashMap<String, &'static str>>> = Arc::default();
    lock(&pool(&site).state).idle.push(Box::new(Fake { files: files.clone(), left: 9, heard: false }));
    let grows = |_| std::fs::OpenOptions::new().append(true).open(&log).and_then(|mut f| f.write_all(b"more\n")).is_ok();
    copy(&log, &site.path("/d/log"), false, &grows).unwrap();
    assert_eq!(*lock(&files), HashMap::from([("/d/log".to_string(), "one line\n")]));
    std::fs::remove_file(log).unwrap();
}

#[test]
fn what_the_system_says_on_the_way_is_put_into_words() {
    // a port nobody listens on
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    for scheme in [Scheme::Sftp, Scheme::FtpPlain, Scheme::FtpExplicit, Scheme::DavPlain] {
        let e = try_out(&Site { scheme, ..at("nobody", port) }, "").unwrap_err();
        assert_eq!((e.kind(), e.to_string().as_str()), (ErrorKind::ConnectionRefused, "The server refuses the connection. Is the port right?"), "{scheme:?}");
    }
    let says = |k: ErrorKind| plain(k.into()).to_string();
    assert_eq!(says(ErrorKind::NetworkUnreachable), "The server can't be reached from here");
    assert_eq!(says(ErrorKind::TimedOut), slow().to_string());
    assert_eq!(says(ErrorKind::ConnectionReset), lost().to_string());
    assert_eq!(plain(unfound()).to_string(), unfound().to_string(), "words of ours stay");
}

#[test]
fn what_was_tried_in_vain_does_not_lock_a_place_out() {
    let (port, ..) = pretend("right");
    let site = at("tried", port);
    let all = [place(&site, "/a", false)];
    learn(&all);
    give(&site, "right").unwrap();
    let had = access(&site);
    assert!(give(&site, "wrong").is_err() && trouble(&site).is_some());
    take_back(&site, had.clone(), &all);
    assert!(trouble(&site).is_none() && access(&site) == had);
    assert_eq!(look(&site, &mut |s| s.home("")).unwrap(), "/", "without asking");
    let pinned = Place { pin: Some("AA".into()), ..all[0].clone() };
    take_back(&site, had.clone(), &[pinned]);
    assert_eq!(access(&site).pin.as_deref(), Some("AA"), "accepted between the tries");
    // and nothing stays of one that never became a place
    let other = at("tried-new", port);
    assert!(give(&other, "wrong").is_err());
    take_back(&other, Access::default(), &all);
    assert!(trouble(&other).is_none() && access(&other) == Access::default());
}

#[test]
fn nobody_waits_for_a_connection_that_waits_for_another() {
    let site = |n: &str, scheme| Site { scheme, ..at(n, 1) };
    // servers with few connections and with many, and copies that go every way at once, with looks between them
    let all = [site("slots-a", Scheme::FtpPlain), site("slots-b", Scheme::FtpPlain), site("slots-c", Scheme::Sftp)];
    let (tx, rx) = std::sync::mpsc::channel();
    let wait = || std::thread::sleep(Duration::from_millis(2));
    for n in 0..60 {
        let (a, b, tx) = (all[n % 3].clone(), all[n / 3 % 3].clone(), tx.clone());
        std::thread::spawn(move || {
            for _ in 0..5 {
                let _both = two(&a, &b, &|| true).unwrap();
                wait();
                let _small = pool(&b).room(false, 1, &|| true).unwrap();
                wait();
            }
            tx.send(()).unwrap();
        });
    }
    (0..60).for_each(|_| rx.recv_timeout(Duration::from_secs(60)).expect("two wait for each other"));
    // files on their way that are paused take all they may: something small still gets through
    let _paused = (pool(&all[0]).room(true, 1, &|| true).unwrap(), pool(&all[0]).room(true, 1, &|| true).unwrap());
    assert!(pool(&all[0]).room(true, 1, &|| false).is_err(), "one more file waits, until it's stopped");
    assert!(pool(&all[0]).room(false, 1, &|| true).is_ok());
}

#[test]
fn the_process_for_transfers_never_writes_to_the_store() {
    let (port, ..) = pretend("right");
    let site = at("unticked", port);
    let places = [place(&site, "/a", true)];
    let sign_in = || {
        receive(&site, Access { keep: false, word: Some("right".into()), key: None, pin: None, stored: false, good: false });
        // the settings can say otherwise, from before the person chose
        learn(&places);
        try_out(&site, "").unwrap();
    };
    // each thread of a test is a process of its own here
    std::thread::scope(|s| {
        s.spawn(|| {
            store::only_read();
            sign_in();
            assert_eq!(store::read(&site.address()), None);
            assert!(!not_kept(), "nor does it say that there's no store");
        });
    });
    sign_in();
    assert!(store::read(&site.address()).is_some(), "the window does");
}

#[test]
fn a_password_that_was_right_is_doubted_last() {
    let (port, tries, word) = pretend("right");
    let site = at("doubted", port);
    let all = [place(&site, "/a", true)];
    learn(&all);
    give(&site, "right").unwrap();
    // from the store, as after a start: the server lets nobody more in for a while, and says so as to a wrong one
    start_again(&site, &all);
    *lock(&word) = "nobody";
    let (w, t, n) = (word.clone(), tries.clone(), tries.load(Ordering::SeqCst));
    std::thread::spawn(move || {
        // once it has said no, however long this computer takes for it
        while t.load(Ordering::SeqCst) == n {
            std::thread::sleep(Duration::from_millis(1));
        }
        *lock(&w) = "right";
    });
    assert!(try_out(&site, "").is_ok());
    // when it stays like that somebody is asked, after few tries, and nothing is forgotten
    start_again(&site, &all);
    *lock(&word) = "nobody";
    let n = tries.load(Ordering::SeqCst);
    assert!(matches!(trouble_in(&try_out(&site, "").unwrap_err()), Some(Trouble::SignIn { wrong: true })));
    assert_eq!(tries.load(Ordering::SeqCst), n + 2);
    assert_eq!(store::read(&site.address()).as_deref(), Some("right"));
    *lock(&word) = "right";
    assert!(try_out(&site, "").is_ok(), "and it's still good");
    // one that never was isn't tried twice
    let n = tries.load(Ordering::SeqCst);
    assert!(give(&site, "guess").is_err());
    assert_eq!(tries.load(Ordering::SeqCst), n + 1);
}

#[test]
fn a_certificate_that_was_accepted_goes_once_there_is_a_proper_one() {
    let site = Site { scheme: Scheme::Dav, ..at("me", 4711) };
    unpin(&site);
    set_access(&site, Access { pin: Some("AA".into()), word: Some("w".into()), ..Default::default() });
    unpin(&site);
    assert!(access(&site) == Access { word: Some("w".into()), ..Default::default() });
    let told = unpinned();
    assert!(told.contains(&site) && !unpinned().contains(&site), "told once");
}

/// An FTP server without MLST that says the same to everything it doesn't do: `550 no`. It lists `lines`, and lets nobody
/// but a real folder be gone into. What it was told is written down.
fn vague(lines: &'static [&'static str], size: &'static str) -> (Site, Arc<Mutex<Vec<String>>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let told = Arc::new(Mutex::new(Vec::new()));
    let t = told.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let t = t.clone();
            std::thread::spawn(move || {
                let mut out = s.try_clone().unwrap();
                let mut say = |x: &str| _ = out.write_all(format!("{x}\r\n").as_bytes());
                let mut data: Option<std::net::TcpListener> = None;
                let mut deep = false;
                say("220 hello");
                for line in BufReader::new(s).lines().map_while(Result::ok) {
                    lock(&t).push(line.clone());
                    let (c, arg) = line.split_once(' ').unwrap_or((&line, ""));
                    match c {
                        "USER" => say("331 and the password"),
                        "PASS" => say("230 in"),
                        "TYPE" | "NOOP" => say("200 fine"),
                        "CWD" => {
                            deep = arg == "/d/dir";
                            say(if ["/", "/d", "/d/lnk", "/d/dir"].contains(&arg) { "250 there" } else { "550 no" });
                        }
                        "SIZE" if arg == "/d/busy" => say(size),
                        // one that no list has, as it's new
                        "SIZE" if ["/d/file", "/d/unlisted"].contains(&arg) => say("213 4"),
                        "FEAT" => say("211-It has\r\n SIZE\r\n211 End"),
                        "PASV" => {
                            let d = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                            let n = d.local_addr().unwrap().port();
                            say(&format!("227 here (127,0,0,1,{},{})", n >> 8, n & 255));
                            data = Some(d);
                        }
                        "LIST" => {
                            say("150 now");
                            let (mut d, _) = data.take().unwrap().accept().unwrap();
                            // a folder isn't in itself
                            lines.iter().filter(|l| !deep || !l.ends_with(" dir")).for_each(|l| d.write_all(format!("{l}\r\n").as_bytes()).unwrap());
                            drop(d);
                            say("226 all of it");
                        }
                        "RNFR" => say("350 and the new name"),
                        "RNTO" | "DELE" | "RMD" => say("250 done"),
                        _ => say("550 no"),
                    }
                }
            });
        }
    });
    let site = at("vague", port);
    set_access(&site, Access { word: Some("x".into()), ..Default::default() });
    (site, told)
}

const VAGUE: &[&str] = &[
    "total 4",
    "drwxr-xr-x    2 me me 4096 Dec 27 09:30 .",
    "lrwxrwxrwx    1 me me    3 Dec 27 09:30 lnk -> dir",
    "-rw-r-----    1 me me    4 Dec 27 09:30 file",
    "-rw-r--r--    1 me me    4 Dec 27 09:30 busy",
    "-rw-r--r--    1 me me    4 Dec 27 09:30 secret",
];

#[test]
fn a_link_to_a_folder_is_deleted_as_a_link() {
    use crate::fileops::{Answer, Job, Kind};
    let (site, told) = vague(VAGUE, "550 no");
    let f = stat(&site.path("/d/lnk")).unwrap();
    assert!(f.what == What::Link && f.into && f.link, "{f:?}");
    let j = Job::new(Kind::Delete, vec![site.path("/d/lnk")], None);
    j.run(&|_| Answer::Cancel);
    assert!(j.progress().failed.is_empty() && !j.cancelled());
    let told = lock(&told);
    let gone: Vec<_> = told.iter().filter(|c| c.starts_with("DELE") || c.starts_with("RMD")).collect();
    assert_eq!(gone, ["DELE /d/lnk"], "and nothing in the folder it leads to");
}

#[test]
fn only_a_certain_no_counts_as_not_there() {
    let kind = |site: &Site, n: &str| stat(&site.path(n)).map(|f| f.what).map_err(|e| e.kind());
    let (site, told) = vague(VAGUE, "450 not now");
    assert_eq!(kind(&site, "/d/file"), Ok(What::File));
    assert_eq!(kind(&site, "/d/dir2"), Err(ErrorKind::NotFound), "the list says so");
    assert_eq!(kind(&site, "/none/x"), Err(ErrorKind::NotFound), "nor is there a folder it could be in");
    // there, but the server says about it what it says about nothing
    assert_eq!(kind(&site, "/d/secret"), Ok(What::File));
    assert_eq!(rename(&site.path("/d/file"), &site.path("/d/secret"), false).unwrap_err().kind(), ErrorKind::AlreadyExists);
    // right now isn't never
    assert_eq!(kind(&site, "/d/busy"), Err(ErrorKind::Other));
    assert!(rename(&site.path("/d/file"), &site.path("/d/busy"), false).is_err());
    // one server took a new name without a name in it for the folder it was in, and put one folder into another by a look
    let harm = |c: &String| !["USER", "PASS", "FEAT", "OPTS", "TYPE", "NOOP", "CWD", "PWD", "SIZE", "MDTM", "PASV", "LIST"].contains(&c.split(' ').next().unwrap());
    assert_eq!(lock(&told).iter().find(|c| harm(c)), None, "to look sends nothing that changes something");
    rename(&site.path("/d/file"), &site.path("/d/free"), false).unwrap();
    // names with a dot aren't in this list. The server's own word about them has to do
    let (site, told) = vague(&["-rw-r--r--    1 me me    4 Dec 27 09:30 file"], "550 no");
    rename(&site.path("/d/file"), &site.path("/d/.htaccess"), false).unwrap();
    assert_eq!(kind(&site, "/d/.other"), Err(ErrorKind::NotFound));
    // and many new files don't have the whole folder listed for each
    for i in 0..20 {
        rename(&site.path("/d/file"), &site.path(&format!("/d/new{i}")), false).unwrap();
    }
    assert_eq!(rename(&site.path("/d/file"), &site.path("/d/unlisted"), false).unwrap_err().kind(), ErrorKind::AlreadyExists, "not in the list, but the server knows of it");
    assert!(lock(&told).iter().filter(|c| c.starts_with("LIST")).count() <= 3);
    // one that doesn't want to say how long a file is hasn't said that there's none, so the list is asked anew
    let (site, told) = vague(&["-rw-r--r--    1 me me    4 Dec 27 09:30 file"], "550 Permission denied.");
    for _ in 0..3 {
        assert_eq!(kind(&site, "/d/busy"), Err(ErrorKind::NotFound));
    }
    assert_eq!(lock(&told).iter().filter(|c| c.starts_with("LIST")).count(), 3);
    // a list with a line nobody can read doesn't say that a name in it is free
    let (site, _) = vague(&["-rw-r--r--    1 me me    4 Dec 27 09:30 file", "?????? 1 me me what"], "550 no");
    assert_eq!(kind(&site, "/d/free"), Err(ErrorKind::Other));
    assert_eq!(list_all(&site.path("/d")).map(|(all, left)| (all.len(), left)).unwrap(), (1, 1));
    assert!(remove(&site.path("/d"), What::Folder).is_err());
    // nor does a job take a folder for empty that has something nameless in it
    use crate::fileops::{Answer, Job, Kind};
    for (lines, goes) in [(&["drwxr-xr-x    2 me me 4096 Dec 27 09:30 dir", "-rw-r--r--    1 me me    4 Dec 27 09:30 file", "?????? 1 me me what"][..], false), (&["drwxr-xr-x    2 me me 4096 Dec 27 09:30 dir"], true)] {
        let (site, told) = vague(lines, "550 no");
        let j = Job::new(Kind::Delete, vec![site.path("/d/dir")], None);
        j.run(&|_| Answer::Skip);
        assert_eq!(j.progress().failed.is_empty(), goes);
        assert_eq!(lock(&told).iter().any(|c| c == "RMD /d/dir"), goes);
        assert_eq!(lock(&told).iter().any(|c| c == "DELE /d/dir/file"), !goes, "what has a name goes");
    }
}

/// A web server that answers as `f` says, from the head of what's asked, and hangs up after an answer when that's true.
fn web(f: impl Fn(&str) -> (String, bool) + Send + Sync + 'static) -> Site {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let f = Arc::new(f);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let f = f.clone();
            std::thread::spawn(move || {
                let mut out = s.try_clone().unwrap();
                let mut r = BufReader::new(s);
                loop {
                    let mut head = String::new();
                    while !head.ends_with("\r\n\r\n") {
                        if r.read_line(&mut head).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let n = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse::<u64>().ok())).unwrap_or(0);
                    io::copy(&mut io::Read::take(&mut r, n), &mut io::sink()).unwrap();
                    let (answer, over) = f(&head);
                    let _ = out.write_all(answer.as_bytes());
                    if over {
                        return;
                    }
                }
            });
        }
    });
    Site { scheme: Scheme::DavPlain, ..at("me", port) }
}

fn answer(status: &str, more: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\n\r\n{body}", body.len())
}

fn found_at(at: &str, len: usize) -> String {
    let xml = format!("<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{at}</D:href><D:propstat><D:prop><D:resourcetype/><D:getcontentlength>{len}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>");
    answer("207 Multi-Status", "", &xml)
}

#[test]
fn a_sign_in_nobody_looked_at_is_not_kept() {
    // as Nextcloud: nothing at the top, whoever asks, and the files further down
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    let good = "Basic bWU6cmlnaHQ="; // me:right
    let site = web(move |head| {
        let word = head.lines().find_map(|l| l.strip_prefix("authorization: "));
        let a = match word {
            _ if head.starts_with("PROPFIND / ") => answer("405 Method Not Allowed", "", ""),
            Some(w) if w == good => found_at(head.split(' ').nth(1).unwrap_or_default().trim_end_matches('/'), 0),
            w => {
                t.fetch_add(w.is_some() as usize, Ordering::SeqCst);
                answer("401 Unauthorized", "WWW-Authenticate: Basic\r\n", "")
            }
        };
        (a, false)
    });
    let id = site.address();
    learn(&[place(&site, "/", true)]);
    store::write(&id, "the good one");
    assert!(matches!(trouble_in(&give(&site, "wrong").unwrap_err()), Some(Trouble::SignIn { wrong: true })));
    assert_eq!(store::read(&id).as_deref(), Some("the good one"));
    assert!(matches!(trouble(&site), Some(Trouble::SignIn { wrong: true })), "the window asks");
    // eight at once and more of them later: the wrong one isn't sent again
    let n = tries.load(Ordering::SeqCst);
    assert_eq!(n, 1);
    std::thread::scope(|s| (0..16).for_each(|_| _ = s.spawn(|| assert!(list(&site.path("/remote.php/webdav")).is_err()))));
    assert_eq!(tries.load(Ordering::SeqCst), n);
    // a folder that's opened by its own address, with everything at once
    set_access(&site, Access { word: Some("wrong".into()), keep: true, ..Default::default() });
    std::thread::scope(|s| (0..16).for_each(|_| _ = s.spawn(|| assert!(stat(&site.path("/remote.php/webdav/x")).is_err()))));
    assert_eq!(tries.load(Ordering::SeqCst), n + 1);
    give(&site, "right").unwrap();
    assert_eq!(store::read(&id).as_deref(), Some("right"));
}

#[test]
fn where_everybody_may_look_a_change_shows_whether_the_password_is_right() {
    // `open`: everybody may write as well
    let make = |open: bool| {
        web(move |head| {
            let (how, at) = (head.split(' ').next().unwrap_or_default(), head.split(' ').nth(1).unwrap_or_default());
            let a = match how {
                "PROPFIND" => found_at(at.trim_end_matches('/'), 0),
                "DELETE" if open => answer("404 Not Found", "", ""),
                _ if open || head.contains("authorization: ") => answer("201 Created", "", ""),
                _ => answer("401 Unauthorized", "WWW-Authenticate: Basic\r\n", ""),
            };
            (a, false)
        })
    };
    for open in [false, true] {
        let site = make(open);
        learn(&[place(&site, "/", true)]);
        give(&site, "right").unwrap();
        assert_eq!(store::read(&site.address()), None, "nobody has looked at it yet");
        make_dir(&site.path("/new")).unwrap();
        assert_eq!(store::read(&site.address()).is_some(), !open);
    }
}

#[test]
fn a_stored_password_that_was_changed_is_sent_once() {
    let n = Arc::new(AtomicUsize::new(0));
    let m = n.clone();
    let site = web(move |head| {
        m.fetch_add(head.contains("authorization: ") as usize, Ordering::SeqCst);
        (answer("401 Unauthorized", "WWW-Authenticate: Basic\r\n", ""), false)
    });
    let ssh = ssh_with(n.clone(), &[russh::MethodKind::Password, russh::MethodKind::KeyboardInteractive]);
    for site in [site, ssh] {
        n.store(0, Ordering::SeqCst);
        store::write(&site.address(), "changed since");
        learn(&[place(&site, "/", true)]);
        assert!(matches!(trouble_in(&list(&site.path("/x")).unwrap_err()), Some(Trouble::SignIn { wrong: true })));
        assert_eq!(n.load(Ordering::SeqCst), 1, "{}", site.address());
    }
    // where it's only taken as an answer to a question it's given as that, and once as well
    let site = ssh_with(n.clone(), &[russh::MethodKind::KeyboardInteractive]);
    n.store(0, Ordering::SeqCst);
    assert!(give(&site, "guess").is_err());
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

/// An SSH server that offers these ways in and takes no password. How many it was given is counted.
fn ssh_with(n: Arc<AtomicUsize>, ways: &[russh::MethodKind]) -> Site {
    use russh::server::{Auth, Config, Handler, Response, run_stream};
    /// and whether passwords are asked for as such
    struct No(Arc<AtomicUsize>, bool);
    impl Handler for No {
        type Error = russh::Error;
        async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, russh::Error> {
            self.0.fetch_add(if self.1 { 1 } else { 100 }, Ordering::SeqCst);
            Ok(Auth::reject())
        }
        async fn auth_keyboard_interactive<'a>(&'a mut self, _: &str, _: &str, answer: Option<Response<'a>>) -> Result<Auth, russh::Error> {
            if answer.is_none() {
                return Ok(Auth::Partial { name: "".into(), instructions: "".into(), prompts: vec![("Password: ".into(), false)].into() });
            }
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Auth::reject())
        }
    }
    let key = russh::keys::PrivateKey::from(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[7; 32]));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    hosts::learn(&format!("[127.0.0.1]:{port} {}", key.public_key().to_openssh().unwrap())).unwrap();
    let mut config = Config::default();
    (config.keys, config.methods, config.auth_rejection_time) = (vec![key], ways.into(), Duration::from_millis(10));
    let (config, by_word) = (Arc::new(config), ways.contains(&russh::MethodKind::Password));
    l.set_nonblocking(true).unwrap();
    rt().spawn(async move {
        let l = tokio::net::TcpListener::from_std(l).unwrap();
        while let Ok((s, _)) = l.accept().await {
            if let Ok(s) = run_stream(config.clone(), s, No(n.clone(), by_word)).await {
                tokio::spawn(s);
            }
        }
    });
    Site { scheme: Scheme::Sftp, ..at("me", port) }
}

#[test]
fn a_folder_is_only_checked_for_being_its_own_target_where_it_goes() {
    use crate::fileops::{Answer, Job, Kind};
    let d = std::env::temp_dir().join(format!("daleris-itself-{}", std::process::id()));
    let (src, up) = (d.join("proj"), d.join("home").join("up"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&up).unwrap();
    // called like a folder on the way there, and like one that would be next
    std::fs::write(src.join("home"), "a file").unwrap();
    assert!(!into_itself(&src, &up).unwrap());
    // one of the same name: what's copied may be only for reading, so nothing is tried out in it
    let same = d.join("other").join("proj");
    std::fs::create_dir_all(&same).unwrap();
    let time = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
    let before = (time(&src), time(&same));
    std::thread::sleep(Duration::from_millis(30));
    assert!(!into_itself(&src, &same).unwrap());
    assert!(time(&src) == before.0 && time(&same) != before.1);
    assert!(into_itself(&src, &src).unwrap());
    // a server nobody can get it out of: a copy goes on, a move doesn't
    let (site, _) = vague(&["drwxr-xr-x    2 me me 4096 Dec 27 09:30 dir", "?????? 1 me me what"], "550 no");
    for (kind, goes) in [(Kind::Move, false), (Kind::Copy, true)] {
        let j = Job::new(kind, vec![site.path("/d/dir")], Some(up.clone()));
        j.run(&|_| Answer::Skip);
        assert_eq!(up.join("dir").exists(), goes);
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_file_that_is_too_large_is_not_a_full_server() {
    let site = web(|head| {
        let at = head.split(' ').nth(1).unwrap_or_default();
        let a = match head.split(' ').next() {
            Some("PROPFIND") if at.ends_with('/') => found_at(at, 0),
            Some("PROPFIND") => answer("404 Not Found", "", ""),
            _ => answer("413 Content Too Large", "", ""),
        };
        (a, false)
    });
    set_access(&site, Access::default());
    let e = make_file(&site.path("/big"), b"much").unwrap_err();
    assert_eq!((e.kind(), e.to_string().as_str()), (ErrorKind::FileTooLarge, "The server doesn't take files this large"));
}

#[test]
fn a_server_that_is_busy_is_waited_for() {
    let n = Arc::new(AtomicUsize::new(0));
    let (m, code) = (n.clone(), Arc::new(Mutex::new("429 Too Many Requests")));
    let c = code.clone();
    let site = web(move |head| {
        let at = head.split(' ').nth(1).unwrap_or_default().trim_end_matches('/');
        let busy = at == "/x" && m.fetch_add(1, Ordering::SeqCst) < 3;
        (if busy { answer(*lock(&c), "", "") } else { found_at(at, 5) }, false)
    });
    set_access(&site, Access::default());
    for x in ["429 Too Many Requests", "503 Service Unavailable"] {
        *lock(&code) = x;
        n.store(0, Ordering::SeqCst);
        assert_eq!(stat(&site.path("/x")).unwrap().len, 5, "{x}");
        assert_eq!(n.load(Ordering::SeqCst), 4);
    }
    assert_eq!(lock(&pool(&site).state).limit, Some(1), "and fewer at once from then on");
}

#[test]
fn a_file_is_one_version_and_as_long_as_it_was_said_to_be() {
    let here = std::env::temp_dir().join(format!("daleris-version-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    let site = web(|head| {
        let at = head.split(' ').nth(1).unwrap_or_default();
        let on = head.to_ascii_lowercase().contains("range: bytes=4-");
        match head.split(' ').next().unwrap_or_default() {
            "PROPFIND" => (found_at(at, if at == "/empty" { 0 } else { 10 }), false),
            "GET" if at == "/long" || at == "/empty" => (answer("200 OK", "", "0123456789ab"), false),
            // cut off in the middle, and then the rest of this version or of another
            "GET" if !on => ("HTTP/1.1 200 OK\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\n0123".into(), true),
            "GET" => (answer("206 Partial Content", if at == "/same" { "ETag: W/\"one\"\r\nContent-Range: bytes 4-9/10\r\n" } else { "ETag: \"two\"\r\nContent-Range: bytes 4-9/10\r\n" }, "456789"), false),
            _ => (answer("207 Multi-Status", "", "<D:multistatus xmlns:D=\"DAV:\"/>"), false),
        }
    });
    set_access(&site, Access::default());
    copy(&site.path("/same"), &here.join("same"), false, &go).unwrap();
    assert_eq!(std::fs::read_to_string(here.join("same")).unwrap(), "0123456789");
    assert!(copy(&site.path("/other"), &here.join("other"), false, &go).is_err());
    assert_eq!(std::fs::read_dir(&here).unwrap().count(), 1, "nothing half right stays");
    // what's being written to: as far as it was when it was looked at. What goes afterwards has to be all there
    copy(&site.path("/long"), &here.join("long"), false, &go).unwrap();
    assert_eq!(std::fs::read_to_string(here.join("long")).unwrap(), "0123456789");
    assert!(carry(&site.path("/long"), &here.join("moved"), false, true, &go).is_err() && !here.join("moved").exists());
    // and what's said to be empty and isn't
    copy(&site.path("/empty"), &here.join("empty"), false, &go).unwrap();
    assert_eq!(std::fs::read_to_string(here.join("empty")).unwrap(), "0123456789ab");
    assert!(carry(&site.path("/empty"), &here.join("moved"), false, true, &go).is_err() && !here.join("moved").exists());
    // an answer with parts to something that's done to a whole means that some of it wasn't
    assert!(remove(&site.path("/same"), What::File).is_err());
    assert!(rename(&site.path("/same"), &site.path("/new"), true).is_err());
    assert!(opened::peek(&site.path("/same"), 9).is_err(), "too large to look at");
    std::fs::remove_dir_all(here).unwrap();
}

// ---------------------------------------------------------------- real servers

/// The servers to test with, as `DALERIS_TEST_SERVERS="sftp://me@sftp/up davs://me@dav/up"`, with `DALERIS_TEST_WORD`.
/// Signed in, with the server's key or certificate accepted after it was asked about.
fn servers() -> Vec<PathBuf> {
    static ONCE: Mutex<Vec<Site>> = Mutex::new(Vec::new());
    let word = std::env::var("DALERIS_TEST_WORD").unwrap_or_default();
    let all: Vec<PathBuf> = std::env::var("DALERIS_TEST_SERVERS").unwrap_or_default().split_whitespace().map(PathBuf::from).collect();
    let mut done = lock(&ONCE);
    for dir in &all {
        let (site, at) = of(dir).unwrap();
        if done.contains(&site) {
            continue;
        }
        set_access(&site, Access { word: Some(word.clone()), ..Default::default() });
        for _ in 0..2 {
            match try_out(&site, &at) {
                Ok(home) => assert_eq!(home, at),
                Err(e) => match trouble_in(&e) {
                    Some(Trouble::NewHost { print, line }) => {
                        assert!(print.starts_with("SHA256:"));
                        hosts::learn(line).unwrap();
                        again(&site);
                    }
                    Some(Trouble::Certificate { print, .. }) => set_access(&site, Access { pin: Some(print.clone()), ..access(&site) }),
                    _ => panic!("{}: {e}", site.address()),
                },
            }
        }
        done.push(site);
    }
    all
}

/// A folder of its own on each server, and one here.
fn on_each(what: &str, f: impl Fn(&Path, &Path)) {
    for up in servers() {
        let dir = up.join(format!("{what}-{:x}", std::process::id()));
        let here = std::env::temp_dir().join(format!("daleris-remote-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&here);
        std::fs::create_dir_all(&here).unwrap();
        make_dir(&dir).unwrap();
        let began = Instant::now();
        f(&dir, &here);
        println!("{what}: {} in {:.2} s", of(&dir).unwrap().0.scheme.word(), began.elapsed().as_secs_f32());
        clear(&dir);
        assert_eq!(stat(&dir).unwrap_err().kind(), ErrorKind::NotFound);
        let _ = std::fs::remove_dir_all(&here);
    }
}

fn clear(dir: &Path) {
    let job = crate::fileops::Job::new(crate::fileops::Kind::Delete, vec![dir.to_path_buf()], None);
    job.run(&|q| {
        println!("{q:?}");
        crate::fileops::Answer::Cancel
    });
}

fn go(_: u64) -> bool {
    true
}

fn sum(f: &Path) -> Vec<u8> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let mut from = std::fs::File::open(f).unwrap();
    let mut buf = vec![0; 1 << 20];
    loop {
        match io::Read::read(&mut from, &mut buf).unwrap() {
            0 => return h.finalize().to_vec(),
            n => h.update(&buf[..n]),
        }
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_names_and_what_is_done_with_them() {
    on_each("names", |dir, here| {
        for n in ["plain.txt", "with space.txt", "Übung äöü.txt", "50% # done?.txt", "a;b=c.txt", " lead", ".dot", "quote\"s'.txt"] {
            let n = name(n.as_bytes()).unwrap();
            let at = dir.join(&n);
            make_file(&at, n.as_bytes()).unwrap();
            assert_eq!(make_file(&at, b"other").unwrap_err().kind(), ErrorKind::AlreadyExists, "{n}");
            let f = stat(&at).unwrap();
            assert_eq!((f.what, f.len), (What::File, n.len() as u64), "{n}");
            assert!(list(dir).unwrap().iter().any(|f| f.name == n), "{n} is listed");
            copy(&at, &here.join("back"), true, &go).unwrap();
            assert_eq!(std::fs::read_to_string(here.join("back")).unwrap(), n);
            rename(&at, &dir.join("new name"), false).unwrap();
            assert_eq!(stat(&at).unwrap_err().kind(), ErrorKind::NotFound);
            remove(&dir.join("new name"), What::File).unwrap();
        }
        let sub = dir.join("Neuer Ordner #1");
        make_dir(&sub).unwrap();
        assert_eq!(make_dir(&sub).unwrap_err().kind(), ErrorKind::AlreadyExists);
        make_file(&sub.join("x"), b"x").unwrap();
        assert!(remove(&sub, What::Folder).is_err(), "only an empty one goes");
        assert!(stat(&sub.join("x")).is_ok());
        rename(&sub, &dir.join("moved"), false).unwrap();
        assert!(stat(&dir.join("moved/x")).is_ok());
        make_file(&dir.join("y"), b"y").unwrap();
        assert_eq!(rename(&dir.join("y"), &dir.join("moved/x"), false).unwrap_err().kind(), ErrorKind::AlreadyExists, "never over something");
        rename(&dir.join("y"), &dir.join("moved/x"), true).unwrap();
        copy(&dir.join("moved/x"), &here.join("y"), false, &go).unwrap();
        assert_eq!(std::fs::read(here.join("y")).unwrap(), b"y");
        assert_eq!(copy(&dir.join("moved/x"), &here.join("y"), false, &go).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(list(&dir.join("not there")).unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(entries(&dir.join("not there")).unwrap_err().kind, FailKind::NotFound);
    });
}

/// `DALERIS_TEST_LONG` is a folder with 5000 files that the script made on every server.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_long_list() {
    for up in servers() {
        let began = Instant::now();
        let all = list(&up.join("long")).unwrap();
        println!("5000 names by {} in {:.2} s", of(&up).unwrap().0.scheme.word(), began.elapsed().as_secs_f32());
        assert_eq!(all.len(), 5000);
        assert!(all.iter().all(|f| f.what == What::File && f.mtime > 0));
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_big_file_each_way() {
    let mb: u64 = std::env::var("DALERIS_TEST_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(64);
    on_each("big", |dir, here| {
        let (a, b) = (here.join("a"), here.join("b"));
        let mut f = std::fs::File::create(&a).unwrap();
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..mb {
            let block: Vec<u8> = (0..1 << 17).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).collect();
            f.write_all(&block).unwrap();
        }
        drop(f);
        let word = of(dir).unwrap().0.scheme.word();
        let began = Instant::now();
        copy(&a, &dir.join("big"), false, &go).unwrap();
        println!("{mb} MB up by {word}: {:.0} MB/s", mb as f32 / began.elapsed().as_secs_f32());
        let began = Instant::now();
        copy(&dir.join("big"), &b, false, &go).unwrap();
        println!("{mb} MB down by {word}: {:.0} MB/s", mb as f32 / began.elapsed().as_secs_f32());
        assert_eq!(sum(&a), sum(&b));
        // stopped in the middle: nothing under the name, and nothing beside it
        assert!(copy(&a, &dir.join("half"), false, &|n| n < 20 << 20).is_err());
        assert!(copy(&dir.join("big"), &here.join("half"), false, &|n| n < 20 << 20).is_err());
        assert_eq!(list(dir).unwrap().iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["big"]);
        assert_eq!(std::fs::read_dir(here).unwrap().count(), 2);
    });
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_folders_by_the_job_that_copies() {
    use crate::fileops::{Answer, Choice, Job, Kind, Question};
    let run = |kind, src: Vec<PathBuf>, to: Option<PathBuf>, answer: Option<Answer>| {
        let j = Job::new(kind, src, to);
        j.run(&|q| match (&q, &answer) {
            (Question::Conflict { .. }, Some(a)) => a.clone(),
            // a panic in here would leave the job's other threads waiting
            _ => {
                println!("{q:?}");
                Answer::Cancel
            }
        });
        let p = j.progress();
        assert!(p.failed.is_empty() && !p.cancelled, "{:?}", p.failed);
        j
    };
    on_each("job", |dir, here| {
        let tree = here.join("Fotos 2026");
        std::fs::create_dir_all(tree.join("leer")).unwrap();
        std::fs::create_dir_all(tree.join("Zürich #1")).unwrap();
        for i in 0..60 {
            std::fs::write(tree.join("Zürich #1").join(format!("bild {i}.jpg")), vec![i as u8; 3000 + i]).unwrap();
        }
        run(Kind::Copy, vec![tree.clone()], Some(dir.to_path_buf()), None);
        std::fs::create_dir(here.join("back")).unwrap();
        let j = run(Kind::Copy, vec![dir.join("Fotos 2026")], Some(here.join("back")), None);
        for i in 0..60 {
            assert_eq!(std::fs::read(here.join(format!("back/Fotos 2026/Zürich #1/bild {i}.jpg"))).unwrap(), vec![i as u8; 3000 + i]);
        }
        assert!(here.join("back/Fotos 2026/leer").is_dir());
        // a copy to this PC can be taken back, one to a server can't
        assert!(j.can_undo());
        j.undo().run(&|q| panic!("{q:?}"));
        assert!(!here.join("back/Fotos 2026").exists());
        // names that are taken
        run(Kind::Copy, vec![tree.clone()], Some(dir.to_path_buf()), Some(Answer::Conflict(Choice::Skip, true)));
        run(Kind::Copy, vec![tree.join("Zürich #1/bild 1.jpg")], Some(dir.join("Fotos 2026/Zürich #1")), Some(Answer::Conflict(Choice::KeepBoth, true)));
        assert!(stat(&dir.join("Fotos 2026/Zürich #1/bild 1 (2).jpg")).is_ok());
        std::fs::write(tree.join("Zürich #1/bild 1.jpg"), "newer").unwrap();
        run(Kind::Copy, vec![tree.join("Zürich #1/bild 1.jpg")], Some(dir.join("Fotos 2026/Zürich #1")), Some(Answer::Conflict(Choice::Replace, true)));
        assert_eq!(stat(&dir.join("Fotos 2026/Zürich #1/bild 1.jpg")).unwrap().len, 5);
        // a move on the server, and one down to here
        make_dir(&dir.join("weg")).unwrap();
        run(Kind::Move, vec![dir.join("Fotos 2026")], Some(dir.join("weg")), None);
        assert!(stat(&dir.join("Fotos 2026")).is_err() && stat(&dir.join("weg/Fotos 2026/leer")).is_ok());
        run(Kind::Move, vec![dir.join("weg/Fotos 2026/Zürich #1/bild 2.jpg")], Some(here.join("back")), None);
        assert!(here.join("back/bild 2.jpg").exists() && stat(&dir.join("weg/Fotos 2026/Zürich #1/bild 2.jpg")).is_err());
    });
}

/// As from the shelf: one job with files from this PC and from several servers.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_one_job_from_everywhere() {
    use crate::fileops::{Answer, Job, Kind};
    let all = servers();
    let Some(to) = all.first() else { return };
    let here = std::env::temp_dir().join(format!("daleris-everywhere-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    let run = |kind, src: &[PathBuf], to: Option<&Path>| {
        let j = Job::new(kind, src.to_vec(), to.map(Path::to_path_buf));
        j.run(&|q| {
            println!("{q:?}");
            Answer::Cancel
        });
        let p = j.progress();
        assert!(p.failed.is_empty() && !p.cancelled, "{:?}", p.failed);
        j
    };
    let mut src = vec![here.join("from here")];
    std::fs::write(&src[0], "from here").unwrap();
    for (i, up) in all.iter().enumerate() {
        let dir = up.join(format!("shelf {i}"));
        make_dir(&dir).unwrap();
        make_file(&dir.join("x.txt"), format!("from {i}").as_bytes()).unwrap();
        src.push(dir);
    }
    let dest = to.join("together");
    make_dir(&dest).unwrap();
    assert!(run(Kind::Copy, &src, Some(&dest)).trail().is_empty());
    assert_eq!(list(&dest).unwrap().len(), src.len());
    // moved all together: each is in one place then, and the shelf is told where
    let back = here.join("back");
    std::fs::create_dir(&back).unwrap();
    let mut trail = run(Kind::Move, &src, Some(&back)).trail();
    trail.sort();
    let mut want: Vec<_> = src.iter().map(|s| (s.clone(), back.join(s.file_name().unwrap()))).collect();
    want.sort();
    assert_eq!(trail, want);
    assert!(src[1..].iter().all(|s| stat(s).unwrap_err().kind() == ErrorKind::NotFound) && !src[0].exists());
    for i in 0..all.len() {
        assert_eq!(std::fs::read_to_string(back.join(format!("shelf {i}/x.txt"))).unwrap(), format!("from {i}"));
    }
    run(Kind::Delete, &[dest], None);
    std::fs::remove_dir_all(&here).unwrap();
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_from_one_server_to_another() {
    let all = servers();
    for pair in all.windows(2) {
        let (a, b) = (pair[0].join("across-a"), pair[1].join("across-b"));
        let bytes: Vec<u8> = (0..3_000_000u32).map(|i| (i / 7) as u8).collect();
        make_file(&a, &bytes).unwrap();
        copy(&a, &b, false, &go).unwrap();
        let here = std::env::temp_dir().join(format!("daleris-across-{}", std::process::id()));
        copy(&b, &here, false, &go).unwrap();
        assert!(std::fs::read(&here).unwrap() == bytes);
        std::fs::remove_file(here).unwrap();
        remove(&a, What::File).unwrap();
        remove(&b, What::File).unwrap();
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_file_that_changed_meanwhile_is_not_written_over() {
    on_each("expect", |dir, here| {
        let (at, new) = (dir.join("brief.txt"), here.join("brief.txt"));
        make_file(&at, b"first").unwrap();
        let f = stat(&at).unwrap();
        std::fs::write(&new, "mine").unwrap();
        // as it was: it goes in
        expect(&at, f.len, f.mtime, &f.tag);
        copy(&new, &at, true, &go).unwrap();
        // somebody else's is there now
        remove(&at, What::File).unwrap();
        make_file(&at, b"theirs, longer").unwrap();
        expect(&at, f.len, f.mtime, &f.tag);
        assert!(copy(&new, &at, true, &go).is_err());
        assert_eq!(stat(&at).unwrap().len, 14, "theirs stays");
        assert_eq!(list(dir).unwrap().len(), 1, "and nothing is left beside it");
    });
}

/// The way to a server that is cut after so many bytes, a few times.
fn cut(to: String, after: u64, times: usize) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let left = Arc::new(AtomicUsize::new(times));
        for a in l.incoming().flatten() {
            let Ok(b) = std::net::TcpStream::connect(&to) else { continue };
            let both = Arc::new(AtomicU64::new(0));
            for (mut from, mut into) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                let (both, left) = (both.clone(), left.clone());
                std::thread::spawn(move || {
                    let mut buf = vec![0; 32 << 10];
                    while let Ok(n @ 1..) = io::Read::read(&mut from, &mut buf) {
                        if both.fetch_add(n as u64, Ordering::SeqCst) > after && left.try_update(Ordering::SeqCst, Ordering::SeqCst, |x| x.checked_sub(1)).is_ok() {
                            break;
                        }
                        if into.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = from.shutdown(std::net::Shutdown::Both);
                    let _ = into.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    port
}

/// FTP sends the data over a connection with a port of its own, which `cut` can't be put before. The test servers hang up
/// after five seconds in which nothing moves, as they do on a copy that's been paused.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_ftp_hangs_up() {
    for up in servers() {
        if of(&up).unwrap().0.scheme.most() != 3 {
            continue;
        }
        let file = std::env::temp_dir().join(format!("daleris-stall-{}", std::process::id()));
        std::fs::write(&file, (0..60_000_000u32).map(|i| (i / 11) as u8).collect::<Vec<_>>()).unwrap();
        let back = file.with_extension("back");
        let far = up.join("stalled");
        for (from, to) in [(&file, &far), (&far, &back)] {
            let paused = std::cell::Cell::new(false);
            let pause = |n: u64| {
                if n > 5 << 20 && !paused.replace(true) {
                    std::thread::sleep(Duration::from_secs(12));
                }
                true
            };
            copy(from, to, false, &pause).unwrap_or_else(|e| panic!("{} to {}: {e}", from.display(), to.display()));
            assert!(paused.get());
        }
        assert_eq!(sum(&file), sum(&back), "{}", up.display());
        remove(&far, What::File).unwrap();
        assert!(list(&up).unwrap().iter().all(|f| f.name == "long"), "nothing half done stays behind");
        std::fs::remove_file(&back).unwrap();
        std::fs::remove_file(&file).unwrap();
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_links_and_permissions() {
    use crate::fileops::{Answer, Choice, Job, Kind, Question};
    let all = servers();
    let Some(ssh) = all.iter().find(|p| of(p).unwrap().0.scheme == Scheme::Sftp) else { return };
    let (home, at) = of(ssh).unwrap();
    let here = std::env::temp_dir().join(format!("daleris-links-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    std::fs::write(here.join("new"), "new").unwrap();
    for up in all.iter().filter(|p| !matches!(of(p).unwrap().0.scheme, Scheme::Dav)) {
        let site = of(up).unwrap().0;
        let case = site.address();
        // made by SSH, in the folder all but the web server have
        let dir = home.path(&format!("{at}/links"));
        let same = |n: &str| site.path(&format!("{at}/links/{n}"));
        make_dir(&dir).unwrap();
        make_dir(&dir.join("real")).unwrap();
        make_file(&dir.join("real/keep.txt"), b"precious").unwrap();
        sftp::make_link(&home, "real", &format!("{at}/links/lnk")).unwrap();
        // the link goes, what it leads to stays
        assert_eq!(stat(&same("lnk")).map(|f| (f.what, f.into)).unwrap(), (What::Link, true), "{case}");
        let j = Job::new(Kind::Delete, vec![same("lnk")], None);
        j.run(&|_| Answer::Cancel);
        assert!(j.progress().failed.is_empty(), "{case}: {:?}", j.progress().failed);
        assert!(stat(&dir.join("real/keep.txt")).is_ok(), "{case}: the folder behind the link was emptied");
        assert_eq!(stat(&dir.join("lnk")).unwrap_err().kind(), ErrorKind::NotFound, "{case}");
        // a new file has the permissions of the one it replaces
        for mode in [0o600, 0o755, 0o640] {
            make_file(&dir.join("f"), b"old").unwrap();
            sftp::chmod(&home, &format!("{at}/links/f"), mode).unwrap();
            copy(&here.join("new"), &same("f"), true, &go).unwrap();
            let f = stat(&dir.join("f")).unwrap();
            assert_eq!((f.mode, f.len), (Some(mode), 3), "{case}");
            remove(&dir.join("f"), What::File).unwrap();
        }
        copy(&here.join("new"), &same("usual"), false, &go).unwrap();
        assert_ne!(stat(&dir.join("usual")).unwrap().mode, Some(0o600), "{case}: a new one is as the server has them");
        // a link stays one: its file is written, or where nobody can tell which that is, nothing
        make_file(&dir.join("behind"), b"old").unwrap();
        sftp::make_link(&home, "behind", &format!("{at}/links/to-file")).unwrap();
        let r = copy(&here.join("new"), &same("to-file"), true, &go);
        assert!(stat(&dir.join("to-file")).unwrap().link, "{case}");
        assert_eq!((r.is_ok(), stat(&dir.join("behind")).unwrap().len), if site.scheme == Scheme::Sftp { (true, 3) } else { (false, 3) }, "{case}");
        let mut now = Vec::new();
        look(&home, &mut |s| s.fetch(&format!("{at}/links/behind"), 0, &mut String::new(), &mut |b| { now.extend_from_slice(b); Ok(()) })).unwrap();
        assert_eq!(now, if site.scheme == Scheme::Sftp { b"new" } else { b"old" }, "{case}");
        // the same folder by two addresses: a file moved onto itself stays
        if site != home {
            for (from, to) in [(same("behind"), dir.clone()), (dir.join("behind"), up.join("links"))] {
                let j = Job::new(Kind::Move, vec![from.clone()], Some(to.clone()));
                j.run(&|q| if matches!(q, Question::Conflict { .. }) { Answer::Conflict(Choice::Replace, true) } else { Answer::Skip });
                assert_eq!(j.progress().failed.len(), 1, "{case}");
                // also when lengths and times say nothing
                assert!(carry(&from, &to.join("behind"), true, true, &go).is_err(), "{case}");
                assert_eq!(stat(&dir.join("behind")).unwrap().len, 3, "{case}: the only copy is gone");
            }
        }
        clear(&dir);
        assert!(list(up).unwrap().iter().all(|f| f.name == "long"), "{case}: nothing stays behind");
    }
    std::fs::remove_dir_all(&here).unwrap();
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_many_files_within_one_server() {
    use crate::fileops::{Answer, Job, Kind};
    for up in servers() {
        let case = of(&up).unwrap().0.address();
        let dir = up.join("within");
        make_dir(&dir).unwrap();
        for d in ["a", "b", "c"] {
            make_dir(&dir.join(d)).unwrap();
        }
        for i in 0..40 {
            make_file(&dir.join(format!("a/f{i}")), &vec![7; 300_000]).unwrap();
        }
        // two jobs at once, and a look at the folder all the while
        let run = |to: &str| {
            let j = Arc::new(Job::new(Kind::Copy, vec![dir.join("a")], Some(dir.join(to))));
            let k = j.clone();
            std::thread::spawn(move || k.run(&|_| Answer::Cancel));
            j
        };
        let jobs = [run("b"), run("c")];
        let began = Instant::now();
        while jobs.iter().any(|j| !j.finished()) {
            assert!(began.elapsed() < Duration::from_secs(60), "{case}: it hangs");
            let look = Instant::now();
            list(&dir).unwrap();
            assert!(look.elapsed() < Duration::from_secs(5), "{case}: a look has to wait");
            std::thread::sleep(Duration::from_millis(20));
        }
        for (j, to) in jobs.iter().zip(["b/a", "c/a"]) {
            assert!(j.progress().failed.is_empty() && !j.cancelled(), "{case}");
            assert_eq!(list(&dir.join(to)).unwrap().iter().filter(|f| f.len == 300_000).count(), 40, "{case}");
        }
        println!("two times 40 files within {case} in {:.1} s", began.elapsed().as_secs_f32());
        clear(&dir);
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_slow_or_paused_upload() {
    // longer than a server gets to say something, by pieces and in one pause
    std::thread::scope(|s| {
        for up in servers().into_iter().filter(|p| matches!(of(p).unwrap().0.scheme, Scheme::Dav | Scheme::Sftp)) {
            for paused in [false, true] {
                let up = up.clone();
                s.spawn(move || {
                    let f = std::env::temp_dir().join(format!("daleris-slow-{}-{paused}-{}", of(&up).unwrap().0.scheme.word(), std::process::id()));
                    std::fs::write(&f, vec![1u8; 14 << 20]).unwrap();
                    let once = std::cell::Cell::new(true);
                    let wait = |n: u64| {
                        if !paused {
                            std::thread::sleep(Duration::from_millis(1000));
                        } else if n > 5 << 20 && once.replace(false) {
                            std::thread::sleep(Duration::from_secs(55));
                        }
                        true
                    };
                    let to = up.join(format!("slow-{paused}"));
                    let began = Instant::now();
                    copy(&f, &to, false, &wait).unwrap_or_else(|e| panic!("{} paused {paused}: {e}", to.display()));
                    assert!(began.elapsed() > Duration::from_secs(50));
                    assert_eq!(stat(&to).unwrap().len, 14 << 20);
                    remove(&to, What::File).unwrap();
                    std::fs::remove_file(f).unwrap();
                });
            }
        }
    });
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_file_that_is_gone_goes_back() {
    on_each("gone", |dir, here| {
        let at = dir.join("brief.txt");
        make_file(&at, b"first").unwrap();
        let o = opened::Opened::for_test(at.clone(), here);
        std::fs::write(&o.copy, "mine").unwrap();
        remove(&at, What::File).unwrap();
        assert!(matches!(opened::theirs(&o), Ok(opened::Theirs::Gone)));
        assert!(opened::put_back(&o, &opened::How::Over(o.there.clone())).is_err(), "there's nothing to replace");
        assert_eq!(opened::put_back(&o, &opened::How::Again).unwrap(), at);
        assert_eq!(stat(&at).unwrap().len, 4);
        // somebody put another there meanwhile: that stays
        assert_eq!(opened::put_back(&o, &opened::How::Again).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(list(dir).unwrap().len(), 1);
        // the folders it was in are gone too
        let at = dir.join("a/b/brief.txt");
        make_all(&dir.join("a/b")).unwrap();
        make_file(&at, b"first").unwrap();
        let o = opened::Opened::for_test(at.clone(), here);
        std::fs::write(&o.copy, "mine").unwrap();
        clear(&dir.join("a"));
        assert_eq!(opened::put_back(&o, &opened::How::Again).unwrap(), at);
        assert_eq!(stat(&at).unwrap().len, 4);
    });
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_file_that_is_written_to() {
    let here = std::env::temp_dir().join(format!("daleris-busy-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    for up in servers().into_iter().filter(|p| of(p).unwrap().0.scheme != Scheme::Dav) {
        let site = of(&up).unwrap().0;
        for i in 0..20 {
            copy(&site.path("/home/me/busy/log"), &here.join(format!("log{i}")), true, &go).unwrap_or_else(|e| panic!("{}: {e}", site.address()));
            assert!(std::fs::metadata(here.join(format!("log{i}"))).unwrap().len() > 0);
        }
        // from there to another place on the same server, which has to know the length before
        copy(&site.path("/home/me/busy/log"), &up.join("log"), false, &go).unwrap();
        remove(&up.join("log"), What::File).unwrap();
        if site.scheme == Scheme::Sftp {
            copy(&site.path("/proc/version"), &here.join("version"), false, &go).unwrap();
            assert!(std::fs::read_to_string(here.join("version")).unwrap().starts_with("Linux"));
            copy(&site.path("/proc/version"), &up.join("version"), false, &go).unwrap();
            assert!(stat(&up.join("version")).unwrap().len > 10);
            remove(&up.join("version"), What::File).unwrap();
            assert!(opened::peek(&site.path("/proc/version"), 1 << 20).is_ok_and(|p| std::fs::metadata(p).unwrap().len() > 10));
        }
    }
    std::fs::remove_dir_all(&here).unwrap();
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_somebody_elses_file() {
    let new = std::env::temp_dir().join(format!("daleris-theirs-{}", std::process::id()));
    std::fs::write(&new, "new one").unwrap();
    for up in servers().into_iter().filter(|p| of(p).unwrap().0.scheme != Scheme::Dav) {
        let site = of(&up).unwrap().0;
        let at = |n: &str| site.path(&format!("/home/me/theirs/{n}"));
        for n in ["600", "644", "664", "group"] {
            let e = copy(&new, &at(n), true, &go).expect_err(n).to_string();
            assert!(e.contains("belongs to") || e.contains("gehört"), "{} {n}: {e}", site.address());
            assert_eq!(stat(&at(n)).unwrap().len, 4, "{} {n}", site.address());
        }
        // everybody could write it, and still can
        copy(&new, &at("666"), true, &go).unwrap_or_else(|e| panic!("{}: {e}", site.address()));
        assert_eq!(stat(&at("666")).unwrap().len, 7);
        assert_eq!(list(&site.path("/home/me/theirs")).unwrap().len(), 5, "nothing stays beside them");
    }
    std::fs::remove_file(new).unwrap();
}

/// More of them that only do FTP without TLS, by their port.
fn odd(port: u16) -> Option<Site> {
    let word = std::env::var("DALERIS_TEST_WORD").ok()?;
    let site = Site { scheme: Scheme::FtpPlain, user: "me".into(), host: "plain".into(), port };
    set_access(&site, Access { word: Some(word), ..Default::default() });
    Some(site)
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_servers_that_let_one_in() {
    use crate::fileops::{Answer, Job, Kind};
    for port in [2101, 2123] {
        let Some(site) = odd(port) else { return };
        let here = std::env::temp_dir().join(format!("daleris-once-{}", std::process::id()));
        std::fs::create_dir_all(here.join("few")).unwrap();
        for i in 0..12 {
            std::fs::write(here.join(format!("few/f{i}")), vec![7; 300_000]).unwrap();
        }
        let up = site.path("/home/me/up/once");
        make_dir(&up).unwrap();
        make_dir(&up.join("b")).unwrap();
        // up, from there to another place there, and down again
        for (from, to) in [(here.join("few"), up.clone()), (up.join("few"), up.join("b")), (up.join("b/few"), here.join("back"))] {
            let _ = std::fs::create_dir_all(here.join("back"));
            let j = Job::new(Kind::Copy, vec![from.clone()], Some(to));
            j.run(&|_| Answer::Cancel);
            assert!(j.progress().failed.is_empty() && !j.cancelled(), "{port} {}: {:?} {:?}", from.display(), j.progress().failed, trouble(&site));
        }
        assert_eq!(std::fs::read_dir(here.join("back/few")).unwrap().count(), 12);
        assert!(std::fs::read(here.join("back/few/f3")).unwrap() == vec![7; 300_000]);
        assert!(trouble(&site).is_none() && access(&site).word.is_some());
        assert_eq!(lock(&pool(&site).state).limit, Some(1));
        clear(&up);
        std::fs::remove_dir_all(&here).unwrap();
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_server_without_new_folders() {
    let Some(site) = odd(2122) else { return };
    let new = std::env::temp_dir().join(format!("daleris-nomkd-{}", std::process::id()));
    std::fs::write(&new, "new one").unwrap();
    let up = site.path("/home/me/up");
    assert!(make_dir(&up.join("no")).is_err());
    let home = of(&servers()[0]).unwrap().0;
    for mode in [0o644, 0o600] {
        make_file(&up.join("page.html"), b"old").unwrap();
        sftp::chmod(&home, "/home/me/up/page.html", mode).unwrap();
        copy(&new, &up.join("page.html"), true, &go).unwrap();
        assert_eq!(stat(&home.path("/home/me/up/page.html")).map(|f| (f.len, f.mode)).unwrap(), (7, Some(mode)));
        remove(&up.join("page.html"), What::File).unwrap();
    }
    std::fs::remove_file(new).unwrap();
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_one_place_by_two_addresses() {
    use crate::fileops::{Answer, Choice, Job, Kind, Question};
    let all = servers();
    let Some((home, at)) = all.first().map(|p| of(p).unwrap()) else { return };
    // a folder into itself, straight and further down
    for site in all.iter().skip(1).map(|p| of(p).unwrap().0).filter(|s| s.scheme != Scheme::Dav) {
        let dir = home.path(&format!("{at}/loop"));
        make_all(&dir.join("in/deep")).unwrap();
        make_file(&dir.join("f"), b"one").unwrap();
        for kind in [Kind::Copy, Kind::Move] {
            for to in ["loop", "loop/in", "loop/in/deep"] {
                let j = Job::new(kind, vec![dir.clone()], Some(site.path(&format!("{at}/{to}"))));
                j.run(&|_| Answer::Skip);
                assert_eq!(j.progress().failed.len(), 1, "{} {to}", site.address());
                assert_eq!((list(&dir).unwrap().len(), list(&dir.join("in")).unwrap().len()), (2, 1));
                assert!(list(&dir.join("in/deep")).unwrap().is_empty());
            }
        }
        // beside it is somewhere else, whatever the names say
        make_all(&home.path(&format!("{at}/other/loop"))).unwrap();
        let j = Job::new(Kind::Copy, vec![dir.clone()], Some(site.path(&format!("{at}/other/loop"))));
        j.run(&|_| Answer::Skip);
        assert!(j.progress().failed.is_empty(), "{:?}", j.progress().failed);
        assert!(stat(&home.path(&format!("{at}/other/loop/loop/in/deep"))).is_ok());
        clear(&dir);
        clear(&home.path(&format!("{at}/other")));
    }
    // two places that have the same file: a move that was broken off goes on
    on_each("twice", |dir, here| {
        std::fs::create_dir(here.join("a")).unwrap();
        for n in ["x", "y"] {
            std::fs::write(here.join("a").join(n), "the same").unwrap();
        }
        make_dir(&dir.join("a")).unwrap();
        copy(&here.join("a/x"), &dir.join("a/x"), false, &go).unwrap();
        let j = Job::new(Kind::Move, vec![here.join("a")], Some(dir.to_path_buf()));
        j.run(&|q| if matches!(q, Question::Conflict { .. }) { Answer::Conflict(Choice::Replace, true) } else { Answer::Skip });
        assert!(j.progress().failed.is_empty(), "{:?}", j.progress().failed);
        assert!(!here.join("a").exists());
        assert_eq!(list(&dir.join("a")).unwrap().len(), 2, "and nothing else");
    });
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_many_new_ones_into_a_full_folder() {
    use crate::fileops::{Answer, Job, Kind};
    let here = std::env::temp_dir().join(format!("daleris-full-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    let files: Vec<PathBuf> = (0..200).map(|i| here.join(format!("s{i}"))).collect();
    files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
    for up in servers() {
        let began = Instant::now();
        let to = up.join("long");
        let j = Job::new(Kind::Copy, files.clone(), Some(to.clone()));
        let why = Mutex::new(String::new());
        j.run(&|q| {
            *lock(&why) = format!("{q:?}");
            Answer::Cancel
        });
        assert!(j.progress().failed.is_empty() && !j.cancelled(), "{}: {}", up.display(), lock(&why));
        println!("200 files into 5000 by {} in {:.1} s", of(&up).unwrap().0.address(), began.elapsed().as_secs_f32());
        assert!(began.elapsed() < Duration::from_secs(5), "{}: the folder is listed again and again", up.display());
        assert_eq!(list(&to).unwrap().len(), 5200);
        // once more: each of them is taken now
        let j = Job::new(Kind::Copy, files[..5].to_vec(), Some(to.clone()));
        j.run(&|_| Answer::Skip);
        assert_eq!((list(&to).unwrap().len(), j.progress().skipped), (5200, 5));
        for f in &files {
            remove(&to.join(f.file_name().unwrap()), What::File).unwrap();
        }
    }
    std::fs::remove_dir_all(here).unwrap();
}

/// With `installer/test/servers.sh start cloud`.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_cloud_keeps_what_belongs_to_a_file() {
    let Ok(up) = std::env::var("DALERIS_TEST_CLOUD") else { return println!("without a cloud") };
    let up = PathBuf::from(up);
    let site = of(&up).unwrap().0;
    learn(&[place(&site, "/", true)]);
    assert!(give(&site, "wrong").is_err() && trouble(&site).is_some());
    let top = give(&site, &std::env::var("DALERIS_TEST_WORD").unwrap()).unwrap();
    assert_eq!(site.path(&top), up, "found by itself");
    assert!(store::read(&site.address()).is_some());
    let here = std::env::temp_dir().join(format!("daleris-cloud-{}", std::process::id()));
    std::fs::create_dir_all(&here).unwrap();
    let dir = up.join("shared");
    make_dir(&dir).unwrap();
    let at = dir.join("brief.txt");
    make_file(&at, b"first").unwrap();
    let web = "/remote.php/dav/files/me/shared/brief.txt";
    let id = || {
        let ask = r#"<propfind xmlns="DAV:"><prop><fileid xmlns="http://owncloud.org/ns"/></prop></propfind>"#;
        let (n, x) = dav::ask_it(&site, "PROPFIND", web, &[("Depth", "0")], ask);
        assert_eq!(n, 207);
        x.split("fileid>").nth(1).unwrap().split('<').next().unwrap().to_string()
    };
    let (n, x) = dav::ask_it(&site, "POST", "/ocs/v2.php/apps/files_sharing/api/v1/shares?format=json", &[("Content-Type", "application/x-www-form-urlencoded")], "path=/shared/brief.txt&shareType=3");
    assert_eq!(n, 200, "{x}");
    let token = x.split("\"token\":\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let shared = || dav::ask_it(&site, "GET", &format!("/public.php/dav/files/{token}"), &[("nobody", "")], "");
    let versions = |id: &str| dav::ask_it(&site, "PROPFIND", &format!("/remote.php/dav/versions/me/versions/{id}"), &[("Depth", "1")], "").1.matches("<d:response>").count();
    let first = id();
    assert_eq!(shared(), (200, "first".to_string()));
    let had = versions(&first);
    // replaced from here, put back after it was opened, and from another server
    std::fs::write(here.join("two"), "second one").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    copy(&here.join("two"), &at, true, &go).unwrap();
    assert_eq!((id(), shared()), (first.clone(), (200, "second one".to_string())));
    let age = std::fs::metadata(here.join("two")).unwrap().modified().unwrap();
    assert_eq!(unix_of(stat(&at).unwrap().mtime), age.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), "with its time");
    let o = opened::Opened::for_test(at.clone(), &here);
    std::fs::write(&o.copy, "third time").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    opened::put_back(&o, &opened::How::Over(o.there.clone())).unwrap();
    assert_eq!((id(), shared()), (first.clone(), (200, "third time".to_string())));
    if let Some(other) = servers().first() {
        let from = other.join("for-the-cloud");
        make_file(&from, b"the fourth").unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        copy(&from, &at, true, &go).unwrap();
        remove(&from, What::File).unwrap();
        assert_eq!((id(), shared()), (first.clone(), (200, "the fourth".to_string())));
    }
    assert!(versions(&first) > had, "the old versions are kept: {} and {had}", versions(&first));
    // somebody else saved meanwhile: theirs stays, and it's asked again
    let o = opened::Opened::for_test(at.clone(), &here);
    std::fs::write(&o.copy, "mine").unwrap();
    assert!(matches!(dav::ask_it(&site, "PUT", web, &[], "theirs, in between").0, 200..=204));
    assert_eq!(opened::put_back(&o, &opened::How::Over(o.there.clone())).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert!(matches!(opened::theirs(&o), Ok(opened::Theirs::Changed(_))));
    // also when that happens after the look, which only the server itself can tell
    let was = o.there.clone();
    let r = look(&site, &mut |s| s.put_onto(&of(&at).unwrap().1, (4, 0), &was, false, &mut |_| Ok(0), &mut |_| Ok(())));
    assert!(r.is_err());
    assert_eq!(shared(), (200, "theirs, in between".to_string()));
    assert_eq!(list(&dir).unwrap().len(), 1, "nothing lies beside it");
    clear(&dir);
    std::fs::remove_dir_all(&here).unwrap();
}

/// SFTP and WebDAV, which have only one connection to cut.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_a_cut_connection() {
    for up in servers() {
        let (site, at) = of(&up).unwrap();
        if site.scheme.most() == 3 {
            continue;
        }
        let file = std::env::temp_dir().join(format!("daleris-cut-{}", std::process::id()));
        std::fs::write(&file, (0..30_000_000u32).map(|i| (i / 11) as u8).collect::<Vec<_>>()).unwrap();
        let through = |times: usize| {
            let far = Site { host: "127.0.0.1".into(), port: cut(format!("{}:{}", site.host, site.port), 9 << 20, times), ..site.clone() };
            set_access(&far, access(&site));
            for _ in 0..2 {
                if let Err(e) = try_out(&far, &at) {
                    match trouble_in(&e) {
                        Some(Trouble::NewHost { line, .. }) => hosts::learn(line).unwrap(),
                        Some(Trouble::Certificate { print, .. }) => set_access(&far, Access { pin: Some(print.clone()), ..access(&site) }),
                        t => panic!("{t:?} {e}"),
                    }
                }
            }
            far.path(&at)
        };
        // once: it goes on by itself
        copy(&file, &through(1).join("cut up"), false, &go).unwrap();
        let back = file.with_extension("back");
        copy(&through(1).join("cut up"), &back, false, &go).unwrap();
        assert_eq!(sum(&file), sum(&back));
        std::fs::remove_file(&back).unwrap();
        // again and again: it fails, and the real name never holds half of it
        let bad = through(1000);
        if site.scheme != Scheme::Sftp {
            assert!(copy(&file, &bad.join("cut never"), false, &go).is_err());
        }
        assert_eq!(stat(&up.join("cut never")).unwrap_err().kind(), ErrorKind::NotFound);
        remove(&up.join("cut up"), What::File).unwrap();
        std::fs::remove_file(&file).unwrap();
    }
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_strangers_are_not_let_in() {
    for up in servers() {
        let (site, at) = of(&up).unwrap();
        let known = access(&site);
        // one that's only known by its number has no other name: its key is forgotten instead
        let numbered = site.host.parse::<std::net::IpAddr>().is_ok();
        let by = |more: &str| if numbered { site.clone() } else { Site { host: format!("{}-{more}", site.host), ..site.clone() } };
        let fresh = |a: Access| {
            // the same server by another name counts as another
            let s = by("alias");
            if numbered && s.scheme == Scheme::Sftp {
                hosts::forget();
            }
            set_access(&s, a);
            (try_out(&s, &at).map_err(|e| trouble_in(&e).cloned()), s)
        };
        let first = fresh(Access { word: known.word.clone(), ..Default::default() }).0;
        let line = if let Err(Some(Trouble::NewHost { line, .. })) = &first { line.clone() } else { String::new() };
        match (site.scheme, first) {
            (Scheme::Sftp, Err(Some(Trouble::NewHost { .. }))) | (Scheme::FtpExplicit | Scheme::FtpImplicit | Scheme::Dav, Err(Some(Trouble::Certificate { other: false, .. }))) | (Scheme::FtpPlain | Scheme::DavPlain, Ok(_)) => {}
            (_, other) => panic!("{}: {other:?}", site.address()),
        }
        if site.scheme == Scheme::Sftp {
            // a key it doesn't have, in the place of its own
            let s = by("other");
            hosts::learn(&format!("{} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ", if s.port == 22 { s.host.clone() } else { format!("[{}]:{}", s.host, s.port) })).unwrap();
            set_access(&s, known.clone());
            assert!(matches!(trouble_in(&try_out(&s, &at).unwrap_err()), Some(Trouble::OtherHost { .. })));
            if numbered {
                hosts::forget();
                hosts::learn(&line).unwrap();
            }
        }
        // a certificate that isn't the one someone said yes to
        if known.pin.is_some() {
            let (r, _) = fresh(Access { pin: Some("00:11".into()), ..known.clone() });
            assert!(matches!(r, Err(Some(Trouble::Certificate { other: true, .. }))));
        }
        let bad = Site { user: "nobody".into(), ..site.clone() };
        set_access(&bad, Access { word: Some("wrong".into()), ..known.clone() });
        assert!(matches!(trouble_in(&try_out(&bad, &at).unwrap_err()), Some(Trouble::SignIn { wrong: true })), "{}", site.address());
        assert_eq!(entries(&bad.path(&at)).unwrap_err().kind, FailKind::SignIn);
        set_access(&site, known);
        assert!(try_out(&site, &at).is_ok());
    }
}

/// Names that Windows can't have: they're listed, copied here under one it can, and what was opened goes back to the
/// real one.
#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_names_not_every_system_has() {
    use crate::fileops::{Answer, Job, Kind};
    const ODD: [&str; 12] = ["16:32 a.txt", "back\\slash.txt", "what?.txt", "st*r.txt", "<a|b>\".txt", "dot at the end.", "space at the end ", " space before", "CON", "nul.txt", "a.txt:stream", "caf\u{e9} \u{1F600}.txt"];
    on_each("odd", |dir, here| {
        for n in ODD {
            let at = dir.join(name(n.as_bytes()).unwrap());
            make_file(&at, n.as_bytes()).unwrap_or_else(|e| panic!("{n}: {e}"));
            assert_eq!(stat(&at).unwrap().len, n.len() as u64, "{n}");
        }
        let listed = list(dir).unwrap();
        assert_eq!(listed.len(), ODD.len());
        for n in ODD {
            let f = listed.iter().find(|f| raw(&f.name) == n.as_bytes()).unwrap_or_else(|| panic!("{n} isn't listed"));
            let e = f.entry();
            assert_eq!(e.name.as_ref(), n, "as it's shown");
            // as the list puts the path together
            let at = dir.join(e.raw.as_ref().map_or_else(|| std::ffi::OsString::from(e.name.as_ref()), |r| std::ffi::OsString::from(r.clone())));
            assert_eq!(stat(&at).unwrap().len, n.len() as u64, "{n}");
            // opened, changed and put back
            let o = opened::begin(&at).unwrap();
            let j = Job::new(Kind::Copy, vec![at.clone()], o.copy.parent().map(Path::to_path_buf));
            j.run(&|_| Answer::Cancel);
            assert!(opened::watch(o.clone()), "{n}: {:?}", j.progress().failed);
            assert_eq!(std::fs::read(&o.copy).unwrap(), n.as_bytes(), "{n}");
            std::fs::write(&o.copy, "changed").unwrap();
            opened::put_back(&o, &opened::How::Over(o.there.clone())).unwrap();
            assert_eq!(stat(&at).unwrap().len, 7, "{n}");
        }
        assert_eq!(list(dir).unwrap().len(), ODD.len(), "each under its own name");
        // all of them at once, with the folder they're in
        let j = Job::new(Kind::Copy, vec![dir.to_path_buf()], Some(here.to_path_buf()));
        j.run(&|_| Answer::Cancel);
        assert!(j.progress().failed.is_empty(), "{:?}", j.progress().failed);
        let got: Vec<_> = std::fs::read_dir(here.join(dir.file_name().unwrap())).unwrap().map(|e| e.unwrap().path()).collect();
        assert!(got.len() == ODD.len() && got.iter().all(|p| std::fs::read(p).unwrap() == b"changed"), "{got:?}");
    });
}

#[test]
#[ignore = "needs the servers of installer/test/servers.sh"]
fn live_with_a_key_file() {
    let (Ok(key), Some(up)) = (std::env::var("DALERIS_TEST_KEY"), servers().into_iter().find(|p| p.starts_with("sftp:/"))) else { return };
    let (site, at) = of(&up).unwrap();
    let old = access(&site);
    let with = |word: Option<&str>| {
        set_access(&site, Access { word: word.map(Into::into), key: Some(p(&key)), ..Default::default() });
        try_out(&site, &at).map_err(|e| trouble_in(&e).cloned())
    };
    assert_eq!(with(None), Err(Some(Trouble::KeyLocked { wrong: false })));
    assert_eq!(with(Some("wrong")), Err(Some(Trouble::KeyLocked { wrong: true })));
    assert_eq!(with(Some("open sesame")), Ok(at.clone()));
    set_access(&site, old);
}
