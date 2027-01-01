//! Git where the files are: marks on them, the branch in the ribbon bar, the last commit of each in columns, and links to
//! the web. What git has to say is asked for beside the window, see `crate::git`: one run at a time for a repository, only
//! for the folders on screen, and the longer one takes the longer it is until the next.

use super::*;
use crate::git::{self, Doing, Fail, Known, Last, Look, Status, Web, Why};

/// A run that took this long is made without untracked and ignored files from then on.
const SLOW: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) struct GitView {
    /// whether git is installed was asked
    asked: bool,
    /// which repository each folder that was shown is in
    folders: HashMap<PathBuf, Folder>,
    repos: HashMap<PathBuf, Repo>,
    /// folders whose `.git` isn't a repository's
    not: Vec<PathBuf>,
    /// the window was in front in the last frame
    front: bool,
    /// the page in Settings
    pub(super) page: git_page::PageState,
    /// clones, the server and other branches
    pub(super) sync: git_sync::Sync,
    /// how much of the ribbon bar the branch's button leaves to the others
    pub(super) room: f32,
}

struct Folder {
    /// the listing it was looked up for
    stamp: u64,
    looking: bool,
    top: Option<PathBuf>,
}

struct Repo {
    known: Option<Arc<Known>>,
    status: Option<Arc<Status>>,
    why: Option<Why>,
    web: Option<Web>,
    /// what it was remembered by
    key: Option<String>,
    run: Option<Run>,
    /// when to look again
    due: Option<Instant>,
    ended: Option<Instant>,
    took: Duration,
    /// look for untracked and ignored files too
    all: bool,
    watched: Vec<fsx::Watcher>,
    /// no folder of it was on screen, so whatever happened meanwhile wasn't seen
    away: bool,
    /// the last commit of items, and as of which one; None when it wasn't found
    last: HashMap<Vec<u8>, (String, Option<Last>)>,
    /// items on screen whose last commit isn't known
    wanted: Vec<Vec<u8>>,
}

/// What git is doing for a repository right now.
struct Run {
    stop: Arc<AtomicBool>,
    /// the items whose last commit it looks for, or none when it's a status
    items: Vec<Vec<u8>>,
}

impl Default for Repo {
    fn default() -> Repo {
        Repo { known: None, status: None, why: None, web: None, key: None, run: None, due: None, ended: None, took: Duration::ZERO, all: true, watched: Vec::new(), away: false, last: HashMap::new(), wanted: Vec::new() }
    }
}

impl Repo {
    /// Something may have changed. What comes until the next look is one with it, and that isn't sooner than five times as
    /// long as the last one took.
    fn wants(&mut self) {
        let now = Instant::now();
        let pace = (self.took * 5).clamp(Duration::from_millis(300), Duration::from_secs(120));
        let at = self.ended.map_or(now, |e| (now + Duration::from_millis(100)).max(e + pace));
        self.due.get_or_insert(at);
    }

    fn rest(&mut self) {
        if let Some(r) = &self.run {
            r.stop.store(true, Ordering::Relaxed);
        }
        self.away = true;
        self.watched.clear();
        self.due = None;
        self.wanted.clear();
    }
}

/// What can be asked for with a click.
#[derive(Clone)]
pub(super) enum Do {
    /// the item on the web, and whether it's a folder
    Open(PathBuf, bool),
    CopyLink(PathBuf, bool),
    /// the branch's name, or the commit
    CopyName(String),
    /// the programs a repository's settings name may be run
    Trust(PathBuf),
    /// the dialog that clones, into a folder and with an address when there are any
    Clone(Option<PathBuf>, Option<String>),
    /// and what becomes of the changes there are
    Switch(PathBuf, git::To, git::Changes),
    Step(PathBuf, git::Step),
    /// with what's changed in a stash meanwhile
    PullAround(PathBuf),
    Stash(PathBuf, git::Aside),
}

/// The marks of the folder a tab shows.
pub(super) struct Rows {
    pub(super) status: Arc<Status>,
    top: PathBuf,
    /// the folder is ignored itself, so there it's nothing special
    ignored: bool,
}

impl Rows {
    pub(super) fn mark(&self, path: &Path) -> u8 {
        let m = git::within(&self.top, path).map_or(0, |p| self.status.mark(&p));
        if self.ignored { m & !git::IGNORED } else { m }
    }
}

/// Whether a folder is looked at. `network`: on shares too. Git couldn't go to a server Daleris speaks to itself.
fn goes_to(dir: &Path, network: bool) -> bool {
    !fsx::is_shell(dir) && !fsx::is_remote(dir) && (network || !fsx::is_network_path(dir))
}

impl App {
    /// Git, when it's installed and wanted. A file dialog does without.
    pub(super) fn git_program(&self) -> Option<git::Git> {
        if !self.settings.git || self.picker.is_some() { None } else { git::here().flatten() }
    }

