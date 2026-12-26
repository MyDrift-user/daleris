//! The process that does the downloads, `daleris --downloads`. What's to do and how far it is: see `download`.
//!
//! The system's curl does the fetching, one for each connection, as it knows the PC's proxy and certificates. A file is
//! cut into pieces, one for each connection; one that's through takes half of the largest piece that's left, so no slow
//! one is waited for at the end. What's still missing is written down only once the rest is safely on the disk.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::download::{list_dir, write, Go, Now, State, Want};
use crate::i18n::tr;
use crate::util::Kind;

/// What the person set.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub folder: PathBuf,
    /// into a folder in it for the kind of file
    pub by_type: bool,
    pub at_once: usize,
    pub connections: usize,
    /// bytes a second for all together, 0 for no limit
    pub limit: u64,
}

/// A piece isn't cut in two below this: starting a connection takes longer than fetching the rest.
const LEAST: u64 = 1 << 20;
/// How often what's fetched is put safely on the disk and written down.
const SAVED: Duration = Duration::from_secs(3);
/// How often a connection that breaks off is tried again without a byte in between.
const TRIES: u32 = 6;
/// The same for a server that says it's busy or was asked too often: it only wants some time.
const PATIENT: u32 = 14;

// ---------------------------------------------------------------- the process

fn lock_file() -> std::io::Result<std::fs::File> {
    let d = list_dir().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&d)?;
    std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(d.join("lock"))
}

/// Starts that process if there's something to do and none is running. Touches the disk.
pub fn see_to_it() -> std::io::Result<()> {
    if cfg!(test) || std::env::var_os("DALERIS_TEST_DOWNLOADS_DIR").is_some_and(|_| std::env::var_os("DALERIS_TEST_FETCH").is_none()) {
        return Ok(());
    }
    // whoever has the lock does it, and looks at the list again before letting go
    match lock_file()?.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    let me = std::env::current_exe()?;
    let start = |_apart: bool| {
        let mut c = std::process::Command::new(&me);
        c.arg("--downloads").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // a browser that hands a download over ends its helper afterwards, with all that one started
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, if _apart { windows::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB.0 } else { 0 });
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        c.spawn().map(drop)
    };
    // refused where the job doesn't allow it
    start(true).or_else(|_| start(false))
}

/// Whether there's a download nobody is at although there should be, as after a restart of the PC.
pub fn waiting(all: &[(Want, Now)]) -> bool {
    all.iter().any(|(w, n)| w.go == Go::Remove || w.go == Go::Run && open(w, n) || w.go == Go::Pause && matches!(n.state, State::Queued | State::Running))
}

/// Whether there's still something to fetch.
fn open(w: &Want, n: &Now) -> bool {
    match n.state {
        State::Done => false,
        State::Failed => w.tries > n.tries,
        _ => true,
    }
}

