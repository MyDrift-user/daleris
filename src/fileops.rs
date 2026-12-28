//! Copying, moving and deleting for good, with Daleris's own progress, questions and cancel instead of the system's dialogs.
//!
//! A job runs on a thread of its own, which hands the files to several workers (see `Pool`): most of the time a small
//! file takes goes into opening, checking and closing it, by the disk, the virus scanner or the server, and that's done
//! for many at once as well as for one. How many depends on the drives.
//!
//! A name that's taken or a file that fails never holds up the rest. The workers put it aside, and the job's own thread
//! puts up a question and waits for the window to answer it while they carry on. Failures are asked about together, once
//! everything else is done.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

#[cfg(windows)]
use windows::core::PCWSTR;

use crate::fsx;
use crate::i18n::{tr, tx};
use crate::remote;

mod archives;
mod packing;
pub use archives::ODD_PASSWORD;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Copy,
    Move,
    Delete,
    /// takes back what a copy or move did
    Undo,
    /// packs the items into the archive `dest`, whose ending says the format
    Pack,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// still finding out how much there is, while the first files are on their way already
    Counting,
    Working,
    Done,
}

/// Where a job stands, as the window shows it.
#[derive(Clone, Debug)]
pub struct Progress {
    pub stage: Stage,
    pub files_total: u64,
    pub files_done: u64,
    pub bytes_total: u64,
    pub bytes_done: u64,
    /// the name last started on
    pub current: String,
    /// bytes and files a second, lately
    pub speed: Option<(f64, f64)>,
    /// items left alone because of a question's answer
    pub skipped: u64,
    /// what went wrong with items that were skipped after all
    pub failed: Vec<String>,
    #[cfg_attr(not(windows), allow(dead_code))]
    /// what's left for the system to do, when the person asked for that: from where, and to where under its final name
    pub handed_off: Vec<(PathBuf, PathBuf)>,
    pub cancelled: bool,
}

/// One side of a name that's taken: what's being copied or moved, or what's there already.
#[derive(Clone, Debug)]
pub struct Side {
    pub size: u64,
    /// as a FILETIME, for `util::fmt_filetime`
    pub modified: Option<u64>,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub enum Question {
    /// `dst` exists already. A folder is never replaced, so `can_replace` is false when either side is one.
    Conflict { dst: PathBuf, from: Side, there: Side, can_replace: bool },
    /// What failed, and why, all together: `count` of them, the first few in `shown`. `needs_admin` when the system
    /// could do some with administrator rights.
    Errors { count: usize, shown: Vec<(PathBuf, String)>, needs_admin: bool },
    /// an archive is locked; `wrong` when the password there was isn't it
    Password { file: PathBuf, wrong: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Replace,
    /// replace what's older than the new one, leave the rest
    ReplaceOlder,
    Skip,
    KeepBoth,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Answer {
    /// what to do with this name, and whether to do the same for every other one
    Conflict(Choice, bool),
    Retry,
    Skip,
    /// let the system do those that need administrator rights, which can ask for them
    HandOff,
    Password(String),
    Cancel,
}

/// One of the items the person chose, and how far along it is.
struct Item {
    src: PathBuf,
    /// where it goes under its final name, once that's known
    dst: OnceLock<PathBuf>,
    total: AtomicU64,
    done: AtomicU64,
    /// something of it has been started on, and all of it is over with
    begun: AtomicBool,
    over: AtomicBool,
}

/// An item as the window shows it.
pub struct Hand {
    pub src: PathBuf,
    pub dst: Option<PathBuf>,
    pub done: u64,
    pub total: u64,
    /// which of how many the person chose
    pub index: usize,
    pub count: usize,
}

impl Hand {
    pub fn frac(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f32 / self.total as f32).clamp(0.0, 1.0) }
    }
}

/// Bytes and files a second, smoothed, and what they were at each percent of the way.
#[derive(Default)]
struct Speed {
    last: Option<(Instant, u64, u64)>,
    now: Option<(f64, f64)>,
    /// bytes a second at each percent done, as far as the job got
    course: Vec<f32>,
}

pub struct Job {
    pub kind: Kind,
    pub sources: Vec<PathBuf>,
    pub dest: Option<PathBuf>,
    /// for `Kind::Pack`
    pub packing: crate::archive::Packing,
    pub started: Instant,
    items: Vec<Item>,
    /// what it did, for taking it back
    made: Mutex<Vec<Made>>,
    /// what the person chose and was moved to or from a server, all of it, and can't be taken back: from where, and to
    /// where
    moved_far: Mutex<Vec<(PathBuf, PathBuf)>>,
    /// for an undo: what the other job did, and which kind that was
    back: Option<(Kind, Vec<Made>)>,
    files_total: AtomicU64,
    files_done: AtomicU64,
    bytes_total: AtomicU64,
    bytes_done: AtomicU64,
    current: Mutex<OsString>,
    speed: Mutex<Speed>,
    outcome: Mutex<Outcome>,
    question: Mutex<Option<Question>>,
    answers: (Mutex<Sender<Answer>>, Mutex<Receiver<Answer>>),
    counted: AtomicBool,
    cancel: AtomicBool,
    pause: AtomicBool,
    done: AtomicBool,
}

#[derive(Default)]
struct Outcome {
    skipped: u64,
    failed: Vec<String>,
    handed_off: Vec<(PathBuf, PathBuf)>,
}

impl Job {
    pub fn new(kind: Kind, sources: Vec<PathBuf>, dest: Option<PathBuf>) -> Job {
        let (tx, rx) = channel();
        let item = |src: &PathBuf| Item { src: src.clone(), dst: OnceLock::new(), total: AtomicU64::new(0), done: AtomicU64::new(0), begun: AtomicBool::new(false), over: AtomicBool::new(false) };
        Job {
            kind,
            items: sources.iter().map(item).collect(),
            made: Mutex::default(),
            moved_far: Mutex::default(),
            back: None,
            sources,
            dest,
            packing: Default::default(),
            started: Instant::now(),
            files_total: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            current: Mutex::default(),
            speed: Mutex::default(),
            outcome: Mutex::default(),
            question: Mutex::new(None),
            answers: (Mutex::new(tx), Mutex::new(rx)),
            counted: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            done: AtomicBool::new(false),
        }
    }

    pub fn progress(&self) -> Progress {
        let o = self.outcome.lock().unwrap();
        let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
        Progress {
            stage: if self.finished() {
                Stage::Done
            } else if self.counted.load(Ordering::Relaxed) {
                Stage::Working
            } else {
                Stage::Counting
            },
            files_total: n(&self.files_total),
            files_done: n(&self.files_done),
            bytes_total: n(&self.bytes_total),
            bytes_done: n(&self.bytes_done),
            current: self.current.lock().unwrap().to_string_lossy().into_owned(),
            speed: self.speed(),
            skipped: o.skipped,
            failed: o.failed.clone(),
            handed_off: o.handed_off.clone(),
            cancelled: self.cancelled(),
        }
    }

    pub fn question(&self) -> Option<Question> {
        self.question.lock().unwrap().clone()
    }

    pub fn asking(&self) -> bool {
        self.question.lock().unwrap().is_some()
    }

    pub fn answer(&self, a: Answer) {
        *self.question.lock().unwrap() = None;
        let _ = self.answers.0.lock().unwrap().send(a);
    }

    fn hand(&self, index: usize) -> Hand {
        let i = &self.items[index];
        let total = i.total.load(Ordering::Relaxed);
        Hand { src: i.src.clone(), dst: i.dst.get().cloned(), done: i.done.load(Ordering::Relaxed).min(total), total, index, count: self.items.len() }
    }

    fn in_hand(&self, index: usize) -> bool {
        let i = &self.items[index];
        i.begun.load(Ordering::Relaxed) && !i.over.load(Ordering::Relaxed)
    }

    /// The items being worked on right now.
    pub fn hands(&self) -> Vec<Hand> {
        (0..self.items.len()).filter(|&i| self.in_hand(i)).map(|i| self.hand(i)).collect()
    }

    /// Which items are over with.
    pub fn over(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.items[i].over.load(Ordering::Relaxed)).collect()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn pause(&self, on: bool) {
        self.pause.store(on, Ordering::Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed)
    }

    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Puts up the question and waits for the window to answer it; Cancel if the job is cancelled meanwhile. Once nobody
    /// `sees` it, what it's about is left alone and counts as failed.
    pub fn wait_for(&self, q: Question, sees: &dyn Fn() -> bool) -> Answer {
        *self.question.lock().unwrap() = Some(q.clone());
        let rx = self.answers.1.lock().unwrap();
        loop {
            if !sees() {
                *self.question.lock().unwrap() = None;
                return match q {
                    Question::Conflict { dst, there, .. } => {
                        self.fail(&dst, if there.is_dir { tr("There's already a folder with this name") } else { tr("There's already a file with this name") });
                        Answer::Conflict(Choice::Skip, false)
                    }
                    Question::Errors { .. } => Answer::Skip,
                    Question::Password { file, wrong } => {
                        self.fail(&file, &crate::archive::Problem::Password { wrong }.say());
                        Answer::Cancel
                    }
                };
            }
            if let Ok(a) = rx.recv_timeout(Duration::from_millis(100)) {
                return a;
            }
            self.sample();
            if self.cancelled() {
                *self.question.lock().unwrap() = None;
                return Answer::Cancel;
            }
        }
    }

    /// Bytes and files a second, lately; None while there's nothing to go by.
    pub fn speed(&self) -> Option<(f64, f64)> {
        self.speed.lock().unwrap().now
    }

    /// Bytes a second at each percent of the way so far, for the graph.
    pub fn course(&self) -> Vec<f32> {
        self.speed.lock().unwrap().course.clone()
    }

    /// Takes the speed since it was last asked, if that's long enough ago to say anything.
    fn sample(&self) {
        let mut s = self.speed.lock().unwrap();
        if self.paused() {
            s.last = None;
            return;
        }
        let (at, bytes, files) = (Instant::now(), self.bytes_done.load(Ordering::Relaxed), self.files_done.load(Ordering::Relaxed));
        let Some((t, b, f)) = s.last else {
            s.last = Some((at, bytes, files));
            return;
        };
        let secs = (at - t).as_secs_f64();
        if secs < 0.25 {
            return;
        }
        s.last = Some((at, bytes, files));
        let new = (bytes.saturating_sub(b) as f64 / secs, files.saturating_sub(f) as f64 / secs);
        // about three seconds of memory: steady enough to read, quick enough to notice a change
        let w = 1.0 - (-secs / 3.0).exp();
        let now = s.now.map_or(new, |old| (old.0 + (new.0 - old.0) * w, old.1 + (new.1 - old.1) * w));
        s.now = Some(now);
        let total = self.bytes_total.load(Ordering::Relaxed);
        if self.counted.load(Ordering::Relaxed) && total > 0 {
            let percent = (bytes.min(total) * 100 / total) as usize;
            while s.course.len() <= percent {
                s.course.push(now.0 as f32);
            }
        }
    }

    fn fail(&self, name: &Path, message: &str) {
        let name = name.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.display().to_string());
        self.outcome.lock().unwrap().failed.push(format!("{name}: {message}"));
    }

