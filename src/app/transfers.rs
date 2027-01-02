//! Copies, moves and deletes run in a process of their own, `daleris --transfers`, with a window of its own: closing
//! the window they were started from, or a crash in it, doesn't touch them.
//!
//! The window that starts them keeps the pipes to it. It sends what's to do and hears how far that is, for the rings in
//! its list. When it goes away the other carries on, and ends once everything is done. One that's still wanted by its
//! window stays, without a window of its own, as it knows how to take back what it did.

use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Condvar, Mutex};

use super::ops::{enter_says_yes, errors, file_name, readout};
use super::settings_page::{button, small_btn};
use super::*;
use crate::archive::Packing;
use crate::util::{esc, unesc};
use crate::fileops::{Answer, Choice, Hand, Job, Kind, Progress, Question, Side};

// ---------------------------------------------------------------- what's said between the two

/// What a window asks for.
#[derive(Clone, PartialEq, Debug)]
enum Ask {
    /// `share`: tell other people's Daleris about it in the shared folders it touches. `shelf`: what's moved leaves the
    /// shelf. `packing`: for `Kind::Pack`, and only said when it isn't the usual
    Start { id: u64, kind: Kind, share: bool, shelf: bool, dest: Option<PathBuf>, sources: Vec<PathBuf>, packing: Packing },
    Undo { id: u64 },
    /// the password of an archive
    Password { file: PathBuf, word: String },
    /// how to get into a server: its address, the password unless it's in the system's store, the key file and the
    /// certificate that's let through
    /// `good`: the password has let someone in before
    Access { at: PathBuf, word: Option<String>, key: Option<PathBuf>, pin: Option<String>, good: bool },
    /// bring the window with the progress to the front
    Show,
    /// pause a job, or go on with it
    Pause { id: u64, on: bool },
    Stop { id: u64 },
}

/// What it hears back. A window from before an update passes over lines it doesn't know, but reads those it does by
/// their exact form: what's new gets a line of its own.
#[derive(Clone, PartialEq, Debug)]
enum Told {
    /// how fast it goes, and how far the items being worked on are
    Going { id: u64, frac: Option<f32>, speed: u64, hands: Vec<(usize, u64, u64, Option<PathBuf>)> },
    /// the rest of how it stands, once more right before it's done
    Stands { id: u64, how: How },
    /// items that are over with
    Over { id: u64, items: Vec<usize> },
    Done { id: u64, can_undo: bool, failed: usize, first: String },
}

fn letter(k: Kind) -> &'static str {
    match k {
        Kind::Copy => "c",
        Kind::Move => "m",
        Kind::Delete => "d",
        Kind::Undo => "u",
        Kind::Pack => "p",
    }
}

fn kind_of(letter: &str) -> Option<Kind> {
    [Kind::Copy, Kind::Move, Kind::Delete, Kind::Undo, Kind::Pack].into_iter().find(|k| self::letter(*k) == letter)
}

/// How a job stands, beside how far it is and how fast it goes.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct How {
    pub kind: Kind,
    pub paused: bool,
    /// it was told to stop
    pub stopped: bool,
    /// bytes, or `files`; `total` is 0 until that's known
    pub done: u64,
    pub total: u64,
    pub files: bool,
    /// in seconds
    pub left: Option<u64>,
    /// what it needs an answer to, in a few words
    pub asks: Option<String>,
}

impl How {
    fn of(j: &Job) -> How {
        let p = j.progress();
        let counting = p.stage == crate::fileops::Stage::Counting;
        let files = matches!(j.kind, Kind::Delete | Kind::Undo) || (p.bytes_total == 0 && !counting);
        let (done, total) = if files { (p.files_done, p.files_total) } else { (p.bytes_done, p.bytes_total) };
        let asks = j.question().map(|q| match q {
            Question::Conflict { dst, .. } => trf!("{name} is there already", name = file_name(&dst)),
            Question::Password { file, .. } => trf!("Password for {name}", name = file_name(&file)),
            Question::Errors { shown, .. } => shown.first().map(|(p, why)| format!("{}: {why}", file_name(p))).unwrap_or_default(),
        });
        let left = p.speed.filter(|_| !files && !counting).and_then(|s| super::ops::secs_left(&p, s)).map(|s| s as u64);
        How { kind: j.kind, paused: j.paused(), stopped: j.cancelled(), done, total: if counting { 0 } else { total }, files, left, asks }
    }

    /// Its part of a line. More can be added at the end: what reads it takes the fields it knows.
    fn fields(&self) -> String {
        let marks: String = [(self.paused, 'p'), (self.stopped, 's'), (self.files, 'f'), (self.asks.is_some(), 'a')].iter().filter(|m| m.0).map(|m| m.1).collect();
        let left = self.left.map(|l| l.to_string()).unwrap_or_default();
        format!("{}\t{marks}\t{}\t{}\t{left}\t{}", letter(self.kind), self.done, self.total, esc(Path::new(self.asks.as_deref().unwrap_or_default())))
    }

    fn read(f: &[&str]) -> Option<How> {
        let [kind, marks, done, total, left, asks, ..] = f else { return None };
        let has = |m: char| marks.contains(m);
        Some(How {
            kind: kind_of(kind)?,
            paused: has('p'),
            stopped: has('s'),
            files: has('f'),
            done: done.parse().ok()?,
            total: total.parse().ok()?,
            left: left.parse().ok(),
            asks: has('a').then(|| unesc(asks).to_string_lossy().into_owned()),
        })
    }
}

impl Ask {
    fn line(&self) -> String {
        match self {
            Ask::Start { id, kind, share, shelf, dest, sources, packing } => {
                // how it's packed, in one word with the kind: without it, nothing is packed at all rather than unlocked
                let how = if *packing == Packing::default() { String::new() } else { format!("{}{}", packing.strength, packing.password.as_deref().map(|w| esc(Path::new(w))).unwrap_or_default()) };
                // both in one: a window from before an update asks the new program in the old form, and one more word
                // in between would make a file it should copy the folder to copy into
                let mut s = format!("start\t{id}\t{}{how}\t{}\t{}", letter(*kind), *share as u8 | (*shelf as u8) << 1,dest.as_deref().map(esc).unwrap_or_default());
                for p in sources {
                    s.push('\t');
                    s += &esc(p);
                }
                s
            }
            Ask::Undo { id } => format!("undo\t{id}"),
            Ask::Password { file, word } => format!("password\t{}\t{}", esc(file), esc(Path::new(word))),
            Ask::Access { at, word, key, pin, good } => {
                let text = |w: &Option<String>| w.as_deref().map(|w| esc(Path::new(w))).unwrap_or_default();
                format!("access\t{}\t{}\t{}\t{}\t{}", esc(at), text(word), key.as_deref().map(esc).unwrap_or_default(), text(pin), *good as u8)
            }
            Ask::Show => "show".into(),
            Ask::Pause { id, on } => format!("pause\t{id}\t{}", *on as u8),
            Ask::Stop { id } => format!("stop\t{id}"),
        }
    }

    fn read(line: &str) -> Option<Ask> {
        let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
        match f[..] {
            ["start", id, kind, share, dest, ref sources @ ..] if !sources.is_empty() => Some(Ask::Start {
                id: id.parse().ok()?,
                kind: match kind {
                    "c" => Kind::Copy,
                    "m" => Kind::Move,
                    "d" => Kind::Delete,
                    p if p.starts_with('p') => Kind::Pack,
                    _ => return None,
                },
                packing: match kind.strip_prefix('p').unwrap_or_default() {
                    "" => Packing::default(),
                    how => {
                        let word = how.get(1..)?;
                        Packing { strength: how[..1].parse().ok().filter(|s| *s < 3)?, password: (!word.is_empty()).then(|| unesc(word).to_string_lossy().into_owned()) }
                    }
                },
                share: matches!(share, "1" | "3"),
                shelf: matches!(share, "2" | "3"),
                dest: (!dest.is_empty()).then(|| unesc(dest)),
                sources: sources.iter().map(|s| unesc(s)).collect(),
            }),
            ["undo", id] => Some(Ask::Undo { id: id.parse().ok()? }),
            ["password", file, word] => Some(Ask::Password { file: unesc(file), word: unesc(word).to_string_lossy().into_owned() }),
            ["access", at, word, key, pin, good] => {
                let text = |s: &str| (!s.is_empty()).then(|| unesc(s).to_string_lossy().into_owned());
                Some(Ask::Access { at: unesc(at), word: text(word), key: (!key.is_empty()).then(|| unesc(key)), pin: text(pin), good: good == "1" })
            }
            ["show"] => Some(Ask::Show),
            ["pause", id, on] => Some(Ask::Pause { id: id.parse().ok()?, on: on == "1" }),
            ["stop", id] => Some(Ask::Stop { id: id.parse().ok()? }),
            _ => None,
        }
    }
}