/// `daleris --downloads`: does what's in the list, and ends once there's nothing left to do.
pub fn serve(rules: impl Fn() -> Rules) {
    let Ok(lock) = lock_file() else { return };
    // two started at the same moment: one goes
    if lock.try_lock().is_err() {
        return;
    }
    let Some(dir) = list_dir() else { return };
    let mut doing: HashMap<String, (Arc<Hold>, std::thread::JoinHandle<()>)> = HashMap::new();
    let limit = Arc::new(Limit::default());
    let mut idle = Instant::now();
    let mut now_rules = rules();
    let mut looked = Instant::now();
    loop {
        if looked.elapsed() > Duration::from_secs(2) {
            (now_rules, looked) = (rules(), Instant::now());
        }
        limit.rate.store(now_rules.limit, Relaxed);
        doing.retain(|_, (_, t)| !t.is_finished());
        // the oldest first
        let mut all = crate::download::list();
        all.reverse();
        for (w, n) in &all {
            let at = dir.join(format!("{}.now", w.id));
            match w.go {
                Go::Run => {
                    if let Some((h, _)) = doing.get(&w.id) {
                        h.keep.store(now_rules.connections as u64, Relaxed);
                    } else if open(w, n) && doing.len() < now_rules.at_once.max(1) {
                        let hold = Arc::new(Hold::default());
                        hold.keep.store(now_rules.connections as u64, Relaxed);
                        let id = w.id.clone();
                        let (w, n, h, l, r) = (w.clone(), n.clone(), hold.clone(), limit.clone(), now_rules.clone());
                        let job = std::thread::Builder::new().name("download".into()).spawn(move || one(&w, n, &at, &h, &l, &r));
                        if let Ok(job) = job {
                            doing.insert(id, (hold, job));
                        }
                    } else if open(w, n) && n.state != State::Queued {
                        let _ = write(&at, &Now { state: State::Queued, speed: 0, connections: 0, ..n.clone() }.lines());
                    }
                }
                Go::Pause | Go::Remove => {
                    if let Some((h, _)) = doing.get(&w.id) {
                        h.halt();
                    } else if w.go == Go::Remove {
                        if n.state != State::Done && !n.part.as_os_str().is_empty() {
                            let _ = std::fs::remove_file(&n.part);
                        }
                        let _ = std::fs::remove_file(&at);
                        let _ = std::fs::remove_file(at.with_extension("want"));
                    } else if matches!(n.state, State::Queued | State::Running) {
                        let _ = write(&at, &Now { state: State::Paused, speed: 0, connections: 0, ..n.clone() }.lines());
                    }
                }
            }
        }
        if !doing.is_empty() || waiting(&all) {
            idle = Instant::now();
        } else if idle.elapsed() > Duration::from_secs(5) {
            // whoever adds one now finds the lock taken, so the list is looked at once more without it
            drop(lock);
            if waiting(&crate::download::list()) {
                let _ = see_to_it();
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ---------------------------------------------------------------- one download

/// What the process tells the threads of one download.
#[derive(Default)]
struct Hold {
    stop: AtomicBool,
    /// how many connections it may have
    keep: AtomicU64,
    kids: Mutex<Vec<Arc<Mutex<Child>>>>,
}

impl Hold {
    /// A connection can wait a long time for a server that says nothing, so it's ended rather than asked.
    fn halt(&self) {
        self.stop.store(true, Relaxed);
        self.kids.lock().unwrap_or_else(PoisonError::into_inner).drain(..).for_each(|k| kill(&k));
    }
}

fn kill(k: &Mutex<Child>) {
    let mut k = k.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = k.kill();
    let _ = k.wait();
}

/// How fast all downloads together may be.
#[derive(Default)]
struct Limit {
    rate: AtomicU64,
    left: Mutex<Option<(Instant, f64)>>,
}

impl Limit {
    fn chunk(&self) -> usize {
        match self.rate.load(Relaxed) {
            0 => 128 << 10,
            r => (r / 20).clamp(1 << 10, 64 << 10) as usize,
        }
    }

    /// Waits until `n` more bytes are within the limit.
    fn take(&self, n: usize, hold: &Hold) {
        loop {
            let rate = self.rate.load(Relaxed) as f64;
            if rate == 0.0 || hold.stop.load(Relaxed) {
                return;
            }
            {
                let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
                let (at, had) = left.unwrap_or((Instant::now(), 0.0));
                // what wasn't used is kept for a quarter of a second at the most
                let has = (had + at.elapsed().as_secs_f64() * rate).min(rate / 4.0);
                let may = has >= 0.0;
                *left = Some((Instant::now(), if may { has - n as f64 } else { has }));
                if may {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

/// Why a connection ended early.
#[derive(Debug)]
enum Fault {
    Stopped,
    /// worth another try
    Again(String),
    /// the server has too much to do, or was asked too often; with the seconds it wants left alone
    Busy(String, u64),
    Never(String),
    /// it's another file now, or the server can't go on in the middle
    Afresh,
}

/// Why a download did.
enum End {
    Stopped,
    Failed(String),
    Afresh,
}

/// What a server says before the file.
#[derive(Debug, Default, PartialEq)]
struct Head {
    status: u32,
    /// of the whole file, 0 when it isn't said
    size: u64,
    /// it can begin in the middle
    ranges: bool,
    tag: String,
    name: String,
    /// where it led to
    url: String,
    page: bool,
    /// seconds to leave it alone
    wait: u64,
}

/// A piece: the next byte to fetch, and the one after its last.
type Piece = Arc<Mutex<(u64, u64)>>;

fn peek(p: &Piece) -> (u64, u64) {
    *p.lock().unwrap_or_else(PoisonError::into_inner)
}

fn one(w: &Want, mut now: Now, at: &Path, hold: &Arc<Hold>, limit: &Arc<Limit>, rules: &Rules) {
    (now.state, now.speed, now.connections) = (State::Running, 0, 0);
    now.error.clear();
    let _ = write(at, &now.lines());
    let mut alone = false;
    let mut end = End::Afresh;
    for _ in 0..3 {
        end = match all_of_it(w, &mut now, at, hold, limit, rules, alone) {
            Ok(()) => {
                let _ = write(at, &now.lines());
                return;
            }
            Err(End::Afresh) => {
                let _ = std::fs::remove_file(&now.part);
                (now.rest, now.got, now.resumes) = (Vec::new(), 0, false);
                now.part = PathBuf::new();
                // the simplest way, if it didn't go in pieces
                alone = true;
                End::Afresh
            }
            Err(e) => {
                end = e;
                break;
            }
        };
    }
    (now.speed, now.connections) = (0, 0);
    match end {
        End::Stopped => now.state = State::Paused,
        End::Failed(why) => (now.state, now.error, now.tries, now.ended) = (State::Failed, why, w.tries, crate::history::now()),
        End::Afresh => (now.state, now.error, now.tries, now.ended) = (State::Failed, tr("The file on the server keeps changing").into(), w.tries, crate::history::now()),
    }
    let _ = write(at, &now.lines());
}

fn all_of_it(w: &Want, now: &mut Now, at: &Path, hold: &Arc<Hold>, limit: &Arc<Limit>, rules: &Rules, alone: bool) -> Result<(), End> {
    let disk = |e: std::io::Error| End::Failed(e.to_string());
    let (tx, rx) = channel::<(usize, u64, Result<(), Fault>)>();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut busy: Vec<bool> = Vec::new();
    let mut fails: Vec<(u32, Instant)> = Vec::new();
    let mut active = 0usize;
    // a server that refuses one more connection isn't asked for as many again
    let mut most = if alone { 1 } else { usize::MAX };

    let goes_on = now.resumes && now.size > 0 && !now.rest.is_empty() && now.rest.iter().all(|(a, b)| a < b && *b <= now.size) && std::fs::metadata(&now.part).is_ok_and(|m| m.len() == now.size);
    if goes_on {
        for &(a, b) in &now.rest {
            pieces.push(Arc::new(Mutex::new((a, b))));
        }
    } else {
        if !now.part.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&now.part);
        }
        // the first connection says what the file is, and then fetches it from the start
        let mut n = 0;
        let (kid, body, head) = loop {
            match connect(w, (!alone).then_some((0, None)), hold) {
                Ok(c) => break c,
                Err(Fault::Stopped) => return Err(End::Stopped),
                Err(Fault::Never(m)) => return Err(End::Failed(m)),
                Err(Fault::Afresh) => return Err(End::Afresh),
                Err(f @ (Fault::Again(_) | Fault::Busy(..))) => {
                    n += 1;
                    let (m, tries, wait) = match f {
                        Fault::Busy(m, wait) => (m, PATIENT, wait),
                        Fault::Again(m) => (m, TRIES, 0),
                        _ => unreachable!(),
                    };
                    if n >= tries {
                        return Err(End::Failed(m));
                    }
                    rest_a_while(pause(n).max(Duration::from_secs(wait)), hold)?;
                }
            }
        };
        let name = clean_name(&[w.name.as_str(), &head.name, &name_in(&head.url), &name_in(&w.url)].into_iter().find(|n| !n.trim().is_empty()).map_or_else(String::new, str::to_string));
        let ext = crate::util::ext_of(&name, false);
        if head.page && !ext.is_empty() && !matches!(ext.as_str(), "html" | "htm" | "xhtml" | "mhtml" | "php" | "asp" | "aspx") && !w.name.is_empty() {
            kill(&kid);
            return Err(End::Failed(tr("The site sent a page instead of the file. It may want a login first").into()));
        }
        let folder = if w.folder.as_os_str().is_empty() { if rules.by_type { rules.folder.join(folder_for(&ext)) } else { rules.folder.clone() } } else { w.folder.clone() };
        let made = std::fs::create_dir_all(&folder).and_then(|()| claim(&folder, &name)).and_then(|(file, part, f)| {
            if head.size > 0 {
                sparse(&f);
                f.set_len(head.size)?;
            }
            Ok((file, part))
        });
        (now.file, now.part) = match made {
            Ok(m) => m,
            Err(e) => {
                kill(&kid);
                return Err(disk(e));
            }
        };
        (now.size, now.resumes, now.tag) = (head.size, head.ranges && head.size > 0, head.tag.clone());
        now.rest = if now.resumes { vec![(0, now.size)] } else { Vec::new() };
        let p: Piece = Arc::new(Mutex::new((0, if head.size > 0 { head.size } else { u64::MAX })));
        pieces.push(p.clone());
        busy.push(true);
        active = 1;
        let (tx, part, hold, limit) = (tx.clone(), now.part.clone(), hold.clone(), limit.clone());
        spawn(move || {
            let r = pull(&kid, body, &part, &p, &hold, &limit);
            kill(&kid);
            let _ = tx.send((0, 0, r));
        });
    }
    busy.resize(pieces.len(), false);
    fails.resize(pieces.len(), (0, Instant::now()));

    let mut saved = Instant::now();
    let mut told = Instant::now() - SAVED;
    let mut path: std::collections::VecDeque<(Instant, u64)> = Default::default();
    loop {
        // as many connections as may be, the missing pieces first, then halves of the largest one
        let keep = (hold.keep.load(Relaxed).max(1) as usize).min(most);
        while active < keep && !hold.stop.load(Relaxed) {
            let next = (0..pieces.len()).find(|&i| !busy[i] && fails[i].1 <= Instant::now() && { let (a, b) = peek(&pieces[i]); a < b });
            let i = match next {
                Some(i) => i,
                None if now.resumes => {
                    let Some(p) = halve(&pieces, now.speed) else { break };
                    pieces.push(p);
                    busy.push(false);
                    fails.push((0, Instant::now()));
                    pieces.len() - 1
                }
                None => break,
            };
            busy[i] = true;
            active += 1;
            let (from, _) = peek(&pieces[i]);
            let (w, p, tag, size, part) = (w.clone(), pieces[i].clone(), now.tag.clone(), now.size, now.part.clone());
            let (tx, hold, limit) = (tx.clone(), hold.clone(), limit.clone());
            spawn(move || {
                let r = go_on(&w, &p, &tag, size, &part, &hold, &limit);
                let _ = tx.send((i, from, r));
            });
        }
        if active == 0 && (hold.stop.load(Relaxed) || pieces.iter().all(|p| { let (a, b) = peek(p); a >= b })) {
            break;
        }

        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok((i, from, r)) => {
                (busy[i], active) = (false, active - 1);
                let (a, _) = peek(&pieces[i]);
                match r {
                    Ok(()) | Err(Fault::Stopped) => {}
                    Err(_) if hold.stop.load(Relaxed) => {}
                    // without pieces there's no going on in the middle
                    Err(Fault::Again(m) | Fault::Busy(m, _)) if !now.resumes => {
                        fails[i].0 += 1;
                        if fails[i].0 >= 2 {
                            return Err(End::Failed(m));
                        }
                        rest_a_while(pause(2), hold)?;
                        return Err(End::Afresh);
                    }
                    Err(Fault::Again(m) | Fault::Never(m)) if active > 0 => {
                        log::info!("a download goes on with {active} connections: {m}");
                        most = most.min(active);
                        fails[i].1 = Instant::now() + Duration::from_secs(2);
                    }
                    // it goes on with those it has, or with one once the server had its rest
                    Err(Fault::Busy(m, wait)) => {
                        log::info!("a download goes on with {active} connections: {m}");
                        most = most.min(active.max(1));
                        fails[i].0 = if a > from || active > 0 { 1 } else { fails[i].0 + 1 };
                        if fails[i].0 >= PATIENT {
                            save(now, &pieces, at);
                            return Err(End::Failed(m));
                        }
                        fails[i].1 = Instant::now() + pause(fails[i].0).max(Duration::from_secs(wait));
                    }
                    Err(Fault::Again(m)) => {
                        fails[i].0 = if a > from { 1 } else { fails[i].0 + 1 };
                        if fails[i].0 >= TRIES {
                            save(now, &pieces, at);
                            return Err(End::Failed(m));
                        }
                        fails[i].1 = Instant::now() + pause(fails[i].0);
                    }
                    Err(Fault::Never(m)) => {
                        save(now, &pieces, at);
                        return Err(End::Failed(m));
                    }
                    Err(Fault::Afresh) => {
                        hold.kids.lock().unwrap_or_else(PoisonError::into_inner).drain(..).for_each(|k| kill(&k));
                        while active > 0 && rx.recv_timeout(Duration::from_secs(10)).is_ok() {
                            active -= 1;
                        }
                        return Err(End::Afresh);
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => unreachable!("this end keeps a sender"),
        }

        if told.elapsed() >= Duration::from_millis(500) {
            told = Instant::now();
            now.got = if now.size > 0 { now.size - pieces.iter().map(|p| { let (a, b) = peek(p); b.saturating_sub(a) }).sum::<u64>().min(now.size) } else { peek(&pieces[0]).0 };
            path.push_back((told, now.got));
            while path.len() > 2 && path[1].0.elapsed() > Duration::from_secs(3) {
                path.pop_front();
            }
            let (then, had) = path[0];
            now.speed = (now.got.saturating_sub(had) as f64 / then.elapsed().as_secs_f64().max(0.5)) as u64;
            now.connections = active as u32;
            if now.resumes && saved.elapsed() >= SAVED {
                saved = Instant::now();
                save(now, &pieces, at);
            } else {
                let _ = write(at, &now.lines());
            }
        }
    }
    if hold.stop.load(Relaxed) && pieces.iter().any(|p| { let (a, b) = peek(p); a < b }) {
        save(now, &pieces, at);
        return Err(End::Stopped);
    }
    finish(w, now, at)
}

/// Puts what's there safely on the disk, and only then writes down what's missing.
fn save(now: &mut Now, pieces: &[Piece], at: &Path) {
    if now.resumes {
        let rest: Vec<(u64, u64)> = pieces.iter().map(peek).filter(|(a, b)| a < b).collect();
        if std::fs::OpenOptions::new().write(true).open(&now.part).and_then(|f| f.sync_data()).is_ok() {
            now.got = now.size - rest.iter().map(|(a, b)| b - a).sum::<u64>().min(now.size);
            now.rest = rest;
        }
    }
    let _ = write(at, &now.lines());
}

/// Takes half of what's left of the largest piece for a piece of its own.
/// Not of one that's through in a few seconds anyway: some servers count how often they're asked.
fn halve(pieces: &[Piece], speed: u64) -> Option<Piece> {
    let p = pieces.iter().max_by_key(|p| { let (a, b) = peek(p); b.saturating_sub(a) })?;
    let mut p = p.lock().unwrap_or_else(PoisonError::into_inner);
    let (a, b) = *p;
    if b.saturating_sub(a) < (2 * LEAST).max(speed.saturating_mul(3)) {
        return None;
    }
    let mid = a + (b - a) / 2;
    p.1 = mid;
    Some(Arc::new(Mutex::new((mid, b))))
}

fn pause(n: u32) -> Duration {
    if cfg!(test) { Duration::from_millis(20) } else { Duration::from_secs(1 << n.min(5)) }
}

fn rest_a_while(d: Duration, hold: &Hold) -> Result<(), End> {
    let until = Instant::now() + d;
    while Instant::now() < until {
        if hold.stop.load(Relaxed) {
            return Err(End::Stopped);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn spawn(job: impl FnOnce() + Send + 'static) {
    crate::bg::spawn("connection", job);
}

// ---------------------------------------------------------------- one connection

type Body = BufReader<std::process::ChildStdout>;

/// Fetches a piece from where it is to its end.
fn go_on(w: &Want, p: &Piece, tag: &str, size: u64, part: &Path, hold: &Hold, limit: &Limit) -> Result<(), Fault> {
    let (a, b) = peek(p);
    let (kid, body, head) = connect(w, Some((a, Some(b))), hold)?;
    // a server without pieces sends all of it from the start, and a file that changed isn't glued to the old one
    let r = if head.status != 206 || head.size != size || head.tag != tag { Err(Fault::Afresh) } else { pull(&kid, body, part, p, hold, limit) };
    kill(&kid);
    r
}

/// Writes down what comes in, as long as it's this piece's: its end moves nearer when another connection takes over half.
fn pull(kid: &Mutex<Child>, mut body: Body, part: &Path, p: &Piece, hold: &Hold, limit: &Limit) -> Result<(), Fault> {
    let disk = |e: std::io::Error| Fault::Never(e.to_string());
    let mut f = std::fs::OpenOptions::new().write(true).open(part).map_err(disk)?;
    f.seek(SeekFrom::Start(peek(p).0)).map_err(disk)?;
    let mut buf = vec![0u8; 128 << 10];
    loop {
        if hold.stop.load(Relaxed) {
            return Err(Fault::Stopped);
        }
        let n = body.read(&mut buf[..limit.chunk()]).unwrap_or(0);
        let (a, b) = peek(p);
        if a >= b {
            return Ok(());
        }
        if n == 0 {
            break;
        }
        limit.take(n, hold);
        let n = n.min((b - a).min(usize::MAX as u64) as usize);
        f.write_all(&buf[..n]).map_err(disk)?;
        let mut p = p.lock().unwrap_or_else(PoisonError::into_inner);
        p.0 += n as u64;
        if p.0 >= p.1 {
            return Ok(());
        }
    }
    if hold.stop.load(Relaxed) {
        return Err(Fault::Stopped);
    }
    // nothing more came: that's the end only where nobody said how much there is, and curl has nothing to say about it
    let (ok, why) = parting(kid);
    let mut p = p.lock().unwrap_or_else(PoisonError::into_inner);
    if ok && p.1 == u64::MAX {
        p.1 = p.0;
        return Ok(());
    }
    Err(Fault::Again(if why.is_empty() { tr("The connection broke off").into() } else { why }))
}

/// How a curl that said all it had to say ended, and its words for what went wrong.
fn parting(kid: &Mutex<Child>) -> (bool, String) {
    let mut k = kid.lock().unwrap_or_else(PoisonError::into_inner);
    let mut why = String::new();
    if let Some(e) = k.stderr.take() {
        let _ = e.take(2000).read_to_string(&mut why);
    }
    let ok = k.wait().is_ok_and(|s| s.success());
    let why = why.lines().last().unwrap_or_default().trim();
    // "curl: (6) Could not resolve host: example.org"
    (ok, why.split_once(") ").map_or(why, |w| w.1).to_string())
}

/// Asks for the file, or a piece of it from one byte to the one before another, and reads what the server says about it.
fn connect(w: &Want, piece: Option<(u64, Option<u64>)>, hold: &Hold) -> Result<(Arc<Mutex<Child>>, Body, Head), Fault> {
    let said = |e: std::io::Error| Fault::Never(trf!("Couldn't run curl: {error}", error = e));
    let mut c = crate::update::hidden(crate::update::system_tool("curl"));
    // -q: not the person's own .curlrc. The rest goes by stdin, as anybody on the PC can read a command line
    c.args(["-q", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut kid = c.spawn().map_err(said)?;
    if let Some(mut i) = kid.stdin.take() {
        let _ = i.write_all(config(w, piece).as_bytes());
    }
    let mut body = BufReader::with_capacity(128 << 10, kid.stdout.take().expect("piped"));
    let kid = Arc::new(Mutex::new(kid));
    {
        let mut kids = hold.kids.lock().unwrap_or_else(PoisonError::into_inner);
        kids.retain(|k| k.try_lock().map_or(true, |mut k| matches!(k.try_wait(), Ok(None))));
        kids.push(kid.clone());
    }
    if hold.stop.load(Relaxed) {
        kill(&kid);
        return Err(Fault::Stopped);
    }
    let Some(head) = read_head(&mut body) else {
        let (_, why) = parting(&kid);
        if hold.stop.load(Relaxed) {
            return Err(Fault::Stopped);
        }
        let code = kid.lock().unwrap_or_else(PoisonError::into_inner).wait().ok().and_then(|s| s.code());
        let why = if why.is_empty() { tr("The server didn't answer").into() } else { why };
        // an address that is none, or a server that can't prove who it is, won't be better next time
        return Err(if matches!(code, Some(1 | 3 | 47 | 51 | 58 | 60 | 77 | 83 | 90)) { Fault::Never(why) } else { Fault::Again(why) });
    };
    let bad = match head.status {
        200 | 206 => return Ok((kid, body, head)),
        416 => Fault::Afresh,
        401 | 403 | 407 => Fault::Never(trf!("The site refused it ({status}). It may want a login first", status = head.status)),
        404 | 410 => Fault::Never(trf!("The file isn't there any more ({status})", status = head.status)),
        s @ (429 | 503) => Fault::Busy(trf!("The server can't send it now ({status})", status = s), head.wait.min(300)),
        s @ (408 | 425 | 500..=599) => Fault::Again(trf!("The server can't send it now ({status})", status = s)),
        s => Fault::Never(trf!("The server didn't send it ({status})", status = s)),
    };
    kill(&kid);
    Err(bad)
}

/// What curl is told. Every text is quoted, and none can hold a line of its own.
fn config(w: &Want, piece: Option<(u64, Option<u64>)>) -> String {
    let q = |s: &str| format!("\"{}\"", s.chars().filter(|c| !c.is_control()).flat_map(|c| if matches!(c, '"' | '\\') { vec!['\\', c] } else { vec![c] }).collect::<String>());
    let mut c = format!("url = {}\n", q(&w.url));
    if let Some((from, to)) = piece {
        c += &format!("range = \"{from}-{}\"\n", to.map_or(String::new(), |t| (t - 1).to_string()));
    }
    c += "silent\nshow-error\nlocation\nmax-redirs = 20\ngloboff\nproto = \"=http,https\"\nproto-redir = \"=http,https\"\nconnect-timeout = 20\nspeed-limit = 1\nspeed-time = 90\ninclude\nsuppress-connect-headers\n";
    let agent = if w.agent.is_empty() { concat!("Daleris/", env!("CARGO_PKG_VERSION")) } else { &w.agent }; // i18n-ignore: a program's name for servers
    c += &format!("user-agent = {}\n", q(agent));
    if crate::download::is_web(&w.referrer) {
        c += &format!("referer = {}\n", q(&w.referrer));
    }
    if !w.cookies.is_empty() {
        // as a header curl keeps it from any other site it's sent on to
        c += &format!("header = {}\n", q(&format!("Cookie: {}", w.cookies))); // i18n-ignore: a header
    }
    c
}

/// The headers of the last answer: the ones before it only led there.
fn read_head(body: &mut impl BufRead) -> Option<Head> {
    let mut url = String::new();
    let mut read = 0usize;
    loop {
        let mut h = Head { url: url.clone(), ..Default::default() };
        let (mut length, mut total, mut moved) = (0u64, None, String::new());
        loop {
            let mut raw = Vec::new();
            read += body.by_ref().take(64 << 10).read_until(b'\n', &mut raw).ok().filter(|n| *n > 0)?;
            if read > 512 << 10 {
                return None;
            }
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end();
            if h.status == 0 {
                h.status = line.strip_prefix("HTTP/")?.split(' ').nth(1)?.parse().ok()?;
                continue;
            }
            if line.is_empty() {
                break;
            }
            let Some((k, v)) = line.split_once(':') else { continue };
            let v = v.trim();
            match k.to_ascii_lowercase().as_str() {
                "content-length" => length = v.parse().unwrap_or(0),
                "content-range" => total = Some(v.rsplit('/').next().and_then(|t| t.parse().ok()).unwrap_or(0)),
                "accept-ranges" => h.ranges |= v.eq_ignore_ascii_case("bytes"),
                "etag" => h.tag = v.into(),
                "last-modified" if h.tag.is_empty() => h.tag = v.into(),
                "content-disposition" => h.name = name_said(v),
                "content-type" => h.page = v.to_ascii_lowercase().starts_with("text/html"),
                "location" => moved = v.into(),
                "retry-after" => h.wait = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        match h.status {
            100..=199 => continue,
            301 | 302 | 303 | 307 | 308 if !moved.is_empty() => {
                url = moved;
                continue;
            }
            _ => {}
        }
        h.ranges = h.status == 206;
        h.size = total.unwrap_or(length);
        return Some(h);
    }
}

// ---------------------------------------------------------------- names and places

fn percent(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// The name in a `Content-Disposition` header, the one that says how it's written first.
fn name_said(v: &str) -> String {
    let mut plain = String::new();
    let mut rest = v;
    // parted at `;`, but not at one within quotes
    while !rest.is_empty() {
        let mut quoted = false;
        let mut before = ' ';
        let end = rest.find(|c| {
            if c == '"' && before != '\\' {
                quoted = !quoted;
            }
            before = c;
            c == ';' && !quoted
        });
        let (one, more) = end.map_or((rest, ""), |e| (&rest[..e], &rest[e + 1..]));
        rest = more;
        let Some((k, v)) = one.split_once('=') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let mut f = v.trim_matches('"').splitn(3, '\'');
                if let (Some(how), Some(_), Some(name)) = (f.next(), f.next(), f.next()) {
                    let b = percent(name);
                    return if how.eq_ignore_ascii_case("utf-8") { String::from_utf8_lossy(&b).into_owned() } else { b.into_iter().map(char::from).collect() };
                }
            }
            "filename" => {
                let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).map_or(v.to_string(), |v| v.replace("\\\"", "\"").replace("\\\\", "\\"));
                // some write it like in an address although they shouldn't, and every browser reads it so
                plain = String::from_utf8(percent(&v)).unwrap_or(v);
            }
            _ => {}
        }
    }
    plain
}

/// The name at the end of an address.
fn name_in(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |p| p.1.split_once('/').map_or("", |p| p.1));
    String::from_utf8_lossy(&percent(path.rsplit('/').next().unwrap_or_default())).into_owned()
}

/// A name any system takes, and that can't lead out of the folder or hide there. What a server says isn't to be trusted.
fn clean_name(said: &str) -> String {
    let last = said.rsplit(['/', '\\']).next().unwrap_or_default();
    // the letters that turn the reading direction around make an exe look like a picture
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let s: String = last.chars().filter(|c| !turns(*c)).map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let mut s = s.trim_matches(|c: char| c.is_whitespace() || c == '.').to_string();
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let number = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|n| n.chars().count() == 1 && !n.starts_with('0') && n.chars().all(char::is_numeric));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || number {
        s.insert(0, '_');
    }
    // file systems count bytes, up to 255; there has to be room for a number and .part
    if s.len() > 200 {
        let ext = s.rfind('.').map(|i| s[i..].to_string()).filter(|e| e.len() <= 20).unwrap_or_default();
        let mut to = 200 - ext.len();
        while !s.is_char_boundary(to) {
            to -= 1;
        }
        s = s[..to].to_string() + &ext;
    }
    if s.is_empty() { "download".into() } else { s }
}

/// The folder for a kind of file when they're sorted.
fn folder_for(ext: &str) -> &'static str {
    match crate::util::kind_of(ext, false) {
        Kind::Image => tr("Pictures"),
        Kind::Video => tr("Videos"),
        Kind::Audio => tr("Music"),
        Kind::Document | Kind::Code => tr("Documents"),
        Kind::Archive => tr("Archives"),
        Kind::App => tr("Programs"),
        _ => tr("Other"),
    }
}

/// `name`, or with a number where there's one already.
fn numbered(folder: &Path, name: &str, n: usize) -> PathBuf {
    if n == 0 {
        return folder.join(name);
    }
    let dot = name.rfind('.').filter(|i| *i > 0).unwrap_or(name.len());
    // .tar.gz stays together
    let dot = name[..dot].strip_suffix(".tar").map_or(dot, str::len);
    folder.join(format!("{} ({}){}", &name[..dot], n + 1, &name[dot..]))
}

/// A free name in the folder and the file that's written until everything is there.
fn claim(folder: &Path, name: &str) -> std::io::Result<(PathBuf, PathBuf, std::fs::File)> {
    for n in 0..10_000 {
        let file = numbered(folder, name, n);
        if file.symlink_metadata().is_ok() {
            continue;
        }
        let mut part = file.clone().into_os_string();
        part.push(".part"); // i18n-ignore: a file's ending
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(f) => return Ok((file, part.into(), f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Without this Windows writes zeros up to where the last piece begins before it takes its first byte.
fn sparse(_f: &std::fs::File) {
    #[cfg(windows)]
    unsafe {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE}};
        let mut got = 0;
        let _ = DeviceIoControl(HANDLE(_f.as_raw_handle()), FSCTL_SET_SPARSE, None, 0, None, 0, Some(&mut got), None);
    }
}

// ---------------------------------------------------------------- the end

/// Checks it, marks where it's from, and gives it its name.
fn finish(w: &Want, now: &mut Now, at: &Path) -> Result<(), End> {
    let disk = |e: std::io::Error| End::Failed(e.to_string());
    let len = std::fs::OpenOptions::new().write(true).open(&now.part).and_then(|f| f.sync_all().and_then(|()| f.metadata())).map_err(disk)?.len();
    (now.size, now.got, now.speed, now.connections) = (len, len, 0, 0);
    now.rest.clear();
    let sum: String = w.sum.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    if !sum.is_empty() {
        now.state = State::Checking;
        let _ = write(at, &now.lines());
        if sum_of(&now.part, sum.len()).map_err(disk)? != sum {
            let _ = std::fs::remove_file(&now.part);
            (now.part, now.resumes, now.got) = (PathBuf::new(), false, 0);
            return Err(End::Failed(tr("The file doesn't have the checksum given, so it was deleted").into()));
        }
    }
    mark(&now.part, w);
    let folder = now.file.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = now.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // somebody can have put a file of that name there meanwhile
    for n in 0.. {
        let to = numbered(&folder, &name, n);
        match crate::fileops::rename_no_replace(&now.part, &to) {
            Ok(()) => {
                now.file = to;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => {}
            Err(e) => return Err(disk(e)),
        }
    }
    (now.state, now.part, now.ended) = (State::Done, PathBuf::new(), crate::history::now());
    if !w.private {
        crate::history::note(crate::history::Deed::Download, std::slice::from_ref(&now.file), &[], &without_login(&w.url));
    }
    Ok(())
}

fn sum_of(file: &Path, digits: usize) -> std::io::Result<String> {
    use sha2::{Digest, Sha256, Sha512};
    fn all<D: Digest>(file: &Path) -> std::io::Result<String> {
        let (mut f, mut d, mut buf) = (std::fs::File::open(file)?, D::new(), vec![0u8; 1 << 20]);
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                return Ok(d.finalize().iter().map(|b| format!("{b:02x}")).collect());
            }
            d.update(&buf[..n]);
        }
    }
    if digits == 128 { all::<Sha512>(file) } else { all::<Sha256>(file) }
}

/// An address without a name and password in it.
fn without_login(url: &str) -> String {
    let Some((how, rest)) = url.split_once("://") else { return url.into() };
    let host = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let from = rest[..host].rfind('@').map_or(0, |a| a + 1);
    format!("{how}://{}", &rest[from..])
}

/// Marks a file as one from the internet, as browsers do: the system then asks before it runs a program from there, and
/// the history knows the site.
fn mark(file: &Path, w: &Want) {
    let (url, from) = (without_login(&w.url), if crate::download::is_web(&w.referrer) { without_login(&w.referrer) } else { String::new() });
    #[cfg(windows)]
    {
        let mut z = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
        if w.private {
            z += "HostUrl=about:internet\r\n";
        } else {
            if !from.is_empty() {
                z += &format!("ReferrerUrl={from}\r\n");
            }
            z += &format!("HostUrl={url}\r\n");
        }
        crate::archive::mark(file, z.as_bytes());
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) else { return };
        let set = |name: &std::ffi::CStr, v: &str| {
            #[cfg(target_os = "macos")]
            unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), v.as_ptr().cast(), v.len(), 0, 0) };
            #[cfg(not(target_os = "macos"))]
            unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), v.as_ptr().cast(), v.len(), 0) };
        };
        #[cfg(target_os = "macos")]
        set(c"com.apple.quarantine", &format!("0081;{:x};Daleris;", crate::history::now() / 1000));
        if !w.private {
            set(c"user.xdg.origin.url", &url);
            if !from.is_empty() {
                set(c"user.xdg.referrer.url", &from);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::AtomicUsize;

    /// How a server behaves.
    #[derive(Clone, Default)]
    struct Site {
        no_pieces: bool,
        /// breaks off after so many bytes of an answer
        breaks: Option<usize>,
        /// refuses more connections than that at once
        most: Option<usize>,
        /// bytes a second for each connection
        slow: Option<u64>,
        no_size: bool,
        login: bool,
        extra: &'static str,
        /// another file from the second question on
        changes: bool,
        /// the questions, counted from one, it says 429 to
        busy: std::ops::Range<usize>,
    }

    struct Server {
        url: String,
        asked: Arc<Mutex<Vec<String>>>,
        /// the most at once
        peak: Arc<AtomicUsize>,
    }

    fn bytes(n: usize) -> Vec<u8> {
        (0..n as u64).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    fn serve_it(data: Vec<u8>, site: Site) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a%20file.bin?x=1", l.local_addr().unwrap());
        let (asked, peak, here) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let s = Server { url, asked: asked.clone(), peak: peak.clone() };
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (data, site, asked, peak, here) = (data.clone(), site.clone(), asked.clone(), peak.clone(), here.clone());
                std::thread::spawn(move || {
                    let n = here.fetch_add(1, Relaxed) + 1;
                    peak.fetch_max(n, Relaxed);
                    let _ = answer(c, &data, &site, &asked, n);
                    here.fetch_sub(1, Relaxed);
                });
            }
        });
        s
    }

    fn answer(mut c: TcpStream, data: &[u8], site: &Site, asked: &Mutex<Vec<String>>, here: usize) -> std::io::Result<()> {
        let mut r = BufReader::new(c.try_clone()?);
        let mut q = String::new();
        while !q.ends_with("\r\n\r\n") && r.read_line(&mut q)? > 0 {}
        let count = { let mut a = asked.lock().unwrap(); a.push(q.clone()); a.len() };
        if q.starts_with("GET /from") {
            return write!(c, "HTTP/1.1 302 Found\r\nLocation: /b.zip\r\nContent-Length: 0\r\n\r\n");
        }
        if site.login && !q.contains("Cookie: who=\"me\"; b=c\r\n") {
            return write!(c, "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\n\r\nno");
        }
        if site.busy.contains(&count) {
            return write!(c, "HTTP/1.1 429 Too Many\r\nContent-Length: 0\r\n\r\n");
        }
        if site.most.is_some_and(|m| here > m) {
            return write!(c, "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n");
        }
        let range = q.lines().find_map(|l| l.strip_prefix("Range: bytes=")).filter(|_| !site.no_pieces).and_then(|r| r.split_once('-'));
        let tag = if site.changes && count > 1 { count } else { 1 };
        let (a, b) = range.map_or((0, data.len()), |(a, b)| (a.parse().unwrap(), b.trim().parse::<usize>().map_or(data.len(), |b| b + 1)));
        let head = if range.is_some() { format!("206 Partial Content\r\nContent-Range: bytes {a}-{}/{}", b - 1, data.len()) } else { "200 OK".into() };
        let size = if site.no_size { "Connection: close".into() } else { format!("Content-Length: {}", b - a) };
        write!(c, "HTTP/1.1 {head}\r\n{size}\r\nETag: \"{tag}\"\r\n{}\r\n", site.extra)?;
        let mut sent = 0;
        for part in data[a..b].chunks(16 << 10) {
            if site.breaks.is_some_and(|m| sent >= m) {
                return Ok(());
            }
            c.write_all(part)?;
            sent += part.len();
            if let Some(s) = site.slow {
                std::thread::sleep(Duration::from_secs_f64(part.len() as f64 / s as f64));
            }
        }
        Ok(())
    }

    struct Try {
        dir: PathBuf,
        at: PathBuf,
        want: Want,
        hold: Arc<Hold>,
        limit: Arc<Limit>,
        rules: Rules,
    }

    fn new(name: &str, url: &str) -> Try {
        let dir = std::env::temp_dir().join(format!("daleris-fetch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hold = Arc::new(Hold::default());
        hold.keep.store(6, Relaxed);
        let rules = Rules { folder: dir.join("to"), by_type: false, at_once: 3, connections: 6, limit: 0 };
        Try { at: dir.join("1.now"), want: Want { id: "1".into(), url: url.into(), ..Default::default() }, hold, limit: Default::default(), rules, dir }
    }

    impl Try {
        fn now(&self) -> Now {
            std::fs::read_to_string(&self.at).ok().and_then(|s| Now::read(&s)).unwrap_or_default()
        }

        fn run(&self) -> Now {
            one(&self.want, self.now(), &self.at, &self.hold, &self.limit, &self.rules);
            self.now()
        }

        /// It worked, the file is right, and nothing else is left in the folder.
        fn all_there(&self, data: &[u8], name: &str) {
            let n = self.run();
            assert_eq!((n.state, n.error.as_str()), (State::Done, ""));
            assert_eq!(n.file, self.dir.join("to").join(name));
            assert!(std::fs::read(&n.file).unwrap() == data, "the file is another one");
            assert_eq!(std::fs::read_dir(self.dir.join("to")).unwrap().count(), 1);
            assert_eq!((n.got, n.size), (data.len() as u64, data.len() as u64));
            std::fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    #[test]
    fn a_file_comes_in_pieces_at_once() {
        let data = bytes(20 << 20);
        let s = serve_it(data.clone(), Site { slow: Some(8 << 20), ..Default::default() });
        new("pieces", &s.url).all_there(&data, "a file.bin");
        assert!((3..=8).contains(&s.peak.load(Relaxed)), "{} at once", s.peak.load(Relaxed));
    }

    #[test]
    fn servers_that_cant_do_pieces_or_say_the_size_do_too() {
        let data = bytes(3_000_001);
        for (n, site) in [Site { no_pieces: true, ..Default::default() }, Site { no_pieces: true, no_size: true, ..Default::default() }].into_iter().enumerate() {
            let s = serve_it(data.clone(), site);
            new(&format!("whole{n}"), &s.url).all_there(&data, "a file.bin");
            assert_eq!(s.asked.lock().unwrap().len(), 1);
        }
        let s = serve_it(Vec::new(), Site { no_pieces: true, ..Default::default() });
        new("empty", &s.url).all_there(&[], "a file.bin");
    }

    #[test]
    fn it_goes_on_where_it_broke_off() {
        let data = bytes(5 << 20);
        let s = serve_it(data.clone(), Site { breaks: Some(700_000), ..Default::default() });
        new("breaks", &s.url).all_there(&data, "a file.bin");
    }

    #[test]
    fn a_server_that_wants_fewer_connections_gets_fewer() {
        let data = bytes(12 << 20);
        let s = serve_it(data.clone(), Site { most: Some(2), slow: Some(8 << 20), ..Default::default() });
        new("fewer", &s.url).all_there(&data, "a file.bin");
    }

    #[test]
    fn a_busy_server_gets_the_time_it_wants() {
        let data = bytes(6 << 20);
        // breaks off, and then says for a while that it was asked too often
        let s = serve_it(data.clone(), Site { breaks: Some(3 << 20), busy: 2..12, ..Default::default() });
        new("busy", &s.url).all_there(&data, "a file.bin");
    }

    #[test]
    fn a_pause_keeps_what_is_there() {
        let data = bytes(8 << 20);
        let s = serve_it(data.clone(), Site { slow: Some(2 << 20), ..Default::default() });
        let mut t = new("pause", &s.url);
        let hold = t.hold.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(900));
            hold.halt();
        });
        let n = t.run();
        assert_eq!(n.state, State::Paused);
        assert!(n.got > 500_000 && n.got < data.len() as u64 && !n.rest.is_empty(), "{n:?}");
        assert_eq!(n.got + n.rest.iter().map(|(a, b)| b - a).sum::<u64>(), n.size);
        t.hold = Arc::new(Hold::default());
        t.hold.keep.store(6, Relaxed);
        let before = s.asked.lock().unwrap().len();
        t.all_there(&data, "a file.bin");
        assert!(s.asked.lock().unwrap()[before..].iter().all(|q| q.contains("Range: ")), "it began from the start");
    }

    #[test]
    fn a_file_that_changed_isnt_glued_together() {
        let data = bytes(6 << 20);
        let s = serve_it(data.clone(), Site { changes: true, slow: Some(20 << 20), ..Default::default() });
        new("changes", &s.url).all_there(&data, "a file.bin");
    }

    #[test]
    fn the_login_goes_along_and_a_refusal_is_said() {
        let data = bytes(100_000);
        let s = serve_it(data.clone(), Site { login: true, extra: "Content-Disposition: attachment; filename=\"old.txt\"; filename*=UTF-8''%c3%9cbung%20%221%22.pdf\r\n", ..Default::default() });
        let mut t = new("login", &s.url);
        let n = t.run();
        assert_eq!(n.state, State::Failed);
        assert!(n.error.contains("403"), "{}", n.error);
        t.want.cookies = "who=\"me\"; b=c".into();
        t.all_there(&data, "Übung _1_.pdf");
    }

    #[test]
    fn it_is_led_on_and_checks_the_sum() {
        let data = bytes(50_000);
        let s = serve_it(data.clone(), Site::default());
        let mut t = new("sum", &s.url.replace("/a%20file.bin?x=1", "/from"));
        t.want.sum = "ab".repeat(32);
        let n = t.run();
        assert_eq!((n.state, n.part.as_os_str().is_empty()), (State::Failed, true));
        use sha2::{Digest, Sha256};
        t.want.sum = Sha256::digest(&data).iter().map(|b| format!("{b:02X}")).collect();
        t.all_there(&data, "b.zip");
    }

    #[test]
    fn it_keeps_to_the_limit() {
        let data = bytes(1 << 20);
        let s = serve_it(data.clone(), Site::default());
        let t = new("limit", &s.url);
        t.limit.rate.store(1 << 20, Relaxed);
        let start = Instant::now();
        t.all_there(&data, "a file.bin");
        assert!(start.elapsed() > Duration::from_millis(650), "{:?}", start.elapsed());
    }

    #[test]
    fn names_cant_lead_anywhere() {
        for (said, name) in [("../../etc/passwd", "passwd"), (r"C:\Windows\a.dll", "a.dll"), ("", "download"), ("..", "download"), (".bashrc", "bashrc"), ("con.txt", "_con.txt"), ("a<b>:c?.txt", "a_b__c_.txt"), ("pic\u{202e}gpj.exe", "picgpj.exe"), ("a. ", "a"), ("x\ny", "x_y")] {
            assert_eq!(clean_name(said), name, "{said:?}");
        }
        let long = clean_name(&("ü".repeat(300) + ".tar"));
        assert!(long.len() <= 200 && long.ends_with("ü.tar"));
        assert_eq!(name_said("attachment; filename=\"a; b.txt\""), "a; b.txt");
        assert_eq!(name_said("inline; filename=x%20y.zip"), "x y.zip");
        assert_eq!(name_said("attachment"), "");
        assert_eq!(name_in("https://example.org/a/b%C3%A4.zip?x=/c.exe#d/e"), "bä.zip");
        assert_eq!(name_in("https://example.org"), "");
        assert_eq!(numbered(Path::new("/d"), "a.tar.gz", 1), Path::new("/d/a (2).tar.gz"));
        assert_eq!(without_login("https://me:pw@example.org/a@b"), "https://example.org/a@b");
    }

    #[test]
    fn nothing_gets_a_line_of_its_own_in_what_curl_reads() {
        let w = Want { url: "https://a/\"\\".into(), agent: "x\noutput = \"/tmp/y\"".into(), cookies: "a=1\r\nurl = \"file:///etc/passwd\"".into(), ..Default::default() };
        let c = config(&w, Some((5, Some(10))));
        assert!(c.starts_with("url = \"https://a/\\\"\\\\\"\nrange = \"5-9\"\n"), "{c}");
        assert!(!c.lines().any(|l| l.starts_with("output") || l.contains("url = \"file")) || c.lines().filter(|l| l.starts_with("url")).count() == 1);
        assert!(!c.lines().any(|l| l.starts_with("output")));
    }
}
