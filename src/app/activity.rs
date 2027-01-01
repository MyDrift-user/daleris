//! The activity center: a button beside the search box whose ring says what runs, and the panel below it with that and
//! with what happened. Transfers, downloads, Git, duplicates and updates keep their own state; `App::doing` collects it
//! for every frame, and only what nobody else writes down, such as what failed in this window, is kept here.

use std::rc::Rc;

use egui::Key as Press;

use super::downloads_page::{self as loads, Do};
use super::history_page::{can_undo, filetime, glyph, sentence};
use super::ops::{file_name, Did};
use super::settings_page::small_btn;
use super::transfers::{Finished, How, Moving, Transfers, LINGERS, QUIET};
use super::*;
use crate::download::State;
use crate::fileops;
use crate::history::{self, Deed, Entry};

mod ring;

use ring::{colour, ring, track};

/// What something is known by from one frame to the next.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    /// a transfer of this window
    Own(u64),
    /// one of another's, by its process and its number there
    Board(u32, u64),
    Download(String),
    Git(u64),
    Duplicates,
    Update,
    Busy(u64),
}

/// In the order they have in the ring.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Files,
    Downloads,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stand {
    Goes,
    Paused,
    /// it needs an answer
    Asks,
}

/// Something that runs, or waits to.
#[derive(Clone, PartialEq, Debug)]
struct Doing {
    key: Key,
    kind: Kind,
    glyph: &'static str,
    title: String,
    /// how much, how fast and how long, or what it waits for
    detail: String,
    /// None while nobody knows how much there is
    frac: Option<f32>,
    stand: Stand,
    /// only in the panel: it waits for its turn, or was paused before this window came
    quiet: bool,
    pause: bool,
    stop: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    Done,
    Stopped,
    Failed,
}

type Way = Rc<dyn Fn(&mut App)>;

#[derive(Clone)]
enum What {
    Deed(Entry),
    Download(String, String),
    Other(Kind, &'static str, String),
}

/// Something that happened.
#[derive(Clone)]
struct Past {
    /// milliseconds since 1970
    at: u64,
    /// what it was while it ran, if this window saw it
    key: Option<Key>,
    end: End,
    what: What,
    /// the first item it was about, where `what` doesn't say
    first: Option<PathBuf>,
    /// what went wrong, or how far it was
    why: String,
    /// it was taken back since
    back: bool,
    /// where a click leads, and how it's tried again
    open: Option<Way>,
    again: Option<Way>,
}

/// What the button in the place of the time does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Offer {
    Undo,
    Show,
    Again,
}

impl Offer {
    fn label(self) -> &'static str {
        match self {
            Offer::Undo => tr("Undo"),
            Offer::Show => tr("Show"),
            Offer::Again => tr("Try again"),
        }
    }
}

/// What a click or key in the panel asks for.
enum Asked {
    Click(Key),
    Toggle(Key),
    Stop(Key),
    Open(Past),
    Offer(Past, Offer),
    Do(Do, String),
    ShowAt(PathBuf),
    Copy(String),
    Clear,
    History,
    Downloads,
}