impl Told {
    fn line(&self) -> String {
        match self {
            Told::Going { id, frac, speed, hands } => {
                let mut s = format!("going\t{id}\t{}\t{speed}", frac.map(|f| f.to_string()).unwrap_or_default());
                for (i, done, total, dst) in hands {
                    s += &format!("\t{i}\t{done}\t{total}\t{}", dst.as_deref().map(esc).unwrap_or_default());
                }
                s
            }
            Told::Stands { id, how } => format!("stands\t{id}\t{}", how.fields()),
            Told::Over { id, items } => items.iter().fold(format!("over\t{id}"), |s, i| format!("{s}\t{i}")),
            // the text goes the way of a path, which also may hold anything
            Told::Done { id, can_undo, failed, first } => format!("done\t{id}\t{}\t{failed}\t{}", *can_undo as u8, esc(Path::new(first))),
        }
    }

    fn read(line: &str) -> Option<Told> {
        let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
        match f[..] {
            ["going", id, frac, speed, ref hands @ ..] => Some(Told::Going {
                id: id.parse().ok()?,
                frac: frac.parse().ok(),
                speed: speed.parse().ok()?,
                hands: hands.chunks_exact(4).filter_map(|h| Some((h[0].parse().ok()?, h[1].parse().ok()?, h[2].parse().ok()?, (!h[3].is_empty()).then(|| unesc(h[3]))))).collect(),
            }),
            ["stands", id, ref how @ ..] => Some(Told::Stands { id: id.parse().ok()?, how: How::read(how)? }),
            ["over", id, ref items @ ..] => Some(Told::Over { id: id.parse().ok()?, items: items.iter().filter_map(|i| i.parse().ok()).collect() }),
            ["done", id, undo, failed, first] => Some(Told::Done { id: id.parse().ok()?, can_undo: undo == "1", failed: failed.parse().ok()?, first: unesc(first).to_string_lossy().into_owned() }),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- what every window can see

/// A transfer as any window sees it, also one it didn't start: the process that does it writes them down.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Running {
    pub pid: u32,
    pub frac: Option<f32>,
    /// bytes a second
    pub speed: u64,
    pub title: String,
    /// its number in that process, and how it stands. None from a process of before 0.0.10.
    pub more: Option<(u64, How)>,
}

/// What a window can ask of a job of another one's process, by a file beside that one's entry: `<pid>.<number>.<word>`.
const ORDERS: [&str; 3] = ["pause", "go", "stop"];

/// How often what's running is written down at the least, and when nobody can be writing it any more.
const FRESH: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(6);

/// Where the processes that move files write down what they're at, each in a file named by its number.
fn board() -> Option<PathBuf> {
    Some(crate::util::log_dir()?.join("transfers"))
}

/// Windows from before 0.0.10 read the first three fields of a line and leave the rest.
fn board_lines(jobs: &[Running]) -> String {
    let more = |r: &Running| r.more.as_ref().map(|(n, how)| format!("\t{n}\t{}", how.fields())).unwrap_or_default();
    jobs.iter().map(|r| format!("{}\t{}\t{}{}\n", r.frac.map(|f| f.to_string()).unwrap_or_default(), r.speed, esc(Path::new(&r.title)), more(r))).collect()
}

fn read_board_lines(pid: u32, text: &str) -> Vec<Running> {
    let line = |l: &str| {
        let f: Vec<&str> = l.split('\t').collect();
        let [frac, speed, title, ref more @ ..] = f[..] else { return None };
        let more = more.split_first().and_then(|(n, how)| Some((n.parse().ok()?, How::read(how)?)));
        Some(Running { pid, frac: frac.parse().ok(), speed: speed.parse().ok()?, title: unesc(title).to_string_lossy().into_owned(), more })
    };
    text.lines().filter_map(line).collect()
}

/// Everything that's running, whoever started it.
fn read_board(dir: &Path) -> Vec<Running> {
    let Ok(files) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Running> = files
        .flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            // left behind by one that was ended from outside
            let age = e.metadata().ok()?.modified().ok()?.elapsed().unwrap_or_default();
            (age < STALE).then(|| read_board_lines(pid, &std::fs::read_to_string(e.path()).unwrap_or_default()))
        })
        .flatten()
        .collect();
    out.sort_by_key(|r| r.pid);
    out
}

/// Keeps `into` at what's running, for as long as the program runs. A look at the folder's time once a second is all it
/// takes while nothing is.
pub(super) fn follow_board(into: Arc<Mutex<Vec<Running>>>, ctx: egui::Context) {
    let Some(dir) = board() else { return };
    bg::spawn("transfers-board", move || {
        let mut before = None;
        loop {
            let now = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
            let any = !into.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty();
            if any || now != before {
                before = now;
                let list = read_board(&dir);
                let mut to = into.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if *to != list {
                    *to = list;
                    drop(to);
                    ctx.request_repaint();
                }
            }
            std::thread::sleep(Duration::from_millis(if any { 400 } else { 1000 }));
        }
    });
}

/// Asks the process `pid`, another window's, to show its window.
fn ask_to_show(pid: u32) {
    #[cfg(windows)]
    shell::may_come_to_front(pid);
    if let Some(d) = board() {
        let _ = std::fs::write(d.join(format!("{pid}.show")), "");
    }
}

/// Asks the process `pid` to pause its job `n`, to go on with it, or to stop it.
fn order(pid: u32, n: u64, what: &str) {
    if let Some(d) = board() {
        let _ = std::fs::write(d.join(format!("{pid}.{n}.{what}")), "");
    }
}

/// This process's own entry on the board.
struct Note {
    file: PathBuf,
    show: PathBuf,
    said: String,
    at: Instant,
}

impl Note {
    fn new() -> Option<Note> {
        let dir = board()?;
        std::fs::create_dir_all(&dir).ok()?;
        let pid = std::process::id();
        // what was left behind long ago, or asked of another process that had this one's number
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let to_me = e.file_name().to_str().is_some_and(|n| n.starts_with(&format!("{pid}.")));
            if to_me || e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > STALE * 10) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Some(Note { file: dir.join(pid.to_string()), show: dir.join(format!("{pid}.show")), said: String::new(), at: Instant::now() })
    }

    /// Writes down what's going on, in one step so nobody reads half of it; nothing any more once nothing is.
    fn say(&mut self, jobs: &[Running]) {
        let text = board_lines(jobs);
        if text == self.said && (text.is_empty() || self.at.elapsed() < FRESH) || (!text.is_empty() && !self.said.is_empty() && self.at.elapsed() < Duration::from_millis(400)) {
            return;
        }
        if text.is_empty() {
            let _ = std::fs::remove_file(&self.file);
        } else {
            let part = self.file.with_extension("part");
            let _ = std::fs::write(&part, &text).and_then(|()| std::fs::rename(&part, &self.file));
        }
        (self.said, self.at) = (text, Instant::now());
    }

    /// Whether another window asked to see this one's.
    fn asked(&self) -> bool {
        !self.said.is_empty() && std::fs::remove_file(&self.show).is_ok()
    }

    /// What another window asked of job `n`, each once.
    fn orders(&self, n: u64) -> impl Iterator<Item = &'static str> + use<> {
        let (dir, pid) = (self.file.with_file_name(""), self.file.file_name().unwrap_or_default().to_string_lossy().into_owned());
        ORDERS.into_iter().filter(move |w| std::fs::remove_file(dir.join(format!("{pid}.{n}.{w}"))).is_ok())
    }
}

// ---------------------------------------------------------------- the window that asks

/// A job as the window that started it knows it.
pub(super) struct Moving {
    pub id: u64,
    pub kind: Kind,
    pub dest: Option<PathBuf>,
    pub started: Instant,
    pub frac: Option<f32>,
    /// bytes a second
    pub speed: Option<u64>,
    /// None until the other process says it
    pub how: Option<How>,
    sources: Vec<PathBuf>,
    /// `sources` as paths are compared, and which item each is
    by_src: HashMap<String, usize>,
    /// the items being worked on, by where they go
    by_dst: HashMap<String, usize>,
    hands: HashMap<usize, (u64, u64, Option<PathBuf>)>,
    over: HashSet<usize>,
}

impl Moving {
    fn new(id: u64, kind: Kind, sources: Vec<PathBuf>, dest: Option<PathBuf>) -> Moving {
        Moving {
            id,
            kind,
            dest,
            started: Instant::now(),
            frac: None,
            speed: None,
            how: None,
            by_src: sources.iter().enumerate().map(|(i, s)| (folder_key(s), i)).collect(),
            by_dst: HashMap::new(),
            hands: HashMap::new(),
            over: HashSet::new(),
            sources,
        }
    }

    pub fn title(&self) -> String {
        title_of(self.kind, &self.sources, self.dest.as_deref())
    }

    fn hand(&self, index: usize) -> Hand {
        let (done, total, dst) = self.hands.get(&index).cloned().unwrap_or_default();
        Hand { src: self.sources[index].clone(), dst, done: done.min(total), total, index, count: self.sources.len() }
    }

    /// The item on its way to `p`. Asked for every row drawn, as is `leaving`.
    pub fn arriving(&self, p: &Path) -> Option<Hand> {
        self.by_dst.get(&folder_key(p)).map(|&i| self.hand(i))
    }

