//! Copies, moves and deletes run in a process of their own, `daleris --transfers`, with a window of its own: closing
//! the window they were started from, or a crash in it, doesn't touch them.
//!
//! The window that starts them keeps the pipes to it. It sends what's to do and hears how far that is, for the rings in
//! its list. When it goes away the other carries on, and ends once everything is done. One that's still wanted by its
//! window stays, without a window of its own, as it knows how to take back what it did.

use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use super::ops::{errors, file_name, readout};
use super::settings_page::{button, small_btn};
use super::*;
use crate::fileops::{Answer, Choice, Hand, Job, Kind, Progress, Question, Side};

// ---------------------------------------------------------------- what's said between the two

/// One line for each thing said: words with a tab between them. Paths are escaped byte by byte, so any name gets
/// through, also one that isn't valid Unicode.
fn esc(p: &Path) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for &b in p.as_os_str().as_encoded_bytes() {
        if (0x20..0x7f).contains(&b) && b != b'%' {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn unesc(s: &str) -> PathBuf {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16)).map(|d| d as u8);
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    // SAFETY: `esc` made it from the bytes of a path, in this same program at the other end of a pipe nobody else holds
    PathBuf::from(unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(out) })
}

/// What a window asks for.
#[derive(Clone, PartialEq, Debug)]
enum Ask {
    /// `share`: tell other people's Daleris about it in the shared folders it touches
    Start { id: u64, kind: Kind, share: bool, dest: Option<PathBuf>, sources: Vec<PathBuf> },
    Undo { id: u64 },
    /// the password of an archive
    Password { file: PathBuf, word: String },
    /// bring the window with the progress to the front
    Show,
}

/// What it hears back.
#[derive(Clone, PartialEq, Debug)]
enum Told {
    /// how fast it goes, and how far the items being worked on are
    Going { id: u64, frac: Option<f32>, speed: u64, hands: Vec<(usize, u64, u64, Option<PathBuf>)> },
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

impl Ask {
    fn line(&self) -> String {
        match self {
            Ask::Start { id, kind, share, dest, sources } => {
                let mut s = format!("start\t{id}\t{}\t{}\t{}", letter(*kind), *share as u8, dest.as_deref().map(esc).unwrap_or_default());
                for p in sources {
                    s.push('\t');
                    s += &esc(p);
                }
                s
            }
            Ask::Undo { id } => format!("undo\t{id}"),
            Ask::Password { file, word } => format!("password\t{}\t{}", esc(file), esc(Path::new(word))),
            Ask::Show => "show".into(),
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
                    "p" => Kind::Pack,
                    _ => return None,
                },
                share: share == "1",
                dest: (!dest.is_empty()).then(|| unesc(dest)),
                sources: sources.iter().map(|s| unesc(s)).collect(),
            }),
            ["undo", id] => Some(Ask::Undo { id: id.parse().ok()? }),
            ["password", file, word] => Some(Ask::Password { file: unesc(file), word: unesc(word).to_string_lossy().into_owned() }),
            ["show"] => Some(Ask::Show),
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
            ["over", id, ref items @ ..] => Some(Told::Over { id: id.parse().ok()?, items: items.iter().filter_map(|i| i.parse().ok()).collect() }),
            ["done", id, undo, failed, first] => Some(Told::Done { id: id.parse().ok()?, can_undo: undo == "1", failed: failed.parse().ok()?, first: unesc(first).to_string_lossy().into_owned() }),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- the window that asks

/// A job as the window that started it knows it.
pub(super) struct Moving {
    id: u64,
    pub kind: Kind,
    pub dest: Option<PathBuf>,
    pub started: Instant,
    pub frac: Option<f32>,
    /// bytes a second
    pub speed: Option<u64>,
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
            by_src: sources.iter().enumerate().map(|(i, s)| (folder_key(s), i)).collect(),
            by_dst: HashMap::new(),
            hands: HashMap::new(),
            over: HashSet::new(),
            sources,
        }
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
}

/// What came of a job.
pub(super) struct Finished {
    pub id: u64,
    pub kind: Kind,
    pub can_undo: bool,
    pub failed: usize,
    pub first: String,
}

/// This program, also when it was updated or moved since it was started.
fn myself() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux") { Ok("/proc/self/exe".into()) } else { std::env::current_exe() }
}

impl Transfers {
    /// Starts a job, and the other process if there's none yet. Its number, for `undo`.
    pub fn start(&mut self, kind: Kind, sources: Vec<PathBuf>, dest: Option<PathBuf>, share: bool, tx: &Sender<Msg>, ctx: &egui::Context) -> std::io::Result<u64> {
        self.next += 1;
        let id = self.next;
        self.say(&Ask::Start { id, kind, share, dest: dest.clone(), sources: sources.clone() }, tx, ctx)?;
        self.jobs.push(Moving::new(id, kind, sources, dest));
        Ok(id)
    }