/// Done, and nobody has looked yet.
struct Seen {
    /// it was over in no time, so this goes by itself soon
    short: bool,
    /// counts from when the window is in front
    since: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Activity {
    pub open: bool,
    /// the button, and the panel as it was drawn last
    button: Option<Rect>,
    panel: Option<Rect>,
    /// the pointer is in the panel, where nothing changes places meanwhile
    inside: bool,
    /// what had the keyboard before the panel took it
    focus: Option<egui::Id>,
    /// the row or word the keyboard is on, all of them as drawn last, and a key pressed for it
    at: Option<egui::Id>,
    rows: Vec<egui::Id>,
    pressed: Option<Press>,
    scroll: bool,
    /// everything there is, since when, and what of it ran while this window was there
    known: Vec<(Key, Instant)>,
    ran: HashSet<Key>,
    now: Vec<Doing>,
    /// the rows of what runs, with those that ended under the pointer
    running: Vec<(Doing, bool)>,
    past: Vec<Past>,
    /// what this window saw and nobody writes down
    saw: Vec<Past>,
    /// from before this nothing is shown
    cleared: u64,
    asked_cleared: bool,
    /// what was taken back from the history, and when
    undone: Vec<(u64, Deed, Vec<PathBuf>)>,
    failed: bool,
    done: Option<Seen>,
    /// what runs in a thread of this window that has no state of its own
    busy: Vec<(u64, &'static str, String)>,
    last_busy: u64,
    ring: ring::Drawing,
    /// said by a screen reader when it changes
    news: String,
}

/// So many are kept and shown, and for so long.
const MOST_SEEN: usize = 50;
const MOST_SHOWN: usize = 30;
const SHOWN_FOR: u64 = 7 * 86_400_000;
/// With more than these waiting, they're one line.
const MOST_WAITING: usize = 5;
/// "Done" goes back to grey after this.
const DONE_FOR: Duration = Duration::from_secs(60);

const WIDTH: f32 = 380.0;
const HIGHEST: f32 = 520.0;
const FOOT: f32 = 40.0;
/// Where the words in a row begin, and how far it all is from the edges.
const TEXT_X: f32 = 45.0;
const EDGE: f32 = 17.0;

/// "7.3 of 18.4 GB, 410 MB/s, 28 s left": the unit once if both have the same.
fn words(done: u64, total: u64, files: bool, speed: u64, left: Option<u64>) -> String {
    let n = |v: u64| fmt_count(v as usize);
    let mut v = vec![match (files, total) {
        (_, 0) if done == 0 || files => tr("Finding out how much there is").to_string(),
        (false, 0) => trf!("{size} so far", size = fmt_size(done)),
        (true, 1) => trf!("{done} of {total} file", done = n(done), total = n(total)),
        (true, _) => trf!("{done} of {total} files", done = n(done), total = n(total)),
        _ => {
            let (a, b) = (fmt_size(done), fmt_size(total));
            let same = a.rsplit_once(' ').zip(b.rsplit_once(' ')).filter(|(a, b)| a.1 == b.1);
            trf!("{done} of {total}", done = same.map_or(a.as_str(), |s| s.0.0), total = b)
        }
    }];
    if speed > 0 {
        v.push(format!("{}/s", fmt_size(speed)));
    }
    v.extend(left.map(left_words));
    v.join(", ")
}

fn left_words(secs: u64) -> String {
    match secs {
        0..=55 => trf!("{s} s left", s = secs.max(1)),
        56..=3569 => trf!("{m} min left", m = ((secs + 30) / 60).max(1)),
        s => trf!("{h} h {m} min left", h = s / 3600, m = s % 3600 / 60),
    }
}

/// How a job stands, in words.
fn how_words(how: &How, speed: u64) -> String {
    let much = |speed, left| words(how.done, how.total, how.files, speed, left);
    match &how.asks {
        _ if how.stopped => tr("Stopping").into(),
        Some(a) => a.clone(),
        None if how.paused => format!("{}, {}", tr("Paused"), much(0, None)),
        None => much(speed, how.left),
    }
}

fn deed_of(k: fileops::Kind) -> Deed {
    match k {
        fileops::Kind::Copy => Deed::Copy,
        fileops::Kind::Move => Deed::Move,
        fileops::Kind::Delete => Deed::Erase,
        fileops::Kind::Undo => Deed::Undo,
        fileops::Kind::Pack => Deed::Pack,
    }
}

fn transfer(key: Key, title: String, frac: Option<f32>, speed: u64, how: Option<&How>) -> Doing {
    let stand = match how {
        Some(h) if h.asks.is_some() && !h.stopped => Stand::Asks,
        Some(h) if h.paused && !h.stopped => Stand::Paused,
        _ => Stand::Goes,
    };
    let can = how.is_some_and(|h| !h.stopped);
    // from a program of before it said more
    let less = || if speed > 0 { format!("{}/s", fmt_size(speed)) } else { frac.map(|f| format!("{:.0} %", f * 100.0)).unwrap_or_default() };
    Doing {
        key,
        kind: Kind::Files,
        glyph: glyph(how.map_or(Deed::Copy, |h| deed_of(h.kind))),
        title,
        detail: how.map_or_else(less, |h| how_words(h, speed)),
        frac,
        stand,
        quiet: false,
        pause: can && stand != Stand::Asks,
        stop: can,
    }
}

/// A line of text cut in the middle where it's too long, so that a file's ending stays. With `name`, only that part of it
/// is cut: a "wasn't" must never go.
fn middle(ui: &Ui, text: &str, name: Option<&str>, width: f32) -> (Arc<egui::Galley>, bool) {
    let lay = |s: String| ui.painter().layout_no_wrap(s.replace('\n', " "), FontId::proportional(13.5), TEXT());
    let whole = lay(text.to_string());
    if whole.size().x <= width {
        return (whole, false);
    }
    let (before, part, after) = name.and_then(|n| text.find(n).map(|at| (&text[..at], n, &text[at + n.len()..]))).filter(|p| !p.1.is_empty()).unwrap_or(("", text, ""));
    let all: Vec<char> = part.chars().collect();
    let cut = |keep: usize| {
        let end = keep * 2 / 5;
        let short: String = all[..keep - end].iter().chain(&['…']).chain(&all[all.len() - end..]).collect();
        lay(format!("{before}{short}{after}"))
    };
    let (mut fits, mut not) = (1, all.len());
    while not - fits > 1 {
        let m = (fits + not) / 2;
        if cut(m).size().x <= width { fits = m } else { not = m }
    }
    (cut(fits), true)
}

/// The corner of what's inside the panel.
fn inner() -> CornerRadius {
    CornerRadius::same(if pal().explorer { 4 } else { 8 })
}

/// A word that's a button, ending at `right`, on a box of its own where it lies in a row.
fn word_button(ui: &Ui, id: egui::Id, right: egui::Pos2, label: &str, boxed: bool) -> Response {
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(if boxed { 12.0 } else { 13.5 }), TEXT());
    let r = Rect::from_min_max(pos2(right.x - g.size().x - 20.0, right.y - 12.0), pos2(right.x, right.y + 12.0));
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if boxed || resp.hovered() {
        // seen on the panel as well as on a row that's lit
        let fill = if boxed { mix(RAISED(), TEXT(), if resp.hovered() { 0.26 } else { 0.18 }) } else { HOVER() };
        ui.painter().rect_filled(r, inner(), fill);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
    resp
}

impl What {
    fn title(&self) -> String {
        match self {
            What::Deed(e) => sentence(e),
            What::Download(_, t) | What::Other(_, _, t) => t.clone(),
        }
    }

    fn sign(&self) -> (Kind, &'static str) {
        match self {
            What::Deed(e) => (Kind::Files, glyph(e.deed)),
            What::Download(..) => (Kind::Downloads, I_DOWNLOAD),
            What::Other(k, g, _) => (*k, g),
        }
    }
}

impl Past {
    fn new(end: End, what: What) -> Past {
        Past { at: history::now(), key: None, end, first: if let What::Deed(e) = &what { e.from.first().cloned() } else { None }, what, why: String::new(), back: false, open: None, again: None }
    }

    fn title(&self) -> String {
        if self.back { trf!("{what}, taken back", what = self.what.title()) } else { self.what.title() }
    }

    fn id(&self) -> egui::Id {
        egui::Id::unique(("activity-past", self.at, self.what.title()))
    }

    /// The same thing as an entry of the history: that one was written right before this window heard of it.
    fn is(&self, e: &Entry) -> bool {
        matches!(&self.what, What::Deed(d) if d.deed == e.deed && d.count == e.count && d.from.first() == e.from.first()) && self.at.abs_diff(e.at) < 10_000
    }
}

impl Activity {
    fn saw(&mut self, p: Past) {
        if p.end == End::Failed {
            self.failed = !self.open;
            self.news = format!("{}. {}", p.title(), p.why);
        }
        self.saw.push(p);
        if self.saw.len() > MOST_SEEN {
            self.saw.remove(0);
        }
    }

    /// Something is done that ran for so long.
    fn finished(&mut self, ran: Duration, title: String) {
        self.news = title;
        if !self.open {
            self.done = Some(Seen { short: ran < QUIET, since: None });
        }
    }

    /// Begins something that has no state of its own, and ends it.
    pub(super) fn begins(&mut self, glyph: &'static str, label: String) -> u64 {
        self.last_busy += 1;
        self.busy.push((self.last_busy, glyph, label));
        self.last_busy
    }

    pub(super) fn ends(&mut self, n: u64, well: bool) {
        let ran = self.since(&Key::Busy(n)).unwrap_or_default();
        for b in self.busy.extract_if(.., |b| b.0 == n).collect::<Vec<_>>() {
            if well {
                self.finished(ran, b.2);
            }
        }
    }

    fn since(&self, key: &Key) -> Option<Duration> {
        self.known.iter().find(|k| k.0 == *key).map(|k| k.1.elapsed())
    }

    /// Ctrl+Z, or the button here, took something back.
    pub(super) fn took_back(&mut self, d: &Did) {
        let what = match d {
            Did::Transfer(id) => {
                self.saw.iter_mut().chain(&mut self.past).filter(|p| p.key == Some(Key::Own(*id))).for_each(|p| p.back = true);
                return;
            }
            Did::Recycle(paths) => (history::now(), Deed::Recycle, paths.clone()),
            Did::Rename(_) | Did::Kept(..) => return,
        };
        self.undone.push(what);
    }

    /// The rows of what runs. Under the pointer they stay where they are, also those that ended.
    fn arrange(&mut self, stays: bool) {
        let mut now: Vec<Doing> = self.now.clone();
        if stays {
            for (d, over) in &mut self.running {
                match now.iter().position(|n| n.key == d.key) {
                    Some(i) => (*d, *over) = (now.remove(i), false),
                    None => *over = true,
                }
            }
            self.running.extend(now.into_iter().map(|d| (d, false)));
            return;
        }
        now.sort_by_key(|d| d.stand != Stand::Asks);
        self.running = now.into_iter().map(|d| (d, false)).collect();
    }
}

impl App {
    /// Everything that runs or waits, as those that do it say it.
    fn doing(&self) -> Vec<Doing> {
        #[cfg(debug_assertions)]
        if let Some(list) = made_up().filter(|_| self.shot.is_some()) {
            return list;
        }
        if let Some(parts) = self.intro.as_ref().and_then(|i| i.jobs(&self.ctx)) {
            return examples(parts);
        }
        let mut v: Vec<Doing> = self.transfers.jobs.iter().map(|j| transfer(Key::Own(j.id), j.title(), j.frac, j.speed.unwrap_or(0), j.how.as_ref())).collect();
        let board = self.board.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // a program of before 0.0.10 gives no numbers: then it's the place in its list
        v.extend(self.transfers.others(&board).enumerate().map(|(i, r)| {
            let n = r.more.as_ref().map_or(u64::MAX - i as u64, |m| m.0);
            transfer(Key::Board(r.pid, n), r.title.clone(), r.frac, r.speed, r.more.as_ref().map(|m| &m.1))
        }));
        drop(board);
        v.extend(self.downloads.all.iter().filter(|(w, _)| loads::listed(w)).filter_map(|(w, n)| {
            let s = loads::state(w, n);
            if matches!(s, State::Done | State::Failed) {
                return None;
            }
            let key = Key::Download(w.id.clone());
            let left = (n.size > 0 && n.speed > 0).then(|| n.size.saturating_sub(n.got) / n.speed).filter(|s| *s < 100 * 3600);
            Some(Doing {
                quiet: matches!(s, State::Queued | State::Sharing) || (s == State::Paused && !self.activity.ran.contains(&key)),
                key,
                kind: Kind::Downloads,
                glyph: I_DOWNLOAD,
                title: loads::title(w, n),
                detail: match s {
                    State::Running => words(n.got, n.size, false, n.speed, left),
                    State::Paused if n.got > 0 => format!("{}, {}", tr("Paused"), words(n.got, n.size, false, 0, None)),
                    _ => loads::detail(w, n),
                },
                frac: loads::part(n),
                stand: if matches!(s, State::Running | State::Checking) { Stand::Goes } else { Stand::Paused },
                pause: s != State::Checking && s != State::Sharing,
                stop: true,
            })
        }));
        let other = |key, glyph, title, detail, frac, stop| Doing { key, kind: Kind::Other, glyph, title, detail, frac, stand: Stand::Goes, quiet: false, pause: false, stop };
        v.extend(self.git.sync.under_way().map(|(id, label, told)| {
            let speed = told.filter(|t| t.1 > 0).map(|t| format!(", {}/s", fmt_size(t.1))).unwrap_or_default();
            let detail = told.map_or_else(|| tr("Under way").to_string(), |t| format!("{:.0} %{speed}", t.0 * 100.0));
            other(Key::Git(id), I_BRANCH, label.to_string(), detail, told.map(|t| t.0), true)
        }));
        if let Some((title, p)) = self.duplicates.under_way() {
            use crate::duplicates::Stage;
            let known = p.stage == Stage::Comparing && p.total > 0;
            let detail = if known { trf!("{done} of {total} compared", done = fmt_size(p.done), total = fmt_size(p.total)) } else { trn!(p.files, "{n} file seen", "{n} files seen") };
            v.push(other(Key::Duplicates, I_SAME, title, detail, known.then(|| (p.done as f64 / p.total as f64).min(1.0) as f32), true));
        }
        // one that comes by itself is nobody's business until it's there
        if let Some(crate::update::Status::Downloading(version)) = self.updater.as_ref().filter(|u| u.asked_for()).map(|u| u.status()) {
            v.push(other(Key::Update, I_REFRESH, trf!("Downloading version {version}…", version = version), tr("Under way").into(), None, false));
        }
        v.extend(self.activity.busy.iter().map(|(n, glyph, label)| Doing { kind: Kind::Files, ..other(Key::Busy(*n), glyph, label.clone(), tr("Under way").into(), None, false) }));
        v
    }

    // ------------------------------------------------------------------ what this window sees

    /// A transfer of this window is over.
    pub(super) fn transfer_over(&mut self, f: &Finished, to_open: bool) {
        use fileops::Kind as K;
        if f.kind == K::Undo {
            if f.failed > 0 {
                let (key, a) = (Key::Own(f.id), &mut self.activity);
                a.saw.iter_mut().chain(&mut a.past).filter(|p| p.key.as_ref() == Some(&key)).for_each(|p| p.back = false);
                let title = trn!(f.failed, "{n} item couldn't be undone", "{n} items couldn't be undone");
                a.saw(Past { why: f.first.clone(), ..Past::new(End::Failed, What::Other(Kind::Files, I_UNDO, title)) });
            }
            return;
        }
        let (deed, one) = (deed_of(f.kind), f.sources.len() == 1);
        let key = Some(Key::Own(f.id));
        let place = f.dest.clone().or_else(|| f.sources.first().and_then(|s| s.parent()).map(Path::to_path_buf));
        let place = if f.kind == K::Pack { place.and_then(|p| p.parent().map(Path::to_path_buf)) } else { place };
        let open = |p: Option<PathBuf>| p.map(|p| -> Way { Rc::new(move |app: &mut App| app.acts.push(Act::OpenAt(p.clone(), None))) });
        if f.failed > 0 {
            let name = f.sources.first().map(|s| file_name(s)).unwrap_or_default();
            // the error of a single item begins with its name, which the title has already
            let why = f.first.strip_prefix(&format!("{name}: ")).filter(|_| one);
            let title = match (f.kind, why) {
                (K::Copy, Some(_)) => trf!("{name} wasn't copied", name = name),
                (K::Move, Some(_)) => trf!("{name} wasn't moved", name = name),
                (K::Delete, Some(_)) => trf!("{name} wasn't deleted", name = name),
                (K::Pack, Some(_)) => trf!("{name} wasn't compressed", name = name),
                (K::Copy, None) | (K::Undo, _) => trn!(f.failed, "{n} item couldn't be copied", "{n} items couldn't be copied"),
                (K::Move, None) => trn!(f.failed, "{n} item couldn't be moved", "{n} items couldn't be moved"),
                (K::Delete, None) => trn!(f.failed, "{n} item couldn't be deleted", "{n} items couldn't be deleted"),
                (K::Pack, None) => trn!(f.failed, "{n} item isn't in the archive", "{n} items aren't in the archive"),
            };
            // only where nothing of it was done, or it would be done twice
            let (kind, sources, dest) = (f.kind, f.sources.clone(), f.dest.clone());
            let all = !f.can_undo && !to_open && matches!(kind, K::Copy | K::Move) && f.failed >= sources.len();
            let again: Option<Way> = all.then(|| -> Way { Rc::new(move |app: &mut App| _ = app.start_job(kind, sources.clone(), dest.clone())) });
            let from = f.sources.first().and_then(|s| s.parent()).map(Path::to_path_buf);
            let why = why.unwrap_or(&f.first).to_string();
            self.activity.saw(Past { key, why, first: f.sources.first().cloned(), open: open(from), again, ..Past::new(End::Failed, What::Other(Kind::Files, glyph(deed), title)) });
            return;
        }
        let entry = Entry { at: history::now(), deed, count: f.sources.len(), from: f.sources.clone(), to: f.dest.iter().cloned().collect(), by: String::new() };
        let stopped = f.how.as_ref().filter(|h| h.stopped);
        if let Some(h) = stopped {
            let much = if h.files { trn!(h.done as usize, "{n} file", "{n} files") } else { fmt_size(h.done) };
            let why = if h.done > 0 { trf!("Stopped, with {done} done", done = much) } else { tr("Stopped").into() };
            let title = transfers::title_of(f.kind, &f.sources, f.dest.as_deref());
            self.activity.saw(Past { key, why, first: f.sources.first().cloned(), open: open(place), ..Past::new(End::Stopped, What::Other(Kind::Files, glyph(deed), title)) });
        } else {
            // what's opened from a server leaves nothing behind
            if !to_open {
                self.activity.saw(Past { key, open: open(place), ..Past::new(End::Done, What::Deed(entry.clone())) });
            }
            self.activity.finished(f.started.elapsed(), sentence(&entry));
        }
    }

    /// The process that did them is gone.
    pub(super) fn transfers_lost(&mut self, jobs: &[Moving]) {
        for j in jobs {
            let why = tr("The file transfer ended unexpectedly. What was done already stays done.").to_string();
            self.activity.saw(Past { key: Some(Key::Own(j.id)), why, ..Past::new(End::Failed, What::Other(Kind::Files, glyph(deed_of(j.kind)), j.title())) });
        }
    }

    /// Something of Git's, or another thing that runs in this window, is over. `open`: where a click leads.
    pub(super) fn went(&mut self, git: Option<u64>, glyph: &'static str, title: String, open: Option<PathBuf>) {
        let key = git.map(Key::Git);
        let open = open.map(|p| -> Way { Rc::new(move |app: &mut App| app.acts.push(Act::NavigateNewTab(Loc::Dir(p.clone())))) });
        if let Some(k) = &key {
            self.activity.finished(self.activity.since(k).unwrap_or_default(), title.clone());
        }
        self.activity.saw(Past { key, open, ..Past::new(End::Done, What::Other(if git.is_some() { Kind::Other } else { Kind::Files }, glyph, title)) });
    }

    /// Something else failed. `open`: what shows more about it.
    pub(super) fn went_wrong(&mut self, glyph: &'static str, title: String, why: String, open: Option<Rc<dyn Fn(&mut App)>>) {
        self.activity.saw(Past { why, open, ..Past::new(End::Failed, What::Other(if glyph == I_BRANCH { Kind::Other } else { Kind::Files }, glyph, title)) });
    }

    /// Takes in what there is now, and what ended since the last frame without saying so.
    fn follow_activity(&mut self, ctx: &egui::Context) {
        let mut now = self.doing();
        let a = &mut self.activity;
        a.known.retain(|k| now.iter().any(|d| d.key == k.0));
        for d in &now {
            if !a.known.iter().any(|k| k.0 == d.key) {
                a.known.push((d.key.clone(), Instant::now()));
                if !d.quiet {
                    a.done = None;
                }
            }
            if d.stand != Stand::Paused && !d.quiet {
                a.ran.insert(d.key.clone());
            }
        }
        let before = std::mem::take(&mut a.now);
        for b in &before {
            if b.stand != Stand::Asks && now.iter().any(|d| d.key == b.key && d.stand == Stand::Asks) {
                a.news = format!("{}, {}", b.title, tr("needs an answer"));
            }
        }
        // what's over sooner than this only gives a tick
        let mut wait = None;
        now.retain(|d| {
            let left = QUIET.saturating_sub(a.known.iter().find(|k| k.0 == d.key).map_or(QUIET, |k| k.1.elapsed()));
            let shown = left.is_zero() || d.quiet || d.stand != Stand::Goes || matches!(d.key, Key::Board(..));
            if !shown {
                wait = Some(wait.map_or(left, |w: Duration| w.min(left)));
            }
            shown
        });
        if let Some(w) = wait {
            ctx.request_repaint_after(w);
        }
        // in the order they came in
        now.sort_by_key(|d| a.known.iter().position(|k| k.0 == d.key));
        for b in before.iter().filter(|b| !b.quiet && !now.iter().any(|d| d.key == b.key && !d.quiet)) {
            match &b.key {
                Key::Download(id) => match self.downloads.get(id).map(|(w, n)| (loads::state(w, n), loads::title(w, n), n.error.clone())) {
                    Some((State::Done | State::Sharing, title, _)) => self.activity.finished(QUIET, title),
                    Some((State::Failed, title, error)) => {
                        let a = &mut self.activity;
                        a.failed = !a.open;
                        a.news = format!("{}. {error}", trf!("{name} wasn't downloaded", name = title));
                    }
                    _ => {}
                },
                Key::Duplicates => {
                    if let Some(title) = self.duplicates.found() {
                        let open: Way = Rc::new(|app: &mut App| app.acts.push(Act::Duplicates(Vec::new())));
                        self.activity.finished(QUIET, title.clone());
                        self.activity.saw(Past { key: Some(Key::Duplicates), open: Some(open), ..Past::new(End::Done, What::Other(Kind::Other, I_SAME, title)) });
                    }
                }
                Key::Update => {
                    use crate::update::Status as S;
                    let done = match self.updater.as_ref().map(|u| u.status()) {
                        Some(S::InstallsOnClose(v)) => trf!("Version {version} installs when you close Daleris.", version = v),
                        Some(S::RestartToFinish(v)) => trf!("Version {version} is ready. Restart Daleris to use it.", version = v),
                        Some(S::Failed(e)) => {
                            self.went_wrong(I_REFRESH, tr("Update failed").into(), e, None);
                            continue;
                        }
                        _ => continue,
                    };
                    self.activity.finished(QUIET, done.clone());
                    self.activity.saw(Past::new(End::Done, What::Other(Kind::Other, I_REFRESH, done)));
                }
                _ => {}
            }
        }
        let a = &mut self.activity;
        a.now = now;
        // seen for long enough: grey again
        let front = ctx.input(|i| i.focused);
        if let Some(d) = &mut a.done {
            if front || d.short {
                let left = (if d.short { LINGERS } else { DONE_FOR }).saturating_sub(d.since.get_or_insert_with(Instant::now).elapsed());
                if left.is_zero() { a.done = None } else { ctx.request_repaint_after(left) }
            } else {
                d.since = None;
            }
        }
    }

    // ------------------------------------------------------------------ the button

    pub(super) fn activity_button(&mut self, ui: &mut Ui) {
        self.follow_activity(ui.ctx());
        let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
        let mut a = std::mem::take(&mut self.activity);
        #[cfg(debug_assertions)]
        if let Some(end) = std::env::var("DALERIS_TEST_ACTIVITY").ok().filter(|e| self.shot.is_some() && !a.open && ["failed", "done"].contains(&e.as_str())) {
            (a.failed, a.done) = (end == "failed", (end == "done").then_some(Seen { short: false, since: None }));
        }
        let (parts, sign) = ring(&a.now, a.failed, a.done.is_some());
        let explorer = pal().explorer;
        if !explorer && a.open {
            let round = (r.height() / 2.0) as u8;
            ui.painter().add(shapes::Join::of(ui.ctx(), r, true).neck(ui.ctx().pixels_per_point(), round, round));
        } else if !explorer {
            chrome::text_field(ui, r);
        }
        if (a.open && explorer) || (!a.open && resp.hovered()) {
            // the panel hangs on it
            let c = CornerRadius::same(by_look(5, 16));
            let c = if a.open { CornerRadius { sw: 0, se: 0, ..c } } else { c };
            let (fill, line) = glass::open_look().filter(|_| a.open).unwrap_or((HOVER(), Stroke::NONE));
            ui.painter().rect(r, c, fill, line, StrokeKind::Inside);
        }
        live::on(&resp, || a.ring.show(ui, r.center(), &parts, sign));
        focus_ring(ui, r, 6, &resp);

        let live: Vec<&Doing> = a.now.iter().filter(|d| !d.quiet).collect();
        let name = {
            let mut v = vec![tr("Activity").to_string()];
            let going = live.iter().filter(|d| d.stand != Stand::Paused).count();
            if going > 0 {
                v.push(trn!(going, "{n} running", "{n} running"));
            } else if !live.is_empty() {
                v.push(tr("Paused").into());
            }
            let known: Vec<f32> = live.iter().filter_map(|d| d.frac).collect();
            if !known.is_empty() {
                v.push(format!("{:.0} %", known.iter().sum::<f32>() / known.len() as f32 * 100.0));
            }
            v.extend(live.iter().any(|d| d.stand == Stand::Asks).then(|| tr("needs an answer").into()));
            v.extend(a.failed.then(|| tr("Failed").into()));
            v.join(", ")
        };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        // only the end, a failure and a question are said by themselves
        let said = ui.interact(Rect::from_min_size(r.min, egui::Vec2::ZERO), ui.scope_id().with("activity-news"), Sense::hover());
        said.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &a.news));
        ui.ctx().accesskit_node_builder(said.id, |n| n.set_live(egui::accesskit::Live::Polite));

        a.button = Some(r);
        intro::spot(ui.ctx(), "activity", r);
        let clicked = resp.clicked();
        if resp.hovered() && !a.open {
            let mut tip: Vec<String> = Vec::new();
            if a.failed {
                tip.extend(a.saw.iter().rfind(|p| p.end == End::Failed).map(|p| format!("{}\n{}", p.title(), p.why)).or_else(|| Some(a.news.clone())));
            }
            tip.extend(live.iter().take(8).map(|d| match (d.stand, d.frac) {
                (Stand::Goes, Some(f)) => format!("{}: {:.0} %, {}", d.title, f * 100.0, d.detail),
                (Stand::Asks, _) => format!("{}: {}, {}", d.title, tr("needs an answer"), d.detail),
                _ => format!("{}: {}", d.title, d.detail),
            }));
            if live.len() > 8 {
                tip.push(trn!(live.len() - 8, "and {n} more", "and {n} more"));
            }
            if tip.is_empty() {
                tip.push(if a.done.is_some() && !a.news.is_empty() { a.news.clone() } else { self.keys.tip(tr("Activity"), "activity") });
            }
            resp.on_hover_text(tip.join("\n"));
            // so that what happened is there when the panel opens
            self.activity = a;
            self.follow_history();
        } else {
            self.activity = a;
        }
        if clicked {
            self.toggle_activity();
        }
    }