    /// The item `p` when it's one the person chose and isn't over with, and whether it's being worked on.
    pub fn leaving(&self, p: &Path) -> Option<(Hand, bool)> {
        let i = *self.by_src.get(&folder_key(p))?;
        (!self.over.contains(&i)).then(|| (self.hand(i), self.hands.contains_key(&i)))
    }

    fn hear(&mut self, told: Told) {
        match told {
            Told::Going { frac, speed, hands, .. } => {
                self.frac = frac;
                self.speed = (speed > 0).then_some(speed);
                let hands = hands.into_iter().filter(|h| h.0 < self.sources.len());
                self.hands = hands.map(|(i, done, total, dst)| (i, (done, total, dst))).collect();
                self.by_dst = self.hands.iter().filter_map(|(i, h)| Some((folder_key(h.2.as_deref()?), *i))).collect();
            }
            Told::Over { items, .. } => self.over.extend(items),
            Told::Stands { how, .. } => self.how = Some(how),
            Told::Done { .. } => {}
        }
    }
}

/// The other process, from this side.
#[derive(Default)]
pub(super) struct Transfers {
    to: Option<(Child, ChildStdin)>,
    pub jobs: Vec<Moving>,
    next: u64,
    /// the last one that was over in no time, and when
    last: Option<(Running, Instant)>,
}

/// What came of a job.
pub(super) struct Finished {
    pub id: u64,
    pub kind: Kind,
    pub can_undo: bool,
    pub failed: usize,
    pub first: String,
    pub dest: Option<PathBuf>,
    pub sources: Vec<PathBuf>,
    /// as it stood at the end
    pub how: Option<How>,
    pub started: Instant,
}

/// Whether there's an X server where `display` says. A session can name one that never started or is gone. One on
/// another PC isn't asked: nobody has Wayland beside that.
#[cfg(target_os = "linux")]
fn x_answers(display: &str) -> bool {
    let number = display.strip_prefix("unix").unwrap_or(display).strip_prefix(':').and_then(|n| n.split('.').next()?.parse::<u32>().ok());
    number.is_some_and(|n| std::os::unix::net::UnixStream::connect(format!("/tmp/.X11-unix/X{n}")).is_ok())
}

/// This program, also when it was updated or moved since it was started.
fn myself() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux") { Ok("/proc/self/exe".into()) } else { std::env::current_exe() }
}

impl Transfers {
    /// Starts a job, and the other process if there's none yet. Its number, for `undo`.
    #[allow(clippy::too_many_arguments)]
    pub fn start(&mut self, kind: Kind, sources: Vec<PathBuf>, dest: Option<PathBuf>, packing: Packing, share: bool, shelf: bool, in_corner: bool, tx: &Sender<Msg>, ctx: &egui::Context) -> std::io::Result<u64> {
        self.next += 1;
        let id = self.next;
        self.say(&Ask::Start { id, kind, share, shelf, dest: dest.clone(), sources: sources.clone(), packing }, in_corner, tx, ctx)?;
        self.jobs.push(Moving::new(id, kind, sources, dest));
        Ok(id)
    }

    /// Tells the other process the password of an archive it's about to read.
    pub fn password(&mut self, file: &Path, word: &str, tx: &Sender<Msg>, ctx: &egui::Context) {
        let _ = self.say(&Ask::Password { file: file.to_path_buf(), word: word.to_string() }, false, tx, ctx);
    }

    /// Tells the other process how to get into a server. By the pipe between the two, which nobody else can read.
    pub fn access(&mut self, site: &crate::remote::Site, tx: &Sender<Msg>, ctx: &egui::Context) {
        let a = crate::remote::access(site);
        let _ = self.say(&Ask::Access { at: site.path("/"), word: a.word, key: a.key, pin: a.pin, good: a.good }, false, tx, ctx);
    }

    /// Takes back what a job did. The other process knows what that was, so there's nothing to take back without it.
    pub fn undo(&mut self, id: u64) {
        self.tell(&Ask::Undo { id });
    }

    pub fn pause(&mut self, id: u64, on: bool) {
        self.tell(&Ask::Pause { id, on });
        if let Some(how) = self.jobs.iter_mut().find(|j| j.id == id).and_then(|j| j.how.as_mut()) {
            how.paused = on;
        }
    }

    pub fn stop(&mut self, id: u64) {
        self.tell(&Ask::Stop { id });
    }

    /// Asks the same of a job by its number on the board.
    pub fn pause_there(pid: u32, n: u64, on: bool) {
        order(pid, n, if on { ORDERS[0] } else { ORDERS[1] });
    }

    pub fn stop_there(pid: u32, n: u64) {
        order(pid, n, ORDERS[2]);
    }

    /// What's on the board that isn't among `jobs`: other windows' transfers, and what this one takes back.
    pub fn others<'a>(&self, board: &'a [Running]) -> impl Iterator<Item = &'a Running> + use<'a> {
        let me = self.pid();
        board.iter().filter(move |r| me != Some(r.pid) || r.more.as_ref().is_some_and(|m| m.1.kind == Kind::Undo))
    }

    /// The number of the process that works for this window.
    fn pid(&self) -> Option<u32> {
        self.to.as_ref().map(|(c, _)| c.id())
    }

    /// Everything there is to show in the status bar: this window's own, which it hears about sooner, and all others.
    pub fn everywhere(&self, board: &[Running]) -> Vec<Running> {
        let me = self.pid().unwrap_or(0);
        // also one that's over at once, or it would look as if nothing had happened
        let last = self.last.iter().filter(|(_, at)| self.jobs.is_empty() && at.elapsed() < LINGERS).map(|(r, _)| r.clone());
        let own = self.jobs.iter().map(|j| Running { pid: me, frac: j.frac, speed: j.speed.unwrap_or(0), title: j.title(), more: None });
        own.chain(last).chain(board.iter().filter(|r| r.pid != me).cloned()).collect()
    }

    /// Shows the window of each process in `pids`.
    pub fn show_all(&mut self, pids: impl Iterator<Item = u32>) {
        for pid in pids {
            if self.pid() == Some(pid) { self.show() } else { ask_to_show(pid) }
        }
    }

    pub fn show(&mut self) {
        // someone clicked in this window, so it's this one Windows lets put another in front
        #[cfg(windows)]
        if let Some((child, _)) = &self.to {
            shell::may_come_to_front(child.id());
        }
        self.tell(&Ask::Show);
    }

    fn tell(&mut self, a: &Ask) -> bool {
        let Some((_, to)) = &mut self.to else { return false };
        to.write_all((a.line() + "\n").as_bytes()).and_then(|()| to.flush()).is_ok()
    }

    fn say(&mut self, a: &Ask, in_corner: bool, tx: &Sender<Msg>, ctx: &egui::Context) -> std::io::Result<()> {
        if self.tell(a) {
            return Ok(());
        }
        let mut c = Command::new(myself()?);
        // Wayland lets no program say where its window goes, X11 does, which nearly every Wayland desktop runs too
        #[cfg(target_os = "linux")]
        if in_corner && std::env::var("DISPLAY").is_ok_and(|d| x_answers(&d)) {
            c.env_remove("WAYLAND_DISPLAY").env_remove("WAYLAND_SOCKET");
        }
        #[cfg(not(target_os = "linux"))]
        let _ = in_corner;
        c.arg("--transfers").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Ctrl+C in the terminal this window was started from isn't meant for it
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut child = c.spawn()?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::ErrorKind::BrokenPipe.into()) };
        let (tx, ctx) = (tx.clone(), ctx.clone());
        bg::spawn("transfers", move || {
            for line in std::io::BufReader::new(from).lines().map_while(Result::ok) {
                if let Some(t) = Told::read(&line) {
                    // how far it is comes several times a second, more often than anybody can read it
                    let soon = matches!(t, Told::Going { .. } | Told::Stands { .. });
                    let _ = tx.send(Msg::Transfer(Some(TransferNews(t))));
                    ctx.request_repaint_after(Duration::from_millis(if soon { 250 } else { 0 }));
                }
            }
            let _ = tx.send(Msg::Transfer(None));
            ctx.request_repaint();
        });
        self.to = Some((child, to));
        if self.tell(a) { Ok(()) } else { Err(std::io::ErrorKind::BrokenPipe.into()) }
    }

    /// Takes in what the other process said. A job that's done is given back.
    pub fn hear(&mut self, news: TransferNews) -> Option<Finished> {
        let id = match news.0 {
            Told::Going { id, .. } | Told::Stands { id, .. } | Told::Over { id, .. } | Told::Done { id, .. } => id,
        };
        let Some(at) = self.jobs.iter().position(|j| j.id == id) else {
            // one that's over already: what came of taking it back
            let Told::Done { failed, first, .. } = news.0 else { return None };
            return Some(Finished { id, kind: Kind::Undo, can_undo: false, failed, first, dest: None, sources: Vec::new(), how: None, started: Instant::now() });
        };
        if let Told::Done { can_undo, failed, first, .. } = news.0 {
            let j = self.jobs.remove(at);
            // a longer one was seen, and may have been stopped
            self.last = (failed == 0 && j.started.elapsed() < LINGERS).then(|| (Running { pid: self.pid().unwrap_or(0), frac: Some(1.0), speed: 0, title: j.title(), more: None }, Instant::now()));
            return Some(Finished { id, kind: j.kind, can_undo, failed, first, dest: j.dest, sources: j.sources, how: j.how, started: j.started });
        }
        self.jobs[at].hear(news.0);
        None
    }

    /// The other process is gone. Gives back what that was in the middle of.
    pub fn gone(&mut self) -> Vec<Moving> {
        if let Some((mut child, _)) = self.to.take() {
            let _ = child.wait();
        }
        std::mem::take(&mut self.jobs)
    }
}

