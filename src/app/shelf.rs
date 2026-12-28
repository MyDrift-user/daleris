//! The shelf: a strip above the bottom bar that keeps files and folders from several places at hand, to copy or move
//! them together somewhere else later.
//!
//! It holds where they are, never copies of them. All windows share one, in a file in the state folder that's written
//! whole and renamed into place, by one at a time. A thread per window does that, sees what other windows changed, and
//! looks now and then whether the items are still there. What Daleris renames or moves is followed, by whoever did it:
//! the window for a rename, the process for file transfers for a move, which may outlive the window.

use std::sync::{Mutex, PoisonError, Weak};

use super::list::{drop_mark, why_no_drop, DropLook};
use super::*;
use crate::fileops::Kind as Job;

/// The strip, and an item on it.
const HEIGHT: f32 = 96.0;
const TILE: f32 = 104.0;
/// How often items are looked at: on this PC, and on a server.
const LOOK: Duration = Duration::from_secs(3);
const LOOK_FAR: Duration = Duration::from_secs(15);

// ---------------------------------------------------------------- what's kept

/// The shelf as the file has it.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Kept {
    /// whether a new window starts with the strip open
    open: bool,
    items: Vec<PathBuf>,
}

impl Kept {
    fn read(text: &str) -> Kept {
        let (open, items): (Vec<&str>, Vec<&str>) = text.lines().partition(|l| l.starts_with("open="));
        // anything else than a whole path isn't from here
        Kept { open: open.first() == Some(&"open=1"), items: items.into_iter().map(unesc).filter(|p| is_whole(p)).collect() }
    }

    fn text(&self) -> String {
        self.items.iter().fold(format!("open={}\n", self.open as u8), |s, p| s + &esc(p) + "\n")
    }

    /// Adds what isn't there yet.
    fn put(&mut self, paths: Vec<PathBuf>) {
        let mut there: HashSet<String> = self.items.iter().map(|p| folder_key(p)).collect();
        self.items.extend(paths.into_iter().filter(|p| there.insert(folder_key(p))));
    }

    fn take_off(&mut self, paths: &[PathBuf]) {
        let off: HashSet<String> = paths.iter().map(|p| folder_key(p)).collect();
        self.items.retain(|p| !off.contains(&folder_key(p)));
    }

    /// Follows renames, in the order they were done.
    fn renamed(&mut self, steps: &[(PathBuf, PathBuf)]) {
        for step in steps {
            let one = trail_of(std::slice::from_ref(step));
            for p in &mut self.items {
                if let Some(new) = now_at(p, &one) {
                    *p = new;
                }
            }
        }
    }

    /// Follows a move, or lets go of what was moved. What stayed behind, as it failed or was skipped, stays as it is:
    /// `gone` are the items that didn't.
    fn moved(&mut self, trail: &[(PathBuf, PathBuf)], gone: &HashSet<PathBuf>, leave: bool) {
        let trail = trail_of(trail);
        self.items.retain_mut(|p| match now_at(p, &trail) {
            Some(new) if gone.contains(p) => {
                *p = new;
                !leave
            }
            _ => true,
        });
    }

    /// Which of the items were moved by that. Looks at the disk, where a drive can take its time. A server isn't asked:
    /// what's in the trail from there or to there was moved as a whole, or it wouldn't be in it.
    fn gone_with(&self, trail: &[(PathBuf, PathBuf)]) -> HashSet<PathBuf> {
        let trail = trail_of(trail);
        let far = |p: &Path| fsx::is_remote(p);
        self.items.iter().filter(|p| now_at(p, &trail).is_some_and(|new| far(p) || far(&new) || (is_gone(p) && is_there(&new)))).cloned().collect()
    }
}

/// From where to where, by the form paths are compared in.
fn trail_of(steps: &[(PathBuf, PathBuf)]) -> HashMap<String, &Path> {
    steps.iter().map(|(from, to)| (folder_key(from), to.as_path())).collect()
}

/// Where `p` is after the steps in `trail`: moved itself, or with a folder it's in.
pub(super) fn now_at(p: &Path, trail: &HashMap<String, &Path>) -> Option<PathBuf> {
    p.ancestors().find_map(|a| {
        let to = trail.get(&folder_key(a))?;
        let rest = p.strip_prefix(a).ok().filter(|r| !r.as_os_str().is_empty());
        Some(rest.map_or_else(|| to.to_path_buf(), |r| to.join(r)))
    })
}