    pub(super) fn toggle_activity(&mut self) {
        if self.activity.open {
            return self.close_activity();
        }
        if !self.settings.activity || self.picker.is_some() {
            return;
        }
        if !std::mem::replace(&mut self.activity.asked_cleared, true) {
            self.aside("activity-cleared", || cleared_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.trim().parse().ok()).unwrap_or(0), |app, at: u64| {
                app.activity.cleared = app.activity.cleared.max(at);
                app.activity.past.clear();
            });
        }
        let focus = self.ctx.memory(|m| m.focused());
        let a = &mut self.activity;
        (a.open, a.focus, a.at, a.failed, a.done, a.inside) = (true, focus, None, false, None, false);
        a.arrange(false);
        self.ctx.request_repaint();
    }

    fn close_activity(&mut self) {
        let a = &mut self.activity;
        (a.open, a.panel, a.pressed, a.inside) = (false, None, None, false);
        a.past.clear();
        let back = a.focus.take();
        self.ctx.memory_mut(|m| match (m.focused(), back) {
            (_, Some(b)) => m.request_focus(b),
            (Some(f), None) => m.surrender_focus(f),
            _ => {}
        });
        self.ctx.request_repaint();
    }

    /// The keys while the panel is open, which has all of them then.
    pub(super) fn activity_keys(&mut self, ctx: &egui::Context) -> bool {
        if !self.activity.open {
            return false;
        }
        if egui::Popup::is_any_open(ctx) {
            return true;
        }
        let toggle = |keys: &shortcuts::Keys, e: &egui::Event| shortcuts::Combo::pressed(e).and_then(|k| keys.find(k)).is_some_and(|s| s.id == "activity");
        let mut close = ctx.input(|i| i.events.iter().any(|e| toggle(&self.keys, e)));
        let a = &mut self.activity;
        ctx.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            close |= i.consume_key(none, Press::Escape);
            let last = a.rows.len().saturating_sub(1);
            let row = a.at.and_then(|at| a.rows.iter().position(|r| *r == at));
            let words = ["clear", "history", "downloads"].map(word_id);
            let mut to = None;
            if i.consume_key(none, Press::ArrowDown) {
                to = a.rows.get(row.map_or(0, |r| (r + 1).min(last))).copied();
            }
            if i.consume_key(none, Press::ArrowUp) {
                to = a.rows.get(row.map_or(last, |r| r.saturating_sub(1))).copied();
            }
            let back = i.consume_key(egui::Modifiers::SHIFT, Press::Tab);
            if back || i.consume_key(none, Press::Tab) {
                // the list is one stop, and the words around it one each
                let stops: Vec<egui::Id> = a.rows.first().copied().into_iter().chain(words.into_iter().filter(|w| !a.past.is_empty() || *w != words[0])).collect();
                let at = a.at.and_then(|at| stops.iter().position(|s| *s == at)).or(row.map(|_| 0));
                let n = stops.len();
                to = Some(stops[match (at, back) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(k), false) => (k + 1) % n,
                    (Some(k), true) => (k + n - 1) % n,
                }]);
            }
            if to.is_some() {
                (a.at, a.scroll) = (to, true);
            }
            a.pressed = [Press::Enter, Press::Space, Press::Delete].into_iter().find(|k| i.consume_key(none, *k));
            #[cfg(target_os = "macos")]
            if i.consume_key(none, Press::Backspace) {
                a.pressed = Some(Press::Delete);
            }
        });
        if close {
            self.close_activity();
        }
        true
    }

    // ------------------------------------------------------------------ what happened

    /// From the downloads, the history and what this window saw, newest first, each once.
    fn happened(&self) -> Vec<Past> {
        let a = &self.activity;
        let since = a.cleared.max(history::now().saturating_sub(SHOWN_FOR));
        let mut out: Vec<Past> = a.saw.iter().filter(|p| p.at > since).cloned().collect();
        for (w, n) in self.downloads.all.iter().filter(|(w, n)| loads::listed(w) && n.ended > since) {
            let name = loads::title(w, n);
            let first = Some(PathBuf::from(&name));
            let (end, title, why) = match loads::state(w, n) {
                State::Done if !w.private => (End::Done, name, String::new()),
                State::Failed => (End::Failed, trf!("{name} wasn't downloaded", name = name), n.error.clone()),
                _ => continue,
            };
            out.push(Past { at: n.ended, key: Some(Key::Download(w.id.clone())), first, why, ..Past::new(end, What::Download(w.id.clone(), title)) });
        }
        if self.settings.history {
            let kinds = [Deed::Copy, Deed::Move, Deed::Recycle, Deed::Erase, Deed::Pack, Deed::Undo, Deed::Restore];
            for e in self.history.entries.iter().take_while(|e| e.at > since).filter(|e| kinds.contains(&e.deed)) {
                // what's written down knows where each item went
                if let Some(p) = out.iter_mut().find(|p| p.end == End::Done && p.is(e)) {
                    p.what = What::Deed(e.clone());
                } else {
                    let back = a.undone.iter().any(|(at, deed, from)| e.at <= *at && e.deed == *deed && e.from == *from);
                    out.push(Past { at: e.at, back, ..Past::new(End::Done, What::Deed(e.clone())) });
                }
            }
        }
        // "taken back" is said by the row it's about
        let back: Vec<(u64, Option<PathBuf>)> = out.iter().filter(|p| p.back).map(|p| (p.at, p.first.clone())).collect();
        out.retain(|p| !matches!(&p.what, What::Deed(e) if matches!(e.deed, Deed::Undo | Deed::Restore)) || !back.iter().any(|(at, first)| p.at >= *at && p.first == *first));
        out.sort_by_key(|p| std::cmp::Reverse(p.at));
        out.truncate(MOST_SHOWN);
        out
    }

    fn offer(&self, p: &Past) -> Option<Offer> {
        if p.back {
            return None;
        }
        if let Some(Key::Own(id)) = &p.key {
            if self.did.iter().any(|d| matches!(d, Did::Transfer(i) if i == id)) {
                return Some(Offer::Undo);
            }
        }
        match &p.what {
            What::Download(..) => Some(if p.end == End::Failed { Offer::Again } else { Offer::Show }),
            _ if p.again.is_some() => Some(Offer::Again),
            What::Deed(e) if can_undo(e) => Some(Offer::Undo),
            What::Deed(e) if matches!(e.deed, Deed::Copy | Deed::Move | Deed::Pack | Deed::Restore) => e.result().map(|_| Offer::Show),
            _ => None,
        }
    }

    fn undo_past(&mut self, p: &Past) {
        if let Some(Key::Own(id)) = &p.key {
            if let Some(i) = self.did.iter().position(|d| matches!(d, Did::Transfer(i) if i == id)) {
                // so that Ctrl+Z goes on with the one before
                let did = self.did.remove(i);
                self.transfers.undo(*id);
                return self.activity.took_back(&did);
            }
        }
        let What::Deed(e) = &p.what else { return };
        self.did.retain(|d| !matches!(d, Did::Recycle(paths) if e.deed == Deed::Recycle && *paths == e.from));
        self.activity.undone.push((history::now(), e.deed, e.from.clone()));
        let id = p.id();
        self.activity.past.iter_mut().filter(|x| x.id() == id).for_each(|x| x.back = true);
        self.take_back(e.clone());
    }

    // ------------------------------------------------------------------ the panel

    pub(super) fn activity_panel(&mut self, ctx: &egui::Context) {
        if !self.activity.open {
            return;
        }
        let Some(button) = self.activity.button.filter(|_| self.settings.activity) else { return self.close_activity() };
        let (menu, dialog) = (egui::Popup::is_any_open(ctx), self.op_dialog_open());
        let away = |p: egui::Pos2| !button.contains(p) && self.activity.panel.is_some_and(|r| !r.contains(p));
        if !menu && !dialog && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(away)) {
            return self.close_activity();
        }
        self.follow_history();
        ctx.request_repaint_after(Duration::from_secs(2));
        let inside = !dialog && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| self.activity.panel.is_some_and(|r| r.contains(p)));
        let stays = inside && self.activity.inside;
        self.activity.inside = inside;
        self.activity.arrange(stays);
        if !stays || self.activity.past.is_empty() {
            // what ended under the pointer has its row above
            let above: Vec<Key> = self.activity.running.iter().filter(|r| r.1).map(|r| r.0.key.clone()).collect();
            self.activity.past = self.happened().into_iter().filter(|p| p.key.as_ref().is_none_or(|k| !above.contains(k))).collect();
        }

        let id = egui::Id::unique("activity");
        let style = ctx.global_style();
        let corner = CornerRadius { ne: 0, ..style.visuals.menu_corner_radius };
        let frame = egui::Frame::menu(&style).inner_margin(0);
        let hung = own().then(|| glass::Hung::new(ctx, id, button, R_MENU()));
        let under = if hung.is_none() { glass::under_area(ctx, id) } else { None };
        let frame = hung.as_ref().map_or_else(|| glass::thin(frame.corner_radius(corner)), |h| h.frame(frame, true));
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 16.0) - 2.0;
        let most = HIGHEST.min(screen.bottom() - button.bottom() - 12.0) - FOOT;
        let mut asked = Vec::new();
        let area = egui::Area::new(id).order(egui::Order::Foreground).pivot(Align2::RIGHT_TOP).fixed_pos(button.right_bottom() + vec2(0.0, by_look(0.0, shapes::HANG))).show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                egui::ScrollArea::vertical().id_salt("activity-rows").max_height(most).min_scrolled_height(most).show(ui, |ui| self.activity_rows(ui, &mut asked));
                self.activity_foot(ui, &mut asked);
            });
        });
        let rect = area.response.rect;
        if let Some(h) = hung {
            h.end(rect);
        }
        if let Some(u) = under {
            u.lay(rect, corner);
        }
        self.activity.panel = Some(rect);
        // the keyboard is in the panel for as long as it's open
        let all = area.response.ctx.memory(|m| m.focused());
        let holds = ctx.layer_painter(area.response.layer_id);
        let whole = egui::Id::unique("activity-all");
        let list = ui_of(ctx, holds.layer_id(), rect).interact(rect, whole, Sense::focusable_noninteractive());
        list.widget_info(|| egui::WidgetInfo::labeled(egui::Role::List, true, tr("Activity")));
        let wanted = self.activity.at.unwrap_or(whole);
        if !menu && !dialog {
            ctx.memory_mut(|m| {
                if all != Some(wanted) {
                    m.request_focus(wanted);
                }
                m.set_focus_lock_filter(wanted, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
        }
        self.activity.pressed = None;
        for what in asked {
            self.activity_asked(what);
        }
    }

    fn activity_rows(&mut self, ui: &mut Ui, asked: &mut Vec<Asked>) {
        let width = ui.available_width();
        let mut a = std::mem::take(&mut self.activity);
        let scroll = std::mem::take(&mut a.scroll);
        let (pressed, at) = (a.pressed, a.at);
        let mut rows = Vec::new();
        ui.add_space(7.0);
        let waiting = a.running.iter().filter(|(d, _)| d.quiet).count();
        for (d, over) in &a.running {
            if waiting > MOST_WAITING && d.quiet {
                continue;
            }
            let id = egui::Id::unique(("activity-row", &d.key));
            let (r, _) = ui.allocate_exact_size(vec2(width, 64.0), Sense::hover());
            let resp = ui.interact(r.shrink2(vec2(8.0, 0.0)), id, Sense::click());
            rows.push(id);
            let past = over.then(|| self.ended(&a, &d.key));
            self.doing_row(ui, r, &resp, d, past.as_ref(), pressed.filter(|_| at == Some(id)), asked);
            if scroll && at == Some(id) {
                ui.scroll_to_rect(r, None);
            }
        }
        if waiting > MOST_WAITING {
            let id = egui::Id::unique("activity-waiting");
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
            let resp = ui.interact(r.shrink2(vec2(8.0, 0.0)), id, Sense::click());
            let label = trn!(waiting, "{n} more waiting", "{n} more waiting");
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &label));
            lit(ui, &resp);
            ui.painter().text(pos2(r.left() + TEXT_X, r.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(13.5), TEXT());
            live::on(&resp, || letter(ui.painter(), pos2(r.right() - EDGE - 4.0, r.center().y), I_CHEV_R, 10.0, DIM()));
            rows.push(id);
            if resp.clicked() || (at == Some(id) && pressed == Some(Press::Enter)) {
                asked.push(Asked::Downloads);
            }
        }
        let day = |ms: u64| {
            let t = filetime_local(filetime(ms));
            (t.year, t.month, t.day)
        };
        let now = history::now();
        let mut last = None;
        for p in &a.past {
            let d = day(p.at);
            if last != Some(d) {
                if last.is_some() || !a.running.is_empty() {
                    ui.add_space(4.0);
                }
                let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
                let whole = fmt_filetime(filetime(p.at));
                let name = if d == day(now) { tr("Today") } else if d == day(now.saturating_sub(86_400_000)) { tr("Yesterday") } else { whole.split(' ').next().unwrap_or_default() };
                ui.painter().text(pos2(r.left() + EDGE, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(12.0), DIM());
                if last.is_none() {
                    let id = word_id("clear");
                    let b = word_button(ui, id, pos2(r.right() - EDGE + 10.0, r.center().y), tr("Clear list"), false);
                    focus_ring(ui, b.rect, inner().nw, &b);
                    let hit = b.clicked() || (at == Some(id) && matches!(pressed, Some(Press::Enter | Press::Space)));
                    b.on_hover_text(tr("Empties this list. History, Downloads and the files stay as they are."));
                    if hit {
                        asked.push(Asked::Clear);
                    }
                }
                last = Some(d);
            }
            let (r, _) = ui.allocate_exact_size(vec2(width, if p.why.is_empty() { 32.0 } else { 48.0 }), Sense::hover());
            let id = p.id();
            let resp = ui.interact(r.shrink2(vec2(8.0, 0.0)), id, Sense::click());
            rows.push(id);
            self.past_row(ui, r, &resp, p, pressed.filter(|_| at == Some(id)), asked);
            if scroll && at == Some(id) {
                ui.scroll_to_rect(r, None);
            }
        }
        if rows.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(width, 64.0), Sense::hover());
            ui.painter().text(r.center(), Align2::CENTER_CENTER, tr("Nothing yet"), FontId::proportional(12.0), DIM());
        }
        ui.add_space(4.0);
        // the row the keyboard was on went: the one in its place has it
        if let Some(k) = at.filter(|x| !rows.contains(x)).and_then(|x| a.rows.iter().position(|r| *r == x)) {
            a.at = rows.get(k.min(rows.len().saturating_sub(1))).copied();
        }
        a.rows = rows;
        self.activity = a;
    }

    /// How something came to its end that still has its row among what runs.
    fn ended(&self, a: &Activity, key: &Key) -> Past {
        if let Some(p) = a.saw.iter().rfind(|p| p.key.as_ref() == Some(key)) {
            return p.clone();
        }
        if let Key::Download(id) = key {
            if let Some((w, n)) = self.downloads.get(id) {
                let failed = loads::state(w, n) == State::Failed;
                return Past { key: Some(key.clone()), why: n.error.clone(), ..Past::new(if failed { End::Failed } else { End::Done }, What::Download(id.clone(), loads::title(w, n))) };
            }
        }
        // a transfer of another window doesn't say how it ended: it's done unless it was stopped, as far as was seen
        let done = match key {
            Key::Board(..) => a.running.iter().any(|(d, _)| d.key == *key && d.stop),
            Key::Busy(_) | Key::Update => true,
            _ => false,
        };
        Past { key: Some(key.clone()), ..Past::new(if done { End::Done } else { End::Stopped }, What::Other(Kind::Other, "", String::new())) }
    }

    /// Something that runs: what, how far, and a place each for pause and stop. `over`: it ended under the pointer.
    #[allow(clippy::too_many_arguments)]
    fn doing_row(&self, ui: &mut Ui, r: Rect, resp: &Response, d: &Doing, over: Option<&Past>, key: Option<Press>, asked: &mut Vec<Asked>) {
        lit(ui, resp);
        let offer = over.and_then(|p| self.offer(p));
        let detail = match over {
            Some(p) if p.why.is_empty() => if p.end == End::Stopped { tr("Stopped") } else { tr("Done") }.to_string(),
            Some(p) => p.why.clone(),
            None => d.detail.clone(),
        };
        let percent = d.frac.filter(|_| over.is_none()).map(|f| format!(", {:.0} %", f * 100.0)).unwrap_or_default();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, format!("{}, {detail}{percent}", d.title)));
        let col = colour(d.kind, d.stand);
        sign(ui.painter(), pos2(r.left() + 25.0, r.top() + 18.0), d.glyph, 14.0, col);
        let answer = d.stand == Stand::Asks && over.is_none();
        let wide = |label: &str| text_w(ui, label, 12.0) + 28.0;
        let taken = if answer { 42.0 + wide(tr("Answer")) } else { offer.map_or(0.0, |o| EDGE + wide(o.label())) };
        let right = r.right() - taken.max(75.0);
        let left = r.left() + TEXT_X;
        let title = if over.is_some_and(|p| p.back) { trf!("{what}, taken back", what = d.title) } else { d.title.clone() };
        let (t, cut) = middle(ui, &title, None, right - left);
        ui.painter().galley(pos2(left, r.top() + 18.0 - t.size().y / 2.0), t, TEXT());
        let tone = match over {
            Some(p) if p.end == End::Failed => WARN(),
            None if answer => CAUTION(),
            _ => DIM(),
        };
        let g = truncated(ui, &detail, FontId::proportional(12.0), tone, right - left);
        let cut = cut || g.elided;
        ui.painter().galley(pos2(left, r.top() + 36.0 - g.size().y / 2.0), g, tone);
        let bar = Rect::from_min_max(pos2(left, r.top() + 51.0), pos2(r.right() - EDGE, r.top() + 55.0));
        let round = CornerRadius::same(if pal().explorer { 0 } else { 2 });
        ui.painter().rect_filled(bar, round, track());
        let whole = over.is_some_and(|p| p.end == End::Done);
        let (from, to) = match d.frac {
            _ if whole => (0.0, 1.0),
            Some(f) => (0.0, f.clamp(0.0, 1.0)),
            None if over.is_some() || d.stand != Stand::Goes => (0.0, 0.0),
            None if !ring::moves(ui.ctx()) => (0.0, 0.75),
            None => {
                ui.ctx().request_repaint_after(Duration::from_millis(33));
                let at = 0.35 - 0.35 * (ui.input(|i| i.time) * 1.43).cos() as f32;
                (at, at + 0.3)
            }
        };
        if to > from {
            ui.painter().rect_filled(Rect::from_x_y_ranges(bar.left() + bar.width() * from..=bar.left() + bar.width() * to, bar.y_range()), round, if over.is_some() && !whole { DIM() } else { col });
        }

        let y = r.top() + 27.0;
        // filled, so that they're seen at a glance and nobody takes one for a cross that closes something
        let small = |ui: &mut Ui, x: f32, glyph, tip: &str| {
            let c = pos2(r.right() - x, y);
            let at = Rect::from_center_size(c, vec2(26.0, 26.0));
            let clicked = small_btn(&mut ui.new_child(egui::UiBuilder::new().id_salt(("activity-button", &d.key, x as u8)).max_rect(at)), " ", tip);
            let (p, col) = (ui.painter(), TEXT());
            match glyph {
                I_PAUSE => [-2.5, 2.5].into_iter().for_each(|dx| _ = p.rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(2.0, 8.0)), CornerRadius::ZERO, col)),
                I_PLAY => _ = p.add(egui::Shape::convex_polygon(vec![c + vec2(-3.0, -4.5), c + vec2(4.5, 0.0), c + vec2(-3.0, 4.5)], col, Stroke::NONE)),
                _ => _ = p.rect_filled(Rect::from_center_size(c, vec2(8.0, 8.0)), CornerRadius::same(1), col),
            }
            clicked
        };
        let mut toggle = key == Some(Press::Space);
        let mut stop = key == Some(Press::Delete);
        let mut click = resp.clicked() || key == Some(Press::Enter);
        if let (Some(p), Some(o)) = (over, offer) {
            let b = word_button(ui, resp.id.with("offer"), pos2(r.right() - EDGE, y), o.label(), true);
            if b.clicked() {
                asked.push(Asked::Offer(p.clone(), o));
            }
        } else if over.is_none() {
            if d.pause {
                let (glyph, tip) = if d.stand == Stand::Paused { (I_PLAY, tr("Continue")) } else { (I_PAUSE, tr("Pause")) };
                toggle |= small(ui, 55.0, glyph, tip);
            }
            if answer {
                click |= word_button(ui, resp.id.with("answer"), pos2(r.right() - 42.0, y), tr("Answer"), true).clicked();
            }
            if d.stop {
                stop |= small(ui, 23.0, I_STOP,tr("Stop"));
            }
        }
        if over.is_none() {
            if toggle && d.pause {
                asked.push(Asked::Toggle(d.key.clone()));
            }
            if stop && d.stop {
                asked.push(Asked::Stop(d.key.clone()));
            }
            if click {
                asked.push(Asked::Click(d.key.clone()));
            }
        }
        let resp = if cut { resp.clone().on_hover_text(format!("{}\n{detail}", d.title)) } else { resp.clone() };
        if let Key::Download(id) = &d.key {
            glass::context_menu(&resp, |ui| {
                if menu_item(ui, I_FOLDER, tr("Show in its folder"), "") {
                    asked.push(Asked::Do(Do::ShowInFolder, id.clone()));
                }
                if menu_item(ui, I_COPY, tr("Copy the download address"), "") {
                    asked.push(Asked::Do(Do::CopyAddress, id.clone()));
                }
            });
        }
    }

    fn past_row(&self, ui: &mut Ui, r: Rect, resp: &Response, p: &Past, key: Option<Press>, asked: &mut Vec<Asked>) {
        lit(ui, resp);
        let (kind, glyph) = p.what.sign();
        let title = p.title();
        let time = fmt_filetime(filetime(p.at)).split(' ').nth(1).unwrap_or_default().to_string();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, [&title, &p.why, &time].into_iter().filter(|s| !s.is_empty()).map(String::as_str).collect::<Vec<_>>().join(", ")));
        let y = r.center().y;
        sign(ui.painter(), pos2(r.left() + 25.0, y), glyph, 14.0, colour(kind, Stand::Goes));
        let offer = self.offer(p);
        // the button takes the place of the time and is wider: there's always room for it, so the title stays as it is
        let room = offer.map_or(36.0, |o| text_w(ui, o.label(), 12.0) + 20.0).max(36.0);
        let (left, right) = (r.left() + TEXT_X, r.right() - EDGE - room - 8.0);
        let tall = !p.why.is_empty();
        let (t, cut) = middle(ui, &title, p.first.as_deref().map(file_name).filter(|_| p.end == End::Failed).as_deref(), right - left);
        ui.painter().galley(pos2(left, if tall { r.top() + 16.0 } else { y } - t.size().y / 2.0), t, TEXT());
        let mut whole = cut;
        if tall {
            let col = if p.end == End::Failed { WARN() } else { DIM() };
            let g = truncated(ui, &p.why, FontId::proportional(12.0), col, right - left);
            whole |= g.elided;
            ui.painter().galley(pos2(left, r.top() + 34.0 - g.size().y / 2.0), g, col);
        }
        match offer.filter(|_| resp.contains_pointer() || resp.has_focus()) {
            Some(o) => {
                if word_button(ui, resp.id.with("offer"), pos2(r.right() - EDGE + 4.0, y), o.label(), true).clicked() || key == Some(Press::Space) {
                    asked.push(Asked::Offer(p.clone(), o));
                }
            }
            None => _ = ui.painter().text(pos2(r.right() - EDGE, y), Align2::RIGHT_CENTER, &time, FontId::proportional(12.0), DIM()),
        }
        if resp.clicked() || key == Some(Press::Enter) {
            asked.push(Asked::Open(p.clone()));
        }
        if let (What::Download(id, _), Some(Press::Delete)) = (&p.what, key) {
            asked.push(Asked::Do(Do::Remove, id.clone()));
        }
        let place = match &p.what {
            What::Deed(e) => e.result(),
            What::Download(id, _) => self.downloads.get(id).filter(|_| p.end == End::Done).map(|d| d.1.file.clone()),
            What::Other(..) => None,
        };
        let mut tip = Vec::new();
        if whole {
            tip.push(title.clone());
            tip.extend(tall.then(|| p.why.clone()));
        }
        tip.extend(place.as_ref().map(|p| p.display().to_string()));
        let resp = if tip.is_empty() { resp.clone() } else { resp.clone().on_hover_text(tip.join("\n")) };
        glass::context_menu(&resp, |ui| {
            if let Some(at) = &place {
                if menu_item(ui, I_FOLDER, tr("Show in its folder"), "") {
                    asked.push(Asked::ShowAt(at.clone()));
                }
                if menu_item(ui, I_PATH, tr("Copy as path"), "") {
                    asked.push(Asked::Copy(at.display().to_string()));
                }
            }
            if let Some(o @ (Offer::Undo | Offer::Again)) = offer {
                if menu_item(ui, if o == Offer::Undo { I_UNDO } else { I_REFRESH }, o.label(), "") {
                    asked.push(Asked::Offer(p.clone(), o));
                }
            }
            if p.end == End::Failed && menu_item(ui, I_COPY, tr("Copy the error"), "") {
                asked.push(Asked::Copy(format!("{title}\n{}", p.why)));
            }
            if let What::Download(id, _) = &p.what {
                if menu_item(ui, I_COPY, tr("Copy the download address"), "") {
                    asked.push(Asked::Do(Do::CopyAddress, id.clone()));
                }
                if menu_item(ui, I_CLOSE, tr("Remove from the list"), "") {
                    asked.push(Asked::Do(Do::Remove, id.clone()));
                }
            }
        });
    }

    /// Always in sight, whatever is scrolled above.
    fn activity_foot(&mut self, ui: &mut Ui, asked: &mut Vec<Asked>) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOT), Sense::hover());
        let (at, pressed) = (self.activity.at, self.activity.pressed);
        let y = r.center().y - 2.0;
        let width = text_w(ui, tr("History"), 13.5) + 20.0;
        let word = |name: &str, x: f32, label: &str, tip: String| {
            let id = word_id(name);
            let b = word_button(ui, id, pos2(x, y), label, false);
            focus_ring(ui, b.rect, inner().nw, &b);
            b.on_hover_text(tip).clicked() || (at == Some(id) && matches!(pressed, Some(Press::Enter | Press::Space)))
        };
        if word("history", r.left() + EDGE - 10.0 + width, tr("History"), tr("What's done to files in Daleris, day by day").into()) {
            asked.push(Asked::History);
        }
        if word("downloads", r.right() - EDGE + 10.0, tr("Downloads"), self.keys.tip(tr("Downloads"), "downloads")) {
            asked.push(Asked::Downloads);
        }
    }

    fn activity_asked(&mut self, what: Asked) {
        match what {
            Asked::Toggle(key) => match &key {
                Key::Own(_) | Key::Board(..) => {
                    let on = self.activity.now.iter().any(|d| d.key == key && d.stand == Stand::Goes);
                    match key {
                        Key::Own(id) => self.transfers.pause(id, on),
                        Key::Board(pid, n) => Transfers::pause_there(pid, n, on),
                        _ => {}
                    }
                }
                Key::Download(id) => self.download_do(Do::Toggle, id),
                _ => {}
            },
            Asked::Stop(key) => match key {
                Key::Own(id) => self.transfers.stop(id),
                Key::Board(pid, n) => Transfers::stop_there(pid, n),
                Key::Download(id) => self.download_do(Do::Remove, &id),
                Key::Git(id) => self.git.sync.stop(id),
                Key::Duplicates => self.duplicates.stop(),
                Key::Update | Key::Busy(_) => {}
            },
            Asked::Click(key) => match key {
                Key::Own(_) => {
                    self.close_activity();
                    self.transfers.show();
                }
                Key::Board(pid, _) => {
                    self.close_activity();
                    self.transfers.show_all(std::iter::once(pid));
                }
                Key::Download(id) => {
                    self.close_activity();
                    self.show_download(id);
                }
                Key::Duplicates => {
                    self.close_activity();
                    self.acts.push(Act::Duplicates(Vec::new()));
                }
                Key::Git(_) | Key::Update | Key::Busy(_) => {}
            },
            Asked::Offer(p, Offer::Undo) => self.undo_past(&p),
            Asked::Offer(p, o) => match &p.what {
                What::Download(id, _) if o == Offer::Again => self.download_do(Do::Toggle, id),
                What::Download(id, _) => {
                    self.close_activity();
                    self.download_do(Do::ShowInFolder, id);
                }
                What::Deed(e) if o == Offer::Show => {
                    if let Some(at) = e.result() {
                        self.activity_asked(Asked::ShowAt(at));
                    }
                }
                _ => {
                    // it runs again, so that it failed is over
                    self.activity.saw.retain(|x| x.id() != p.id());
                    self.activity.past.retain(|x| x.id() != p.id());
                    if let Some(again) = p.again {
                        again(self);
                    }
                }
            },
            Asked::Open(p) => match &p.what {
                What::Download(id, _) if p.end == End::Done => {
                    self.close_activity();
                    self.download_do(Do::Open, id);
                }
                What::Download(id, _) => {
                    self.close_activity();
                    self.show_download(id.clone());
                }
                What::Deed(e) if e.result().is_some() || e.folder().is_some() => match e.result() {
                    Some(at) => self.activity_asked(Asked::ShowAt(at)),
                    None => {
                        self.close_activity();
                        self.acts.extend(e.folder().map(|f| Act::OpenAt(f, None)));
                    }
                },
                _ => {
                    if let Some(open) = p.open {
                        self.close_activity();
                        open(self);
                    }
                }
            },
            Asked::Do(what, id) => {
                if matches!(what, Do::ShowInFolder) {
                    self.close_activity();
                }
                self.download_do(what, &id);
            }
            Asked::ShowAt(at) => {
                self.close_activity();
                if let Some(dir) = at.parent() {
                    self.acts.push(Act::OpenAt(dir.to_path_buf(), Some(file_name(&at))));
                }
            }
            Asked::Copy(text) => _ = shell::clipboard_set_text(&text),
            Asked::Clear => {
                let at = history::now();
                (self.activity.cleared, self.activity.at) = (at, None);
                self.activity.past.clear();
                self.activity.saw.clear();
                if self.writes_settings() {
                    bg::spawn("activity-cleared", move || {
                        if let Some(Err(e)) = cleared_file().map(|f| history::rewrite(&f, &at.to_string())) {
                            log::warn!("that the activity was cleared isn't kept: {e}");
                        }
                    });
                }
            }
            Asked::History => {
                self.close_activity();
                self.acts.push(Act::OpenSettings(Some(settings_page::Page::History)));
            }
            Asked::Downloads => {
                self.close_activity();
                self.acts.push(Act::Downloads);
            }
        }
    }

    fn show_download(&mut self, id: String) {
        self.downloads.choose_row(id);
        self.acts.push(Act::Downloads);
    }
}