pub struct TransferNews(Told);

impl TransferNews {
    /// Whether something was taken back: that has no number of its own.
    pub fn took_back(&self) -> bool {
        matches!(self.0, Told::Done { id: 0, .. })
    }
}

// ---------------------------------------------------------------- the process that does it

/// How long a job goes on before there's a window for it: most are over by then, and one that comes and goes is worse
/// than none.
pub(super) const QUIET: Duration = Duration::from_millis(700);
/// How long a window still shows one that was over as quickly as that.
pub(super) const LINGERS: Duration = Duration::from_millis(1500);

/// A job, from the inside.
struct Entry {
    /// the asking window's number for it; none for one this window started itself
    id: Option<u64>,
    /// its number on the board
    n: u64,
    /// the asking window stopped it, and offers to take it back there
    stopped_there: bool,
    job: Arc<Job>,
    /// over with, and everything that comes after it too
    ended: bool,
    /// still shown: it was stopped and can be taken back, or is an undo that couldn't do everything
    kept: bool,
}

#[derive(Default)]
struct Work {
    jobs: Vec<Entry>,
    /// how many there were so far
    count: u64,
    /// the window that asked is gone
    alone: bool,
    /// asked for, or closed although something is going on
    show: bool,
    away: bool,
    /// no window can be made here. It isn't tried again, and nobody can be asked anything
    blind: bool,
    /// where the window comes up, one of `policy::PLACES`
    place: String,
    ctx: Option<egui::Context>,
    hwnd: isize,
    /// brought up unseen, only to close
    #[cfg(windows)]
    unseen: bool,
}

impl Work {
    fn busy(&self) -> bool {
        self.jobs.iter().any(|e| !e.ended)
    }

    fn asking(&self) -> bool {
        self.jobs.iter().any(|e| e.job.asking())
    }

    fn seen(e: &Entry) -> bool {
        e.kept || (!e.ended && (e.job.started.elapsed() > QUIET || e.job.asking()))
    }

    /// There's no window but for a question, or when it's asked for, or none at all.
    fn quiet(&self) -> bool {
        self.away || self.blind || self.place == "none"
    }

    fn wants_window(&self) -> bool {
        !self.blind && (self.asking() || (!self.quiet() && self.jobs.iter().any(Work::seen)) || (self.show && self.busy()))
    }

    /// Takes in that a job is over. True when the window that asked is to be told: of an undo only what it had to leave,
    /// and only when that isn't in the window here.
    fn over(&mut self, job: &Arc<Job>, id: Option<u64>, failed: usize) -> bool {
        let undo = job.kind == Kind::Undo;
        let tell = id.is_some() && (!undo || (failed > 0 && self.quiet()));
        if let Some(e) = self.jobs.iter_mut().find(|e| Arc::ptr_eq(&e.job, job)) {
            e.ended = true;
            e.kept = (job.cancelled() && job.can_undo() && !e.stopped_there) || (undo && failed > 0 && !tell);
        }
        tell
    }

    /// Nothing to do and nothing to show, until something is asked for.
    fn idle(&self) -> bool {
        !self.busy() && !self.alone && self.ctx.is_none() && !self.wants_window()
    }
}

static WORK: Mutex<Option<Work>> = Mutex::new(None);
/// Whoever may have changed something about the work says so here.
static STIRRED: Condvar = Condvar::new();

fn work<T>(f: impl FnOnce(&mut Work) -> T) -> T {
    let r = f(WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Work::default));
    STIRRED.notify_all();
    r
}

/// Between two looks at the work: `moment`, or when it was `quiet` at the last one, for as long as it stays that.
fn rest(quiet: bool, moment: Duration) {
    if !quiet {
        return std::thread::sleep(moment);
    }
    let w = WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    drop(STIRRED.wait_while(w, |w| w.as_ref().is_none_or(Work::idle)));
}

fn tell(t: &Told) {
    // nobody listening is fine: the work goes on
    let mut out = std::io::stdout().lock();
    let _ = out.write_all((t.line() + "\n").as_bytes()).and_then(|()| out.flush());
}

/// `id`: for an undo that of the job it takes back, which stays the one asked for by that number.
fn begin(id: Option<u64>, job: Job, share: bool, shelf: bool) {
    let job = Arc::new(job);
    let settings = Settings::load();
    // before it starts: what goes wrong is put into words then, whether a window comes up or not
    crate::i18n::set(crate::i18n::Lang::from_setting(&settings.language));
    crate::history::keep(settings.history);
    // what goes wrong is also said without a window here
    crate::i18n::set(crate::i18n::Lang::from_setting(&settings.language));
    let place = settings.transfer_window;
    work(|w| {
        w.away = false;
        w.place = place;
        w.count += 1;
        w.jobs.push(Entry { id: id.filter(|_| job.kind != Kind::Undo), n: w.count, stopped_there: false, job: job.clone(), ended: false, kept: false });
    });
    // on a share, a note in each folder it touches tells other people's Daleris what's going on
    if share && job.sources.iter().chain(job.dest.iter()).any(|p| fsx::is_network_path(p) && !fsx::is_remote(p)) {
        let j = job.clone();
        bg::spawn("share-notes", move || super::ops::note_job(&j));
    }
    let j = job.clone();
    let ran = bg::spawn("file-op", move || {
        j.run(&|q| j.wait_for(q, &|| !work(|w| w.blind)));
        end(id, &j, shelf);
    });
    if !ran {
        end(id, &job, shelf);
    }
}

/// After a job: what's left for Windows, then the news.
fn end(id: Option<u64>, job: &Arc<Job>, shelf: bool) {
    let p = job.progress();
    let (mut failed, mut first) = (p.failed.len(), p.failed.first().cloned().unwrap_or_default());
    // only Windows can ask for administrator rights, see `Question::Errors`
    #[cfg(windows)]
    if !p.handed_off.is_empty() {
        let (tx, rx) = channel();
        shell::file_op_each(if job.kind == Kind::Move { Op::Move } else { Op::Copy }, p.handed_off.clone(), move |r| _ = tx.send(r));
        if let Ok(Err(e)) = rx.recv() {
            failed += 1;
            first = e;
        }
    }
    note(job, &p);
    let mut trail = job.trail();
    if job.kind == Kind::Move {
        trail.extend(p.handed_off.clone());
    }
    super::shelf::follow_move(&trail, shelf);
    if p.cancelled && !work(|w| w.blind) {
        // the person did that
        (failed, first) = (0, String::new());
    }
    let (ctx, told) = work(|w| {
        let told = w.over(job, id, failed);
        // what was done can be taken back for a while, but not forever: a big one takes some memory to remember
        let past = w.jobs.iter().filter(|e| e.ended && !e.kept).count();
        let mut drop = past.saturating_sub(20);
        w.jobs.retain(|e| !(e.ended && !e.kept && drop > 0 && { drop -= 1; true }));
        (w.ctx.clone(), told)
    });
    if let Some(id) = id.filter(|_| told) {
        tell(&Told::Stands { id, how: How::of(job) });
        tell(&Told::Done { id, can_undo: job.can_undo(), failed, first });
    }
    if job.kind == Kind::Undo {
        // the numbers start at 1: 0 only says that something was taken back, which the searches of that window go by
        tell(&Told::Done { id: 0, can_undo: false, failed: 0, first: String::new() });
    }
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

/// Into the history, unless nothing came of it.
fn note(job: &Job, p: &Progress) {
    use crate::history::Deed;
    if p.cancelled || p.failed.len() >= job.sources.len() && !p.failed.is_empty() {
        return;
    }
    // what's dropped or pasted from a program that has no file for it comes by way of a temporary one
    let temp = std::env::temp_dir();
    let deed = match job.kind {
        Kind::Copy if job.sources.iter().all(|s| s.starts_with(&temp)) && !job.dest.as_ref().is_some_and(|d| d.starts_with(&temp)) => Deed::Save,
        Kind::Copy => Deed::Copy,
        Kind::Move => Deed::Move,
        Kind::Delete => Deed::Erase,
        Kind::Undo => Deed::Undo,
        Kind::Pack => Deed::Pack,
    };
    // where each went, as a name can be another there, and what was left alone isn't among them
    let (from, there) = if matches!(job.kind, Kind::Copy | Kind::Move) { job.went() } else { (job.sources.clone(), Vec::new()) };
    if deed == Deed::Save {
        crate::history::note(deed, &there, &[], "");
    } else {
        crate::history::note(deed, &from, &job.dest.iter().cloned().chain(there).collect::<Vec<_>>(), "");
    }
}

/// When it's asked to end, as at signing out, everything is stopped first, so no half file stays that looks whole.
/// Every thread started from here on leaves the signal to the one that waits for it.
#[cfg(unix)]
fn end_when_asked() {
    let mut term: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::sigemptyset(&mut term);
        libc::sigaddset(&mut term, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &term, std::ptr::null_mut());
    }
    let waits = bg::spawn("asked-to-end", move || {
        let mut which = 0;
        unsafe { libc::sigwait(&term, &mut which) };
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && work(|w| {
            w.jobs.iter().for_each(|e| e.job.cancel());
            w.busy()
        }) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // at once: the window's thread is still drawing
        unsafe { libc::_exit(0) };
    });
    if !waits {
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &term, std::ptr::null_mut()) };
    }
}