    /// Looks after the repositories of the folders on screen. Called in each frame, before they're drawn.
    pub(super) fn tend_git(&mut self, ctx: &egui::Context, t: &Tab, other: Option<u64>) {
        if !std::mem::replace(&mut self.git.asked, true) {
            self.aside("git", git::look_for_it, |_, ()| {});
        }
        let came = self.was_focused && !std::mem::replace(&mut self.git.front, self.was_focused);
        let Some(program) = self.git_program() else {
            if !self.git.folders.is_empty() {
                self.git_forget();
            }
            return;
        };
        // which drives are on a server is only known a moment after the start
        if self.drives.is_empty() && self.started.elapsed() < Duration::from_secs(3) {
            return;
        }
        if came {
            self.git.not.clear();
        }
        let shown: Vec<(PathBuf, u64)> = [Some(t), other.and_then(|id| self.tabs.iter().find(|t| t.id == id))]
            .into_iter()
            .flatten()
            .filter(|t| !archives::in_archive(t))
            .filter_map(|t| Some((t.dir()?.to_path_buf(), t.stamp)))
            .filter(|(d, _)| goes_to(d, self.settings.git_network))
            .collect();
        for (dir, stamp) in &shown {
            self.git_find(dir, *stamp, came);
        }
        let tops: Vec<PathBuf> = shown.iter().filter_map(|(d, _)| self.git.folders.get(d)?.top.clone()).collect();
        for (_, r) in self.git.repos.iter_mut().filter(|(top, _)| !tops.contains(top)) {
            r.rest();
        }
        // a long day in many folders doesn't add up
        if self.git.folders.len() > 200 {
            self.git.folders.retain(|d, _| shown.iter().any(|(s, _)| s == d));
        }
        if self.git.repos.len() > 20 {
            self.git.repos.retain(|top, r| tops.contains(top) || r.run.is_some());
        }
        let now = Instant::now();
        for top in tops {
            if self.git.repos.get(&top).and_then(|r| r.status.as_ref()).is_some_and(|s| s.head.upstream.is_some()) {
                self.git_fetch_by_itself(ctx, &top);
            }
            let Some(r) = self.git.repos.get_mut(&top) else { continue };
            if std::mem::take(&mut r.away) {
                r.wants();
            }
            let wanted = std::mem::take(&mut r.wanted);
            let due = r.due.is_some_and(|d| d <= now);
            if let Some(run) = &r.run {
                // the state comes before the columns, and rows on screen before those that aren't any more
                if !run.items.is_empty() && (due || (!wanted.is_empty() && !wanted.iter().any(|w| run.items.contains(w)))) {
                    run.stop.store(true, Ordering::Relaxed);
                }
            } else if due {
                self.git_look(program.clone(), top);
            } else if !wanted.is_empty() {
                self.git_last(program.clone(), top, wanted);
            } else if let Some(d) = r.due {
                ctx.request_repaint_after(d.saturating_duration_since(now));
            }
        }
    }

    /// Something was done in a repository from here, so it's looked at without waiting to hear of it.
    pub(super) fn git_changed(&mut self, top: &Path) {
        if let Some(r) = self.git.repos.get_mut(top) {
            r.due = Some(Instant::now());
        }
    }

    pub(super) fn git_state(&self, top: &Path) -> Option<Arc<Status>> {
        self.git.repos.get(top)?.status.clone()
    }

    /// Nothing of it any more, as it was switched off.
    pub(super) fn git_forget(&mut self) {
        self.git.repos.values_mut().for_each(Repo::rest);
        self.git.repos.clear();
        self.git.folders.clear();
        self.git.not.clear();
        for t in &mut self.tabs {
            t.filter.changed = false;
            t.dirty = true;
        }
    }

    /// Which repository a folder is in, asked again with each new listing of it.
    fn git_find(&mut self, dir: &Path, stamp: u64, again: bool) {
        let f = self.git.folders.entry(dir.to_path_buf()).or_insert(Folder { stamp: stamp.wrapping_sub(1), looking: false, top: None });
        if f.looking || (f.stamp == stamp && !again) {
            return;
        }
        (f.stamp, f.looking) = (stamp, true);
        let (d, not, network) = (dir.to_path_buf(), self.git.not.clone(), self.settings.git_network);
        self.away(dir, "git-find", move || (git::above(&d, &not, network), d), |app, (top, dir)| {
            let Some(f) = app.git.folders.get_mut(&dir) else { return };
            f.looking = false;
            f.top.clone_from(&top);
            // one further in that isn't there any more
            app.git.repos.retain(|t, r| {
                let gone = dir.starts_with(t) && top.as_ref().is_none_or(|top| t.as_os_str().len() > top.as_os_str().len());
                if gone {
                    r.rest();
                }
                !gone
            });
            match top {
                Some(top) => app.git.repos.entry(top).or_default().wants(),
                // nothing to narrow it down by here
                None => {
                    for t in app.tabs.iter_mut().filter(|t| t.filter.changed && t.dir() == Some(&dir)) {
                        t.filter.changed = false;
                        t.dirty = true;
                    }
                }
            }
        });
    }