fn cleared_file() -> Option<PathBuf> {
    Some(log_dir()?.join("activity-cleared"))
}

fn word_id(name: &str) -> egui::Id {
    egui::Id::unique(("activity-word", name))
}

fn ui_of(ctx: &egui::Context, layer: egui::LayerId, r: Rect) -> Ui {
    Ui::new(ctx.clone(), egui::Id::unique("activity-keys"), egui::UiBuilder::new().layer_id(layer).max_rect(r))
}

/// A row that's pointed at, or has the keyboard.
fn lit(ui: &Ui, resp: &Response) {
    if resp.contains_pointer() || resp.has_focus() {
        ui.painter().rect_filled(resp.rect, inner(), glass::hover());
    }
    focus_ring(ui, resp.rect, inner().nw, resp);
}

/// Jobs that are only there to show what they look like, for the introduction.
fn examples(parts: [f32; 2]) -> Vec<Doing> {
    let of = |n: usize, kind, glyph, title: &str, total: u64| {
        let done = (total as f32 * parts[n]) as u64;
        let speed = 64 << 20;
        Doing { key: Key::Busy(u64::MAX - n as u64), kind, glyph, title: title.into(), detail: words(done, total, false, speed, Some((total - done) / speed)), frac: Some(parts[n]), stand: Stand::Goes, quiet: false, pause: true, stop: true }
    };
    vec![of(0, Kind::Files, I_COPY, tr("Copying holiday photos"), 2_400_000_000), of(1, Kind::Downloads, I_DOWNLOAD, "setup.zip", 5_100_000_000)]
}