/// `daleris --transfers`: does what comes in, until the window that asks is gone and everything is done.
pub fn serve() -> eframe::Result<()> {
    #[cfg(unix)]
    end_when_asked();
    crate::remote::store::only_read();
    bg::spawn("asked", || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            match Ask::read(&line) {
                Some(Ask::Start { id, kind, share, shelf, dest, sources, packing }) => {
                    let mut job = Job::new(kind, sources, dest);
                    job.packing = packing;
                    begin(Some(id), job, share, shelf);
                }
                Some(Ask::Undo { id }) => {
                    if let Some(j) = work(|w| w.jobs.iter().find(|e| e.id == Some(id) && e.ended && e.job.can_undo()).map(|e| e.job.clone())) {
                        begin(Some(id), j.undo(), false, false);
                        work(|w| w.jobs.iter_mut().filter(|e| e.id == Some(id)).for_each(|e| e.kept = false));
                    }
                }
                Some(Ask::Password { file, word }) => crate::archive::set_password(&file, &word),
                Some(Ask::Access { at, word, key, pin, good }) => {
                    if let Some((site, _)) = crate::remote::of(&at) {
                        // without a password it looks in the store itself, and it never writes there
                        crate::remote::receive(&site, crate::remote::Access { keep: word.is_none(), word, key, pin, stored: false, good });
                    }
                }
                Some(Ask::Show) => come_up(),
                Some(Ask::Pause { id, on }) => work(|w| w.jobs.iter().filter(|e| e.id == Some(id) && !e.ended).for_each(|e| e.job.pause(on))),
                Some(Ask::Stop { id }) => work(|w| {
                    for e in w.jobs.iter_mut().filter(|e| e.id == Some(id) && !e.ended) {
                        e.stopped_there = true;
                        e.job.cancel();
                    }
                }),
                None => log::warn!("transfers: something was asked that makes no sense"),
            }
        }
        work(|w| w.alone = true);
    });
    bg::spawn("progress", report);
    loop {
        let quiet = work(|w| w.idle());
        if work(|w| w.wants_window()) {
            if let Err(e) = window() {
                log::error!("no window for the file transfers, which go on without: {e}");
                work(|w| w.blind = true);
            }
        } else if work(|w| w.alone && !w.busy()) {
            return Ok(());
        }
        rest(quiet, Duration::from_millis(30));
    }
}

/// Someone wants to see the window.
fn come_up() {
    work(|w| {
        (w.show, w.away) = (true, false);
        if let Some(ctx) = &w.ctx {
            #[cfg(windows)]
            shell::unminimize(w.hwnd);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    });
}

/// Tells the asking window how far everything is, writes it down for all others, and shows it on the taskbar button.
fn report() {
    let mut board = Note::new();
    #[cfg(windows)]
    let (mut shown, mut asking) = ((0, shell::TaskbarState::Off), 0);
    let mut over: HashMap<u64, usize> = HashMap::new();
    loop {
        // from before the look, so that the end of a job is still told and written down
        let quiet = work(|w| w.idle());
        let jobs: Vec<(u64, Arc<Job>)> = work(|w| w.jobs.iter().filter(|e| !e.ended).filter_map(|e| Some((e.id?, e.job.clone()))).collect());
        over.retain(|id, _| jobs.iter().any(|j| j.0 == *id));
        for (id, j) in &jobs {
            let hands = j.hands().into_iter().map(|h| (h.index, h.done, h.total, h.dst)).collect();
            let frac = readout(j.kind, &j.progress()).frac;
            tell(&Told::Going { id: *id, frac, speed: j.speed().map_or(0, |s| s.0 as u64), hands });
            tell(&Told::Stands { id: *id, how: How::of(j) });
            let items = j.over();
            let before = over.entry(*id).or_default();
            if items.len() != *before {
                *before = items.len();
                tell(&Told::Over { id: *id, items });
            }
        }
        if let Some(b) = &mut board {
            let seen: Vec<(u64, Arc<Job>)> = work(|w| w.jobs.iter().filter(|e| !e.ended && Work::seen(e)).map(|e| (e.n, e.job.clone())).collect());
            let pid = std::process::id();
            for (n, j) in &seen {
                for what in b.orders(*n) {
                    if what == "stop" { j.cancel() } else { j.pause(what == "pause") }
                }
            }
            b.say(&seen.iter().map(|(n, j)| Running { pid, frac: readout(j.kind, &j.progress()).frac, speed: j.speed().map_or(0, |s| s.0 as u64), title: job_title(j), more: Some((*n, How::of(j))) }).collect::<Vec<_>>());
            if b.asked() {
                come_up();
            }
        }
        #[cfg(windows)]
        {
            let (hwnd, state, ask) = work(|w| (w.hwnd, taskbar(w), w.jobs.iter().filter(|e| e.job.asking()).count()));
            if hwnd != 0 {
                if ask > asking {
                    shell::flash(hwnd);
                    if !shell::minimized(hwnd) {
                        shell::raise(hwnd);
                    }
                }
                if (hwnd, state) != shown {
                    shell::taskbar_state(hwnd, state);
                    shown = (hwnd, state);
                }
                // minimized, the window draws nothing, so it wouldn't close itself: up again, unseen, it does
                if shell::minimized(hwnd) && !work(|w| w.jobs.iter().any(Work::seen)) {
                    crate::ready::cloak(hwnd, true);
                    work(|w| w.unseen = true);
                    shell::unminimize(hwnd);
                }
            }
            asking = ask;
        }
        rest(quiet, Duration::from_millis(150));
    }
}

/// As Explorer shows it: yellow while paused, red while it needs an answer.
#[cfg(windows)]
fn taskbar(w: &Work) -> shell::TaskbarState {
    use shell::TaskbarState as S;
    let going: Vec<&Job> = w.jobs.iter().filter(|e| !e.ended).map(|e| &*e.job).collect();
    if going.is_empty() {
        return S::Off;
    }
    let done: f32 = going.iter().map(|j| readout(j.kind, &j.progress()).frac.unwrap_or(0.0)).sum();
    let percent = (done / going.len() as f32 * 100.0) as u8;
    if going.iter().any(|j| j.asking()) {
        S::Asking(percent)
    } else if going.iter().all(|j| j.paused()) {
        S::Paused(percent)
    } else {
        S::Going(percent)
    }
}

const WIDTH: f32 = 460.0;

/// Shows the window until nothing is left to show in it, or the person closes it.
fn window() -> eframe::Result<()> {
    let settings = Settings::load();
    set_logo(&settings.app_icon);
    let icon = logo_icon();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(tr("File transfers"))
        .with_app_id(daleris_integration::app::ID)
        .with_icon(Arc::new(icon))
        .with_inner_size([WIDTH, 170.0])
        .with_resizable(false)
        .with_maximize_button(false)
        // it comes up while the person goes on with something else, which keeps the keyboard
        .with_active(false);
    #[cfg(windows)]
    if let Some((_, pos)) = shell::fit_window([WIDTH, 360.0], [WIDTH, 170.0], 0, [16.0, 39.0]) {
        viewport = viewport.with_position(pos);
    }
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut options = eframe::NativeOptions { viewport, centered: !cfg!(windows), run_and_return: true, renderer: eframe::Renderer::Glow, ..Default::default() };
    #[cfg(windows)]
    shell::choose_renderer(&mut options);
    let shown = eframe::run_native(
        daleris_integration::app::NAME, // used as its id
        options,
        Box::new(move |cc| {
            install(&cc.egui_ctx);
            crate::motion::choose(&settings.animations);
            bg::spawn("still", || crate::motion::set_system_still(crate::motion::system_still()));
            apply(&cc.egui_ctx, settings.palette());
            work(|w| w.ctx = Some(cc.egui_ctx.clone()));
            Ok(Box::new(Window { height: 0.0, grown: 5, title: String::new(), put: None }))
        }),
    );
    // its own end is a message to this thread, which nobody may be reading any more
    #[cfg(windows)]
    shell::see_off(work(|w| w.hwnd));
    work(|w| {
        (w.ctx, w.hwnd, w.show) = (None, 0, false);
    });
    shown
}

struct Window {
    height: f32,
    /// frames left in which it may still be growing
    grown: u8,
    title: String,
    /// where it was put in its corner, to tell whether the person moved it since
    put: Option<(i32, i32)>,
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|h| h.as_raw()) {
                // Windows opens it behind the window in front, as it doesn't take the keyboard
                if work(|w| std::mem::replace(&mut w.hwnd, h.hwnd.get())) == 0 {
                    shell::raise(h.hwnd.get());
                }
            }
        }
        let ctx = ui.ctx().clone();
        let cards: Vec<(Arc<Job>, bool)> = work(|w| w.jobs.iter().filter(|e| Work::seen(e)).map(|e| (e.job.clone(), e.kept)).collect());
        if ctx.input(|i| i.viewport().close_requested()) {
            self.closing(&ctx, &cards);
        } else if cards.is_empty() || !work(|w| w.wants_window()) {
            // off the screen at once: it takes a moment to go, with nothing in it
            #[cfg(windows)]
            if !work(|w| std::mem::replace(&mut w.unseen, true)) {
                crate::ready::cloak(work(|w| w.hwnd), true);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        #[cfg(windows)]
        if !cards.is_empty() && work(|w| std::mem::take(&mut w.unseen)) {
            // something new came in before it closed
            crate::ready::cloak(work(|w| w.hwnd), false);
        }
        let title = match &cards[..] {
            [(j, false)] => match readout(j.kind, &j.progress()).frac {
                Some(f) => format!("{:.0} %  {}", f * 100.0, job_title(j)),
                None => job_title(j),
            },
            _ => tr("File transfers").to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG())).show(ui, |ui| {
            // the margin inside, so the scroll bar is beside the cards and not on them
            let list = egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Frame::new().inner_margin(16).show(ui, |ui| {
                    ui.set_width(WIDTH - 32.0);
                    for (i, (j, kept)) in cards.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(10.0);
                        }
                        if *kept { stopped_card(ui, j) } else { card(ui, j) }
                    }
                });
            });
            // as tall as what's in it, up to where it scrolls
            let height = list.content_size.y.clamp(100.0, 620.0).ceil();
            if !cards.is_empty() && (height - self.height).abs() > 0.5 {
                self.height = height;
                self.grown = 5;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(WIDTH, height)));
            }
        });
        // the new size is there a frame or two later
        if self.grown > 0 {
            self.grown -= 1;
            self.to_its_place(frame);
            ctx.request_repaint();
        }
        ctx.request_repaint_after(Duration::from_millis(150));
    }
}