    /// Asks for the state of a repository.
    fn git_look(&mut self, program: git::Git, top: PathBuf) {
        let trusted = self.settings.git_trusted.get(&esc(&top)).map(|t| unesc(t).to_string_lossy().into_owned());
        let Some(r) = self.git.repos.get_mut(&top) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        r.due = None;
        r.run = Some(Run { stop: stop.clone(), items: Vec::new() });
        let (known, web, all) = (r.known.clone(), r.web.clone(), r.all);
        let fresh = r.watched.is_empty();
        self.aside(
            "git-status",
            move || {
                let look = program.look(&top, known, trusted.as_deref(), all, web, &stop);
                let watch = look.known.as_ref().filter(|_| fresh).map(|k| k.place.watch()).unwrap_or_default();
                (top, look, watch)
            },
            |app, (top, look, watch)| app.git_looked(top, look, watch),
        );
    }

    fn git_looked(&mut self, top: PathBuf, look: Look, watch: Vec<PathBuf>) {
        let Some(r) = self.git.repos.get_mut(&top) else { return };
        (r.run, r.ended) = (None, Some(Instant::now()));
        if look.status == Err(Why::Git(Fail::Stopped)) {
            return;
        }
        r.took = look.took;
        r.known = look.known;
        for dir in watch {
            // told once until it's seen to: git writes many files one after the other
            let told = Arc::new(AtomicBool::new(false));
            let (tx, ctx, top) = (self.tx.clone(), self.ctx.clone(), top.clone());
            r.watched.push(fsx::watch(&dir, move || {
                if told.swap(true, Ordering::Relaxed) {
                    return;
                }
                let (top, told) = (top.clone(), told.clone());
                let _ = tx.send(Msg::Then(Box::new(move |app| {
                    told.store(false, Ordering::Relaxed);
                    if let Some(r) = app.git.repos.get_mut(&top) {
                        r.wants();
                    }
                })));
                ctx.request_repaint();
            }));
        }
        match look.status {
            Ok(s) => {
                r.all &= look.took < SLOW;
                (r.status, r.why, r.web) = (Some(Arc::new(s)), None, look.web);
                let key = r.web.as_ref().map(Web::key).filter(|k| r.key.as_ref() != Some(k));
                r.key = key.clone().or(r.key.take());
                let host = r.web.as_ref().map(|w| w.host.clone());
                self.git_seen(host);
                // for the browser that asks whether there's a copy
                if let Some(key) = key.filter(|_| self.writes_settings()) {
                    let top = top.clone();
                    self.aside("git-copies", move || git::remember(&top, &key), |_, ()| {});
                }
            }
            Err(Why::NotOne) => {
                self.git.repos.remove(&top);
                self.git.folders.retain(|_, f| f.top.as_ref() != Some(&top));
                self.git.not.push(top);
                return;
            }
            Err(why) => {
                log::debug!("no state of {}: {why:?}", crate::logging::private(&top));
                match why {
                    // the files that git knows are quicker
                    Why::Git(Fail::Late) if r.all => (r.all, r.due) = (false, Some(Instant::now())),
                    // what was known stays on screen
                    Why::Git(_) => {}
                    _ => (r.status, r.web, r.why) = (None, None, Some(why)),
                }
            }
        }
        // these lists depend on it
        let hide = self.settings.git_hide_ignored;
        for t in self.tabs.iter_mut().filter(|t| (hide || t.filter.changed) && t.dir().is_some_and(|d| d.starts_with(&top))) {
            t.dirty = true;
        }
    }

    /// A server that wasn't seen before goes on the list in Settings, where it can be said what it is.
    fn git_seen(&mut self, host: Option<String>) {
        if let Some(h) = host.filter(|h| !policy::is_fixed("git_servers") && !self.settings.git_servers.iter().any(|(s, _)| s == h)) {
            self.settings.git_servers.push((h, None));
            self.save_settings();
        }
    }

    /// Asks for the last commit of the items on screen.
    fn git_last(&mut self, program: git::Git, top: PathBuf, items: Vec<Vec<u8>>) {
        let Some(r) = self.git.repos.get_mut(&top) else { return };
        let (Some(known), Some(commit)) = (r.known.clone(), r.status.as_ref().and_then(|s| s.head.commit.clone())) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        r.run = Some(Run { stop: stop.clone(), items: items.clone() });
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.aside(
            "git-log",
            move || {
                let done = program.last(&known, &commit, items.clone(), &stop, |found| {
                    let (top, commit) = (top.clone(), commit.clone());
                    let _ = tx.send(Msg::Then(Box::new(move |app| {
                        if let Some(r) = app.git.repos.get_mut(&top) {
                            r.last.extend(found.into_iter().map(|(p, l)| (p, (commit.clone(), Some(l)))));
                        }
                    })));
                    ctx.request_repaint();
                });
                (top, commit, items, done)
            },
            |app, (top, commit, items, done)| {
                let Some(r) = app.git.repos.get_mut(&top) else { return };
                r.run = None;
                if done != Err(Fail::Stopped) {
                    // not in what was gone through: not asked for again until there's another commit
                    for i in items {
                        let e = r.last.entry(i).or_insert_with(|| (commit.clone(), None));
                        if e.0 != commit {
                            *e = (commit.clone(), None);
                        }
                    }
                }
            },
        );
    }

    // ------------------------------------------------------------------ what's known