    /// Does the whole job, asking `ask` whenever it needs a decision.
    pub fn run(&self, ask: &dyn Fn(Question) -> Answer) {
        // whatever happens, a job that's over says so
        struct Over<'a>(&'a Job);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                self.0.done.store(true, Ordering::Release);
            }
        }
        let _over = Over(self);
        #[cfg(windows)]
        let _awake = Awake::new();
        if let Some((kind, made)) = &self.back {
            return self.take_back(*kind, made);
        }
        let from_archive = self.kind == Kind::Copy && self.sources.first().is_some_and(|s| crate::archive::is_inside(s));
        if (from_archive || self.kind == Kind::Pack) && self.sources.iter().chain(self.dest.iter()).any(|p| fsx::is_remote(p)) {
            // these work on the disk only
            return self.fail(&self.sources[0], tr("Archives can't be packed or unpacked on a server. Do it on this PC and copy the result"));
        }
        if self.kind == Kind::Pack {
            return self.pack();
        }
        if from_archive {
            return self.unpack(ask);
        }
        let (tx, rx) = channel();
        let (workers, big) = self.lanes();
        let crew = Crew { job: self, pool: Pool::new(big), tx, dates: Mutex::default() };
        self.seed(&crew);
        std::thread::scope(|s| {
            for n in 0..workers {
                let crew = &crew;
                // every second one looks into folders first, so the total is known soon; the others copy meanwhile
                let started = std::thread::Builder::new().name(format!("file-op-{n}")).spawn_scoped(s, move || crew.work(n % 2 == 0));
                // no thread to be had: one is enough
                if started.is_err() && n > 0 {
                    break;
                }
            }
            self.lead(&crew, &rx, ask);
            crew.pool.stop();
        });
        put_dates(crew.dates.into_inner().unwrap());
    }

    /// Whether there's anything to take back. A file deleted for good is gone.
    pub fn can_undo(&self) -> bool {
        self.made.lock().unwrap().iter().any(|m| m.how != How::Merged)
    }

    /// For a move, or one taken back: from where to where it brought the items the person chose, by the names they got.
    /// A folder is one of them once anything in it was moved, so something may have stayed behind.
    pub fn trail(&self) -> Vec<(PathBuf, PathBuf)> {
        let steps = |made: &[Made]| made.iter().filter(|m| m.dir.parent.is_none()).map(|m| (m.src(), m.dst())).collect::<Vec<_>>();
        match (&self.back, self.kind) {
            (Some((Kind::Move, made)), _) => steps(made).into_iter().map(|(from, to)| (to, from)).collect(),
            (None, Kind::Move) => steps(&self.made.lock().unwrap()).into_iter().chain(self.moved_far.lock().unwrap().iter().cloned()).collect(),
            _ => Vec::new(),
        }
        .into_iter()
        // whoever reads this can't look on a server whether it's true, and one that's taken back can have failed
        .filter(|(from, _)| self.back.is_none() || !fsx::is_remote(from) || self.outcome.lock().unwrap().failed.is_empty())
        .collect()
    }

    /// For the history: the items the person chose that a copy or move brought over, and where each is now. No places
    /// where taking the items from there could be wrong: one went into a folder that was there already, one took
    /// another's place, or the system did some and may have given them names of its own.
    pub fn went(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let p = self.progress();
        if self.kind == Kind::Move {
            let mut there: HashMap<PathBuf, PathBuf> = self.trail().into_iter().chain(p.handed_off.iter().cloned()).collect();
            let (from, to): (Vec<PathBuf>, Vec<PathBuf>) = self.sources.iter().filter_map(|s| there.remove_entry(s)).unzip();
            let merged = self.made.lock().unwrap().iter().any(|m| m.dir.parent.is_none() && m.how == How::Merged);
            let sure = !merged && p.handed_off.is_empty() && to.iter().collect::<HashSet<_>>().len() == to.len();
            return (from, if sure { to } else { Vec::new() });
        }
        // an empty folder out of an archive is there without anything that says so
        let all = p.skipped == 0 && p.failed.is_empty();
        let named = |src: &Path| Some(self.dest.as_ref().filter(|_| all)?.join(src.file_name()?));
        self.items.iter().filter_map(|i| Some((i.src.clone(), i.dst.get().cloned().or_else(|| named(&i.src))?))).unzip()
    }

    /// The job that takes back what this one did; it can't be undone again itself.
    pub fn undo(&self) -> Job {
        let made = std::mem::take(&mut *self.made.lock().unwrap());
        let mut job = Job::new(Kind::Undo, self.sources.clone(), self.dest.clone());
        job.back = Some((self.kind, made));
        job
    }

    /// Takes back a copy by deleting the copies, and a move by moving everything back. It never replaces anything, and
    /// never deletes a copy that isn't the same as its original any more, or has none.
    fn take_back(&self, kind: Kind, made: &[Made]) {
        let (folders, files): (Vec<&Made>, Vec<&Made>) = made.iter().partition(|m| matches!(m.how, How::Folder | How::Merged));
        self.files_total.store(files.len() as u64, Ordering::Relaxed);
        let copied_back = |m: &Made| if kind == Kind::Move && m.how == How::Copied { m.len } else { 0 };
        self.bytes_total.store(files.iter().map(|m| copied_back(m)).sum(), Ordering::Relaxed);
        self.counted.store(true, Ordering::Relaxed);
        let mut dates = Vec::new();
        if kind == Kind::Move {
            // as they were made from the top down, each has the one it's in by now
            for f in &folders {
                if f.how == How::Folder {
                    dates.extend(date_for(&f.dst(), &f.src()));
                }
                if let Err(e) = private_as(&f.dst()).recursive(true).create(f.src()) {
                    self.fail(&f.src(), &reason(&f.src(), &e));
                }
            }
        }
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..self.lanes().0 {
                s.spawn(|| {
                    while let Some(m) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        while self.paused() && !self.cancelled() {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        if self.cancelled() {
                            return;
                        }
                        self.current.lock().unwrap().clone_from(&m.name);
                        if let Err(why) = self.take_back_one(kind, m) {
                            self.fail(&m.dst(), &why);
                        }
                        self.files_done.fetch_add(1, Ordering::Relaxed);
                        self.sample();
                    }
                });
            }
        });
        put_dates(dates);
        if !self.cancelled() {
            // the deepest first; one that something else is in by now stays
            for f in folders.iter().rev().filter(|f| f.how == How::Folder) {
                let _ = remove_emptied(&f.dst());
            }
        }
    }

    fn take_back_one(&self, kind: Kind, m: &Made) -> Result<(), String> {
        let (src, dst) = (m.src(), m.dst());
        if matches!(m.how, How::Unpacked | How::Packed) {
            return match std::fs::symlink_metadata(&dst) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(reason(&dst, &e)),
                Ok(md) if m.how == How::Packed && md.len() != m.len => Err(tr("It has been changed since, so it stays").into()),
                Ok(md) if m.how == How::Unpacked && !archives::is_as_unpacked(&src, &dst, &md, m.len) => Err(tr("It has been changed since, so it stays").into()),
                Ok(_) => remove_one(&dst).map_err(|e| reason(&dst, &e)),
            };
        }
        if kind == Kind::Copy {
            let copy = match look(&dst) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                other => other.map_err(|e| reason(&dst, &e))?,
            };
            // two seconds, as FAT drives keep no better time
            let near = |a: &Seen, b: &Seen| a.modified.zip(b.modified).is_some_and(|(a, b)| a.abs_diff(b) <= 20_000_000);
            let same = |o: &Seen| o.what == copy.what && (o.what == What::Link || (o.len == copy.len && near(o, &copy)));
            if !look(&src).is_ok_and(|o| same(&o)) {
                return Err(tr("It isn't the same as its original any more, so it stays").into());
            }
            return remove_one(&dst).map_err(|e| reason(&dst, &e));
        }
        if let Some(dir) = src.parent().filter(|_| !fsx::is_remote(&src)) {
            std::fs::create_dir_all(dir).map_err(|e| reason(dir, &e))?;
        }
        if m.how == How::Renamed {
            return rename_no_replace(&dst, &src).map_err(|e| reason(&dst, &e));
        }
        let what = What::of(std::fs::symlink_metadata(&dst).map_err(|e| reason(&dst, &e))?.file_type());
        let told_bytes = std::cell::Cell::new(0u64);
        copy_file(&dst, &src, what, true, &|done| {
            self.bytes_done.fetch_add(done.wrapping_sub(told_bytes.replace(done)), Ordering::Relaxed);
            self.sample();
            while self.paused() && !self.cancelled() {
                std::thread::sleep(Duration::from_millis(50));
            }
            !self.cancelled()
        })
        .map_err(|e| reason(&dst, &e))?;
        remove_one(&dst).map_err(|e| reason(&dst, &e))
    }

    /// How many workers the drives can keep busy, and how many of them may have a big file at once.
    fn lanes(&self) -> (usize, usize) {
        let ends = || self.sources.iter().take(1).chain(self.dest.iter());
        // as many as there are connections. From the shelf they can come from anywhere, so each is asked
        if let Some(n) = self.sources.iter().chain(self.dest.iter()).filter_map(|p| remote::at_once(p)).min() {
            return (n, 3);
        }
        if ends().any(|p| fsx::seek_penalty(p) == Some(true) || fsx::is_stick(p)) {
            // a hard disk's head has to travel between two files, and a stick or card writes one thing at a time
            return (2, 1);
        }
        if ends().any(|p| fsx::is_network_path(p)) {
            // all waiting for the server, not for this PC
            return (16, 4);
        }
        (std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 16), 4)
    }

    /// The items the person chose, as the first tasks.
    fn seed(&self, crew: &Crew) {
        let moving = self.kind == Kind::Move;
        // the same folders with links and junctions resolved, so one reached through a link is still caught
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        let real_dest = self.dest.as_deref().and_then(real);
        // many items are usually from one folder: resolved once
        let mut parent: Option<(PathBuf, Option<PathBuf>)> = None;
        let mut tasks = Vec::new();
        for (item, src) in self.sources.iter().enumerate() {
            let over = || self.items[item].over.store(true, Ordering::Relaxed);
            let (Some(from), Some(name)) = (src.parent(), src.file_name()) else {
                over();
                continue;
            };
            // the top of a server is everything there is on it
            if self.kind != Kind::Copy && fsx::is_remote(src) && remote::parent_of(src).is_none() {
                self.fail(src, tr("A whole server can't be moved or deleted"));
                over();
                continue;
            }
            let mut then = Then::Ask;
            if let Some(dest) = &self.dest {
                if parent.as_ref().is_none_or(|(p, _)| p != from) {
                    parent = Some((from.to_path_buf(), real(from)));
                }
                let real_parent = parent.as_ref().and_then(|p| p.1.as_ref());
                // a link itself is what's copied, so only the folder it's in is resolved
                let real_src = real_parent.map(|p| p.join(name));
                let into_itself = fsx::same_path(src, dest) || fsx::is_under(dest, src) || real_src.as_ref().zip(real_dest.as_ref()).is_some_and(|(s, d)| fsx::is_under(d, s));
                if into_itself {
                    self.outcome.lock().unwrap().failed.push(trf!("{name}: a folder can't go into itself", name = name.to_string_lossy()));
                    over();
                    continue;
                }
                let here = fsx::same_path(from, dest) || real_parent.zip(real_dest.as_ref()).is_some_and(|(p, d)| fsx::same_path(p, d));
                if here && moving {
                    over();
                    continue;
                }
                // a copy into its own folder is a second one next to it, as in Explorer
                if here {
                    then = Then::Number;
                }
            }
            let md = look(src).ok();
            let what = md.as_ref().map_or(What::File, |m| m.what);
            let len = md.filter(|_| what == What::File).map_or(0, |m| m.len);
            let dir = Folder { src: from.into(), dst: self.dest.clone().unwrap_or_default(), fresh: false, elsewhere: AtomicBool::new(false), parent: None, left: AtomicUsize::new(1), kept: AtomicBool::new(false), item, one: OnceLock::new() };
            tasks.push(Task { as_name: dir.fits(name), dir: Arc::new(dir), name: name.into(), what, len, then, copied: false });
        }
        crew.add(tasks);
    }

    /// What to do about a name that's taken: `Then::Replace`, `Then::Number`, or None to leave it alone. None at all when
    /// the person stopped the job. `rule` is what they said to do with every one.
    fn settle(&self, rule: &mut Option<Choice>, dst: &Path, by: &Taken, ask: &dyn Fn(Question) -> Answer) -> Option<Option<Then>> {
        let choice = match *rule {
            Some(c) => c,
            None => match ask(Question::Conflict { dst: dst.to_path_buf(), from: by.from.clone(), there: by.there.clone(), can_replace: by.can_replace() }) {
                Answer::Conflict(c, all) => {
                    if all {
                        *rule = Some(c);
                    }
                    c
                }
                Answer::Cancel => {
                    self.cancel();
                    return None;
                }
                _ => Choice::Skip,
            },
        };
        // two seconds, as FAT drives keep no better time
        let newer = by.from.modified.zip(by.there.modified).is_some_and(|(a, b)| a > b + 20_000_000);
        Some(match choice {
            Choice::Replace if by.can_replace() => Some(Then::Replace),
            Choice::ReplaceOlder if by.can_replace() && newer => Some(Then::Replace),
            Choice::Replace | Choice::KeepBoth => Some(Then::Number),
            Choice::Skip | Choice::ReplaceOlder => None,
        })
    }

    /// The job's own thread: asks about what the workers put aside, and says when everything is over with.
    fn lead(&self, crew: &Crew, rx: &Receiver<Told>, ask: &dyn Fn(Question) -> Answer) {
        let mut rule: Option<Choice> = None;
        let mut taken: VecDeque<(Task, Taken)> = VecDeque::new();
        let mut failed: Vec<(Task, std::io::Error)> = Vec::new();
        let mut stuck = false;
        // told once that nothing works, and the person said to go on
        let mut warned = false;
        // failures one after the other, with nothing working in between
        let (mut row, mut worked) = (0, 0);
        loop {
            // asked before looking what was told: a worker tells first and is idle after
            let idle = crew.pool.idle();
            let first = if idle || !taken.is_empty() { rx.try_recv().ok() } else { rx.recv_timeout(Duration::from_millis(100)).ok() };
            for told in first.into_iter().chain(rx.try_iter()) {
                match told {
                    Told::Taken(t, by) => taken.push_back((*t, by)),
                    Told::Failed(t, e) => {
                        let done = self.files_done.load(Ordering::Relaxed);
                        row = if done == worked { row + 1 } else { 1 };
                        worked = done;
                        // a full disk, or a drive that's gone, fails for every file that's left. One that needs other
                        // rights says nothing about the next.
                        stuck |= !warned && (e.kind() == std::io::ErrorKind::StorageFull || (row >= 20 && !denied(&e)));
                        failed.push((*t, e));
                    }
                    Told::Idle => {}
                }
            }
            self.sample();
            if crew.pool.counted() {
                self.counted.store(true, Ordering::Relaxed);
            }
            if self.cancelled() {
                return;
            }
            if stuck || (idle && taken.is_empty() && !failed.is_empty()) {
                if stuck {
                    crew.pool.hold(true);
                }
                let far = self.sources.iter().chain(self.dest.iter()).any(|p| fsx::is_remote(p));
                let admin = |e: &std::io::Error| cfg!(windows) && denied(e) && self.kind != Kind::Delete && !far;
                let q = Question::Errors {
                    count: failed.len(),
                    shown: failed.iter().take(50).map(|(t, e)| (t.src(), reason(&t.src(), e))).collect(),
                    needs_admin: failed.iter().any(|(_, e)| admin(e)),
                };
                let answer = ask(q);
                warned = stuck && answer != Answer::Retry;
                match answer {
                    Answer::Retry => crew.add_again(failed.drain(..).map(|(t, _)| t).collect()),
                    Answer::Cancel => {
                        self.cancel();
                        return;
                    }
                    _ => {
                        for (t, e) in failed.drain(..) {
                            if answer == Answer::HandOff && admin(&e) {
                                // Windows does the whole of it again, and would only ask about the copy that's there
                                if t.copied {
                                    let _ = remove_one(&t.dst());
                                }
                                self.outcome.lock().unwrap().handed_off.push((t.src(), t.dst()));
                            } else {
                                self.fail(&t.src(), &reason(&t.src(), &e));
                            }
                            crew.leave(&t);
                        }
                    }
                }
                (stuck, row) = (false, 0);
                crew.pool.hold(false);
                continue;
            }
            if let Some((mut t, by)) = taken.pop_front() {
                let dst = t.dst();
                let Some(settled) = self.settle(&mut rule, &dst, &by, ask) else { return };
                let Some(then) = settled else {
                    self.outcome.lock().unwrap().skipped += 1;
                    crew.leave(&t);
                    continue;
                };
                t.then = then;
                crew.add_again(vec![t]);
                continue;
            }
            if idle && failed.is_empty() {
                return;
            }
        }
    }
}