/// Test hook for pictures of the ring and the panel: DALERIS_TEST_ACTIVITY="files:40;downloads:?;other:p10;files:a70", each
/// its kind and percent, with p for paused, a for one that asks, q for one that waits and ? for an unknown size; or
/// "failed" or "done" alone.
#[cfg(debug_assertions)]
fn made_up() -> Option<Vec<Doing>> {
    let spec = std::env::var("DALERIS_TEST_ACTIVITY").ok()?;
    let one = |(i, s): (usize, &str)| {
        let (kind, how) = s.split_once(':')?;
        let (kind, glyph, title) = match kind {
            "files" => (Kind::Files, I_COPY, "Copying \"Videos 2025\" to Backup"), // i18n-ignore: only in test pictures
            "downloads" => (Kind::Downloads, I_DOWNLOAD, "LibreOffice_26.8.2_Linux_x86-64_deb.tar.gz"),
            _ => (Kind::Other, I_BRANCH, "Cloning daleris"), // i18n-ignore: only in test pictures
        };
        let stand = if how.starts_with('p') || how.starts_with('q') { Stand::Paused } else if how.starts_with('a') { Stand::Asks } else { Stand::Goes };
        let frac = how.trim_start_matches(['p', 'a', 'q']).parse::<f32>().ok().map(|f| f / 100.0);
        let taken = "Budget 2027.xlsx"; // i18n-ignore: a file's name
        let total = 18_400_000_000 / (i as u64 + 1);
        let h = How { kind: fileops::Kind::Copy, paused: stand == Stand::Paused, stopped: false, done: (total as f32 * frac.unwrap_or(0.0)) as u64, total: if frac.is_some() { total } else { 0 }, files: false, left: Some(28 * (i as u64 + 1)), asks: (stand == Stand::Asks).then(|| trf!("{name} is there already", name = taken)) };
        Some(Doing { key: Key::Busy(1000 + i as u64), kind, glyph, title: title.into(), detail: how_words(&h, 410 << 20), frac, stand, quiet: how.starts_with('q'), pause: kind != Kind::Other && stand != Stand::Asks, stop: true })
    };
    Some(spec.split(';').enumerate().filter_map(one).collect())
}

// at the end: what reads the source for texts to translate stops here
#[cfg(test)]
mod tests;