    /// The repository `path` is in, the innermost one that was looked at, and where in it.
    fn git_at(&self, path: &Path) -> Option<(&PathBuf, &Repo, Vec<u8>)> {
        let (top, r) = self.git.repos.iter().filter(|(top, _)| path.starts_with(top)).max_by_key(|(top, _)| top.as_os_str().len())?;
        let at = git::within(top, path)?;
        (at != b".git" && !at.starts_with(b".git/")).then_some((top, r, at))
    }

    /// The repository's own folder.
    pub(super) fn git_top(&self, path: &Path) -> Option<PathBuf> {
        self.git_at(path).map(|(top, ..)| top.clone())
    }

    /// Whether the tab shows a folder of a repository.
    pub(super) fn in_git(&self, t: &Tab) -> bool {
        t.dir().is_some_and(|d| self.git.folders.get(d).is_some_and(|f| f.top.is_some()) && self.git_at(d).is_some_and(|(_, r, _)| r.status.is_some()))
    }

    pub(super) fn git_rows(&self, t: &Tab) -> Option<Rows> {
        let dir = t.dir()?;
        self.git.folders.get(dir)?.top.as_ref()?;
        let (top, r, at) = self.git_at(dir)?;
        let status = r.status.clone()?;
        let ignored = status.mark(&at) & git::IGNORED != 0;
        Some(Rows { status, top: top.clone(), ignored })
    }

    /// The text of a column about an item's last commit. One that isn't known yet is asked for.
    pub(super) fn git_cell(&mut self, path: &Path, column: &str) -> String {
        let Some((top, r, at)) = self.git_at(path) else { return String::new() };
        let Some(status) = r.status.clone() else { return String::new() };
        // what no commit has yet
        if status.mark(&at) & (git::NEW | git::IGNORED | git::RENAMED) != 0 {
            return String::new();
        }
        let Some(commit) = &status.head.commit else { return String::new() };
        let known = r.last.get(&at);
        // what there was before stays until the new one is here
        let text = known.and_then(|(_, l)| l.as_ref()).map(|l| cell(l, column));
        if known.is_none_or(|(c, _)| c != commit) {
            let (top, idle) = (top.clone(), r.run.is_none());
            if let Some(r) = self.git.repos.get_mut(&top).filter(|r| r.wanted.len() < 100 && !r.wanted.contains(&at)) {
                r.wanted.push(at);
                if idle {
                    self.ctx.request_repaint();
                }
            }
        }
        text.unwrap_or_default()
    }

    /// The same, of what's known already.
    pub(super) fn git_known(&self, path: &Path, column: &str) -> String {
        self.git_at(path).and_then(|(_, r, at)| Some(cell(r.last.get(&at)?.1.as_ref()?, column))).unwrap_or_default()
    }

    /// The link to an item, or why there's none.
    fn git_link(&self, path: &Path, is_dir: bool) -> Result<String, String> {
        let none = || tr("This has no address on the web").to_string();
        let (_, r, at) = self.git_at(path).ok_or_else(none)?;
        let web = r.web.as_ref().ok_or_else(none)?;
        let kind = self.settings.git_kind(&web.host);
        if let Some(site) = kind.name() {
            let mark = r.status.as_ref().map_or(0, |s| s.mark(&at));
            if mark & (git::NEW | git::IGNORED | git::RENAMED) != 0 {
                return Err(trf!("{name} isn't on {site}: it isn't in a commit yet", name = ops::file_name(path), site = site));
            }
        }
        web.link(kind, &at, is_dir).ok_or_else(|| tr("The server has neither this commit nor its branch yet. Push it first").to_string())
    }

    pub(super) fn git_act(&mut self, what: Do) {
        match what {
            Do::Open(p, is_dir) => match self.git_link(&p, is_dir) {
                Ok(url) => shell::open_url(&url),
                Err(e) => self.toast(e, true),
            },
            Do::CopyLink(p, is_dir) => match self.git_link(&p, is_dir) {
                Ok(url) => {
                    shell::clipboard_set_text(&url);
                    self.toast(tr("Link copied"), false);
                }
                Err(e) => self.toast(e, true),
            },
            Do::CopyName(name) => {
                shell::clipboard_set_text(&name);
                self.toast(trf!("Copied: {name}", name = git::plain(&name)), false);
            }
            Do::Trust(top) => {
                let Some(r) = self.git.repos.get_mut(&top) else { return };
                if let Some(Why::Asks(asks)) = &r.why {
                    self.settings.git_trusted.insert(esc(&top), esc(Path::new(&git::trust(asks))));
                    r.due = Some(Instant::now());
                    self.save_settings();
                }
            }
            Do::Clone(folder, url) => self.clone_dialog(folder, url),
            Do::Switch(top, to, changes) => self.git_switch(top, to, changes),
            Do::Step(top, step) => self.git_step(top, step, false, false),
            Do::PullAround(top) => self.git_step(top, git::Step::Pull, false, true),
            Do::Stash(top, what) => self.git_stash(top, what),
        }
    }

    /// "Open on GitHub", or whatever it is there.
    fn open_label(&self, web: &Web) -> String {
        match self.settings.git_kind(&web.host).name() {
            Some(site) => trf!("Open on {site}", site = site),
            None => tr("Open on the web").to_string(),
        }
    }