/// The PC stays awake while this is around: a copy left running overnight should be done in the morning.
#[cfg(windows)]
struct Awake;

#[cfg(windows)]
impl Awake {
    fn new() -> Awake {
        use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Awake
    }
}

#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    File,
    /// copied, moved and deleted as itself, never what it points to
    Link,
    Folder,
}

impl What {
    fn of(t: std::fs::FileType) -> What {
        if t.is_symlink() {
            What::Link
        } else if t.is_dir() {
            What::Folder
        } else {
            What::File
        }
    }
}

/// What to do when the name is taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Then {
    Ask,
    Replace,
    /// "name (2)", or the next one that's free
    Number,
}

/// A folder the tasks in it share. The items the person chose each have one that stands for the folder they're in,
/// without a `parent`, which is never touched itself.
struct Folder {
    src: PathBuf,
    dst: PathBuf,
    /// this job made `dst`, so nothing can be in it that it didn't put there
    fresh: bool,
    /// `dst` is on another drive than `src`, where nothing can be renamed to
    elsewhere: AtomicBool,
    parent: Option<Arc<Folder>>,
    /// how many of the things in it aren't over with
    left: AtomicUsize,
    /// something in it stays where it is, so the folder does too
    kept: AtomicBool,
    item: usize,
    /// whether `src` and `dst` are one folder by two addresses, once that was looked at; None when nobody can say
    one: OnceLock<Option<bool>>,
}

impl Folder {
    fn is_one(&self) -> Option<bool> {
        *self.one.get_or_init(|| remote::one_folder(&self.src, &self.dst).ok())
    }

    /// The name something of this name gets at the other end, when a server is at one of them and the name has to change:
    /// what one holds, the other may not have.
    fn fits(&self, name: &std::ffi::OsStr) -> Option<OsString> {
        let (from, to) = (fsx::is_remote(&self.src), fsx::is_remote(&self.dst));
        if from == to || self.dst.as_os_str().is_empty() {
            return None;
        }
        let n = name.to_string_lossy();
        // a name the server couldn't have is refused by it, and says so
        // the bytes as they are: what isn't text is held, and the server gets it back
        let new = if to { remote::name(name.as_encoded_bytes())? } else { remote::local_name(&n) };
        (new != n).then(|| new.into())
    }
}

struct Task {
    dir: Arc<Folder>,
    name: OsString,
    /// the name it gets, when that's another one
    as_name: Option<OsString>,
    what: What,
    len: u64,
    then: Then,
    /// for a move: the copy is made, and only the original has to go
    copied: bool,
}

impl Task {
    fn src(&self) -> PathBuf {
        self.dir.src.join(&self.name)
    }

    fn dst(&self) -> PathBuf {
        self.dir.dst.join(self.as_name.as_ref().unwrap_or(&self.name))
    }
}

/// Something a job did, kept small: there can be a million of them.
struct Made {
    dir: Arc<Folder>,
    name: OsString,
    as_name: Option<OsString>,
    len: u64,
    how: How,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum How {
    Copied,
    Renamed,
    /// taken out of an archive
    Unpacked,
    /// an archive this job made
    Packed,
    /// a folder this job made
    Folder,
    /// a folder that was there already and had things put into it
    Merged,
}

impl Made {
    fn src(&self) -> PathBuf {
        self.dir.src.join(&self.name)
    }

    fn dst(&self) -> PathBuf {
        self.dir.dst.join(self.as_name.as_ref().unwrap_or(&self.name))
    }
}

/// Both sides of a name that's taken.
struct Taken {
    from: Side,
    there: Side,
}

impl Taken {
    fn can_replace(&self) -> bool {
        !self.from.is_dir && !self.there.is_dir
    }
}

/// What the workers tell the job's own thread.
enum Told {
    Taken(Box<Task>, Taken),
    Failed(Box<Task>, std::io::Error),
    /// nothing is left to do, unless something put aside is taken up again
    Idle,
}

enum Step {
    Done,
    /// a folder whose contents are tasks of their own now
    Opened,
    Taken(Taken),
}

/// From this size on a file is limited by the drive rather than by opening and closing it, so only a few go at once.
const BIG: u64 = 32 << 20;

/// The tasks waiting, and who's at work on one.
struct Pool {
    queue: Mutex<Queue>,
    wake: Condvar,
    most_big: usize,
}

#[derive(Default)]
struct Queue {
    folders: Vec<Task>,
    small: VecDeque<Task>,
    big: VecDeque<Task>,
    running: usize,
    folders_running: usize,
    big_running: usize,
    hold: bool,
    stop: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Folder,
    Small,
    Big,
}

impl Pool {
    fn new(most_big: usize) -> Pool {
        Pool { queue: Mutex::default(), wake: Condvar::new(), most_big }
    }

    fn add(&self, tasks: Vec<Task>) {
        let mut q = self.queue.lock().unwrap();
        for t in tasks {
            match t.what {
                What::Folder => q.folders.push(t),
                What::File if t.len >= BIG => q.big.push_back(t),
                _ => q.small.push_back(t),
            }
        }
        drop(q);
        self.wake.notify_all();
    }

    /// The next task, waiting for one; None once the job is over with or stopped.
    fn take(&self, job: &Job, folders_first: bool) -> Option<(Task, Lane)> {
        let mut q = self.queue.lock().unwrap();
        loop {
            if q.stop || job.cancelled() {
                return None;
            }
            if !q.hold && !job.paused() {
                let lanes = if folders_first { [Lane::Folder, Lane::Small, Lane::Big] } else { [Lane::Big, Lane::Small, Lane::Folder] };
                for lane in lanes {
                    let t = match lane {
                        Lane::Folder => q.folders.pop(),
                        Lane::Small => q.small.pop_front(),
                        Lane::Big if q.big_running < self.most_big => q.big.pop_front(),
                        Lane::Big => None,
                    };
                    if let Some(t) = t {
                        q.running += 1;
                        q.folders_running += (lane == Lane::Folder) as usize;
                        q.big_running += (lane == Lane::Big) as usize;
                        return Some((t, lane));
                    }
                }
            }
            // a pause and a stop don't wake anybody, so look again soon
            q = self.wake.wait_timeout(q, Duration::from_millis(100)).unwrap().0;
        }
    }

    /// The worker is done with what it took. True when nothing is left.
    fn put_back(&self, lane: Lane) -> bool {
        let mut q = self.queue.lock().unwrap();
        q.running -= 1;
        q.folders_running -= (lane == Lane::Folder) as usize;
        q.big_running -= (lane == Lane::Big) as usize;
        let idle = q.idle();
        drop(q);
        if lane == Lane::Big {
            self.wake.notify_one();
        }
        idle
    }

    fn idle(&self) -> bool {
        self.queue.lock().unwrap().idle()
    }

    /// Every folder has been looked into, so the totals are what they'll be.
    fn counted(&self) -> bool {
        let q = self.queue.lock().unwrap();
        q.folders.is_empty() && q.folders_running == 0
    }

    fn hold(&self, on: bool) {
        self.queue.lock().unwrap().hold = on;
        self.wake.notify_all();
    }

    fn stop(&self) {
        self.queue.lock().unwrap().stop = true;
        self.wake.notify_all();
    }
}

impl Queue {
    fn idle(&self) -> bool {
        self.running == 0 && self.folders.is_empty() && self.small.is_empty() && self.big.is_empty()
    }
}

/// What the workers share.
struct Crew<'a> {
    job: &'a Job,
    pool: Pool,
    tx: Sender<Told>,
    /// for a move: the folders made, and the date each gets once everything is in it
    dates: Mutex<Vec<(PathBuf, SystemTime)>>,
}