fn is_gone(p: &Path) -> bool {
    matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

fn is_there(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Whether it says by itself where it is.
fn is_whole(p: &Path) -> bool {
    p.is_absolute() || fsx::is_remote(p)
}

fn file() -> Option<PathBuf> {
    Some(log_dir()?.join("shelf.txt"))
}

fn load(file: &Path) -> std::io::Result<Kept> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(Kept::read(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
        Err(e) => Err(e),
    }
}

/// When the file was last written, to know whether to read it again.
type Stamp = Option<(std::time::SystemTime, u64)>;

fn stamp(file: &Path) -> Stamp {
    std::fs::metadata(file).and_then(|m| Ok((m.modified()?, m.len()))).ok()
}

/// Changes the shelf in its file, with what other windows did to it since `kept`, which is what it is afterwards.
fn change_in(file: &Path, kept: &mut Kept, f: impl FnOnce(&mut Kept)) -> Stamp {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // two windows at once: one after the other. Where files can't be locked it goes ahead all the same
    let lock = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(file.with_extension("lock"));
    let _held = lock.as_ref().map(std::fs::File::lock);
    let read = load(file);
    if let Ok(k) = &read {
        kept.clone_from(k);
    }
    f(kept);
    // one that can't be read isn't written over
    let done = read.and_then(|before| if before == *kept { Ok(()) } else { crate::download::write(file, kept.text()) });
    if let Err(e) = done {
        log::warn!("the shelf can't be saved: {e}");
    }
    stamp(file)
}

/// The same for whoever has no window with a shelf. Touches the disk.
fn change(f: impl FnOnce(&mut Kept)) {
    // nothing was ever put on it
    if let Some(file) = file().filter(|f| f.exists()) {
        change_in(&file, &mut Kept::default(), f);
    }
}

/// What's on it, without anybody having to wait.
fn now() -> Kept {
    file().and_then(|f| load(&f).ok()).unwrap_or_default()
}

pub(super) fn follow_renames(steps: &[(PathBuf, PathBuf)]) {
    change(|k| k.renamed(steps));
}

/// After a move, from where to where. `leave`: it was made from the shelf, and what was moved leaves it.
pub(super) fn follow_move(trail: &[(PathBuf, PathBuf)], leave: bool) {
    // looked at first: all windows wait while the shelf is changed
    let gone = if trail.is_empty() { HashSet::new() } else { now().gone_with(trail) };
    if !gone.is_empty() {
        change(|k| k.moved(trail, &gone, leave));
    }
}

/// After the system moved items from the shelf: those that are gone from where they were leave it.
pub(super) fn left(srcs: &[PathBuf]) {
    let from: Vec<(PathBuf, PathBuf)> = srcs.iter().map(|s| (s.clone(), PathBuf::new())).collect();
    let from = trail_of(&from);
    let gone: HashSet<PathBuf> = now().items.into_iter().filter(|p| now_at(p, &from).is_some() && is_gone(p)).collect();
    change(|k| k.items.retain(|p| !gone.contains(p)));
}

// ---------------------------------------------------------------- the thread beside the window

/// What a tile needs to know of its item.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    is_dir: bool,
    attrs: u32,
    mtime: u64,
}

/// What was last seen of the items; None for one that's gone, or can't be reached.
type Looks = Arc<Mutex<HashMap<PathBuf, Option<Look>>>>;

enum Word {
    Change(Box<dyn FnOnce(&mut Kept) + Send>),
    /// says so once everything before it is written
    Done(Sender<()>),
}

struct Follower {
    /// None for a test's window, which leaves the person's alone
    file: Option<PathBuf>,
    kept: Kept,
    looks: Looks,
    shown: Arc<AtomicBool>,
    tx: Sender<Msg>,
    ctx: egui::Context,
    /// by lane: when its items were last looked at, and whether that's still going on
    asked: HashMap<String, (Instant, Weak<()>)>,
}

impl Follower {
    fn run(mut self, rx: Receiver<Word>) {
        use std::sync::mpsc::RecvTimeoutError;
        let mut seen = self.file.as_deref().and_then(stamp);
        loop {
            let shown = self.shown.load(Ordering::Relaxed);
            if shown {
                self.look();
            }
            match rx.recv_timeout(Duration::from_millis(if shown { 400 } else { 1000 })) {
                Ok(Word::Change(f)) => {
                    match &self.file {
                        Some(file) => seen = change_in(file, &mut self.kept, f),
                        None => f(&mut self.kept),
                    }
                    self.tell();
                }
                Ok(Word::Done(tx)) => _ = tx.send(()),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(file) = &self.file {
                        let now = stamp(file);
                        if now != seen {
                            if let Ok(k) = load(file) {
                                (self.kept, seen) = (k, now);
                                self.tell();
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn tell(&mut self) {
        let there: HashSet<&PathBuf> = self.kept.items.iter().collect();
        self.looks.lock().unwrap_or_else(PoisonError::into_inner).retain(|p, _| there.contains(p));
        self.asked.clear();
        let items = self.kept.items.clone();
        let _ = self.tx.send(Msg::Then(Box::new(move |app| app.shelf.took(items))));
        self.ctx.request_repaint();
    }

    /// Looks at the items again where it's time to, one job for each drive or server, so a dead one holds up its own.
    fn look(&mut self) {
        let mut lanes: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in &self.kept.items {
            // the shelf connects to no server, and doesn't keep one from hanging up: it looks once, while there's a
            // connection anyway
            if fsx::is_remote(p) && (!crate::remote::is_awake(p) || matches!(self.looks.lock().unwrap_or_else(PoisonError::into_inner).get(p), Some(Some(_)))) {
                continue;
            }
            lanes.entry(bg::lane_of(p)).or_default().push(p.clone());
        }
        for (lane, paths) in lanes {
            let first = paths[0].clone();
            let every = if fsx::is_network_path(&first) { LOOK_FAR } else { LOOK };
            if self.asked.get(&lane).is_some_and(|(at, going)| at.elapsed() < every || going.strong_count() > 0) {
                continue;
            }
            let going = Arc::new(());
            self.asked.insert(lane, (Instant::now(), Arc::downgrade(&going)));
            let (looks, ctx) = (self.looks.clone(), self.ctx.clone());
            bg::submit(&first, "shelf-look", move || {
                let _going = going;
                shell::init_com();
                let mut news = false;
                for p in paths {
                    // a server that didn't answer hasn't said it's gone
                    if fsx::is_remote(&p) && crate::remote::stat(&p).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
                        continue;
                    }
                    let look = fsx::stat(&p).map(|e| Look { is_dir: e.is_dir, attrs: e.attrs, mtime: e.mtime });
                    news |= looks.lock().unwrap_or_else(PoisonError::into_inner).insert(p, look) != Some(look);
                }
                if news {
                    ctx.request_repaint();
                }
            });
        }
    }
}

// ---------------------------------------------------------------- the window's side

#[derive(Default)]
pub(super) struct Shelf {
    /// the strip is there, in this window
    open: bool,
    items: Vec<PathBuf>,
    sel: HashSet<PathBuf>,
    cursor: Option<usize>,
    anchor: usize,
    /// the arrow keys, Delete and the like are for the shelf, not for the list
    pub keys: bool,
    /// a key was pressed there since the mouse was, so it shows which item it's at
    ring: bool,
    /// Tab was pressed there: on to its buttons
    to_buttons: bool,
    /// the item to bring into sight
    scroll_to: Option<usize>,
    /// something was put on it here, and is at its end
    to_end: bool,
    /// files are dragged over it this frame, for the label beside the pointer
    pub over: bool,
    /// where it is, and its button in the ribbon bar
    area: Option<Rect>,
    pub button: Option<Rect>,
    looks: Looks,
    shown: Arc<AtomicBool>,
    to: Option<Sender<Word>>,
}

/// What can be asked of the shelf.
#[derive(Clone)]
pub(super) enum Do {
    Toggle,
    /// F7: to it, opening it if it's closed, and from it to closed
    Go,
    Put(Vec<PathBuf>),
    /// what's selected on it, or all of it, into the folder in front; true to move it
    Here(bool),
}

impl Shelf {
    /// `write`: false for a test's window, which starts with what's there and changes nothing.
    pub(super) fn begin(write: bool, tx: Sender<Msg>, ctx: egui::Context) -> Shelf {
        let file = file();
        let kept = file.as_deref().and_then(|f| load(f).ok()).unwrap_or_default();
        let (to, rx) = channel();
        let shelf = Shelf { open: kept.open, items: kept.items.clone(), shown: Arc::new(AtomicBool::new(kept.open)), to: Some(to), ..Shelf::default() };
        let f = Follower { file: file.filter(|_| write), kept, looks: shelf.looks.clone(), shown: shelf.shown.clone(), tx, ctx, asked: HashMap::new() };
        bg::spawn("shelf", move || f.run(rx));
        shelf
    }

    fn tell(&self, f: impl FnOnce(&mut Kept) + Send + 'static) {
        if let Some(to) = &self.to {
            let _ = to.send(Word::Change(Box::new(f)));
        }
    }

    /// Waits until everything is written, for the end of the program.
    pub(super) fn finish(&self) {
        let (tx, rx) = channel();
        if self.to.as_ref().is_some_and(|to| to.send(Word::Done(tx)).is_ok()) {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Whether files let go of at `p` are for the shelf.
    pub(super) fn is_at(&self, p: egui::Pos2) -> bool {
        self.area.iter().chain(&self.button).any(|r| r.contains(p))
    }

    /// The list as it is now.
    fn took(&mut self, items: Vec<PathBuf>) {
        let there: HashSet<&PathBuf> = items.iter().collect();
        self.sel.retain(|p| there.contains(p));
        self.cursor = self.cursor.filter(|_| !items.is_empty()).map(|c| c.min(items.len() - 1));
        if std::mem::take(&mut self.to_end) {
            self.scroll_to = items.len().checked_sub(1);
        }
        self.items = items;
    }

    fn set_open(&mut self, open: bool) {
        self.open = open;
        self.keys &= open;
        self.shown.store(open, Ordering::Relaxed);
        self.tell(move |k| k.open = open);
    }

    fn look(&self, p: &Path) -> Option<Option<Look>> {
        self.looks.lock().unwrap_or_else(PoisonError::into_inner).get(p).copied()
    }

    /// What's selected, or everything.
    fn chosen(&self) -> Vec<PathBuf> {
        self.items.iter().filter(|p| self.sel.is_empty() || self.sel.contains(*p)).cloned().collect()
    }

    /// The same without what's gone.
    fn usable(&self) -> Vec<PathBuf> {
        let looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
        self.chosen().into_iter().filter(|p| !matches!(looks.get(p), Some(None))).collect()
    }

    fn folders(&self, of: &[PathBuf]) -> Vec<PathBuf> {
        let looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
        of.iter().filter(|p| matches!(looks.get(*p), Some(Some(l)) if l.is_dir)).cloned().collect()
    }

    /// A click on the item at `i`, or the arrow keys going there.
    fn select(&mut self, i: usize, toggle: bool, range: bool) {
        let Some(p) = self.items.get(i).cloned() else { return };
        if range {
            let a = self.anchor.min(self.items.len() - 1);
            self.sel = self.items[a.min(i)..=a.max(i)].iter().cloned().collect();
        } else {
            if !toggle {
                self.sel.clear();
            }
            if !self.sel.remove(&p) {
                self.sel.insert(p);
            }
            self.anchor = i;
        }
        self.cursor = Some(i);
    }
}

impl App {
    pub(super) fn shelf_act(&mut self, t: &Tab, what: Do) {
        match what {
            Do::Toggle => self.shelf.set_open(!self.shelf.open),
            // Settings has the window to itself
            Do::Go if t.loc == Loc::Settings => {}
            Do::Go if self.shelf.keys => self.shelf.set_open(false),
            Do::Go => {
                if !self.shelf.open {
                    self.shelf.set_open(true);
                }
                (self.shelf.keys, self.shelf.ring) = (true, true);
                self.shelf.cursor = self.shelf.cursor.or((!self.shelf.items.is_empty()).then_some(0));
            }
            Do::Put(paths) => {
                let n = paths.len();
                // a copy from an archive or a phone is a job of its own, not one together with files from elsewhere
                let paths: Vec<PathBuf> = paths.into_iter().filter(|p| is_whole(p) && p.file_name().is_some() && !fsx::is_shell(p) && !crate::archive::is_inside(p)).collect();
                if paths.len() < n {
                    self.toast(tr("What's in an archive or on a phone can't go on the shelf. Copy it to a folder first"), true);
                }
                if paths.is_empty() {
                    return;
                }
                if !self.shelf.open {
                    self.shelf.set_open(true);
                }
                self.shelf.to_end = true;
                self.shelf.tell(move |k| k.put(paths));
            }
            Do::Here(moving) => {
                let Some(dest) = shelf_target(t) else { return };
                match drop_plan(&self.shelf.usable(), &dest, if moving { DropMode::Move } else { DropMode::Copy }) {
                    Ok((op, srcs)) => self.shelf_job(op, srcs, dest),
                    Err(why) => self.toast(why_no_drop(why, &ops::file_name(&dest)), true),
                }
            }
        }
    }

    /// Copies or moves things from the shelf, by the same process as everything else.
    pub(super) fn shelf_job(&mut self, op: Op, mut srcs: Vec<PathBuf>, dest: PathBuf) {
        if op == Op::Move {
            // on their way already, as after a double-click
            srcs.retain(|p| !self.transfers.jobs.iter().any(|j| matches!(j.kind, Job::Move | Job::Delete) && j.leaving(p).is_some()));
            // and what's there already has nowhere to go
            let there: Vec<PathBuf>;
            (there, srcs) = ops::without_inner(srcs).into_iter().partition(|p| p.parent().is_some_and(|d| fsx::same_path(d, &dest)));
            if !there.is_empty() {
                self.shelf.tell(move |k| k.take_off(&there));
            }
        }
        if !srcs.is_empty() {
            self.start_job_from(if op == Op::Move { Job::Move } else { Job::Copy }, srcs, Some(dest), true);
        }
    }

    /// Whether files are dragged over a place that puts them on the shelf. Letting go does.
    pub(super) fn shelf_zone(&mut self, ctx: &egui::Context, resp: &Response) -> bool {
        // what's dragged from the shelf is on it
        let over = resp.dnd_hover_payload::<DragFiles>().is_some_and(|d| !d.1);
        self.shelf.over |= over;
        if egui::DragAndDrop::has_payload_of_type::<DragFiles>(ctx) {
            if let Some(d) = resp.dnd_release_payload::<DragFiles>().filter(|d| !d.1) {
                self.acts.push(Act::Shelf(Do::Put(d.0.clone())));
            }
        }
        over
    }

    /// The keys while the shelf has them.
    pub(super) fn shelf_keys(&mut self, ctx: &egui::Context, t: &Tab) {
        let events = ctx.input(|i| i.events.clone());
        let last = self.shelf.items.len().checked_sub(1);
        for ev in events {
            let command = super::shortcuts::Combo::pressed(&ev).and_then(|c| self.keys.find(c)).map(|s| s.id);
            match command {
                Some("copy") => self.shelf_to_clipboard(false),
                Some("cut") => self.shelf_to_clipboard(true),
                Some("selectall") => self.shelf.sel = self.shelf.items.iter().cloned().collect(),
                Some("delete") if !self.shelf.sel.is_empty() => self.shelf_take_off(self.shelf.chosen()),
                Some("open") => {
                    if let Some(p) = self.shelf.cursor.and_then(|c| self.shelf.items.get(c)).cloned() {
                        self.shelf_open_item(t, p);
                    }
                }
                _ => {}
            }
            match ev {
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => {
                    self.shelf.ring = true;
                    let at = self.shelf.cursor;
                    let to = match key {
                        Key::ArrowRight if !m.alt => at.map_or(Some(0), |c| Some(c + 1)),
                        Key::ArrowLeft if !m.alt => at.map_or(Some(0), |c| Some(c.saturating_sub(1))),
                        Key::Home => Some(0),
                        Key::End => last,
                        _ => None,
                    };
                    if let (Some(to), Some(last)) = (to, last) {
                        self.shelf.select(to.min(last), false, m.shift);
                        self.shelf.scroll_to = Some(to.min(last));
                    }
                    match key {
                        // the key a Mac calls Delete
                        Key::Backspace if cfg!(target_os = "macos") && !m.any() && !self.shelf.sel.is_empty() => self.shelf_take_off(self.shelf.chosen()),
                        Key::Tab if !m.any() => self.shelf.to_buttons = true,
                        Key::Escape => self.shelf.keys = false,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn shelf_to_clipboard(&mut self, cut: bool) {
        let paths = if self.shelf.sel.is_empty() { Vec::new() } else { self.shelf.usable() };
        self.to_clipboard(&paths, cut);
    }

    fn shelf_take_off(&self, paths: Vec<PathBuf>) {
        self.shelf.tell(move |k| k.take_off(&paths));
    }

    fn shelf_open_item(&mut self, t: &Tab, p: PathBuf) {
        match self.shelf.look(&p) {
            Some(Some(l)) if l.is_dir => self.acts.push(if t.loc.is_page() { Act::NavigateNewTab(Loc::Dir(p)) } else { Act::Navigate(Loc::Dir(p)) }),
            Some(Some(_)) => self.acts.push(Act::Open(p)),
            None if fsx::is_remote(&p) => self.visit_server(p),
            _ => {}
        }
    }

    /// The strip, over the width of the files. `preview` is how much of the sheet beside it is there.
    pub(super) fn shelf_ui(&mut self, root: &mut Ui, t: &Tab, preview: f32) {
        let shown = self.shelf.open && t.loc != Loc::Settings;
        self.shelf.shown.store(shown, Ordering::Relaxed);
        if !shown {
            self.shelf.area = None;
            self.shelf.keys = false;
            return;
        }
        let ctx = &root.ctx().clone();
        let frame = if own() { shapes::side_sheet(egui::Margin::symmetric(8, 6)).outer_margin(egui::Margin { left: 4, right: (8.0 - 4.0 * preview).round() as i8, top: 8, bottom: 0 }) } else { egui::Frame::new().fill(STATUS()).inner_margin(egui::Margin::symmetric(8, 6)) };
        let strip = egui::Panel::bottom("shelf").exact_size(HEIGHT + by_look(0.0, 8.0)).show_separator_line(!own()).frame(frame).show(root, |ui| {
            let all = ui.max_rect();
            // before the tiles, which take the clicks on them
            let zone = ui.interact(all.expand2(vec2(8.0, 6.0)), ui.scope_id().with("zone"), Sense::click());
            if zone.clicked() {
                self.shelf.sel.clear();
            }
            let over = self.shelf_zone(ctx, &zone);
            let words = [tr("Copy here"), tr("Move here"), tr("Clear shelf")];
            let wide = words.iter().map(|w| text_w(ui, w, 13.0)).fold(0.0, f32::max).ceil() + 46.0;
            // with little room the items need it more than the words
            let compact = all.width() < wide + 3.5 * TILE;
            let (buttons, tiles) = (all.with_min_x(all.right() - if compact { 32.0 } else { wide }), all);
            let tiles = tiles.with_max_x(buttons.left() - 10.0);
            self.shelf_buttons(ui, t, buttons, words, compact);
            if self.shelf.items.is_empty() {
                let g = truncated(ui, tr("The shelf is empty"), FontId::proportional(13.0), DIM(), tiles.width());
                ui.painter().galley(tiles.center() - g.size() / 2.0, g, DIM());
                if !egui::DragAndDrop::has_any_payload(ctx) {
                    zone.on_hover_text(tr("Drag files and folders here from anywhere, then copy or move them together to another folder. They stay where they are until then."));
                }
            } else {
                self.shelf_tiles(ui, t, tiles);
            }
            if over {
                drop_mark(ui.painter(), all.expand2(vec2(4.0, 3.0)), R_PART(), DropLook::Fine);
            }
        });
        let area = strip.response.rect;
        self.shelf.area = Some(area);
        // a press says whose the keys are, unless it's in a menu over it
        let press = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(p) = press {
            self.shelf.ring = false;
            self.shelf.keys = area.contains(p) && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background);
        }
    }

    fn shelf_buttons(&mut self, ui: &mut Ui, t: &Tab, area: Rect, words: [&'static str; 3], compact: bool) {
        let some = !self.shelf.usable().is_empty();
        let can = some && shelf_target(t).is_some();
        let tips = [
            tr("Copies what's selected on the shelf, or all of it, into the folder in front"),
            tr("Moves what's selected on the shelf, or all of it, into the folder in front"),
            tr("Takes what's selected, or everything, off the shelf. The files stay where they are"),
        ];
        let on = [can, can, !self.shelf.items.is_empty()];
        let step = (area.height() - 26.0) / 2.0;
        let mut focus = std::mem::take(&mut self.shelf.to_buttons);
        let mut ours = false;
        for (i, glyph) in [I_COPY, I_FWD, I_CLOSE].into_iter().enumerate() {
            let r = Rect::from_min_size(area.min + vec2(0.0, step * i as f32), vec2(area.width(), 26.0));
            let resp = ui.interact(r, ui.scope_id().with(("shelf-button", i)), if on[i] { Sense::click() } else { Sense::hover() });
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on[i], words[i]));
            if on[i] && std::mem::take(&mut focus) {
                resp.request_focus();
            }
            ours |= resp.has_focus();
            let p = ui.painter();
            p.rect_filled(r, CornerRadius::same(by_look(5, 13)), if on[i] && resp.hovered() { by_look(HOVER(), DOWN()) } else { CONTROL() });
            let line = if resp.has_focus() { Stroke::new(2.0_f32, TEXT()) } else { if own() { Stroke::NONE } else { Stroke::new(1.0_f32, if on[i] { FAINT() } else { LINE() }) } };
            p.rect_stroke(r, CornerRadius::same(by_look(5, 13)), line, StrokeKind::Inside);
            let colour = if on[i] { TEXT() } else { OFF() };
            let x = if compact { r.center().x } else { r.left() + 17.0 };
            p.text(pos2(x, r.center().y), Align2::CENTER_CENTER, ic(glyph), icon_font(12.5), colour);
            if !compact {
                p.text(pos2(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, words[i], FontId::proportional(13.0), colour);
            }
            let tip = if compact { format!("{}\n{}", words[i], tips[i]) } else { tips[i].to_string() };
            if resp.on_hover_text(tip).clicked() {
                match i {
                    2 => self.shelf_take_off(self.shelf.chosen()),
                    _ => self.acts.push(Act::Shelf(Do::Here(i == 1))),
                }
            }
        }
        // typing somewhere else, such as in the search box
        if !ours && ui.memory(|m| m.focused().is_some()) {
            self.shelf.keys = false;
        }
    }

    fn shelf_tiles(&mut self, ui: &mut Ui, t: &Tab, area: Rect) {
        ui.scope_builder(egui::UiBuilder::new().max_rect(area).id_salt("shelf-tiles"), |ui| {
            // the wheel goes along it
            ui.style_mut().always_scroll_the_only_direction = true;
            let source = egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() };
            egui::ScrollArea::horizontal().auto_shrink([false, false]).scroll_source(source).id_salt("shelf").show_viewport(ui, |ui, view| {
                let n = self.shelf.items.len();
                let start = ui.max_rect().min;
                let rect = |i: usize| Rect::from_min_size(start + vec2(TILE * i as f32, 0.0), vec2(TILE, area.height()));
                ui.set_min_size(vec2(TILE * n as f32, area.height()));
                if let Some(i) = self.shelf.scroll_to.take().filter(|i| *i < n) {
                    ui.scroll_to_rect_animation(rect(i), None, egui::style::ScrollAnimation::none());
                }
                for i in (view.left() / TILE).max(0.0) as usize..((view.right() / TILE).ceil().max(0.0) as usize).min(n) {
                    self.shelf_tile(ui, t, i, rect(i));
                }
            });
        });
    }

    fn shelf_tile(&mut self, ui: &mut Ui, t: &Tab, i: usize, full: Rect) {
        let Some(p) = self.shelf.items.get(i).cloned() else { return };
        let r = full.shrink2(vec2(2.0, 0.0));
        let look = self.shelf.look(&p);
        let gone = look == Some(None);
        let name = ops::file_name(&p);
        let id = ui.scope_id().with(("shelf-tile", &p));
        let resp = ui.interact(r, id, Sense::click_and_drag());
        let selected = self.shelf.sel.contains(&p);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, !gone, selected, &name));
        let dragging = egui::DragAndDrop::has_any_payload(ui.ctx());
        let hover = !dragging && ui.rect_contains_pointer(r) && ui.ctx().dragged_id().is_none();
        if selected || hover {
            ui.painter().rect_filled(r, CornerRadius::same(R_PART()), if selected { SIDE_SEL() } else { SIDE_HOVER() });
        }
        if self.shelf.keys && self.shelf.ring && self.shelf.cursor == Some(i) {
            ui.painter().rect_stroke(r, CornerRadius::same(R_PART()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
        }

        // ---- what it shows
        let img = Rect::from_min_size(r.min + vec2(12.0, 6.0), vec2(r.width() - 24.0, 46.0));
        let l = look.flatten().unwrap_or(Look { is_dir: false, attrs: 0, mtime: 0 });
        let ext = ext_of(&name, l.is_dir);
        self.in_hand = selected || hover;
        if gone {
            // faint, as something hidden is
            self.draw_icon(ui, Rect::from_center_size(img.center(), vec2(36.0, 36.0)), &p, &ext, false, fsx::A_HIDDEN);
        } else if look.is_some() {
            self.draw_thumb(ui, img, &p, &ext, l.is_dir, l.attrs, l.mtime);
        } else if fsx::is_network_path(&p) {
            // the server hasn't said yet what it is. On this PC that's a moment
            self.draw_icon(ui, Rect::from_center_size(img.center(), vec2(36.0, 36.0)), &p, &ext, false, 0);
        }
        self.in_hand = false;
        if let Some(tr) = self.transit(t, &p) {
            tr.draw(ui, Rect::from_center_size(img.right_top() + vec2(-6.0, 12.0), vec2(16.0, 16.0)));
        }
        let colour = if gone { FAINT() } else { TEXT() };
        let g = both_ends(ui, &name, FontId::proportional(12.0), colour, r.width() - 10.0, 7);
        let at = pos2(r.center().x - g.size().x / 2.0, img.bottom() + 6.0);
        if gone {
            let y = at.y + g.size().y * 0.55;
            ui.painter().hline(at.x..=at.x + g.size().x, y, Stroke::new(1.0_f32, FAINT()));
        }
        ui.painter().galley(at, g, colour);

        // ---- what can be done with it
        let mods = ui.input(|i| i.modifiers);
        if resp.clicked() {
            self.shelf.select(i, mods.command, mods.shift);
        }
        if resp.double_clicked() {
            self.shelf_open_item(t, p.clone());
        }
        if (resp.drag_started() || resp.secondary_clicked()) && !selected {
            self.shelf.select(i, false, false);
        }
        if resp.drag_started() {
            let files = self.shelf.usable();
            if !files.is_empty() {
                let folders = self.shelf.folders(&files);
                resp.dnd_set_drag_payload(DragFiles(files, true, folders));
            }
        }
        glass::context_menu(&resp, |ui| {
            if !gone {
                if menu_item(ui, I_FOLDER, tr("Show in its folder"), "") {
                    self.acts.push(if t.loc.is_page() { Act::OpenAt(p.parent().unwrap_or(&p).to_path_buf(), Some(name.clone())) } else { Act::OpenLocation(p.clone()) });
                }
                if menu_item(ui, I_COPY, tr("Copy"), &self.keys.text("copy")) {
                    self.shelf_to_clipboard(false);
                }
                if menu_item(ui, I_CUT, tr("Cut"), &self.keys.text("cut")) {
                    self.shelf_to_clipboard(true);
                }
                ui.separator();
            }
            if menu_item(ui, I_CLOSE, tr("Take off the shelf"), &self.keys.text("delete")) {
                self.shelf_take_off(self.shelf.chosen());
            }
        });
        if hover {
            let x = Rect::from_center_size(r.right_top() + vec2(-12.0, 12.0), vec2(18.0, 18.0));
            let off = ui.interact(x, id.with("off"), Sense::click());
            off.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Take off the shelf")));
            ui.painter().rect_filled(x, CornerRadius::same(R_ROW()), if off.hovered() { HOVER() } else { CONTROL() });
            ui.painter().rect_stroke(x, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
            ui.painter().text(x.center(), Align2::CENTER_CENTER, ic(I_CLOSE), icon_font(9.0), TEXT());
            if off.on_hover_text(tr("Take off the shelf")).clicked() {
                self.shelf_take_off(vec![p.clone()]);
            }
        }
        let place = fsx::readable(&p);
        resp.on_hover_text(if gone { format!("{place}\n\n{}", tr("It isn't there any more, or its drive can't be reached")) } else { place });
    }
}

/// A name with as much of it as there's room for, cut in its middle: what tells "Invoice 11.pdf" from "Invoice 12.pdf" is
/// at the end.
pub(super) fn both_ends(ui: &Ui, name: &str, font: FontId, colour: Color32, room: f32, last: usize) -> Arc<egui::Galley> {
    let lay = |s: String| ui.painter().layout_no_wrap(s, font.clone(), colour);
    let whole = lay(name.to_string());
    let chars: Vec<char> = name.chars().collect();
    let end = chars.len().saturating_sub(last).max(chars.len() / 2);
    if whole.size().x <= room {
        return whole;
    }
    let cut = |n: usize| format!("{}…{}", chars[..n].iter().collect::<String>().trim_end(), chars[end..].iter().collect::<String>());
    (1..end).rev().map(|n| lay(cut(n))).find(|g| g.size().x <= room).unwrap_or_else(|| truncated(ui, name, font.clone(), colour, room))
}

/// The folder in front, if things can be put into it: the pane in use, when there are two.
fn shelf_target(t: &Tab) -> Option<PathBuf> {
    t.dir().filter(|_| !t.searching() && !archives::in_archive(t)).map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("daleris-shelf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn it_reads_back_and_two_windows_add_to_each_other() {
        let d = scratch("file");
        let f = d.join("shelf.txt");
        let odd = d.join("100% a|b \u{fc}.txt");
        let (mut one, mut two) = (Kept::default(), Kept::default());
        change_in(&f, &mut one, |k| k.put(vec![odd.clone(), odd.clone()]));
        let there = change_in(&f, &mut two, |k| {
            k.open = true;
            k.put(vec![d.join("b"), odd.clone()]);
        });
        assert_eq!(two, Kept { open: true, items: vec![odd.clone(), d.join("b")] });
        assert_eq!((load(&f).unwrap(), stamp(&f)), (two, there));
        change_in(&f, &mut one, |k| k.take_off(&[odd]));
        assert_eq!(load(&f).unwrap().items, [d.join("b")], "what the other window did stays");
        assert_eq!(Kept::read("rubbish\nopen=0\n../x\n"), Kept::default());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn many_windows_at_once_lose_nothing() {
        let d = scratch("many");
        let f = d.join("shelf.txt");
        std::thread::scope(|s| {
            for w in 0..8 {
                let (d, f) = (&d, &f);
                s.spawn(move || (0..20).for_each(|i| _ = change_in(f, &mut Kept::default(), |k| k.put(vec![d.join(format!("{w}-{i}"))]))));
            }
        });
        assert_eq!(load(&f).unwrap().items.len(), 160);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn renames_are_followed_also_a_swap_and_a_folder_above() {
        let p = |s: &str| std::env::temp_dir().join(s);
        let mut k = Kept { open: false, items: vec![p("a"), p("b"), p("dir/in/x"), p("dirt")] };
        k.renamed(&[(p("a"), p("tmp")), (p("b"), p("a")), (p("tmp"), p("b")), (p("dir"), p("new"))]);
        assert_eq!(k.items, [p("b"), p("a"), p("new/in/x"), p("dirt")]);
    }

    #[test]
    fn what_was_moved_is_followed_or_leaves_and_what_stayed_stays() {
        let d = scratch("move");
        for n in ["from/a", "from/b", "from/dir/in", "from/dir/kept"] {
            std::fs::create_dir_all(d.join(n).parent().unwrap()).unwrap();
            std::fs::write(d.join(n), n).unwrap();
        }
        std::fs::create_dir_all(d.join("to/dir")).unwrap();
        // the folder was merged into one that's there, and one file in it skipped
        std::fs::rename(d.join("from/a"), d.join("to/a (2)")).unwrap();
        std::fs::rename(d.join("from/dir/in"), d.join("to/dir/in")).unwrap();
        let trail = [(d.join("from/a"), d.join("to/a (2)")), (d.join("from/b"), d.join("to/b")), (d.join("from/dir"), d.join("to/dir"))];
        let k = Kept { open: true, items: ["from/a", "from/b", "from/dir/in", "from/dir/kept", "from/dir"].map(|n| d.join(n)).to_vec() };
        let mut followed = k.clone();
        let gone = k.gone_with(&trail);
        followed.moved(&trail, &gone, false);
        assert_eq!(followed.items, ["to/a (2)", "from/b", "to/dir/in", "from/dir/kept", "from/dir"].map(|n| d.join(n)));
        let mut left = k;
        left.moved(&trail, &gone, true);
        assert_eq!(left.items, ["from/b", "from/dir/kept", "from/dir"].map(|n| d.join(n)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn what_is_on_a_server_is_kept_and_nothing_is_asked_there() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let far = |n: &str| PathBuf::from(format!("sftp://me@{}/{n}", l.local_addr().unwrap()));
        let mut k = Kept::default();
        k.put(vec![far("a"), far("A"), far("a"), far("dir/x")]);
        assert_eq!(k.items, [far("a"), far("A"), far("dir/x")], "upper and lower case are two");
        assert_eq!(Kept::read(&k.text()), k);
        k.renamed(&[(far("dir"), far("new"))]);
        assert_eq!(k.items[2], far("new/x"));
        k.take_off(&[far("a")]);
        assert_eq!(k.items, [far("A"), far("new/x")]);
        let (tx, _rx) = channel();
        let mut f = Follower { file: None, kept: k, looks: Looks::default(), shown: Arc::default(), tx, ctx: egui::Context::default(), asked: HashMap::new() };
        f.look();
        assert!(f.asked.is_empty() && f.looks.lock().unwrap().is_empty());
        // nor for what the job knows that it moved
        let trail = [(far("A"), std::env::temp_dir().join("A")), (std::env::temp_dir().join("up"), far("up"))];
        let mut k = Kept { open: false, items: vec![far("A"), far("Ab"), std::env::temp_dir().join("up/in")] };
        let gone = k.gone_with(&trail);
        k.moved(&trail, &gone, false);
        assert_eq!(k.items, [std::env::temp_dir().join("A"), far("Ab"), far("up/in")]);
        assert!(l.accept().is_err(), "nobody connected");
    }

    #[test]
    fn a_selection_follows_clicks_and_the_list() {
        let items: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!("/{i}"))).collect();
        let mut s = Shelf { items: items.clone(), ..Shelf::default() };
        assert_eq!(s.chosen(), items, "all of it while nothing is selected");
        s.select(1, false, false);
        s.select(3, false, true);
        assert_eq!(s.chosen(), items[1..4]);
        s.select(2, true, false);
        assert_eq!(s.chosen(), [items[1].clone(), items[3].clone()]);
        s.looks.lock().unwrap().insert(items[1].clone(), None);
        assert_eq!(s.usable(), [items[3].clone()], "not what's gone");
        s.took(vec![items[1].clone()]);
        assert_eq!((s.chosen(), s.cursor), (vec![items[1].clone()], Some(0)));
    }
}