    pub(super) fn git_entries(&self, path: &Path, is_dir: bool) -> Vec<menu::MEntry> {
        let Some((_, r, _)) = self.git_at(path) else { return Vec::new() };
        let Some(web) = &r.web else { return Vec::new() };
        vec![
            menu::MEntry::act("app:gitopen", I_WEB, self.open_label(web), "", menu::G_OPEN, Act::Git(Do::Open(path.to_path_buf(), is_dir))),
            menu::MEntry::act("app:gitlink", I_LINK, tr("Copy link"), "", menu::G_ORG, Act::Git(Do::CopyLink(path.to_path_buf(), is_dir))),
        ]
    }

    // ------------------------------------------------------------------ drawing

    /// The item's mark at `c`, and in words while the pointer is over `area`.
    pub(super) fn draw_git(&self, ui: &Ui, rows: &Rows, path: &Path, mark: u8, c: egui::Pos2, area: Rect) {
        draw_mark(ui.painter(), c, mark);
        if mark != 0 && ui.rect_contains_pointer(area) {
            let was = git::within(&rows.top, path).and_then(|p| rows.status.was(&p).map(String::from));
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with(("git", path)), egui::PopupAnchor::Pointer).show(|ui| {
                for line in in_words(mark, was) {
                    ui.label(line);
                }
            });
        }
    }

    /// Whether the ribbon bar has the branch: in a repository.
    pub(super) fn has_git_button(&self, t: &Tab) -> bool {
        let known = |d: &Path| self.git.folders.get(d).is_some_and(|f| f.top.is_some()) && self.git_at(d).is_some_and(|(_, r, _)| r.why.is_some() || r.status.is_some());
        self.settings.git_branch && t.dir().is_some_and(known)
    }

    /// The branch, in the ribbon bar.
    pub(super) fn git_button(&mut self, ui: &mut Ui, t: &Tab, part: shapes::Part<'_>) {
        let Some((top, r, _)) = t.dir().and_then(|d| self.git_at(d)) else { return };
        let room = ui.available_width() - self.git.room;
        if let Some(why) = r.why.clone() {
            let top = top.clone();
            let resp = branch_button(ui, part, I_SHIELD, tr("Git is off here"), &[], room);
            let open = under_button(ui, &resp, egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(14)), |ui| self.git_why(ui, &top, &why));
            if !open {
                let _ = resp.on_hover_text(tr("Click to see why"));
            }
            return;
        }
        let Some(s) = r.status.clone() else { return };
        let (web, all, known, top) = (r.web.clone(), r.all, r.known.clone(), top.clone());
        let name = s.head.name();
        let doing = s.head.doing.map(|d| match d {
            Doing::Merge => tr("Merging"),
            Doing::Rebase => tr("Rebasing"),
            Doing::CherryPick => tr("Cherry-picking"),
            Doing::Revert => tr("Reverting"),
            Doing::Bisect => tr("Bisecting"),
        });
        // after the name: how far ahead and behind, then what's going on
        let mut after: Vec<(Option<&'static str>, String, Color32)> = Vec::new();
        let jobs = self.git_jobs(&top);
        if let Some((_, _, done)) = jobs.first() {
            after.push((None, done.map_or_else(|| "…".to_string(), |d| format!("{:.0} %", d * 100.0)), ACCENT()));
        } else {
            for (glyph, n) in [(I_UP, s.head.ahead), (I_DOWN, s.head.behind)] {
                if n > 0 {
                    after.push((Some(glyph), fmt_count(n as usize), DIM()));
                }
            }
        }
        // changes of this branch that are put aside
        let aside = self.own_stashes(&s).len();
        if aside > 0 {
            after.push((Some(I_STASH), String::new(), DIM()));
        }
        if let Some(d) = doing {
            after.push((None, d.to_string(), CAUTION()));
        }
        let resp = branch_button(ui, part, I_BRANCH, &name, &after, room);
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        // asked for a moment before they're needed
        if let Some(k) = known.as_ref().filter(|_| open || resp.contains_pointer()) {
            self.git_branches(&top, k, &s);
        }
        under_button(ui, &resp, glass::menu_frame(ui.style()), |ui| {
            for (id, label, _) in &jobs {
                if menu_item(ui, I_STOP, &trf!("Stop: {what}", what = label), "") {
                    self.stop_git_job(*id);
                }
            }
            if known.as_ref().is_some_and(|k| !self.branch_menu(ui, &top, k, &s)) {
                return;
            }
            let (label, text) = match (&s.head.branch, &s.head.commit) {
                (Some(b), _) => (tr("Copy branch name"), b.clone()),
                (None, c) => (tr("Copy commit"), c.clone().unwrap_or_default()),
            };
            if menu_item(ui, I_COPY, label, "") {
                self.acts.push(Act::Git(Do::CopyName(text)));
            }
            if let Some(web) = &web {
                if menu_item(ui, I_WEB, &self.open_label(web), "") {
                    let url = web.branch_page(self.settings.git_kind(&web.host), &s.head);
                    shell::open_url(&url);
                }
            }
        });
        let mut tip = vec![if s.head.branch.is_some() { name } else { trf!("Commit {commit}, on no branch", commit = name) }];
        if let Some(up) = &s.head.upstream {
            let up = git::plain(up);
            if s.head.ahead > 0 {
                tip.push(trn!(s.head.ahead as usize, "{n} commit that {branch} doesn't have", "{n} commits that {branch} doesn't have", branch = up));
            }
            if s.head.behind > 0 {
                tip.push(trn!(s.head.behind as usize, "{n} commit in {branch} that isn't here", "{n} commits in {branch} that aren't here", branch = up));
            }
        }
        if aside > 0 {
            tip.push(trn!(aside, "{n} stash of this branch", "{n} stashes of this branch"));
        }
        if !all {
            tip.push(tr("New files aren't marked: looking for them takes too long here").into());
        }
        // not over its own menu
        if !open {
            let _ = resp.on_hover_text(tip.join("\n"));
        }
    }

    /// Why git is off in a repository, and the way to have it anyway.
    fn git_why(&mut self, ui: &mut Ui, top: &Path, why: &Why) {
        ui.set_width(380.0_f32.min(ui.ctx().content_rect().width() - 40.0));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let Why::Asks(asks) = why else {
            ui.label(egui::RichText::new(tr("This repository belongs to somebody else")).strong());
            ui.add_space(4.0);
            ui.label(tr("Git doesn't look into a folder of another account, as what's set there could run programs as you. The same goes for a drive that doesn't say whose files are whose. If it's fine, Git in a terminal says how to allow this one folder."));
            return;
        };
        ui.label(egui::RichText::new(tr("This repository wants to run programs")).strong());
        ui.add_space(4.0);
        ui.label(tr("Its settings have Git start these commands by itself, already when it looks for changes. Only say yes if you know where the repository is from."));
        ui.add_space(8.0);
        programs_box(ui, asks);
        ui.add_space(8.0);
        if ui.add(primary_button(tr("Trust this repository"), true)).on_hover_text(tr("For exactly these commands. If they change, you're asked again.")).clicked() {
            self.acts.push(Act::Git(Do::Trust(top.to_path_buf())));
            ui.close();
        }
    }

    /// The menu of the column titles: which of the columns about the last commit are there.
    pub(super) fn git_column_menu(&mut self, ui: &Ui, header: Rect) {
        let asked = ui.input(|i| i.pointer.secondary_clicked() && i.pointer.interact_pos().is_some_and(|p| header.contains(p)));
        let id = egui::Id::unique("git-columns");
        glass::show(egui::Popup::new(id, ui.ctx().clone(), egui::PopupAnchor::PointerFixed, ui.layer_id()).open_memory(asked.then_some(egui::SetOpenCommand::Bool(true))), ui.ctx(), |ui| {
            let mut ch = false;
            for (key, label, on) in self.settings.git_columns() {
                if ui.add_enabled_ui(!policy::is_fixed(key), |ui| menu_item(ui, if *on { I_CHECK } else { " " }, tr(label), "")).inner {
                    *on = !*on;
                    ch = true;
                }
            }
            if ch {
                self.save_settings();
            }
        });
    }
}