/// Whether the system said no, rather than something being wrong.
fn denied(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

impl Crew<'_> {
    /// New tasks, counted into what there is to do.
    fn add(&self, tasks: Vec<Task>) {
        for t in tasks.iter().filter(|t| t.what != What::Folder) {
            self.job.files_total.fetch_add(1, Ordering::Relaxed);
            self.job.bytes_total.fetch_add(t.len, Ordering::Relaxed);
            self.job.items[t.dir.item].total.fetch_add(t.len, Ordering::Relaxed);
        }
        self.add_again(tasks);
    }

    /// Tasks that were counted before and put aside since.
    fn add_again(&self, tasks: Vec<Task>) {
        self.pool.add(tasks);
    }

    fn work(&self, folders_first: bool) {
        while let Some((mut t, lane)) = self.pool.take(self.job, folders_first) {
            // the panic hook has written it to the log; for the person it's a file that failed
            let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| if self.job.kind == Kind::Delete { self.delete(&t) } else { self.transfer(&mut t) }));
            match step.unwrap_or_else(|_| Err(std::io::ErrorKind::Other.into())) {
                Ok(Step::Done) => {
                    if t.what != What::Folder {
                        self.job.files_done.fetch_add(1, Ordering::Relaxed);
                    }
                    self.over(&t.dir, false);
                }
                Ok(Step::Opened) => {}
                Ok(Step::Taken(by)) => _ = self.tx.send(Told::Taken(Box::new(t), by)),
                // stopped: what it was is no failure
                Err(_) if self.job.cancelled() => {}
                Err(e) => _ = self.tx.send(Told::Failed(Box::new(t), e)),
            }
            if self.pool.put_back(lane) {
                let _ = self.tx.send(Told::Idle);
            }
        }
    }

    /// A task that isn't done after all: it no longer counts, and its folder stays.
    fn leave(&self, t: &Task) {
        if t.copied {
            self.job.files_done.fetch_add(1, Ordering::Relaxed);
        } else if t.what != What::Folder {
            self.job.files_total.fetch_sub(1, Ordering::Relaxed);
            self.uncount(t);
        }
        self.over(&t.dir, true);
    }

    /// The bytes of a file nothing had to be copied for don't count, or they'd make the speed look like it.
    fn uncount(&self, t: &Task) {
        self.job.bytes_total.fetch_sub(t.len, Ordering::Relaxed);
        self.job.items[t.dir.item].total.fetch_sub(t.len, Ordering::Relaxed);
    }

    /// One of the things in `dir` is over with. After the last, a folder that's moved or deleted goes too, and then
    /// it's one less in the folder it was in.
    fn over(&self, dir: &Arc<Folder>, kept: bool) {
        let (mut dir, mut kept) = (dir.clone(), kept);
        loop {
            if kept {
                dir.kept.store(true, Ordering::Relaxed);
            }
            if dir.left.fetch_sub(1, Ordering::AcqRel) > 1 {
                return;
            }
            kept = dir.kept.load(Ordering::Relaxed);
            let Some(parent) = &dir.parent else {
                self.job.items[dir.item].over.store(true, Ordering::Relaxed);
                return;
            };
            if self.job.kind != Kind::Copy && !kept && !self.job.cancelled() {
                match remove_emptied(&dir.src) {
                    Err(e) => {
                        self.job.fail(&dir.src, &reason(&dir.src, &e));
                        kept = true;
                    }
                    Ok(()) if self.job.kind == Kind::Move && parent.parent.is_none() && (fsx::is_remote(&dir.src) || fsx::is_remote(&dir.dst)) => {
                        self.job.moved_far.lock().unwrap().push((dir.src.clone(), dir.dst.clone()));
                    }
                    Ok(()) => {}
                }
            }
            dir = parent.clone();
        }
    }

    /// Makes a task of everything in the folder `t`, which goes to `dst`.
    fn open(&self, t: &Task, src: PathBuf, dst: PathBuf, fresh: bool) -> std::io::Result<Step> {
        // the whole list first: a folder that can't be read to its end is asked about before anything in it is done
        let mut nameless = 0;
        let entries: Vec<(OsString, What, u64)> = if fsx::is_remote(&src) {
            let (all, left) = remote::list_all(&src)?;
            nameless = left;
            all.into_iter().map(|f| (f.name.into(), f.what.into(), f.len)).collect()
        } else {
            let one = |e: std::fs::DirEntry| {
                let what = What::of(e.file_type()?);
                Ok((e.file_name(), what, if what == What::File { e.metadata().map_or(0, |m| m.len()) } else { 0 }))
            };
            std::fs::read_dir(&src)?.map(|e| e.and_then(one)).collect::<std::io::Result<_>>()?
        };
        let elsewhere = AtomicBool::new(t.dir.elsewhere.load(Ordering::Relaxed));
        // one more than there are, until they're all in the queue
        if nameless > 0 {
            self.job.fail(&src, &trn!(nameless, "{n} item in it has a name Daleris can't use, so it stays where it is", "{n} items in it have names Daleris can't use, so they stay where they are"));
        }
        let kept = AtomicBool::new(nameless > 0);
        let dir = Arc::new(Folder { src, dst, fresh, elsewhere, parent: Some(t.dir.clone()), left: AtomicUsize::new(entries.len() + 1), kept, item: t.dir.item, one: OnceLock::new() });
        let tasks = entries.into_iter().map(|(name, what, len)| Task { dir: dir.clone(), as_name: dir.fits(&name), name, what, len, then: Then::Ask, copied: false });
        self.add(tasks.collect());
        self.over(&dir, false);
        Ok(Step::Opened)
    }

    /// The name shown: with several at once, the one whose bytes moved last.
    fn show(&self, t: &Task) {
        self.job.current.lock().unwrap().clone_from(&t.name);
    }

    fn begin(&self, t: &Task) {
        self.job.items[t.dir.item].begun.store(true, Ordering::Relaxed);
    }

    fn delete(&self, t: &Task) -> std::io::Result<Step> {
        self.begin(t);
        let src = t.src();
        if t.what == What::Folder {
            return self.open(t, src, PathBuf::new(), false);
        }
        self.show(t);
        erase_one(&src, t.what)?;
        self.job.bytes_done.fetch_add(t.len, Ordering::Relaxed);
        self.job.items[t.dir.item].done.fetch_add(t.len, Ordering::Relaxed);
        Ok(Step::Done)
    }

    fn transfer(&self, t: &mut Task) -> std::io::Result<Step> {
        self.begin(t);
        let moving = self.job.kind == Kind::Move;
        let src = t.src();
        if t.copied {
            erase_one(&src, t.what)?;
            self.made(t, How::Copied);
            return Ok(Step::Done);
        }
        // in a folder this job made nothing is looked for: a name that's taken all the same is refused below
        let mut look = !t.dir.fresh || t.then != Then::Ask;
        let mut again = 0;
        loop {
            let there = match if look { self::look(&t.dst()) } else { Err(std::io::ErrorKind::NotFound.into()) } {
                Ok(m) => Some(m),
                // a server that doesn't answer hasn't said that the name is free
                Err(e) if fsx::is_remote(&t.dst()) && e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                Err(_) => None,
            };
            let mut replace = false;
            let mut merge = false;
            if let Some(there) = there {
                let md = self::look(&src)?;
                // the very file it would replace, reached by another way such as a link: a move would delete it. A copy
                // is a second one next to it, a move has nothing to do.
                if t.what != What::Folder && same_file(&src, &t.dst(), t.what == What::Link) {
                    if moving {
                        self.uncount(t);
                        return Ok(Step::Done);
                    }
                    t.then = Then::Number;
                }
                let there_is = there.what;
                let both = t.what == What::Folder && there_is == What::Folder;
                match t.then {
                    Then::Number => {
                        let name = t.dir.fits(&t.name).unwrap_or_else(|| t.name.clone());
                        t.as_name = free_name(&t.dir.dst, &name).file_name().map(Into::into);
                    }
                    _ if both => merge = true,
                    // one file by two addresses, such as a share and SFTP: it would be deleted after it was put in its
                    // own place. On one server a rename is no copy and does no harm, but WebDAV clears the place first
                    Then::Replace if moving && t.what == What::File && remote::may_meet(&src, &t.dst()) && t.dir.is_one() != Some(false) => {
                        return Err(std::io::Error::other(tr("This may be the same file, reached by two addresses. It stays where it is")));
                    }
                    Then::Replace if t.what != What::Folder && there_is != What::Folder => replace = true,
                    // also when it was to be replaced and has become a folder since
                    _ => {
                        let side = |m: &Seen| Side { size: m.len, modified: m.modified, is_dir: m.what == What::Folder };
                        return Ok(Step::Taken(Taken { from: side(&md), there: side(&there) }));
                    }
                }
            }
            let dst = t.dst();
            if t.dir.parent.is_none() {
                let item = &self.job.items[t.dir.item];
                let _ = item.dst.set(dst.clone());
            }
            let done = if t.what == What::Folder { self.folder(t, &src, &dst, merge) } else { self.file(t, &src, &dst, replace) };
            match done {
                // taken since it was looked at, by another program or another of the files being copied
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !replace && !merge => look = true,
                // or changed on the server since it was asked about: so it's asked again
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && replace && again < 3 => (look, t.then, again) = (true, Then::Ask, again + 1),
                done => return done,
            }
        }
    }

    fn made(&self, t: &Task, how: How) {
        // on a server only another name can be taken back for sure, and on this PC what was copied from one: whether
        // something there is still what was put there, not every server can tell
        let far = |p: &Path| fsx::is_remote(p);
        if how != How::Renamed && (far(&t.dir.dst) || (far(&t.dir.src) && self.job.kind == Kind::Move)) {
            // a folder is only gone from there once it's empty, see `over`
            if self.job.kind == Kind::Move && t.dir.parent.is_none() && how == How::Copied {
                self.job.moved_far.lock().unwrap().push((t.src(), t.dst()));
            }
            return;
        }
        self.job.made.lock().unwrap().push(Made { dir: t.dir.clone(), name: t.name.clone(), as_name: t.as_name.clone(), len: t.len, how });
    }

    /// Renames `src` into place, which takes no time however big it is. False when only copying gets it there.
    fn renamed(&self, t: &Task, src: &Path, dst: &Path, replace: bool) -> std::io::Result<bool> {
        if self.job.kind != Kind::Move {
            return Ok(false);
        }
        if !t.dir.elsewhere.load(Ordering::Relaxed) {
            match if replace { rename_over(src, dst) } else { rename_no_replace(src, dst) } {
                Ok(()) => return Ok(true),
                // copying it instead would leave it in both places, as it can't be taken from here
                Err(e) if denied(&e) || e.kind() == std::io::ErrorKind::AlreadyExists || in_use(&e) => return Err(e),
                Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => t.dir.elsewhere.store(true, Ordering::Relaxed),
                // on one server there's no other way that would work better
                Err(e) if remote::one_server(src, dst) => return Err(e),
                Err(_) => {}
            }
        }
        if t.dir.parent.is_none() && !fsx::is_remote(src) {
            may_leave(src)?;
        }
        Ok(false)
    }

    fn folder(&self, t: &mut Task, src: &Path, dst: &Path, merge: bool) -> std::io::Result<Step> {
        // by its paths that was looked at before, but a server can be reached by more than one
        if t.dir.parent.is_none() && (fsx::is_remote(src) || fsx::is_remote(dst)) {
            match remote::into_itself(src, &t.dir.dst) {
                Ok(true) => return Err(std::io::Error::other(tr("A folder can't go inside itself"))),
                // nobody can say. A copy takes nothing away, but what's moved is gone from where it was
                Err(e) if self.job.kind == Kind::Move => return Err(e),
                _ => {}
            }
        }
        if !merge {
            if self.renamed(t, src, dst, false)? {
                self.made(t, How::Renamed);
                return Ok(Step::Done);
            }
            if fsx::is_remote(dst) { remote::make_dir(dst)? } else { private_as(src).create(dst)? }
            if self.job.kind == Kind::Move {
                self.dates.lock().unwrap().extend(date_for(src, dst));
            }
            // it's there now: trying again goes on with it instead of making another
            t.then = Then::Ask;
        }
        self.made(t, if merge { How::Merged } else { How::Folder });
        self.open(t, src.into(), dst.into(), !merge)
    }

    fn file(&self, t: &mut Task, src: &Path, dst: &Path, replace: bool) -> std::io::Result<Step> {
        let moving = self.job.kind == Kind::Move;
        if self.renamed(t, src, dst, replace)? {
            self.uncount(t);
            self.made(t, How::Renamed);
            return Ok(Step::Done);
        }
        let item = &self.job.items[t.dir.item];
        let told = std::cell::Cell::new(0u64);
        let count = |done: u64| {
            // what's done can also turn out less, so the difference wraps around
            let more = done.wrapping_sub(told.replace(done));
            self.job.bytes_done.fetch_add(more, Ordering::Relaxed);
            item.done.fetch_add(more, Ordering::Relaxed);
        };
        let shown = std::cell::Cell::new(Instant::now());
        self.show(t);
        let tick = |done: u64| {
            count(done);
            if shown.get().elapsed() > Duration::from_millis(500) {
                shown.set(Instant::now());
                self.show(t);
            }
            while self.job.paused() && !self.job.cancelled() {
                std::thread::sleep(Duration::from_millis(50));
            }
            !self.job.cancelled()
        };
        let far = fsx::is_remote(src) || fsx::is_remote(dst);
        let before = if moving && far { Some(look(src)?) } else { None };
        let copied = if far {
            // a link means something only where it is
            if t.what == What::Link { Err(std::io::Error::other(tr("It's a link, which can't be copied to or from a server"))) } else { remote::carry(src, dst, replace, moving, &tick) }
        } else if replace {
            copy_over(src, dst, t.what, moving, &tick)
        } else {
            copy_file(src, dst, t.what, moving, &tick)
        };
        if let Err(e) = copied {
            count(0);
            return Err(e);
        }
        count(t.len);
        if let Some(b) = before {
            let now = look(src)?;
            if (now.len, now.modified) != (b.len, b.modified) {
                return Err(was_changed());
            }
        }
        if moving {
            t.copied = true;
            erase_one(src, t.what)?;
        }
        // a copy that took another file's place stays, or both would be gone
        if moving || !replace {
            self.made(t, How::Copied);
        }
        Ok(Step::Done)
    }
}

/// Another program has it open in a way that keeps it where it is (ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION).
fn in_use(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

/// What went wrong, for a person: who has it open when that's it, else what the system says, without its number.
fn reason(path: &Path, e: &std::io::Error) -> String {
    let apps = if in_use(e) { crate::presence::local_apps(path) } else { Vec::new() };
    if !apps.is_empty() {
        let apps = apps.join(", ");
        return trf!("Open in {apps}", apps = apps);
    }
    let said = e.to_string();
    let said = said.split(" (os error").next().unwrap_or_default(); // i18n-ignore: how Rust ends the system's own text
    SYSTEM_SAYS.iter().find(|s| **s == said).map_or(said, |s| tr(s)).to_string()
}

/// What Linux and macOS say about the usual failures, always in English. Windows says it in its own language.
const SYSTEM_SAYS: [&str; 7] = [tx("No such file or directory"), tx("Permission denied"), tx("Operation not permitted"), tx("No space left on device"), tx("File name too long"), tx("File exists"), tx("Read-only file system")];

/// Does `f`, which deletes or replaces the file at `path`. Windows and some servers refuse that for a read-only one, so
/// then it's tried once more with the file writable for its owner. When that fails too, it's as read-only as before.
fn past_read_only(path: &Path, f: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    let e = match f() {
        Err(e) if denied(&e) => e,
        done => return done,
    };
    let Some(was) = std::fs::symlink_metadata(path).ok().map(|m| m.permissions()).filter(|p| p.readonly()) else { return Err(e) };
    let mut open = was.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        open.set_mode(was.mode() | 0o200);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    open.set_readonly(false);
    if std::fs::set_permissions(path, open).is_err() {
        return Err(e);
    }
    f().inspect_err(|_| _ = std::fs::set_permissions(path, was))
}

/// Makes a folder in the place of `like` that nobody can open who couldn't open that one: what's in it can be readable
/// for everybody and rely on that.
pub fn private_as(like: &Path) -> std::fs::DirBuilder {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    if let Ok(m) = std::fs::metadata(like) {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        // things have to go into it, also when nothing could go into the other
        b.mode(m.permissions().mode() & 0o777 | 0o700);
    }
    #[cfg(not(unix))]
    let _ = like;
    b
}

/// The date the folder `dir` gets, which is made in the place of `like`.
fn date_for(like: &Path, dir: &Path) -> Option<(PathBuf, SystemTime)> {
    Some((dir.to_path_buf(), std::fs::metadata(like).ok()?.modified().ok()?))
}

/// Whatever is put into a folder or taken out changes its date, so this comes last.
/// ponytail: Windows opens no folder this way, so there it keeps today's; FILE_FLAG_BACKUP_SEMANTICS would do it
fn put_dates(dates: Vec<(PathBuf, SystemTime)>) {
    for (dir, t) in dates {
        let _ = std::fs::File::open(&dir).and_then(|f| f.set_modified(t));
    }
}

fn was_changed() -> std::io::Error {
    std::io::Error::other(tr("It was changed while it was being moved, so it stays where it is"))
}

/// Whether nothing was written to a file between the two looks at it.
fn unchanged(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// Removes a folder everything was taken out of. On Windows a file can still be on its way out for a moment, while a
/// virus scanner or the search index has it open.
fn remove_emptied(path: &Path) -> std::io::Result<()> {
    if fsx::is_remote(path) {
        return remote::remove(path, remote::What::Folder);
    }
    let mut tries = 0;
    loop {
        match std::fs::remove_dir(path) {
            Err(e) if cfg!(windows) && tries < 5 && e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20 * tries));
            }
            Err(e) if cfg!(windows) && tries == 0 && denied(&e) => {
                // a read-only folder: Windows marks those with an icon of their own that way
                tries += 1;
                let _ = fsx::set_attrs(path, Some(false), None);
            }
            done => return done,
        }
    }
}