impl Window {
    /// Into its corner, when it has one and the person hasn't moved it away from there; on the screen as it grows, else.
    fn to_its_place(&mut self, frame: &eframe::Frame) {
        let place = work(|w| w.place.clone());
        let corner = match place.as_str() {
            "top_left" => Some((false, false)),
            "top_right" => Some((true, false)),
            "bottom_left" => Some((false, true)),
            "bottom_right" => Some((true, true)),
            _ => None,
        };
        if let Some(corner) = corner {
            return into_corner(frame, corner, &mut self.put, work(|w| w.hwnd));
        }
        #[cfg(windows)]
        shell::keep_on_screen(work(|w| w.hwnd));
    }

    /// Closing it stops nothing. What was stopped already is put away; with something still going on it's out of the
    /// way until it needs an answer: on the taskbar on Windows, and elsewhere, where a desktop may have no such place,
    /// gone until the status bar brings it back.
    fn closing(&mut self, ctx: &egui::Context, cards: &[(Arc<Job>, bool)]) {
        let busy = cards.iter().any(|c| !c.1);
        work(|w| w.jobs.iter_mut().for_each(|e| e.kept = false));
        if busy && cfg!(windows) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        } else if busy {
            work(|w| w.away = true);
        }
    }
}

/// Into a corner of its screen, the right one and the lower one or not, unless the person has moved it since it was `put`
/// there: then it only stays on the screen.
pub(super) fn into_corner(frame: &eframe::Frame, (right, bottom): (bool, bool), put: &mut Option<(i32, i32)>, _hwnd: isize) {
    let Some(w) = frame.winit_window() else { return };
    if put.is_some() && w.outer_position().ok().map(|p| (p.x, p.y)) != *put {
        #[cfg(windows)]
        shell::keep_on_screen(_hwnd);
        return;
    }
    #[cfg(windows)]
    let area = shell::work_area(_hwnd);
    // ponytail: the whole screen, less what a bar at its edges usually takes. Asking each desktop for its bars if
    // that's ever not enough
    #[cfg(not(windows))]
    let area = w.current_monitor().or_else(|| w.primary_monitor()).map(|m| {
        let (p, s, bar) = (m.position(), m.size(), (36.0 * m.scale_factor()) as i32);
        (p.x, p.y + bar, p.x + s.width as i32, p.y + s.height as i32 - bar)
    });
    let Some((l, t, r, b)) = area else { return };
    let (size, gap) = (w.outer_size(), (12.0 * w.scale_factor()) as i32);
    let x = if right { r - size.width as i32 - gap } else { l + gap };
    let y = if bottom { b - size.height as i32 - gap } else { t + gap };
    // Wayland doesn't say where a window is, and doesn't take a place for it either
    let Ok(mut to) = w.outer_position() else { return };
    (to.x, to.y) = (x, y);
    w.set_outer_position(to);
    *put = Some((x, y));
}

fn job_title(j: &Job) -> String {
    title_of(j.kind, &j.sources, j.dest.as_deref())
}

pub(super) fn title_of(kind: Kind, sources: &[PathBuf], dest: Option<&Path>) -> String {
    let to = dest.map(file_name).unwrap_or_default();
    match (kind, sources) {
        (Kind::Copy, [one]) => trf!("Copying \"{name}\" to {folder}", name = file_name(one), folder = to),
        (Kind::Copy, more) => trf!("Copying {count} items to {folder}", count = more.len(), folder = to),
        (Kind::Move, [one]) => trf!("Moving \"{name}\" to {folder}", name = file_name(one), folder = to),
        (Kind::Move, more) => trf!("Moving {count} items to {folder}", count = more.len(), folder = to),
        (Kind::Pack, [one]) => trf!("Compressing \"{name}\" to {folder}", name = file_name(one), folder = to),
        (Kind::Pack, more) => trf!("Compressing {count} items to {folder}", count = more.len(), folder = to),
        (Kind::Delete, [one]) => trf!("Deleting \"{name}\"", name = file_name(one)),
        (Kind::Delete, more) => trf!("Deleting {count} items", count = more.len()),
        (Kind::Undo, [one]) => trf!("Undoing \"{name}\"", name = file_name(one)),
        (Kind::Undo, more) => trf!("Undoing {count} items", count = more.len()),
    }
}

/// A job's card: what it's doing, how far it is, and its question if it has one.
fn card(ui: &mut Ui, j: &Job) {
    let p = j.progress();
    let r = readout(j.kind, &p);
    let question = j.question();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // it can take a while, as on a share that has stopped answering
            if j.cancelled() {
                ui.disable();
            }
            if small_btn(ui, I_CLOSE, tr("Stop")) {
                j.cancel();
            }
            if j.paused() {
                if small_btn(ui, I_PLAY, tr("Continue")) {
                    j.pause(false);
                }
            } else if small_btn(ui, I_PAUSE, tr("Pause")) {
                j.pause(true);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(job_title(j)).strong()).truncate());
            });
        });
    });
    // what's being worked on, and which of how many
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(&r.count).small().color(FAINT()));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let name = match &question {
                    _ if j.cancelled() => tr("Stopping").to_string(),
                    // everything that can be done is done
                    Some(Question::Errors { .. }) => tr("Waiting for your answer").to_string(),
                    _ if j.paused() => tr("Paused").to_string(),
                    _ => p.current.clone(),
                };
                ui.add(egui::Label::new(egui::RichText::new(name).color(DIM())).truncate());
            });
        });
    });
    ui.add_space(6.0);
    if matches!(j.kind, Kind::Delete | Kind::Undo) {
        ui.add(egui::ProgressBar::new(r.frac.unwrap_or(0.0)).fill(SEL_STRONG()).desired_height(6.0).animate(r.frac.is_none()));
    } else {
        speed_graph(ui, &j.course(), r.frac);
    }
    ui.add_space(6.0);
    // two columns: how much on the left, how far and how long on the right
    let pair = |ui: &mut Ui, left: &str, right: &str, color: Color32| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(left).color(color));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(right).color(color));
            });
        });
    };
    let percent = r.frac.map(|f| format!("{:.0} %", f * 100.0)).unwrap_or_default();
    pair(ui, &r.amount, &percent, TEXT());
    let moving = !j.paused() && !j.cancelled() && !matches!(question, Some(Question::Errors { .. }));
    pair(ui, r.speed.as_deref().filter(|_| moving).unwrap_or(""), r.left.as_deref().filter(|_| moving).unwrap_or(""), DIM());
    if let Some(q) = question {
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let answer = match &q {
            Question::Conflict { dst, from, there, can_replace } => conflict(ui, j, p.files_total > 1, dst, from, there, *can_replace),
            Question::Password { file, wrong } => password(ui, j, file, *wrong),
            Question::Errors { count, shown, needs_admin } => errors(ui, j.kind, *count, shown, *needs_admin),
        };
        if let Some(a) = answer {
            j.answer(a);
        }
    }
}