impl Settings {
    /// What runs on a server: as said in Settings, or as far as its name tells.
    pub(super) fn git_kind(&self, host: &str) -> git::Kind {
        self.git_servers.iter().find(|(h, _)| h == host).and_then(|(_, k)| *k).unwrap_or_else(|| git::Kind::of(host))
    }

    /// The columns about the last commit: the key of each, its title, and whether it's there.
    pub(super) fn git_columns(&mut self) -> [(&'static str, &'static str, &mut bool); 3] {
        [
            ("git_col_message", tx("Last commit"), &mut self.git_col_message),
            ("git_col_author", tx("Commit by"), &mut self.git_col_author),
            ("git_col_date", tx("Commit date"), &mut self.git_col_date),
        ]
    }
}

/// `host=kind` items as the settings file and the policy have them. A kind nobody has said is left empty.
pub(super) fn servers(text: &str) -> Vec<(String, Option<git::Kind>)> {
    let mut out: Vec<(String, Option<git::Kind>)> = Vec::new();
    for item in policy::list(text) {
        let (h, k) = item.split_once('=').unwrap_or((&item, ""));
        let h = h.trim().to_lowercase();
        if !h.is_empty() && !out.iter().any(|(o, _)| *o == h) {
            out.push((h, git::Kind::from_word(k.trim())));
        }
    }
    out
}

pub(super) fn servers_text(all: &[(String, Option<git::Kind>)]) -> String {
    all.iter().map(|(h, k)| format!("{h}={}", k.map_or("", git::Kind::word))).collect::<Vec<_>>().join("|")
}

fn cell(l: &Last, column: &str) -> String {
    match column {
        "gitmsg" => l.subject.clone(),
        "gitwho" => l.author.clone(),
        _ => date(l.at),
    }
}

/// What a commit says about its time can be anything.
pub(super) fn date(at: u64) -> String {
    fmt_filetime(at.min(200_000_000_000).saturating_add(11_644_473_600) * 10_000_000)
}