/// "name (2).ext" in `dir`, or the next number that's free, as Explorer names a second one.
pub fn free_name(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    free_name_but(dir, name, &|_| false)
}

/// The same, but none that's `spoken` for by something still to come.
fn free_name_but(dir: &Path, name: &std::ffi::OsStr, spoken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    let Ok(seen) = look(&first) else { return first };
    let is_dir = seen.what == What::Folder || std::fs::metadata(&first).is_ok_and(|m| m.is_dir());
    let p = Path::new(name);
    let (stem, ext) = match (p.file_stem(), p.extension()) {
        (Some(s), Some(e)) if !is_dir => (s.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string_lossy().into_owned(), String::new()),
    };
    (2..).map(|k| dir.join(format!("{stem} ({k}){ext}"))).find(|c| look(c).is_err() && !spoken(c)).unwrap()
}

pub fn filetime(t: SystemTime) -> u64 {
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    crate::fscommon::unix_secs_to_filetime(d.as_secs() as i64, d.subsec_nanos())
}

/// Gives `from` a new name, never taking one that's in use: the system's rename would replace what has it without a
/// word. A change of case only, on a drive that doesn't tell case apart, is the same item and goes ahead.
/// The system refuses a name in use itself, in the same step. On file systems that can't, the name is checked just before, so a file made in between could still be replaced.
pub fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if fsx::is_remote(from) || fsx::is_remote(to) {
        return remote::rename(from, to, false);
    }
    match rename_exclusive(from, to) {
        Some(Err(e)) if e.kind() == std::io::ErrorKind::AlreadyExists && same_file(from, to, true) => return std::fs::rename(from, to),
        Some(done) => return done,
        None => {}
    }
    if std::fs::symlink_metadata(to).is_ok() && !same_file(from, to, true) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// Gives many items new names: the steps that were done, for taking them back from the last to the first, and what
/// couldn't be. A name another of them still has is waited for, and where they'd wait for each other, as when two swap
/// names, one steps aside under a name of its own meanwhile.
pub fn rename_many(pairs: &[(PathBuf, PathBuf)]) -> (Vec<(PathBuf, PathBuf)>, Vec<(PathBuf, std::io::Error)>) {
    let key = |p: &Path| if cfg!(target_os = "linux") { p.to_path_buf() } else { PathBuf::from(p.to_string_lossy().to_lowercase()) };
    // what's in a folder before the folder, whose new name would make its path wrong
    let mut todo: Vec<(PathBuf, PathBuf)> = pairs.to_vec();
    todo.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    let mut held: HashSet<PathBuf> = todo.iter().map(|(from, _)| key(from)).collect();
    let (mut steps, mut failed) = (Vec::new(), Vec::new());
    // stepped aside: the name for now, the one it had
    let mut aside: HashMap<PathBuf, PathBuf> = HashMap::new();
    while !todo.is_empty() {
        let before = todo.len();
        let mut later = Vec::new();
        for (from, to) in todo {
            let mine = key(&from);
            if key(&to) != mine && held.contains(&key(&to)) {
                later.push((from, to));
                continue;
            }
            held.remove(&mine);
            match rename_no_replace(&from, &to) {
                Ok(()) => steps.push((from, to)),
                Err(e) => {
                    let first = aside.remove(&from);
                    if let Some(back) = first.as_ref().filter(|b| rename_no_replace(&from, b).is_ok()) {
                        steps.push((from.clone(), back.clone()));
                    }
                    failed.push((first.unwrap_or(from), e));
                }
            }
        }
        if later.len() == before {
            let (from, to) = later.remove(0);
            let for_now = from.with_file_name(format!(".daleris-{}-{}", std::process::id(), steps.len()));
            held.remove(&key(&from));
            match rename_no_replace(&from, &for_now) {
                Ok(()) => {
                    steps.push((from.clone(), for_now.clone()));
                    aside.insert(for_now.clone(), from);
                    later.push((for_now, to));
                }
                Err(e) => failed.push((from, e)),
            }
        }
        todo = later;
    }
    (steps, failed)
}

/// What became of taking things back. One that can't go back doesn't hold up the others.
#[derive(Default)]
pub struct Back<T> {
    pub done: Vec<T>,
    /// can still go back, once what's in the way is gone
    pub left: Vec<T>,
    /// why, for each that isn't done
    pub failed: Vec<String>,
}

impl<T> Back<T> {
    pub fn result(&self) -> Result<(), String> {
        match &self.failed[..] {
            [] => Ok(()),
            [one] => Err(one.clone()),
            [first, ..] => Err(not_undone(self.failed.len(), first)),
        }
    }
}

pub fn not_undone(n: usize, first: &str) -> String {
    trn!(n, "{n} item couldn't be undone: {first}", "{n} items couldn't be undone. The first: {first}", first = first)
}

/// Why what's at `now` can't go back to `old`.
pub fn why_not_back(now: &Path, old: &Path, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists if old.is_dir() => tr("There's already a folder with this name").into(),
        std::io::ErrorKind::AlreadyExists => tr("There's already a file with this name").into(),
        _ => reason(now, e),
    }
}

/// Takes renames back, the last first, as a name can have been free only by then.
pub fn rename_back(steps: &[(PathBuf, PathBuf)]) -> Back<(PathBuf, PathBuf)> {
    let mut back = Back::default();
    for (from, to) in steps.iter().rev() {
        match rename_no_replace(to, from) {
            Ok(()) => {
                // what has this name now isn't what an earlier one was looking for under it
                back.left.retain(|(_, l)| l != from);
                back.done.push((from.clone(), to.clone()));
            }
            Err(e) => {
                let name = to.file_name().unwrap_or_default().to_string_lossy();
                back.failed.push(trf!("Couldn't rename \"{name}\": {error}", name = name, error = why_not_back(to, from, &e)));
                // it's gone, unless another that has to go back first was in its way
                if e.kind() != std::io::ErrorKind::NotFound || !back.left.is_empty() {
                    back.left.push((from.clone(), to.clone()));
                }
            }
        }
    }
    back.left.reverse();
    back
}

/// A rename the system itself refuses when `to` is taken; None when it can't do that here.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_exclusive(from: &Path, to: &Path) -> Option<std::io::Result<()>> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(from.as_os_str().as_bytes()).ok()?;
    let b = std::ffi::CString::new(to.as_os_str().as_bytes()).ok()?;
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    #[cfg(target_os = "macos")]
    let r = {
        // in libSystem since macOS 10.12
        unsafe extern "C" {
            fn renamex_np(from: *const libc::c_char, to: *const libc::c_char, flags: libc::c_uint) -> libc::c_int;
        }
        const RENAME_EXCL: libc::c_uint = 0x4;
        unsafe { renamex_np(a.as_ptr(), b.as_ptr(), RENAME_EXCL) }
    };
    if r == 0 {
        return Some(Ok(()));
    }
    let e = std::io::Error::last_os_error();
    // an old kernel, or a file system that can't promise it: the check before the rename does
    match e.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) => None,
        _ => Some(Err(e)),
    }
}

#[cfg(windows)]
fn rename_exclusive(from: &Path, to: &Path) -> Option<std::io::Result<()>> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    let (a, b) = (fsx::long_path(from), fsx::long_path(to));
    // without MOVEFILE_REPLACE_EXISTING a taken name is refused, without MOVEFILE_COPY_ALLOWED so is another drive
    Some(unsafe { MoveFileExW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(io_error))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn rename_exclusive(_from: &Path, _to: &Path) -> Option<std::io::Result<()>> {
    None
}

#[cfg(windows)]
fn io_error(e: windows::core::Error) -> std::io::Error {
    std::io::Error::from_raw_os_error((e.code().0 as u32 & 0xFFFF) as i32)
}

/// Whether `a` and `b` are the same file on disk, whatever the paths say. With `link`, the links themselves are compared,
/// not what they point to.
fn same_file(a: &Path, b: &Path, link: bool) -> bool {
    let look = |p: &Path| if link { std::fs::symlink_metadata(p) } else { std::fs::metadata(p) };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(x), Ok(y)) = (look(a), look(b)) {
            return x.dev() == y.dev() && x.ino() == y.ino();
        }
        false
    }
    // ponytail: by resolved path, which misses two hard links to one file; the file index would catch those
    #[cfg(not(unix))]
    {
        let real = |p: &Path| if link { p.parent().and_then(|d| std::fs::canonicalize(d).ok()).zip(p.file_name()).map(|(d, n)| d.join(n)) } else { std::fs::canonicalize(p).ok() };
        look(a).is_ok() && look(b).is_ok() && real(a).zip(real(b)).is_some_and(|(x, y)| fsx::same_path(&x, &y))
    }
}

/// Something as a job sees it, on this PC or on a server Daleris speaks to itself.
struct Seen {
    what: What,
    /// of a file, or of a link here
    len: u64,
    /// as a FILETIME
    modified: Option<u64>,
}

impl From<remote::What> for What {
    fn from(w: remote::What) -> What {
        match w {
            remote::What::File => What::File,
            remote::What::Folder => What::Folder,
            remote::What::Link => What::Link,
        }
    }
}

fn look(p: &Path) -> std::io::Result<Seen> {
    if fsx::is_remote(p) {
        return remote::stat(p).map(|f| Seen { what: f.what.into(), len: f.len, modified: (f.mtime > 0).then_some(f.mtime) });
    }
    let m = std::fs::symlink_metadata(p)?;
    Ok(Seen { what: What::of(m.file_type()), len: if m.is_dir() { 0 } else { m.len() }, modified: m.modified().ok().map(filetime) })
}

fn erase_one(p: &Path, what: What) -> std::io::Result<()> {
    if !fsx::is_remote(p) {
        return remove_one(p);
    }
    remote::remove(p, if what == What::Link { remote::What::Link } else { remote::What::File })
}

fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    if fsx::is_remote(from) || fsx::is_remote(to) { remote::rename(from, to, true) } else { past_read_only(to, || std::fs::rename(from, to)) }
}

/// Removes one file or link, also when it's read-only. A link to a folder goes, never what it points to.
fn remove_one(path: &Path) -> std::io::Result<()> {
    // a link to a folder, or a junction, is a folder entry on Windows, whether or not what it points to is still there
    past_read_only(path, || std::fs::remove_file(path).or_else(|e| if cfg!(windows) { std::fs::remove_dir(path).map_err(|_| e) } else { Err(e) }))
}

/// A name for what's written until all of it is there, in the same folder. Its own name isn't in it: with more added,
/// a long one would be too long.
fn part_beside(dst: &Path) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(".daleris-copy-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)); // i18n-ignore: a file name on disk
    free_name(dst.parent().unwrap_or(Path::new(".")), name.as_ref())
}

/// Copies over what's at `dst` without touching it until the copy is complete: into a new name beside it, then renamed
/// into its place in one step (MoveFileEx with MOVEFILE_REPLACE_EXISTING on Windows). A copy that fails or is stopped
/// leaves the old one as it was.
fn copy_over(src: &Path, dst: &Path, what: What, moving: bool, tick: &dyn Fn(u64) -> bool) -> std::io::Result<()> {
    let tmp = part_beside(dst);
    copy_file(src, &tmp, what, moving, tick)?;
    rename_over(&tmp, dst).inspect_err(|_| {
        let _ = remove_one(&tmp);
    })
}

/// Copies one file with its times and attributes. `tick` hears how many bytes are done and answers whether to go on; it
/// may take its time, which pauses the copy. A link is copied as a link. A name that's taken is refused, never written
/// over, and nothing half done is left behind.
/// `moving`: the original is deleted next, so it fails when that was changed meanwhile.
#[cfg(windows)]
fn copy_file(src: &Path, dst: &Path, what: What, moving: bool, tick: &dyn Fn(u64) -> bool) -> std::io::Result<()> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::*;

    if what == What::Link && std::fs::metadata(src).is_ok_and(|m| m.is_dir()) {
        return std::os::windows::fs::symlink_dir(std::fs::read_link(src)?, dst);
    }
    struct Tick<'a>(&'a dyn Fn(u64) -> bool);
    unsafe extern "system" fn heard(_: i64, done: i64, _: i64, _: i64, _: u32, _: LPPROGRESS_ROUTINE_CALLBACK_REASON, _: HANDLE, _: HANDLE, data: *const c_void) -> COPYPROGRESSROUTINE_PROGRESS {
        let t = unsafe { &*(data as *const Tick) };
        if (t.0)(done as u64) { PROGRESS_CONTINUE } else { PROGRESS_CANCEL }
    }
    let t = Tick(tick);
    // with the long form, so paths past 260 characters work too
    let (s, d) = (fsx::long_path(src), fsx::long_path(dst));
    let flags = COPY_FILE_FAIL_IF_EXISTS | if what == What::Link { COPY_FILE_COPY_SYMLINK } else { COPYFILE_FLAGS(0) };
    let before = if moving { Some(std::fs::symlink_metadata(src)?) } else { None };
    unsafe { CopyFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), Some(heard), Some(&t as *const Tick as *const c_void), None, flags) }.map_err(io_error)?;
    if before.is_some_and(|b| std::fs::symlink_metadata(src).is_ok_and(|now| !unchanged(&b, &now))) {
        let _ = remove_one(dst);
        return Err(was_changed());
    }
    Ok(())
}