/// A job the person stopped: what it did already is still there, and can be taken back. Or an undo, with what it had
/// to leave.
fn stopped_card(ui: &mut Ui, j: &Arc<Job>) {
    let p: Progress = j.progress();
    if j.kind == Kind::Undo {
        let n = p.failed.len();
        ui.label(egui::RichText::new(trn!(n, "{n} item couldn't be undone", "{n} items couldn't be undone")).strong());
        ui.add_space(4.0);
        for f in p.failed.iter().take(50) {
            ui.add(egui::Label::new(egui::RichText::new(f).color(DIM())).wrap());
        }
        ui.add_space(8.0);
        if button(ui, None, tr("Close"), true).clicked() {
            work(|w| w.jobs.iter_mut().filter(|e| Arc::ptr_eq(&e.job, j)).for_each(|e| e.kept = false));
        }
        return;
    }
    ui.add(egui::Label::new(egui::RichText::new(job_title(j)).strong()).truncate());
    ui.label(egui::RichText::new(trf!("Stopped, with {done} done", done = readout(j.kind, &p).amount)).color(DIM()));
    ui.add_space(8.0);
    let mut away = false;
    ui.horizontal(|ui| {
        if button(ui, None, tr("Undo"), true).on_hover_text(if j.kind == Kind::Move { tr("Moves back what was moved already") } else { tr("Deletes what was copied already") }).clicked() {
            begin(work(|w| w.jobs.iter().find(|e| Arc::ptr_eq(&e.job, j)).and_then(|e| e.id)), j.undo(), false, false);
            away = true;
        }
        if button(ui, None, tr("Keep what's done"), true).clicked() {
            away = true;
        }
    });
    if away {
        work(|w| w.jobs.iter_mut().filter(|e| Arc::ptr_eq(&e.job, j)).for_each(|e| e.kept = false));
    }
}

/// How fast it went at each percent of the way, filled as far as it is: the progress bar and the speed in one, as
/// Explorer's details show them.
fn speed_graph(ui: &mut Ui, course: &[f32], frac: Option<f32>) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 4, HOVER());
    let Some(frac) = frac else {
        // how much there is isn't known yet: a piece going across
        let t = (ui.input(|i| i.time) as f32 * 0.6).fract() * 1.3 - 0.3;
        let x = |f: f32| r.left() + r.width() * f.clamp(0.0, 1.0);
        p.rect_filled(Rect::from_min_max(pos2(x(t), r.bottom() - 4.0), pos2(x(t + 0.3), r.bottom())), 0, ACCENT());
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        return;
    };
    let done = r.left() + r.width() * frac;
    let top = course.iter().copied().fold(0.0, f32::max) * 1.25;
    // at least as tall as a progress bar, so how far it is always shows
    let height = |v: f32| if top > 0.0 { (v / top * r.height()).max(4.0) } else { 4.0 };
    let step = r.width() / 100.0;
    let mut x = r.left();
    let mut i = 0;
    while x < done {
        let v = course.get(i).or(course.last()).copied().unwrap_or(0.0);
        let to = (x + step).min(done);
        p.rect_filled(Rect::from_min_max(pos2(x, r.bottom() - height(v)), pos2(to, r.bottom())), 0, ACCENT());
        (x, i) = (r.left() + step * (i + 1) as f32, i + 1);
    }
    if let Some(at) = resp.hover_pos().filter(|at| at.x < done) {
        if let Some(v) = course.get(((at.x - r.left()) / step) as usize) {
            resp.on_hover_text_at_pointer(format!("{}/s", crate::util::fmt_size(*v as u64)));
        }
    }
}

/// A name that's taken, with both sides of it.
fn conflict(ui: &mut Ui, j: &Job, many: bool, dst: &Path, from: &Side, there: &Side, can_replace: bool) -> Option<Answer> {
    let mut answer = None;
    let all_id = egui::Id::unique(("op_all", std::ptr::from_ref(j) as usize));
    let mut all = ui.data(|d| d.get_temp::<bool>(all_id).unwrap_or(false));
    ui.label(egui::RichText::new(if there.is_dir { tr("There's already a folder with this name") } else { tr("There's already a file with this name") }).strong());
    ui.add(egui::Label::new(file_name(dst)).truncate()).on_hover_text(dst.display().to_string());
    ui.add_space(6.0);
    let newer = |a: &Side, b: &Side| a.modified.zip(b.modified).is_some_and(|(x, y)| x > y);
    side_row(ui, if j.kind == Kind::Move { tr("Being moved") } else { tr("Being copied") }, from, newer(from, there));
    side_row(ui, tr("Already there"), there, newer(there, from));
    if many {
        ui.add_space(6.0);
        tick_box(ui, egui::Checkbox::new(&mut all, tr("Do the same for every other one")));
        ui.data_mut(|d| d.insert_temp(all_id, all));
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if can_replace {
            if button(ui, None, tr("Replace"), true).clicked() {
                answer = Some(Choice::Replace);
            }
            if button(ui, None, tr("Only if newer"), true).on_hover_text(tr("Replaces it if the new one was changed later, and leaves it otherwise")).clicked() {
                answer = Some(Choice::ReplaceOlder);
            }
        }
        if button(ui, None, tr("Keep both"), true).on_hover_text(tr("The new one gets a number after its name")).clicked() {
            answer = Some(Choice::KeepBoth);
        }
        if button(ui, None, tr("Skip"), true).clicked() {
            answer = Some(Choice::Skip);
        }
    });
    answer.map(|c| Answer::Conflict(c, all))
}

/// An archive that's locked.
fn password(ui: &mut Ui, j: &Job, file: &Path, wrong: bool) -> Option<Answer> {
    let id = egui::Id::unique(("op_password", std::ptr::from_ref(j) as usize));
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    ui.add(egui::Label::new(egui::RichText::new(trf!("Password for {name}", name = file_name(file))).strong()).truncate()).on_hover_text(file.display().to_string());
    ui.add_space(6.0);
    archives::password_field(ui, &mut text, wrong, ui.available_width());
    ui.add_space(8.0);
    let enter = !text.is_empty() && enter_says_yes(ui);
    let mut answer = None;
    ui.horizontal(|ui| {
        if button(ui, None, tr("Continue"), !text.is_empty()).clicked() || enter {
            answer = Some(Answer::Password(text.clone()));
        }
        if button(ui, None, tr("Stop"), true).clicked() {
            answer = Some(Answer::Cancel);
        }
    });
    ui.data_mut(|d| if answer.is_some() { d.remove::<String>(id); } else { d.insert_temp(id, text); });
    answer
}

fn tick_box(ui: &mut Ui, check: egui::Checkbox) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, FAINT());
        ui.add(check)
    })
    .inner
}