    /// Tells the other process the password of an archive it's about to read.
    pub fn password(&mut self, file: &Path, word: &str, tx: &Sender<Msg>, ctx: &egui::Context) {
        let _ = self.say(&Ask::Password { file: file.to_path_buf(), word: word.to_string() }, tx, ctx);
    }

    /// Takes back what a job did. The other process knows what that was, so there's nothing to take back without it.
    pub fn undo(&mut self, id: u64) {
        self.tell(&Ask::Undo { id });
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

    fn say(&mut self, a: &Ask, tx: &Sender<Msg>, ctx: &egui::Context) -> std::io::Result<()> {
        if self.tell(a) {
            return Ok(());
        }
        let mut c = Command::new(myself()?);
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
                    let _ = tx.send(Msg::Transfer(Some(TransferNews(t))));
                    ctx.request_repaint();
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
            Told::Going { id, .. } | Told::Over { id, .. } | Told::Done { id, .. } => id,
        };
        let at = self.jobs.iter().position(|j| j.id == id)?;
        if let Told::Done { can_undo, failed, first, .. } = news.0 {
            let j = self.jobs.remove(at);
            return Some(Finished { id, kind: j.kind, can_undo, failed, first });
        }
        self.jobs[at].hear(news.0);
        None
    }

    /// The other process is gone. True if that was in the middle of something.
    pub fn gone(&mut self) -> bool {
        if let Some((mut child, _)) = self.to.take() {
            let _ = child.wait();
        }
        !std::mem::take(&mut self.jobs).is_empty()
    }
}

pub struct TransferNews(Told);

// ---------------------------------------------------------------- the process that does it

/// How long a job goes on before there's a window for it: most are over by then, and one that comes and goes is worse
/// than none.
const QUIET: Duration = Duration::from_millis(700);

/// A job, from the inside.
struct Entry {
    /// the asking window's number for it; none for one this window started itself
    id: Option<u64>,
    job: Arc<Job>,
    /// over with, and everything that comes after it too
    ended: bool,
    /// still shown: it was stopped and can be taken back, or is an undo that couldn't do everything
    kept: bool,
}

#[derive(Default)]
struct Work {
    jobs: Vec<Entry>,
    /// the window that asked is gone
    alone: bool,
    /// asked for, or closed although something is going on
    show: bool,
    away: bool,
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

    fn wants_window(&self) -> bool {
        self.asking() || (!self.away && self.jobs.iter().any(Work::seen)) || (self.show && self.busy())
    }
}

static WORK: Mutex<Option<Work>> = Mutex::new(None);

fn work<T>(f: impl FnOnce(&mut Work) -> T) -> T {
    f(WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Work::default))
}

fn tell(t: &Told) {
    // nobody listening is fine: the work goes on
    let mut out = std::io::stdout().lock();
    let _ = out.write_all((t.line() + "\n").as_bytes()).and_then(|()| out.flush());
}

fn begin(id: Option<u64>, job: Job, share: bool) {
    let job = Arc::new(job);
    work(|w| {
        w.away = false;
        w.jobs.push(Entry { id, job: job.clone(), ended: false, kept: false });
    });
    // on a share, a note in each folder it touches tells other people's Daleris what's going on
    if share && job.sources.iter().chain(job.dest.iter()).any(|p| fsx::is_network_path(p)) {
        let j = job.clone();
        bg::spawn("share-notes", move || super::ops::note_job(&j));
    }
    let j = job.clone();
    let ran = bg::spawn("file-op", move || {
        j.run(&|q| j.wait_for(q));
        end(id, &j);
    });
    if !ran {
        end(id, &job);
    }
}