/// One file or link, for the Trash. It must not be there yet.
#[cfg(unix)]
pub fn copy_one(src: &Path, dst: &Path) -> std::io::Result<()> {
    copy_file(src, dst, What::of(std::fs::symlink_metadata(src)?.file_type()), true, &|_| true)
}

/// Whether `file` is still what's at `path`: another transfer can have put its own there. Compared by what it holds too,
/// for file systems that number their files anew.
#[cfg(not(windows))]
fn is_at(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let both = file.metadata().ok().zip(std::fs::symlink_metadata(path).ok());
    both.is_some_and(|(a, b)| (a.dev(), a.ino()) == (b.dev(), b.ino()) || unchanged(&a, &b))
}

#[cfg(not(windows))]
fn copy_file(src: &Path, dst: &Path, what: What, moving: bool, tick: &dyn Fn(u64) -> bool) -> std::io::Result<()> {
    if what == What::Link {
        return std::os::unix::fs::symlink(std::fs::read_link(src)?, dst);
    }
    // opening a pipe waits for somebody to write into it, and a device may never end
    let before = std::fs::metadata(src)?;
    if !before.is_file() && !before.is_dir() {
        return Err(std::io::Error::other(tr("It's a pipe, a socket or a device, which can't be copied")));
    }
    let mut from = std::fs::File::open(src)?;
    let md = from.metadata()?;
    let mut new = std::fs::OpenOptions::new();
    new.read(true).write(true).create_new(true);
    // nobody else reads it before it has the rights of the original
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    let mut to = new.open(dst)?;
    let copied = copy_bytes(&mut from, &mut to, md.len(), tick).and_then(|()| {
        if !moving {
            return Ok(());
        }
        // a full disk or share can show only when the data is written out, and then the original must stay
        to.sync_all()?;
        if std::fs::metadata(src).is_ok_and(|now| !unchanged(&before, &now)) {
            return Err(was_changed());
        }
        // another transfer put its own in the copy's place: the original is all there is, and the name is taken
        if is_at(&to, dst) { Ok(()) } else { Err(std::io::ErrorKind::AlreadyExists.into()) }
    });
    if copied.is_err() {
        // half a file is worse than none
        let mine = is_at(&to, dst);
        drop(to);
        if mine {
            let _ = std::fs::remove_file(dst);
        }
        return copied;
    }
    // FAT drives and some shares keep no permissions, which is no reason to call the copy failed
    let _ = to.set_permissions(md.permissions());
    if let Ok(m) = md.modified() {
        let _ = to.set_modified(m);
    }
    Ok(())
}