fn side_row(ui: &mut Ui, label: &str, s: &Side, newer: bool) {
    // as wide as the widest of the three labels in the language shown, so both rows line up
    let font = egui::TextStyle::Body.resolve(ui.style());
    let w = [tr("Being moved"), tr("Being copied"), tr("Already there")].iter().map(|l| ui.fonts_mut(|f| f.layout_no_wrap(l.to_string(), font.clone(), DIM()).size().x)).fold(0.0, f32::max) + 12.0;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(w.max(110.0), 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(w.max(110.0));
            ui.label(egui::RichText::new(label).color(DIM()));
        });
        let mut parts = Vec::new();
        if !s.is_dir {
            parts.push(crate::util::fmt_size(s.size));
        }
        if let Some(m) = s.modified {
            parts.push(trf!("changed {date}", date = crate::util::fmt_filetime(m)));
        }
        ui.label(parts.join(", "));
        if newer {
            ui.label(egui::RichText::new(tr("newer")).small().color(ACCENT()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_nothing_to_do_it_sleeps_until_something_comes() {
        assert!(work(|w| w.idle()));
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            rest(true, Duration::ZERO);
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "it's still asleep");
        work(|w| w.alone = true);
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok(), "the window is gone, so it has to see to its end");
        work(|w| w.alone = false);
    }

    fn asking() -> How {
        How { kind: Kind::Copy, paused: false, stopped: true, done: 5, total: 20, files: false, left: Some(7), asks: Some("a\tb.txt is there already".into()) }
    }

    #[test]
    fn a_job_of_another_window_is_asked_by_a_file_and_each_order_counts_once() {
        let dir = std::env::temp_dir().join(format!("daleris-orders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = Note { file: dir.join("12"), show: dir.join("12.show"), said: String::new(), at: Instant::now() };
        for f in ["12.3.stop", "12.4.pause", "13.3.pause"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        assert!(read_board(&dir).is_empty(), "an order is nobody's transfer");
        assert_eq!((note.orders(3).collect::<Vec<_>>(), note.orders(3).count(), note.orders(4).collect::<Vec<_>>()), (vec!["stop"], 0, vec!["pause"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_stopped_from_its_window_is_offered_there_and_not_here() {
        for there in [true, false] {
            let from = std::env::temp_dir().join(format!("daleris-stopped-{}-{there}", std::process::id()));
            std::fs::create_dir_all(from.join("to")).unwrap();
            std::fs::write(from.join("a"), "a").unwrap();
            let job = Arc::new(Job::new(Kind::Copy, vec![from.join("a")], Some(from.join("to"))));
            job.run(&|_| Answer::Skip);
            job.cancel();
            let mut w = Work { place: "float".into(), jobs: vec![Entry { id: Some(1), n: 1, stopped_there: there, job: job.clone(), ended: false, kept: false }], ..Default::default() };
            assert!(job.can_undo() && w.over(&job, Some(1), 0));
            assert_eq!(w.wants_window(), !there);
            std::fs::remove_dir_all(&from).unwrap();
        }
    }

    #[test]
    fn what_is_running_is_read_back_as_written() {
        let jobs = vec![
            Running { pid: 7, frac: Some(0.25), speed: 3_000_000, title: "Copying \"a\tb\nc ü\" to X".into(), more: Some((3, asking())) },
            Running { pid: 7, frac: None, speed: 0, title: "Deleting 3 items".into(), more: None },
        ];
        let lines = board_lines(&jobs);
        assert_eq!(read_board_lines(7, &lines), jobs);
        // a window from before 0.0.10 takes the first three fields, which are what they were
        assert!(lines.starts_with("0.25\t3000000\t") && lines.lines().nth(1) == Some("\t0\tDeleting 3 items"), "{lines}");
        // a newer program may say more, or have a kind this one doesn't know: then it's shown without buttons
        assert_eq!(read_board_lines(7, "0.5\t1\tx\t4\tm\tpz\t1\t2\t\t\tmore\n")[0].more, Some((4, How { kind: Kind::Move, paused: true, stopped: false, done: 1, total: 2, files: false, left: None, asks: None })));
        assert_eq!(read_board_lines(7, "0.5\t1\tx\t4\tq\t\t1\t2\t\t\n"), [Running { pid: 7, frac: Some(0.5), speed: 1, title: "x".into(), more: None }]);
        // half a line, or something else altogether, is nobody's transfer
        assert!(read_board_lines(7, "0.5\t12\nrubbish\n").is_empty());
    }

    #[test]
    fn what_an_undo_had_to_leave_is_said_in_one_place() {
        let undo = |place: &str, failed: usize| {
            let job = Arc::new(Job::new(Kind::Undo, vec!["/a".into()], None));
            let mut w = Work { place: place.into(), jobs: vec![Entry { id: None, n: 1, stopped_there: false, job: job.clone(), ended: false, kept: false }], ..Default::default() };
            (w.over(&job, Some(7), failed), w.wants_window())
        };
        assert_eq!((undo("none", 1), undo("float", 1), undo("none", 0)), ((true, false), (false, true), (false, false)));
        // the job it took back is over for the window that hears it
        let told = |failed| TransferNews(Told::Done { id: 7, can_undo: false, failed, first: "a: in use".into() });
        let f = Transfers::default().hear(told(2)).unwrap();
        assert_eq!((f.kind, f.failed, f.first.as_str(), f.can_undo), (Kind::Undo, 2, "a: in use", false));
        assert!(Transfers::default().hear(TransferNews(Told::Over { id: 7, items: vec![0] })).is_none());
    }

    #[test]
    fn everyones_transfers_are_read_but_not_those_of_a_dead_process() {
        let dir = std::env::temp_dir().join(format!("daleris-board-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let one = |pid| Running { pid, frac: Some(0.5), speed: 1, title: "x".into(), more: None };
        for pid in [12, 5, 9] {
            std::fs::write(dir.join(pid.to_string()), board_lines(&[one(pid)])).unwrap();
        }
        std::fs::write(dir.join("12.show"), "").unwrap();
        std::fs::File::options().write(true).open(dir.join("9")).unwrap().set_modified(std::time::SystemTime::now() - STALE * 2).unwrap();
        assert_eq!(read_board(&dir), [one(5), one(12)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_is_said_reads_back() {
        let odd = PathBuf::from("/tmp/100% a\tb\nc\u{fc} \\ x");
        for a in [
            Ask::Start { id: 7, kind: Kind::Move, share: true, shelf: true, dest: Some("/to".into()), sources: vec![odd.clone(), "/b".into()], packing: Packing::default() },
            Ask::Start { id: 7, kind: Kind::Move, share: false, shelf: true, dest: Some("/to".into()), sources: vec!["/b".into()], packing: Packing::default() },
            Ask::Start { id: 8, kind: Kind::Delete, share: false, shelf: false, dest: None, sources: vec!["/b".into()], packing: Packing::default() },
            Ask::Start { id: 9, kind: Kind::Pack, share: false, shelf: false, dest: Some("/a.7z".into()), sources: vec!["/b".into()], packing: Packing { strength: 2, password: Some("a\tb\n%09 \\ \u{fc}".into()) } },
            Ask::Start { id: 9, kind: Kind::Pack, share: false, shelf: false, dest: Some("/a.7z".into()), sources: vec!["/b".into()], packing: Packing { strength: 0, password: None } },
            Ask::Undo { id: 7 },
            Ask::Show,
            Ask::Pause { id: 7, on: true },
            Ask::Stop { id: 7 },
            Ask::Access { at: "sftp://me@nas/".into(), word: Some("a\tb %09 \\ \u{fc}".into()), key: Some(odd.clone()), pin: Some("ab12".into()), good: true },
            Ask::Access { at: "ftpes://me@nas/".into(), word: None, key: None, pin: None, good: false },
        ] {
            assert_eq!(Ask::read(&a.line()), Some(a.clone()));
            assert!(!a.line().contains('\n'));
        }
        for t in [
            Told::Going { id: 1, frac: Some(0.25), speed: 9, hands: vec![(0, 1, 2, Some(odd.clone())), (3, 0, 0, None)] },
            Told::Going { id: 1, frac: None, speed: 0, hands: vec![] },
            Told::Stands { id: 1, how: asking() },
            Told::Over { id: 1, items: vec![0, 5] },
            Told::Done { id: 1, can_undo: true, failed: 2, first: "a\tb: gone".into() },
        ] {
            assert_eq!(Told::read(&t.line()), Some(t));
        }
        assert_eq!(Ask::read("start\t1\tc\t0\t/to"), None, "nothing to copy");
        assert!(matches!(Ask::read("start\t1\tp\t0\t/a.zip\t/b"), Some(Ask::Start { kind: Kind::Pack, packing: Packing { strength: 1, password: None }, .. })), "as it was asked before there was a choice");
        assert_eq!((Ask::read("start\t1\tp7\t0\t/a.zip\t/b"), Ask::read("start\t1\tpü\t0\t/a.zip\t/b")), (None, None));
        assert_eq!(Ask::read(""), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_x_server_that_is_gone_is_not_counted_on() {
        std::fs::create_dir_all("/tmp/.X11-unix").unwrap();
        let n = std::process::id();
        let at = format!("/tmp/.X11-unix/X{n}");
        let there = std::os::unix::net::UnixListener::bind(&at).unwrap();
        assert!(x_answers(&format!(":{n}")) && x_answers(&format!("unix:{n}.0")));
        drop(there);
        // a program another test starts at this moment has it open too, until it begins
        let gone = (0..50).any(|_| !x_answers(&format!(":{n}")) || { std::thread::sleep(Duration::from_millis(20)); false });
        assert!(gone, "its socket is still there, and nobody listens");
        std::fs::remove_file(at).unwrap();
        assert!(!x_answers(&format!(":{n}")) && !x_answers("") && !x_answers("pc:0") && !x_answers(":x"));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_unicode_gets_through() {
        use std::os::unix::ffi::OsStrExt;
        let p = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/bad\xffname"));
        assert_eq!(unesc(&esc(p)), p);
    }

    #[test]
    fn a_job_knows_its_own_items() {
        let sep = std::path::MAIN_SEPARATOR;
        let mut job = Moving::new(1, Kind::Copy, vec![PathBuf::from(format!("{sep}work{sep}Report.txt"))], None);
        assert!(job.leaving(Path::new(&format!("{sep}work{sep}Report.txt{sep}"))).is_some());
        assert_eq!(job.leaving(Path::new(&format!("{sep}work{sep}report.txt"))).is_some(), cfg!(any(windows, target_os = "macos")), "case counts where the system says");
        assert!(job.leaving(Path::new(&format!("{sep}work{sep}Other.txt"))).is_none());
        let to = PathBuf::from(format!("{sep}to{sep}Report.txt"));
        job.hear(Told::Going { id: 1, frac: None, speed: 5, hands: vec![(0, 1, 4, Some(to.clone())), (9, 0, 0, None)] });
        assert_eq!(job.arriving(&to).map(|h| h.frac()), Some(0.25));
        job.hear(Told::Over { id: 1, items: vec![0] });
        assert!(job.leaving(Path::new(&format!("{sep}work{sep}Report.txt"))).is_none());
    }
}