/// After a job: what's left for Windows, then the news.
fn end(id: Option<u64>, job: &Arc<Job>) {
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
    if p.cancelled {
        // the person did that
        (failed, first) = (0, String::new());
    }
    let ctx = work(|w| {
        if let Some(e) = w.jobs.iter_mut().find(|e| Arc::ptr_eq(&e.job, job)) {
            e.ended = true;
            e.kept = (p.cancelled && job.can_undo()) || (job.kind == Kind::Undo && failed > 0);
        }
        // what was done can be taken back for a while, but not forever: a big one takes some memory to remember
        let past = w.jobs.iter().filter(|e| e.ended && !e.kept).count();
        let mut drop = past.saturating_sub(20);
        w.jobs.retain(|e| !(e.ended && !e.kept && drop > 0 && { drop -= 1; true }));
        w.ctx.clone()
    });
    if let Some(id) = id {
        tell(&Told::Done { id, can_undo: job.can_undo(), failed, first });
    }
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

/// `daleris --transfers`: does what comes in, until the window that asks is gone and everything is done.
pub fn serve() -> eframe::Result<()> {
    bg::spawn("asked", || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            match Ask::read(&line) {
                Some(Ask::Start { id, kind, share, dest, sources }) => begin(Some(id), Job::new(kind, sources, dest), share),
                Some(Ask::Undo { id }) => {
                    if let Some(j) = work(|w| w.jobs.iter().find(|e| e.id == Some(id) && e.ended && e.job.can_undo()).map(|e| e.job.clone())) {
                        begin(None, j.undo(), false);
                        work(|w| w.jobs.iter_mut().filter(|e| e.id == Some(id)).for_each(|e| e.kept = false));
                    }
                }
                Some(Ask::Password { file, word }) => crate::archive::set_password(&file, &word),
                Some(Ask::Show) => work(|w| {
                    (w.show, w.away) = (true, false);
                    if let Some(ctx) = &w.ctx {
                        #[cfg(windows)]
                        shell::unminimize(w.hwnd);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        ctx.request_repaint();
                    }
                }),
                None => log::warn!("transfers: something was asked that makes no sense"),
            }
        }
        work(|w| w.alone = true);
    });
    bg::spawn("progress", report);
    loop {
        if work(|w| w.wants_window()) {
            window()?;
        } else if work(|w| w.alone && !w.busy()) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Tells the asking window how far everything is, and shows it on the taskbar button.
fn report() {
    #[cfg(windows)]
    let (mut shown, mut asking) = ((0, shell::TaskbarState::Off), 0);
    let mut over: HashMap<u64, usize> = HashMap::new();
    loop {
        let jobs: Vec<(u64, Arc<Job>)> = work(|w| w.jobs.iter().filter(|e| !e.ended).filter_map(|e| Some((e.id?, e.job.clone()))).collect());
        over.retain(|id, _| jobs.iter().any(|j| j.0 == *id));
        for (id, j) in &jobs {
            let hands = j.hands().into_iter().map(|h| (h.index, h.done, h.total, h.dst)).collect();
            let frac = readout(j.kind, &j.progress()).frac;
            tell(&Told::Going { id: *id, frac, speed: j.speed().map_or(0, |s| s.0 as u64), hands });
            let items = j.over();
            let before = over.entry(*id).or_default();
            if items.len() != *before {
                *before = items.len();
                tell(&Told::Over { id: *id, items });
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
        std::thread::sleep(Duration::from_millis(150));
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
    crate::i18n::set(crate::i18n::Lang::from_setting(&settings.language));
    set_logo(&settings.app_icon);
    let icon = logo_icon();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(tr("File transfers"))
        .with_app_id("daleris")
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
        "Daleris", // i18n-ignore: the app's name, used as its id
        options,
        Box::new(move |cc| {
            install(&cc.egui_ctx);
            apply(&cc.egui_ctx, settings.palette());
            work(|w| w.ctx = Some(cc.egui_ctx.clone()));
            Ok(Box::new(Window { height: 0.0, grown: 0, title: String::new() }))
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
        let _ = frame;
        let ctx = ui.ctx().clone();
        let cards: Vec<(Arc<Job>, bool)> = work(|w| w.jobs.iter().filter(|e| Work::seen(e)).map(|e| (e.job.clone(), e.kept)).collect());
        if ctx.input(|i| i.viewport().close_requested()) {
            self.closing(&ctx, &cards);
        } else if cards.is_empty() {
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
            #[cfg(windows)]
            shell::keep_on_screen(work(|w| w.hwnd));
            ctx.request_repaint();
        }
        ctx.request_repaint_after(Duration::from_millis(150));
    }
}

impl Window {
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

fn job_title(j: &Job) -> String {
    let to = j.dest.as_deref().map(file_name).unwrap_or_default();
    match (j.kind, j.sources.as_slice()) {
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
        ui.add(egui::ProgressBar::new(r.frac.unwrap_or(0.0)).desired_height(6.0).animate(r.frac.is_none()));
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
    let moving = !j.paused() && !matches!(question, Some(Question::Errors { .. }));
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
            begin(None, j.undo(), false);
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
    let enter = !text.is_empty() && ui.input(|i| i.key_pressed(Key::Enter));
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
    fn what_is_said_reads_back() {
        let odd = PathBuf::from("/tmp/100% a\tb\nc\u{fc} \\ x");
        for a in [
            Ask::Start { id: 7, kind: Kind::Move, share: true, dest: Some("/to".into()), sources: vec![odd.clone(), "/b".into()] },
            Ask::Start { id: 8, kind: Kind::Delete, share: false, dest: None, sources: vec!["/b".into()] },
            Ask::Undo { id: 7 },
            Ask::Show,
        ] {
            assert_eq!(Ask::read(&a.line()), Some(a.clone()));
            assert!(!a.line().contains('\n'));
        }
        for t in [
            Told::Going { id: 1, frac: Some(0.25), speed: 9, hands: vec![(0, 1, 2, Some(odd.clone())), (3, 0, 0, None)] },
            Told::Going { id: 1, frac: None, speed: 0, hands: vec![] },
            Told::Over { id: 1, items: vec![0, 5] },
            Told::Done { id: 1, can_undo: true, failed: 2, first: "a\tb: gone".into() },
        ] {
            assert_eq!(Told::read(&t.line()), Some(t));
        }
        assert_eq!(Ask::read("start\t1\tc\t0\t/to"), None, "nothing to copy");
        assert_eq!(Ask::read(""), None);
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