/// Leaves the copying to the kernel (`copy_file_range`, which `io::copy` uses): on Btrfs and XFS nothing is copied at
/// all, the new file shares the old one's data, and a file server copies on its own side where it can.
#[cfg(target_os = "linux")]
fn copy_bytes(from: &mut std::fs::File, to: &mut std::fs::File, _len: u64, tick: &dyn Fn(u64) -> bool) -> std::io::Result<()> {
    use std::io::Read;
    let mut done = 0;
    loop {
        if !tick(done) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        // a piece at a time, so progress shows and Stop is heard
        match std::io::copy(&mut from.by_ref().take(8 << 20), to)? {
            0 => return Ok(()),
            n => done += n,
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn copy_bytes(from: &mut std::fs::File, to: &mut std::fs::File, len: u64, tick: &dyn Fn(u64) -> bool) -> std::io::Result<()> {
    use std::io::{Read, Write};
    // no bigger than the file: thousands of small files shouldn't each cost a megabyte
    let mut buf = vec![0u8; len.clamp(64 << 10, 1 << 20) as usize];
    let mut done = 0;
    loop {
        if !tick(done) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                to.write_all(&buf[..n])?;
                done += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Says no before anything is copied when `src` can't be deleted afterwards: a move that turns out to be half a copy
/// is worse than one that never starts.
#[cfg(windows)]
fn may_leave(src: &Path) -> std::io::Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::*;
    let s = fsx::long_path(src);
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let h = unsafe { CreateFileW(PCWSTR(s.as_ptr()), DELETE.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, None) }.map_err(io_error)?;
    let _ = unsafe { CloseHandle(h) };
    Ok(())
}

#[cfg(not(windows))]
fn may_leave(_src: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) use tests::{as_anybody, other_drive};

#[cfg(test)]
mod tests {
    use super::*;
    
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("daleris-fileops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("from/sub")).unwrap();
        std::fs::create_dir_all(d.join("to")).unwrap();
        std::fs::write(d.join("from/a.txt"), "new a").unwrap();
        std::fs::write(d.join("from/sub/b.txt"), "new b").unwrap();
        d
    }

    fn read(p: PathBuf) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    /// Runs a job, answering every question with the next of `answers`, and returns the questions it asked.
    fn run(kind: Kind, sources: Vec<PathBuf>, dest: Option<PathBuf>, answers: &[Answer]) -> (Progress, Vec<Question>) {
        let job = Job::new(kind, sources, dest);
        let asked = std::cell::RefCell::new(Vec::new());
        job.run(&|q| {
            let mut a = asked.borrow_mut();
            a.push(q);
            answers.get(a.len() - 1).cloned().unwrap_or(Answer::Cancel)
        });
        (job.progress(), asked.into_inner())
    }

    #[cfg(unix)]
    #[test]
    fn the_usual_failures_are_said_in_the_language_shown() {
        use crate::i18n::{tr_in, Lang};
        // no such file, not permitted, denied, exists, disk full, read-only
        for code in [2, 1, 13, 17, 28, 30] {
            let said = reason(Path::new("x"), &std::io::Error::from_raw_os_error(code));
            let known = SYSTEM_SAYS.into_iter().find(|s| *s == said).unwrap_or_else(|| panic!("{said}"));
            assert!(tr_in(Lang::De, known) != known && tr_in(Lang::It, known) != known);
        }
        assert_eq!(reason(Path::new("x"), &std::io::Error::other("something of its own")), "something of its own");
    }

    #[test]
    fn many_get_new_names_and_the_old_ones_back() {
        let d = std::env::temp_dir().join(format!("daleris-many-{}", std::process::id()));
        std::fs::create_dir_all(d.join("dir")).unwrap();
        for n in ["a", "b", "c", "x", "dir/in"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let list = |pairs: &[(&str, &str)]| pairs.iter().map(|(a, b)| (d.join(a), d.join(b))).collect::<Vec<_>>();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
        // a circle, a chain into it, and a folder together with what's in it
        let (steps, failed) = rename_many(&list(&[("dir", "new"), ("a", "b"), ("b", "c"), ("c", "a"), ("dir/in", "dir/out")]));
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!((read("a").as_str(), read("b").as_str(), read("c").as_str(), read("new/out").as_str()), ("c", "a", "b", "dir/in"));
        for (from, to) in steps.iter().rev() {
            rename_no_replace(to, from).unwrap();
        }
        assert_eq!((read("a").as_str(), read("b").as_str(), read("c").as_str(), read("dir/in").as_str()), ("a", "b", "c", "dir/in"));
        // one that can't: "x" is taken by something that stays, and "a" keeps its name
        let (_, failed) = rename_many(&list(&[("a", "x"), ("b", "A2")]));
        assert_eq!((failed.len(), read("a").as_str(), read("x").as_str(), read("A2").as_str()), (1, "a", "x", "b"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 5);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn renames_are_taken_back_past_one_that_cannot_be() {
        let d = std::env::temp_dir().join(format!("daleris-back-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let list = |pairs: &[(&str, &str)]| pairs.iter().map(|(a, b)| (d.join(a), d.join(b))).collect::<Vec<_>>();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
        for n in ["new 1", "new 2", "new 3", "new 5"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        // "old 2" is in use again, and "new 4" is gone
        std::fs::write(d.join("old 2"), "another").unwrap();
        let steps = list(&[("old 1", "new 1"), ("old 2", "new 2"), ("old 3", "new 3"), ("old 4", "new 4"), ("old 5", "new 5")]);
        let back = rename_back(&steps);
        assert_eq!((read("old 1"), read("old 2"), read("old 3"), read("old 5")), ("new 1".into(), "another".into(), "new 3".into(), "new 5".into()));
        assert_eq!((&back.left[..], back.failed.len(), back.done.len()), (&steps[1..2], 2, 3), "{:?}", back.failed);
        std::fs::remove_file(d.join("old 2")).unwrap();
        rename_back(&back.left).result().unwrap();
        assert_eq!(read("old 2"), "new 2");
        // a chain: "c" was "b", and "b" was "a" but is gone. What's called "b" after that is never made "a"
        std::fs::write(d.join("c"), "c").unwrap();
        std::fs::write(d.join("x"), "another").unwrap();
        std::fs::write(d.join("y"), "y").unwrap();
        let back = rename_back(&list(&[("b", "c"), ("a", "b"), ("x", "y")]));
        assert_eq!((read("b").as_str(), &back.left), ("c", &list(&[("x", "y")])));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn says_where_what_was_moved_is_now() {
        let d = scratch("went");
        let to = d.join("to");
        std::fs::write(d.join("from/c.txt"), "new c").unwrap();
        std::fs::write(d.join("to/a.txt"), "another").unwrap();
        std::fs::write(d.join("to/c.txt"), "another").unwrap();
        let went = |kind: Kind, sources: &[&str], answers: &[Answer]| {
            let job = Job::new(kind, sources.iter().map(|s| d.join(s)).collect(), Some(to.clone()));
            let asked = std::cell::Cell::new(0);
            job.run(&|_| answers.get(asked.replace(asked.get() + 1)).cloned().unwrap_or(Answer::Cancel));
            job.went()
        };
        let keep = Answer::Conflict(Choice::KeepBoth, true);
        let skip = Answer::Conflict(Choice::Skip, true);
        assert_eq!(went(Kind::Copy, &["from/c.txt"], &[skip.clone()]), (vec![], vec![]), "what was skipped went nowhere");
        assert_eq!(went(Kind::Move, &["from/c.txt"], &[skip]), (vec![], vec![]));
        assert_eq!(went(Kind::Copy, &["from/a.txt"], &[keep.clone()]), (vec![d.join("from/a.txt")], vec![to.join("a (2).txt")]));
        assert_eq!(went(Kind::Move, &["from/a.txt", "from/sub"], &[keep]), (vec![d.join("from/a.txt"), d.join("from/sub")], vec![to.join("a (3).txt"), to.join("sub")]));
        // into the folder that's there by now, with what's in it already
        std::fs::create_dir_all(d.join("from/sub")).unwrap();
        std::fs::write(d.join("from/sub/z"), "z").unwrap();
        assert_eq!(went(Kind::Move, &["from/sub"], &[]), (vec![d.join("from/sub")], vec![]), "not all in it is from there");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn copies_a_folder_with_everything_in_it() {
        let d = scratch("copy");
        let (p, asked) = run(Kind::Copy, vec![d.join("from")], Some(d.join("to")), &[]);
        assert!(asked.is_empty());
        assert_eq!((p.stage, p.files_total, p.files_done, p.bytes_done), (Stage::Done, 2, 2, 10));
        assert_eq!(read(d.join("to/from/sub/b.txt")), "new b");
        assert_eq!(read(d.join("from/a.txt")), "new a", "a copy leaves the original");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_taken_name_is_asked_about() {
        for (choice, a, kept) in [(Choice::Replace, "new a", None), (Choice::Skip, "old a", None), (Choice::KeepBoth, "old a", Some("a (2).txt"))] {
            let d = scratch("conflict");
            std::fs::write(d.join("to/a.txt"), "old a").unwrap();
            let (p, asked) = run(Kind::Copy, vec![d.join("from/a.txt")], Some(d.join("to")), &[Answer::Conflict(choice, false)]);
            assert!(matches!(&asked[..], [Question::Conflict { can_replace: true, .. }]), "{asked:?}");
            assert_eq!(read(d.join("to/a.txt")), a, "{choice:?}");
            if let Some(k) = kept {
                assert_eq!(read(d.join("to").join(k)), "new a");
            }
            assert_eq!(p.skipped, (choice == Choice::Skip) as u64);
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn folders_merge_and_one_answer_can_cover_the_rest() {
        let d = scratch("merge");
        std::fs::create_dir_all(d.join("to/from/sub")).unwrap();
        std::fs::write(d.join("to/from/a.txt"), "old a").unwrap();
        std::fs::write(d.join("to/from/sub/b.txt"), "old b").unwrap();
        std::fs::write(d.join("to/from/keep.txt"), "mine").unwrap();
        let (_, asked) = run(Kind::Copy, vec![d.join("from")], Some(d.join("to")), &[Answer::Conflict(Choice::Replace, true)]);
        assert!(matches!(&asked[..], [Question::Conflict { .. }]), "asked once for both: {asked:?}");
        assert_eq!((read(d.join("to/from/a.txt")), read(d.join("to/from/sub/b.txt"))), ("new a".into(), "new b".into()));
        assert_eq!(read(d.join("to/from/keep.txt")), "mine", "a merge leaves what was there");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_copy_into_its_own_folder_is_a_second_one() {
        let d = scratch("same");
        let (_, asked) = run(Kind::Copy, vec![d.join("from/a.txt"), d.join("from/sub")], Some(d.join("from")), &[]);
        assert!(asked.is_empty());
        assert_eq!(read(d.join("from/a (2).txt")), "new a");
        assert_eq!(read(d.join("from/sub (2)/b.txt")), "new b");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_move_takes_everything_but_what_was_skipped() {
        let d = scratch("move");
        std::fs::create_dir_all(d.join("to/from")).unwrap();
        std::fs::write(d.join("to/from/a.txt"), "old a").unwrap();
        let (p, _) = run(Kind::Move, vec![d.join("from")], Some(d.join("to")), &[Answer::Conflict(Choice::Skip, false)]);
        assert_eq!(read(d.join("to/from/sub/b.txt")), "new b");
        assert_eq!(read(d.join("to/from/a.txt")), "old a");
        assert_eq!(read(d.join("from/a.txt")), "new a", "the skipped file stays where it was");
        assert!(!d.join("from/sub").exists(), "a folder that's moved entirely goes");
        assert_eq!(p.skipped, 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_folder_never_goes_into_itself() {
        let d = scratch("itself");
        let (p, asked) = run(Kind::Copy, vec![d.join("from")], Some(d.join("from").join("sub")), &[]);
        assert!(asked.is_empty());
        assert_eq!(p.failed.len(), 1);
        assert!(!d.join("from/sub/from").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_reached_through_a_link_is_still_itself() {
        let d = scratch("linked");
        std::os::unix::fs::symlink(d.join("from"), d.join("here")).unwrap();
        std::os::unix::fs::symlink(d.join("from/sub"), d.join("deeper")).unwrap();
        // into its own folder by another name: a second one, never a question that could empty it
        let (_, asked) = run(Kind::Copy, vec![d.join("from/a.txt")], Some(d.join("here")), &[Answer::Conflict(Choice::Replace, false)]);
        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!((read(d.join("from/a.txt")), read(d.join("from/a (2).txt"))), ("new a".into(), "new a".into()));
        // a move there has nothing to do
        let (p, asked) = run(Kind::Move, vec![d.join("from/a.txt")], Some(d.join("here")), &[Answer::Conflict(Choice::Replace, false)]);
        assert!(asked.is_empty() && p.failed.is_empty(), "{asked:?} {:?}", p.failed);
        assert_eq!(read(d.join("from/a.txt")), "new a");
        // into a folder inside itself by a link
        let (p, _) = run(Kind::Copy, vec![d.join("from")], Some(d.join("deeper")), &[]);
        assert_eq!(p.failed.len(), 1);
        assert!(!d.join("from/sub/from").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_link_never_writes_through_it() {
        let d = scratch("through");
        std::fs::write(d.join("other.txt"), "other").unwrap();
        // the same file, by a link: replacing it would have emptied the original
        std::os::unix::fs::symlink(d.join("from/a.txt"), d.join("to/a.txt")).unwrap();
        std::os::unix::fs::symlink(d.join("other.txt"), d.join("to/b.txt")).unwrap();
        let (_, asked) = run(Kind::Copy, vec![d.join("from/a.txt")], Some(d.join("to")), &[Answer::Conflict(Choice::Replace, false)]);
        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!((read(d.join("from/a.txt")), read(d.join("to/a (2).txt"))), ("new a".into(), "new a".into()));
        // a link to something else is replaced by the file, and what it pointed to stays as it was
        std::fs::rename(d.join("from/sub/b.txt"), d.join("from/b.txt")).unwrap();
        let (_, asked) = run(Kind::Copy, vec![d.join("from/b.txt")], Some(d.join("to")), &[Answer::Conflict(Choice::Replace, false)]);
        assert_eq!(asked.len(), 1);
        assert!(!std::fs::symlink_metadata(d.join("to/b.txt")).unwrap().file_type().is_symlink());
        assert_eq!((read(d.join("to/b.txt")), read(d.join("other.txt"))), ("new b".into(), "other".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_replace_that_stops_leaves_the_old_file() {
        let d = scratch("replace-stop");
        std::fs::write(d.join("to/a.txt"), "old a").unwrap();
        let job = Job::new(Kind::Copy, vec![d.join("from/a.txt")], Some(d.join("to")));
        // stopped right after saying Replace, before a byte is written
        job.run(&|_| {
            job.cancel();
            Answer::Conflict(Choice::Replace, false)
        });
        assert!(job.progress().cancelled);
        assert_eq!(read(d.join("to/a.txt")), "old a");
        let left: Vec<_> = std::fs::read_dir(d.join("to")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["a.txt"], "nothing half done is left beside it");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_copy_is_taken_back_but_never_the_last_of_a_file() {
        let d = scratch("undo-copy");
        many(&d.join("big"), 120);
        std::fs::create_dir_all(d.join("to/big")).unwrap();
        std::fs::write(d.join("to/big/mine.txt"), "mine").unwrap();
        let job = Job::new(Kind::Copy, vec![d.join("big")], Some(d.join("to")));
        job.run(&|_| Answer::Cancel);
        assert!(job.can_undo() && all_there(&d.join("to/big"), 120));
        // one was worked on since, and one's original is gone
        std::fs::write(d.join("to/big/d0/e0/5.txt"), "worked on").unwrap();
        std::fs::remove_file(d.join("big/d0/e0/6.txt")).unwrap();
        let undo = job.undo();
        undo.run(&|_| Answer::Cancel);
        assert!(!job.can_undo(), "once");
        assert_eq!(undo.progress().failed.len(), 2, "{:?}", undo.progress().failed);
        assert_eq!((read(d.join("to/big/d0/e0/5.txt")), read(d.join("to/big/d0/e0/6.txt"))), ("worked on".into(), "6".repeat(7)));
        assert_eq!(read(d.join("to/big/mine.txt")), "mine");
        assert!(!d.join("to/big/d1").exists() && !d.join("to/big/d0/e1").exists(), "its folders go too");
        assert_eq!(read(d.join("big/d0/e0/7.txt")), "7".repeat(8), "the originals stay");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_move_is_taken_back() {
        let d = scratch("undo-move");
        many(&d.join("big"), 120);
        std::fs::create_dir_all(d.join("big/empty")).unwrap();
        // half of it merged into what's there, so it isn't one rename
        std::fs::create_dir_all(d.join("to/big/d0")).unwrap();
        std::fs::write(d.join("to/big/mine.txt"), "mine").unwrap();
        let job = Job::new(Kind::Move, vec![d.join("big"), d.join("from/a.txt")], Some(d.join("to")));
        job.run(&|_| Answer::Cancel);
        assert!(!d.join("big").exists() && all_there(&d.join("to/big"), 120));
        let mut trail = job.trail();
        trail.sort();
        assert_eq!(trail, [(d.join("big"), d.join("to/big")), (d.join("from/a.txt"), d.join("to/a.txt"))]);
        // the name it had is used again: that one stays, and so does the moved one
        std::fs::write(d.join("from/a.txt"), "another").unwrap();
        let undo = job.undo();
        assert!(undo.trail().contains(&(d.join("to/big"), d.join("big"))));
        undo.run(&|_| Answer::Cancel);
        assert_eq!(undo.progress().failed.len(), 1, "{:?}", undo.progress().failed);
        assert_eq!((read(d.join("from/a.txt")), read(d.join("to/a.txt"))), ("another".into(), "new a".into()));
        assert!(all_there(&d.join("big"), 120) && d.join("big/empty").is_dir());
        assert_eq!(read(d.join("to/big/mine.txt")), "mine");
        assert!(d.join("to/big/d0").is_dir() && !d.join("to/big/d1").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_rename_never_takes_a_name_in_use() {
        let d = scratch("rename");
        std::fs::write(d.join("from/b.txt"), "b").unwrap();
        let e = rename_no_replace(&d.join("from/a.txt"), &d.join("from/b.txt")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!((read(d.join("from/a.txt")), read(d.join("from/b.txt"))), ("new a".into(), "b".into()));
        assert!(rename_no_replace(&d.join("from/a.txt"), &d.join("from/sub")).is_err(), "nor a folder's");
        rename_no_replace(&d.join("from/a.txt"), &d.join("from/A.txt")).unwrap();
        assert_eq!(read(d.join("from/A.txt")), "new a", "a change of case only");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn deletes_for_good() {
        let d = scratch("delete");
        let (p, _) = run(Kind::Delete, vec![d.join("from")], None, &[]);
        assert!(!d.join("from").exists());
        assert_eq!((p.files_total, p.files_done), (2, 2));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_cancelled_job_stops_and_says_so() {
        let d = scratch("cancel");
        std::fs::write(d.join("to/a.txt"), "old a").unwrap();
        let (p, _) = run(Kind::Copy, vec![d.join("from/a.txt"), d.join("from/sub")], Some(d.join("to")), &[Answer::Cancel]);
        assert!(p.cancelled);
        assert_eq!(read(d.join("to/a.txt")), "old a", "what was asked about stays as it was");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_failed_step_can_be_skipped() {
        let d = scratch("fail");
        let (p, asked) = run(Kind::Copy, vec![d.join("from/missing.txt"), d.join("from/a.txt")], Some(d.join("to")), &[Answer::Skip]);
        assert!(matches!(&asked[..], [Question::Errors { count: 1, .. }]), "{asked:?}");
        assert_eq!(p.failed.len(), 1);
        assert_eq!(read(d.join("to/a.txt")), "new a", "the rest still happens");
        let _ = std::fs::remove_dir_all(d);
    }

    /// A tree of `n` files in folders of ten, each holding its own name.
    fn many(root: &Path, n: usize) {
        for k in 0..n {
            let dir = root.join(format!("d{}/e{}", k / 100, k / 10));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{k}.txt")), format!("{k}").repeat(k % 50 + 1)).unwrap();
        }
    }

    fn all_there(root: &Path, n: usize) -> bool {
        (0..n).all(|k| read(root.join(format!("d{}/e{}/{k}.txt", k / 100, k / 10))) == format!("{k}").repeat(k % 50 + 1))
    }

    #[test]
    fn many_files_all_arrive_and_leave_nothing_behind() {
        let d = scratch("many");
        many(&d.join("big"), 1500);
        let (p, asked) = run(Kind::Copy, vec![d.join("big")], Some(d.join("to")), &[]);
        assert!(asked.is_empty() && p.failed.is_empty(), "{asked:?} {:?}", p.failed);
        assert_eq!((p.files_total, p.files_done, p.bytes_total), (1500, 1500, p.bytes_done));
        assert!(all_there(&d.join("to/big"), 1500));
        // moved into a folder that has the same ones already, half of them kept
        for k in 0..750 {
            std::fs::remove_file(d.join(format!("to/big/d{}/e{}/{k}.txt", k / 100, k / 10))).unwrap();
        }
        let (p, asked) = run(Kind::Move, vec![d.join("big")], Some(d.join("to")), &[Answer::Conflict(Choice::Skip, true)]);
        assert_eq!((asked.len(), p.skipped, p.failed.len()), (1, 750, 0));
        assert!(all_there(&d.join("to/big"), 1500));
        assert!(!d.join("big/d0").exists(), "a folder all of it was moved out of goes");
        assert!(d.join("big/d14/e149/1499.txt").exists() && d.join("big/d7/e75/750.txt").exists(), "what was skipped stays");
        let (p, _) = run(Kind::Delete, vec![d.join("big"), d.join("to/big")], None, &[]);
        assert!(p.failed.is_empty() && !d.join("big").exists() && !d.join("to/big").exists(), "{:?}", p.failed);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_question_holds_up_nothing_else() {
        let d = scratch("goes-on");
        std::fs::write(d.join("to/a.txt"), "old a").unwrap();
        let job = Job::new(Kind::Copy, vec![d.join("from/a.txt"), d.join("from/sub")], Some(d.join("to")));
        job.run(&|_| {
            // answered only once the other one has arrived
            let end = Instant::now() + Duration::from_secs(10);
            while read(d.join("to/sub/b.txt")) != "new b" {
                assert!(Instant::now() < end, "the rest waits for the answer");
                std::thread::sleep(Duration::from_millis(5));
            }
            Answer::Conflict(Choice::Replace, false)
        });
        assert_eq!(read(d.join("to/a.txt")), "new a");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn files_of_one_name_from_several_folders_never_write_over_each_other() {
        // as when they're chosen in search results
        let d = scratch("same-name");
        let sources: Vec<PathBuf> = (0..40).map(|k| d.join(format!("s{k}/x.txt"))).collect();
        for (k, s) in sources.iter().enumerate() {
            std::fs::create_dir_all(s.parent().unwrap()).unwrap();
            std::fs::write(s, format!("{k}")).unwrap();
        }
        let (p, asked) = run(Kind::Move, sources.clone(), Some(d.join("to")), &[Answer::Conflict(Choice::KeepBoth, true)]);
        assert_eq!((asked.len(), p.failed.len()), (1, 0), "{:?}", p.failed);
        let mut got: Vec<usize> = std::fs::read_dir(d.join("to")).unwrap().flatten().map(|e| read(e.path()).parse().unwrap()).collect();
        got.sort();
        assert_eq!(got, (0..40).collect::<Vec<_>>(), "every one of them is there, once");
        assert!(sources.iter().all(|s| !s.exists()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_older_ones_are_replaced_when_asked_for() {
        let d = scratch("older");
        let day = Duration::from_secs(86400);
        for (name, age) in [("old.txt", 2u32), ("new.txt", 0)] {
            std::fs::write(d.join("from").join(name), "incoming").unwrap();
            std::fs::File::options().write(true).open(d.join("from").join(name)).unwrap().set_modified(SystemTime::now() - day).unwrap();
            std::fs::write(d.join("to").join(name), "there").unwrap();
            std::fs::File::options().write(true).open(d.join("to").join(name)).unwrap().set_modified(SystemTime::now() - day * age).unwrap();
        }
        let (p, _) = run(Kind::Copy, vec![d.join("from/old.txt"), d.join("from/new.txt")], Some(d.join("to")), &[Answer::Conflict(Choice::ReplaceOlder, true)]);
        assert_eq!((read(d.join("to/old.txt")), read(d.join("to/new.txt")), p.skipped), ("incoming".into(), "there".into(), 1));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn failures_are_asked_about_once_and_can_be_tried_again() {
        let d = scratch("retry");
        let sources = vec![d.join("from/late1.txt"), d.join("from/a.txt"), d.join("from/late2.txt")];
        let job = Job::new(Kind::Copy, sources, Some(d.join("to")));
        let asked = AtomicUsize::new(0);
        job.run(&|q| {
            assert!(matches!(q, Question::Errors { count: 2, .. }), "{q:?}");
            assert_eq!(read(d.join("to/a.txt")), "new a", "the rest is done first");
            asked.fetch_add(1, Ordering::Relaxed);
            std::fs::write(d.join("from/late1.txt"), "1").unwrap();
            std::fs::write(d.join("from/late2.txt"), "2").unwrap();
            Answer::Retry
        });
        let p = job.progress();
        assert_eq!((asked.into_inner(), p.failed.len(), p.files_done), (1, 0, 3));
        assert_eq!((read(d.join("to/late1.txt")), read(d.join("to/late2.txt"))), ("1".into(), "2".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_move_that_may_not_take_the_original_makes_no_copy() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("may-not");
        let lock = |mode| std::fs::set_permissions(d.join("from"), std::fs::Permissions::from_mode(mode)).unwrap();
        lock(0o555);
        // root may do anything, so there's nothing to see
        if std::fs::write(d.join("from/probe"), "").is_err() {
            let (p, asked) = run(Kind::Move, vec![d.join("from/a.txt")], Some(d.join("to")), &[Answer::Skip]);
            assert!(matches!(&asked[..], [Question::Errors { count: 1, .. }]), "{asked:?}");
            assert_eq!(p.failed.len(), 1);
            assert!(!d.join("to/a.txt").exists() && d.join("from/a.txt").exists());
        }
        lock(0o755);
        let _ = std::fs::remove_dir_all(d);
    }

    /// A folder on another drive than the temporary ones, where there is one.
    #[cfg(target_os = "linux")]
    pub(crate) fn other_drive(name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        let drive = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
        let shm = Path::new("/dev/shm");
        if drive(shm)? == drive(&std::env::temp_dir())? {
            return None;
        }
        let d = shm.join(format!("daleris-fileops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).ok()?;
        Some(d)
    }

    /// Runs `f` as an ordinary person: root may do anything, so there'd be nothing to see. The system knows this thread
    /// and those it starts under the other number, and nothing else of the process.
    #[cfg(target_os = "linux")]
    pub(crate) fn as_anybody(f: impl FnOnce() + Send) {
        std::thread::scope(|s| {
            s.spawn(|| {
                if unsafe { libc::geteuid() } == 0 {
                    assert_eq!(unsafe { libc::syscall(libc::SYS_setresuid, 65534, 65534, 65534) }, 0);
                }
                f()
            })
            .join()
            .unwrap()
        });
    }

    #[cfg(target_os = "linux")]
    fn mode(p: &Path) -> u32 {
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(p).unwrap().permissions()) & 0o777
    }

    #[cfg(target_os = "linux")]
    fn set_mode(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_private_folder_stays_private_and_a_moved_one_keeps_its_date() {
        let d = scratch("private");
        set_mode(&d.join("from/sub"), 0o700);
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
        let date = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        put_dates(vec![(d.join("from/sub"), old)]);
        run(Kind::Copy, vec![d.join("from")], Some(d.join("to")), &[]);
        assert_eq!((mode(&d.join("to/from/sub")), mode(&d.join("to/from/sub/b.txt"))), (0o700, mode(&d.join("from/sub/b.txt"))));
        let Some(far) = other_drive("private") else { return };
        let job = Job::new(Kind::Move, vec![d.join("from")], Some(far.clone()));
        job.run(&|_| Answer::Cancel);
        assert!(!d.join("from").exists());
        assert_eq!((mode(&far.join("from/sub")), date(&far.join("from/sub"))), (0o700, old));
        job.undo().run(&|_| Answer::Cancel);
        assert_eq!((mode(&d.join("from/sub")), date(&d.join("from/sub")), read(d.join("from/sub/b.txt"))), (0o700, old, "new b".into()));
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(far);
    }

    // Windows may not let anybody write to it meanwhile at all
    #[cfg(unix)]
    #[test]
    fn a_file_changed_while_it_is_moved_stays_with_its_change() {
        let d = scratch("changed");
        let (src, dst) = (d.join("from/a.txt"), d.join("to/a.txt"));
        std::fs::write(d.join("to/old.txt"), "old").unwrap();
        for replace in [None, Some(d.join("to/old.txt"))] {
            std::fs::write(&src, "new a").unwrap();
            let save = |done| {
                if done > 0 {
                    std::fs::write(&src, "saved meanwhile").unwrap();
                }
                true
            };
            let done = match &replace {
                None => copy_file(&src, &dst, What::File, true, &save),
                Some(old) => copy_over(&src, old, What::File, true, &save),
            };
            assert!(done.is_err());
            assert_eq!((read(src.clone()), read(d.join("to/old.txt"))), ("saved meanwhile".into(), "old".into()));
            assert_eq!(std::fs::read_dir(d.join("to")).unwrap().count(), 1, "no old copy is left either");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_takes_away_only_its_own_half() {
        let d = scratch("whose");
        let (src, dst) = (d.join("from/a.txt"), d.join("to/a.txt"));
        // stopped, and gone through with
        for (goes_on, moving) in [(false, false), (false, true), (true, true)] {
            let _ = std::fs::remove_file(&dst);
            let done = copy_file(&src, &dst, What::File, moving, &|done| {
                if done == 0 {
                    return true;
                }
                // another transfer replaces what's there so far
                std::fs::write(d.join("other"), "from another transfer").unwrap();
                std::fs::rename(d.join("other"), &dst).unwrap();
                goes_on
            });
            assert!(done.is_err(), "or a move would delete the original next");
            assert_eq!(read(dst.clone()), "from another transfer");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_said_no_to_instead_of_waited_for() {
        let d = scratch("pipe");
        let pipe = std::ffi::CString::new(d.join("from/pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
        let (tx, rx) = channel();
        let (from, to) = (d.join("from"), d.join("to"));
        std::thread::spawn(move || tx.send(run(Kind::Copy, vec![from], Some(to), &[Answer::Skip])));
        let (p, asked) = rx.recv_timeout(Duration::from_secs(10)).expect("it waits for the pipe");
        assert!(matches!(&asked[..], [Question::Errors { count: 1, .. }]), "{asked:?}");
        assert_eq!((p.failed.len(), read(d.join("to/from/a.txt"))), (1, "new a".into()));
        assert!(!d.join("to/from/pipe").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_only_file_that_stays_is_still_read_only() {
        as_anybody(|| {
            let d = scratch("read-only");
            std::fs::write(d.join("to/a.txt"), "old a").unwrap();
            set_mode(&d.join("to/a.txt"), 0o444);
            set_mode(&d.join("to"), 0o555);
            let (p, _) = run(Kind::Delete, vec![d.join("to/a.txt")], None, &[Answer::Skip]);
            assert_eq!((p.failed.len(), mode(&d.join("to/a.txt"))), (1, 0o444));
            let (p, _) = run(Kind::Copy, vec![d.join("from/a.txt")], Some(d.join("to")), &[Answer::Conflict(Choice::Replace, false), Answer::Skip]);
            assert_eq!((p.failed.len(), mode(&d.join("to/a.txt")), read(d.join("to/a.txt"))), (1, 0o444, "old a".into()));
            set_mode(&d.join("to"), 0o755);
            let _ = std::fs::remove_dir_all(d);
        });
    }

    #[test]
    fn a_file_with_the_longest_name_is_replaced() {
        let d = scratch("long");
        let name = "n".repeat(250);
        std::fs::write(d.join("from").join(&name), "new").unwrap();
        std::fs::write(d.join("to").join(&name), "old").unwrap();
        let (p, _) = run(Kind::Copy, vec![d.join("from").join(&name)], Some(d.join("to")), &[Answer::Conflict(Choice::Replace, false), Answer::Skip]);
        assert_eq!((p.failed, read(d.join("to").join(&name))), (vec![], "new".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn with_nobody_to_ask_what_it_is_about_is_left_alone_and_said() {
        let d = scratch("nobody");
        std::fs::write(d.join("to/a.txt"), "old a").unwrap();
        let job = Job::new(Kind::Copy, vec![d.join("from/a.txt"), d.join("from/missing"), d.join("from/sub")], Some(d.join("to")));
        // the window is there at first, and goes while it asks
        let looks = AtomicUsize::new(0);
        job.run(&|q| job.wait_for(q, &|| looks.fetch_add(1, Ordering::Relaxed) == 0));
        let p = job.progress();
        assert_eq!((p.failed.len(), p.cancelled, job.asking()), (2, false, false), "{:?}", p.failed);
        assert_eq!((read(d.join("to/a.txt")), read(d.join("to/sub/b.txt"))), ("old a".into(), "new b".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_text_still_leads_to_the_server() {
        let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"caf\xe9.txt");
        let dir = Folder { src: "/home/a".into(), dst: "sftp://me@nas/x".into(), fresh: false, elsewhere: AtomicBool::new(false), parent: None, left: AtomicUsize::new(1), kept: AtomicBool::new(false), item: 0, one: OnceLock::new() };
        let new = dir.fits(name).expect("another name");
        assert!(fsx::is_remote(&dir.dst.join(&new)), "{new:?}");
        assert_eq!(dir.fits("cafe.txt".as_ref()), None);
    }

    #[test]
    fn a_paused_job_waits_and_a_stopped_one_ends() {
        let d = scratch("pause");
        many(&d.join("big"), 200);
        let job = Job::new(Kind::Copy, vec![d.join("big")], Some(d.join("to")));
        job.pause(true);
        std::thread::scope(|s| {
            s.spawn(|| job.run(&|_| Answer::Cancel));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!job.finished() && !d.join("to/big").exists(), "nothing happens while it's paused");
            job.pause(false);
        });
        assert!(all_there(&d.join("to/big"), 200));
        let job = Job::new(Kind::Copy, vec![d.join("big")], Some(d.join("to")));
        job.pause(true);
        std::thread::scope(|s| {
            s.spawn(|| job.run(&|_| Answer::Cancel));
            job.cancel();
        });
        assert!(job.finished() && job.progress().cancelled);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Not a check but a stopwatch, for judging a change to the engine on a real system:
    /// `DALERIS_BENCH_FROM=<folder> DALERIS_BENCH_TO=<folder> cargo test --release bench -- --ignored --nocapture`.
    /// Copies the folder, moves nothing, and deletes the copy again, printing how long each took.
    #[test]
    #[ignore = "a stopwatch, run by hand"]
    fn bench() {
        let (Some(from), Some(to)) = (std::env::var_os("DALERIS_BENCH_FROM"), std::env::var_os("DALERIS_BENCH_TO")) else { return };
        let (from, to) = (PathBuf::from(from), PathBuf::from(to));
        std::fs::create_dir_all(&to).unwrap();
        let copy = to.join(from.file_name().unwrap());
        assert!(!copy.exists(), "{} is there already", copy.display());
        for (what, kind, sources, dest) in [("copy", Kind::Copy, vec![from], Some(to)), ("delete", Kind::Delete, vec![copy], None)] {
            let start = Instant::now();
            let (p, _) = run(kind, sources, dest, &[]);
            println!("{what}: {:.2} s, {} files, {} failed", start.elapsed().as_secs_f64(), p.files_done, p.failed.len());
        }
    }
}