/// The settings a repository asks a yes for.
pub(super) fn programs_box(ui: &mut Ui, asks: &[(String, String)]) {
    git_sync::code_box(ui, |ui| {
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for (k, v) in asks {
                ui.label(egui::RichText::new(git::plain(k)).size(11.5).color(DIM()));
                ui.label(egui::RichText::new(git::plain(v)).monospace().size(12.0));
            }
        });
    });
}

/// The ribbon bar's button for the branch, `room` wide at most: the name gets shorter, and goes when there's none left for
/// it, and at last what stands after it does too.
fn branch_button(ui: &mut Ui, part: shapes::Part<'_>, glyph: &'static str, name: &str, after: &[(Option<&'static str>, String, Color32)], room: f32) -> Response {
    const TEXT_AT: f32 = 34.0;
    const ARROW: f32 = 26.0;
    let mut after: Vec<_> = after.iter().map(|(g, t, c)| (*g, truncated(ui, t, FontId::proportional(12.5), *c, 200.0), *c)).collect();
    let mut tail: f32 = after.iter().map(|(g, t, _)| 8.0 + if g.is_some() { 12.0 } else { 0.0 } + t.size().x).sum();
    if room < TEXT_AT + tail {
        after.clear();
        tail = 0.0;
    }
    let left = room - TEXT_AT - tail - ARROW;
    let shown = (left >= 40.0).then(|| truncated(ui, name, FontId::proportional(13.5), TEXT(), left.min(220.0)));
    let w = shown.as_ref().map_or(if after.is_empty() { TEXT_AT } else { TEXT_AT + tail }, |g| TEXT_AT + g.size().x + tail + ARROW).round();
    let (r, resp) = ui.allocate_exact_size(vec2(w, by_look(chrome::BAR_BUTTON_H, 32.0)), Sense::click());
    intro::spot(ui.ctx(), "git", r);
    if ui.data_mut(|d| d.remove_temp::<bool>(intro::branch_id())).is_some() {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if own() {
        part.paint(ui, r, &resp, false, open);
    } else if let Some((fill, line)) = glass::open_look().filter(|_| open) {
        ui.painter().rect(r, CornerRadius::same(R_BUTTON()), fill, line, StrokeKind::Inside);
    } else if open || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
    }
    let (p, y) = (ui.painter(), r.center().y);
    live::on(&resp, || command(p, pos2(r.left() + if w > TEXT_AT { 19.0 } else { 17.0 }, y), glyph, 15.0, TEXT(), true));
    let mut x = r.left() + if shown.is_some() { TEXT_AT } else { 24.0 };
    let named = shown.is_some();
    if let Some(g) = shown {
        let w = g.size().x;
        p.galley(pos2(x, y - g.size().y / 2.0), g, TEXT());
        x += w;
    }
    for (glyph, text, col) in after {
        x += 8.0;
        if let Some(g) = glyph {
            p.text(pos2(x + 5.0, y), Align2::CENTER_CENTER, ic(g), icon_font(10.0), col);
            x += 12.0;
        }
        let w = text.size().x;
        p.galley(pos2(x, y - text.size().y / 2.0), text, col);
        x += w;
    }
    if named {
        live::on_part(&resp, "arrow", || letter(p, pos2(r.right() - 15.0, y), I_CHEV_D, 9.0, DIM()));
    }
    resp
}

/// What the branch's button opens, with things to type in, so a click in it doesn't close it. Whether it's open.
fn under_button(ui: &Ui, resp: &Response, frame: egui::Frame, add: impl FnOnce(&mut Ui)) -> bool {
    let popup = egui::Popup::from_toggle_button_response(resp).anchor(chrome::under_bar(resp.rect)).align(egui::RectAlign::BOTTOM_START).align_alternatives(&[egui::RectAlign::BOTTOM_END]).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let open = popup.is_open();
    if own() {
        glass::show_hung_in(popup, ui.ctx(), resp.rect, frame, add);
    } else {
        glass::show_in(popup.gap(chrome::BAR_GAP), ui.ctx(), frame, add);
    }
    open
}

/// A popup that stands on the bottom bar over what opened it.
pub(super) fn above_bar(resp: &Response) -> egui::Popup<'_> {
    let anchor = Rect::from_min_max(resp.rect.min - vec2(5.0, 4.0), resp.rect.max);
    egui::Popup::from_toggle_button_response(resp).anchor(anchor).align(egui::RectAlign::TOP_START).align_alternatives(&[egui::RectAlign::TOP_END]).gap(0.0)
}

/// A small disc whose shape says what it is: plain for changed, a tick for staged, a plus for new, an arrow for renamed,
/// an exclamation mark for a conflict, and a ring for a folder with something of that in it.
pub(super) fn draw_mark(p: &egui::Painter, c: egui::Pos2, mark: u8) {
    let colour = match mark {
        m if m & git::CONFLICT != 0 => WARN(),
        m if m & (git::CHANGED | git::INSIDE) != 0 => CAUTION(),
        m if m & git::STAGED != 0 => GREEN(),
        m if m & git::NEW != 0 => CLOUD_BLUE(),
        _ => return,
    };
    p.circle_filled(c, 5.5, BG());
    if mark & git::ANY_CHANGE == git::INSIDE {
        p.circle_stroke(c, 3.2, Stroke::new(1.6_f32, colour));
        return;
    }
    p.circle_filled(c, 4.5, colour);
    let s = Stroke::new(1.3_f32, BG());
    let line = |a: egui::Vec2, b: egui::Vec2| {
        p.line_segment([c + a, c + b], s);
    };
    if mark & git::CONFLICT != 0 {
        line(vec2(0.0, -2.8), vec2(0.0, 0.6));
        line(vec2(0.0, 1.8), vec2(0.0, 2.9));
    } else if mark & git::CHANGED != 0 {
        // the most common one is the plainest
    } else if mark & git::RENAMED != 0 {
        line(vec2(-2.6, 0.0), vec2(2.4, 0.0));
        line(vec2(2.4, 0.0), vec2(0.4, -2.0));
        line(vec2(2.4, 0.0), vec2(0.4, 2.0));
    } else if mark & git::STAGED != 0 {
        line(vec2(-2.4, 0.1), vec2(-0.6, 1.9));
        line(vec2(-0.6, 1.9), vec2(2.5, -1.7));
    } else {
        line(vec2(-2.6, 0.0), vec2(2.6, 0.0));
        line(vec2(0.0, -2.6), vec2(0.0, 2.6));
    }
}

/// The same in words, a line for each thing there is to say.
fn in_words(mark: u8, was: Option<String>) -> Vec<String> {
    let has = |m: u8| mark & m != 0;
    let mut out: Vec<String> = Vec::new();
    if has(git::CONFLICT) {
        out.push(tr("Conflict: changed on both sides").into());
    }
    if let (true, Some(was)) = (has(git::RENAMED), was) {
        out.push(trf!("Renamed, was {name}", name = was));
    }
    if has(git::NEW) {
        out.push(tr("New").into());
    }
    if has(git::STAGED) {
        out.push(tr("Staged for the next commit").into());
    }
    if has(git::CHANGED) {
        out.push(if has(git::STAGED) { tr("Changed again since it was staged") } else { tr("Changed since the last commit") }.into());
    }
    if has(git::INSIDE) {
        out.push(tr("Something in it has changed").into());
    }
    if has(git::IGNORED) {
        out.push(tr("Ignored by Git").into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_and_a_yes_survive_the_settings_file() {
        let mut s = Settings::load_from(Some("version=1\ngit_servers=Git.example.org=forgejo|other.example=|git.example.org=github|x=nonsense\n".into()));
        assert_eq!(s.git_servers, [("git.example.org".to_string(), Some(git::Kind::Forgejo)), ("other.example".to_string(), None), ("x".to_string(), None)]);
        assert_eq!((s.git_kind("git.example.org"), s.git_kind("github.com"), s.git_kind("other.example")), (git::Kind::Forgejo, git::Kind::GitHub, git::Kind::Other));
        let asks = git::trust(&[("filter.x.clean".into(), "a\tb\n\"c\" | ü".into())]);
        s.git_trusted.insert(esc(Path::new("/srv/a\tb")), esc(Path::new(&asks)));
        let back = Settings::load_from(Some(s.body()));
        assert_eq!((&back.git_servers, &back.git_trusted), (&s.git_servers, &s.git_trusted));
        assert_eq!(back.git_trusted.get(&esc(Path::new("/srv/a\tb"))).map(|t| unesc(t).to_string_lossy().into_owned()), Some(asks));
    }

    #[test]
    fn a_server_is_never_looked_at() {
        for at in ["sftp://me@example.org/home/me/repo", "davs://example.org/x", "ftp://example.org/"] {
            let at = crate::remote::find(at).unwrap();
            assert!(!goes_to(&at, false) && !goes_to(&at, true), "{}", at.display());
        }
        assert!(goes_to(&std::env::temp_dir(), true));
    }

    #[test]
    fn looks_are_paced_by_how_long_one_takes() {
        let mut r = Repo::default();
        r.wants();
        assert!(r.due.unwrap() <= Instant::now(), "the first one at once");
        r.ended = Some(Instant::now());
        for (took, least, most) in [(0, 0.2, 0.4), (2, 9.0, 10.1), (100, 110.0, 120.1)] {
            (r.took, r.due) = (Duration::from_secs(took), None);
            r.wants();
            let first = r.due;
            let wait = (first.unwrap() - Instant::now()).as_secs_f32();
            assert!((least..most).contains(&wait), "{took} s: {wait}");
            r.wants();
            assert_eq!(r.due, first, "what comes meanwhile is one with it");
        }
    }

    #[test]
    fn every_mark_has_words() {
        for m in [git::STAGED, git::CHANGED, git::NEW, git::STAGED | git::NEW, git::CONFLICT, git::IGNORED, git::INSIDE, git::STAGED | git::RENAMED] {
            assert!(!in_words(m, None).is_empty());
        }
        assert_eq!(in_words(git::STAGED | git::RENAMED | git::CHANGED, Some("a".into())).len(), 3);
        assert!(in_words(0, None).is_empty());
    }
}
