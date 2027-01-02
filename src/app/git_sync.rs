//! Git that goes to a server or switches branches: the dialog that clones, the menu of the branch in the ribbon bar, how
//! far things are, what's asked meanwhile, and what the browser's extension wants. Stashes are in `stash`. The work itself
//! is in `crate::git`.

use std::sync::{Mutex, PoisonError, Weak};

use super::git_ui::Do;
use super::ops::{dialog_frame, enter_says_yes, file_name};
use super::settings_page::button;
use super::*;
use crate::git::{self, Address, Aside, Branch, Changes, Kind, Step, Stop, To, Told};
use crate::links::Offer;

mod stash;

/// Between two fetches that nobody asked for, and after one that failed.
const EACH: Duration = Duration::from_secs(10 * 60);
const AFTER_FAIL: Duration = Duration::from_secs(60 * 60);

/// Servers that need no introduction.
pub(super) const WELL_KNOWN: [&str; 3] = ["github.com", "gitlab.com", "codeberg.org"];

#[derive(Default)]
pub(super) struct Sync {
    jobs: Vec<Job>,
    last_id: u64,
    cloning: Option<Cloning>,
    ask: Option<Ask>,
    note: Option<Note>,
    menu: BranchMenu,
    contents: stash::Contents,
    /// servers whose key was asked about already: if it's still not enough then, asking again won't help
    hosts: Vec<String>,
    /// when each repository on screen is fetched next, where that's switched on
    next_fetch: HashMap<PathBuf, Instant>,
}

/// Something under way.
struct Job {
    id: u64,
    label: String,
    of: Of,
    /// nobody asked for it, so it isn't shown
    quiet: bool,
    /// a fetch nobody asked for, which ends for anything else in its repository
    gives_way: bool,
    stop: Arc<AtomicBool>,
    told: Arc<Mutex<Option<Told>>>,
    /// held by the thread that does it too, for as long as it isn't done
    busy: Arc<()>,
}

/// Says that something is under way until it's dropped.
struct Turn {
    busy: Arc<()>,
    /// what gave way to it, and may not have ended yet
    before: Vec<Weak<()>>,
}

impl Turn {
    /// To be called by the thread that does the work.
    fn wait(self) -> Arc<()> {
        let until = Instant::now() + Duration::from_secs(8);
        while self.before.iter().any(|b| b.strong_count() > 0) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.busy
    }
}

#[derive(Clone, PartialEq)]
enum Of {
    /// by the repository's key
    Clone(String),
    Repo(PathBuf),
}

/// What to do once more after an answer.
#[derive(Clone)]
enum Again {
    /// to where, and whether it's opened by itself at the end
    Clone(Address, PathBuf, bool),
    /// and whether what's changed goes into a stash for as long as it takes
    Step(PathBuf, Step, bool),
    Switch(PathBuf, To, Changes),
    Stash(PathBuf, Aside),
}

/// The dialog that clones.
struct Cloning {
    url: String,
    /// where to, when that's not the folder for projects
    folder: Option<PathBuf>,
    name: String,
    /// the name follows the address until somebody types another
    named: bool,
    /// it's opened by itself at the end
    open: bool,
    /// a website asked for it, on a server nobody has met
    web: bool,
    focus: bool,
    /// what's on the clipboard was asked for then, and may be an address
    clipboard: Option<Instant>,
    /// where it would go, and whether something is there, once that's known
    looked: Option<(PathBuf, Option<bool>)>,
}

/// A question on the way.
enum Ask {
    /// None until the server has said its key
    Host { host: String, key: Option<git::HostKey>, again: Again },
    Programs { top: PathBuf, asks: Vec<(String, String)>, again: Again },
    /// a stash, by its commit, and what it's called
    Delete { top: PathBuf, id: String, title: String, branch: String },
}

/// What came of it, in a corner until it's closed.
struct Note {
    title: String,
    text: String,
    open: Option<PathBuf>,
    /// the label of a button, and the page it opens
    link: Option<(&'static str, &'static str)>,
    /// what can be done about it: the label of a button, its tooltip, and what it does
    ways: Vec<(&'static str, &'static str, Do)>,
    /// goes away by itself then
    until: Option<Instant>,
}

#[derive(Default)]
struct BranchMenu {
    page: stash::Page,
    /// of which repository, and as of which look at it. Kept, so that no later one can be at its address
    of: Option<(PathBuf, Arc<git::Status>)>,
    all: Option<Vec<Branch>>,
    text: String,
    /// the line the keyboard is on
    at: Option<usize>,
    /// the last frame it was open in
    seen: u64,
}

impl Sync {
    pub(super) fn dialog_open(&self) -> bool {
        self.cloning.is_some() || self.ask.is_some()
    }

    /// Whether something is under way there that has to be waited for.
    fn busy(&self, of: &Of) -> bool {
        self.jobs.iter().any(|j| j.of == *of && !j.gives_way)
    }

    /// Ends what gives way there.
    fn make_way(&mut self, of: &Of) -> Vec<Weak<()>> {
        let ends = self.jobs.extract_if(.., |j| j.of == *of && j.gives_way);
        ends.map(|j| {
            j.stop.store(true, Ordering::Relaxed);
            Arc::downgrade(&j.busy)
        })
        .collect()
    }

    fn end(&mut self, id: u64) {
        self.jobs.retain(|j| j.id != id);
    }

    /// For the activity center: what somebody asked for, how far it is and how fast.
    pub(super) fn under_way(&self) -> impl Iterator<Item = (u64, &str, Option<Told>)> {
        self.jobs.iter().filter(|j| !j.quiet).map(|j| (j.id, j.label.as_str(), *j.told.lock().unwrap_or_else(PoisonError::into_inner)))
    }

    pub(super) fn stop(&self, id: u64) {
        self.jobs.iter().filter(|j| j.id == id).for_each(|j| j.stop.store(true, Ordering::Relaxed));
    }
}

impl BranchMenu {
    /// Whether its list is the one for this look at the repository.
    fn is_of(&self, top: &Path, look: &Arc<git::Status>) -> bool {
        self.of.as_ref().is_some_and(|(t, l)| t == top && Arc::ptr_eq(l, look))
    }
}

/// How far a branch's name is from what's typed: that very name comes first, then those that begin with it.
fn how_far(name: &str, typed: &str) -> (bool, bool, bool) {
    let (low, part) = (name.to_lowercase(), typed.to_lowercase());
    (name != typed, low != part, !low.starts_with(&part))
}

/// Which servers are known: those in Settings, and the ones everybody knows.
pub(super) fn known_servers(s: &Settings) -> Vec<(String, Kind)> {
    let mut all: Vec<(String, Kind)> = s.git_servers.iter().map(|(h, _)| (h.clone(), s.git_kind(h))).collect();
    all.extend(WELL_KNOWN.iter().filter(|w| !s.git_servers.iter().any(|(h, _)| h == *w)).map(|w| (w.to_string(), s.git_kind(w))));
    all
}

/// What the browser's helper needs to know: Git, when there is one and it's switched on, the servers known and the folder
/// for projects. Touches the disk, and runs nothing: it's asked for each page that's looked at.
pub fn git_for_browser() -> Option<(git::Git, Vec<(String, Kind)>, PathBuf)> {
    let s = Settings::load();
    let program = if s.git { git::at_once() } else { None }?;
    let home = fsx::known_folders().into_iter().find(|p| p.name == "Home").map(|p| p.path); // i18n-ignore: a place name the code compares
    Some((program, known_servers(&s), s.projects_folder(home.as_deref())))
}

/// Puts a server on the list in the settings file, while no window is there to do it.
pub fn add_git_server(host: &str, kind: &str) {
    let mut s = Settings::load();
    if s.add_git_server(host, kind) {
        let tabs = s.tabs.clone();
        s.save(&tabs);
    }
}

impl Settings {
    /// Where repositories are cloned to.
    pub(super) fn projects_folder(&self, home: Option<&Path>) -> PathBuf {
        if !self.git_projects.is_empty() {
            return PathBuf::from(&self.git_projects);
        }
        home.map(|h| h.join("Projects")).unwrap_or_default() // i18n-ignore: a folder's name
    }

    /// Whether that changed something.
    fn add_git_server(&mut self, host: &str, kind: &str) -> bool {
        let Some(kind) = Kind::from_word(kind).filter(|_| !policy::is_fixed("git_servers") && !host.is_empty()) else { return false };
        match self.git_servers.iter_mut().find(|(h, _)| h == host) {
            Some((_, k)) if *k == Some(kind) => return false,
            Some((_, k)) => *k = Some(kind),
            None => self.git_servers.push((host.to_string(), Some(kind))),
        }
        true
    }

    /// The folder a repository's own goes into, by itself.
    fn clone_folder(&self, home: Option<&Path>, a: &Address) -> PathBuf {
        let projects = self.projects_folder(home);
        if self.git_sorted && !projects.as_os_str().is_empty() {
            return a.owner.iter().fold(projects.join(git::as_folder(&a.host)), |d, o| d.join(o));
        }
        projects
    }
}

fn is_a_name(name: &str) -> bool {
    !name.is_empty() && git::as_folder(name) == name && !name.eq_ignore_ascii_case(".git")
}

impl App {
    fn home(&self) -> Option<PathBuf> {
        self.home_loc().path().map(Path::to_path_buf)
    }

    pub(super) fn projects_folder(&self) -> PathBuf {
        self.settings.projects_folder(self.home().as_deref())
    }

    /// The repository an address typed in the address bar is of.
    pub(super) fn repository_at(&self, text: &str) -> Option<Address> {
        self.git_program()?;
        Address::in_passing(text, |h| self.settings.git_kind(h))
    }

    /// "Clone repository…" in the menu of a folder.
    pub(super) fn clone_entry(&self, dir: &Path) -> Option<menu::MEntry> {
        self.git_program().filter(|_| !fsx::is_shell(dir))?;
        Some(menu::MEntry::act("app:gitclone", I_BRANCH, tr("Clone repository…"), "", menu::G_ORG, Act::Git(Do::Clone(Some(dir.to_path_buf()), None))))
    }

    fn note(&mut self, title: impl Into<String>, text: impl Into<String>) -> &mut Note {
        self.git.sync.note.insert(Note { title: title.into(), text: text.into(), open: None, link: None, ways: Vec::new(), until: None })
    }

    /// Goes on with a git that's fit for cloning, or says why not. One that's out of date is looked at again, as it may
    /// have been updated.
    fn with_git(&mut self, then: impl FnOnce(&mut App, git::Git) + Send + 'static) {
        if !self.settings.git {
            self.note(tr("Git is off"), tr("It's switched off in Settings > Git."));
            return;
        }
        if let Some(g) = git::here().flatten().filter(|g| g.old.is_none()) {
            return then(self, g);
        }
        self.aside("git", git::look_for_it, |app, ()| match git::here().flatten() {
            None => app.note(tr("Git isn't installed"), tr("It's free. Once it's there, Daleris finds it by itself.")).link = Some((tr("Get Git"), "https://git-scm.com/downloads")),
            Some(g) => match &g.old {
                None => then(app, g),
                Some(v) => {
                    let text = trf!("Version {version} has a hole through which a repository can run programs while it's cloned. Get a newer one first.", version = v);
                    app.note(tr("Your Git is out of date"), text).link = Some((tr("Get Git"), "https://git-scm.com/downloads"));
                }
            },
        });
    }

    // ------------------------------------------------------------------ what's under way

    fn begin(&mut self, label: String, of: Of, quiet: bool) -> (u64, Arc<AtomicBool>, impl FnMut(Told) + Send + Clone + 'static + use<>, Turn) {
        let s = &mut self.git.sync;
        s.last_id += 1;
        let before = s.make_way(&of);
        let (stop, told, busy) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)), Arc::new(()));
        s.jobs.push(Job { id: s.last_id, label, of, quiet, gives_way: false, stop: stop.clone(), told: told.clone(), busy: busy.clone() });
        let ctx = self.ctx.clone();
        let tell = move |t: Told| {
            *told.lock().unwrap_or_else(PoisonError::into_inner) = Some(t);
            ctx.request_repaint();
        };
        (s.last_id, stop, tell, Turn { busy, before })
    }

    /// What the branch's button says about its repository while there's no activity center: each job's number, what it is and
    /// how far.
    pub(super) fn git_jobs(&self, top: &Path) -> Vec<(u64, String, Option<f32>)> {
        let of = Of::Repo(top.to_path_buf());
        let jobs = self.git.sync.jobs.iter().filter(|j| !self.settings.activity && !j.quiet && j.of == of);
        jobs.map(|j| (j.id, j.label.clone(), j.told.lock().unwrap_or_else(PoisonError::into_inner).map(|t| t.0))).collect()
    }

    pub(super) fn stop_git_job(&self, id: u64) {
        self.git.sync.jobs.iter().filter(|j| j.id == id).for_each(|j| j.stop.store(true, Ordering::Relaxed));
    }

    /// In the bottom bar: how far it is, and a click to end it. Not what the branch's button says already.
    pub(super) fn git_status(&mut self, ui: &mut Ui, t: &Tab) {
        let on_bar = self.has_git_button(t) && [&self.settings.ribbon_left, &self.settings.ribbon_right].iter().any(|s| self.settings.ribbon_shown(s).iter().any(|id| id == "git"));
        let there = t.dir().filter(|_| on_bar).and_then(|d| self.git_top(d)).map(Of::Repo);
        let shown: Vec<&Job> = self.git.sync.jobs.iter().filter(|j| !j.quiet && there.as_ref() != Some(&j.of)).collect();
        let Some(first) = shown.first() else { return };
        let told = *first.told.lock().unwrap_or_else(PoisonError::into_inner);
        let speed = told.filter(|t| t.1 > 0).map(|t| format!("{}/s", fmt_size(t.1))).unwrap_or_default();
        let about = shown.iter().map(|j| j.label.as_str()).collect::<Vec<_>>().join("\n");
        let resp = App::bar_progress(ui, I_BRANCH, told.map(|t| t.0), Some(&speed), tr("Click to stop it"), &about);
        glass::show(git_ui::above_bar(&resp), ui.ctx(), |ui| {
            for j in shown {
                if menu_item(ui, I_STOP, &trf!("Stop: {what}", what = j.label), "") {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
        });
    }

    /// The window goes: what isn't done is ended, and an unfinished clone taken away.
    pub(super) fn end_git(&mut self) {
        let jobs = std::mem::take(&mut self.git.sync.jobs);
        jobs.iter().for_each(|j| j.stop.store(true, Ordering::Relaxed));
        let until = Instant::now() + Duration::from_secs(8);
        while jobs.iter().any(|j| Arc::strong_count(&j.busy) > 1) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// It didn't work out: asks what there is to ask, or says why.
    fn git_stopped(&mut self, title: String, why: Stop, again: Again) {
        if let (true, Stop::Said(text) | Stop::InTheWay { text, .. }) = (self.settings.activity, &why) {
            // the note goes away, and the row there brings it back
            let (t, w, a, text) = (title.clone(), why.clone(), again.clone(), text.lines().next().unwrap_or_default().to_string());
            self.went_wrong(I_BRANCH, title.clone(), text, Some(std::rc::Rc::new(move |app: &mut App| app.git_says_why(t.clone(), w.clone(), a.clone()))));
        }
        self.git_says_why(title, why, again);
    }

    fn git_says_why(&mut self, title: String, why: Stop, again: Again) {
        match why {
            Stop::Ended => {}
            Stop::Said(s) => {
                self.note(title, s);
            }
            Stop::InTheWay { text, along } => self.note(title, text).ways = App::ways_out(&again, along),
            Stop::Asks(asks) => {
                if let Again::Step(top, ..) | Again::Switch(top, ..) | Again::Stash(top, _) = &again {
                    self.git.sync.ask = Some(Ask::Programs { top: top.clone(), asks, again });
                }
            }
            Stop::Host(url) => {
                let Some(program) = self.git_program() else { return };
                let host = Address::read(&url).map(|a| a.host).unwrap_or_default();
                if self.git.sync.hosts.contains(&host) {
                    self.note(title, trf!("SSH doesn't know the server {host} yet. Connect to it once with ssh in a terminal, and say yes to its key.", host = host));
                    return;
                }
                self.git.sync.ask = Some(Ask::Host { host: host.clone(), key: None, again });
                self.aside("git-host", move || program.host_key(&url), move |app, found| {
                    let Some(Ask::Host { host: asked, key, .. }) = &mut app.git.sync.ask else { return };
                    if *asked != host {
                        return;
                    }
                    if found.is_some() {
                        *key = found;
                        return;
                    }
                    app.git.sync.ask = None;
                    app.note(title, trf!("SSH doesn't know the server {host} yet. Connect to it once with ssh in a terminal, and say yes to its key.", host = host));
                });
            }
        }
    }

    fn git_again(&mut self, a: Again) {
        match a {
            Again::Clone(a, to, open) => self.with_git(move |app, g| app.clone_now(g, a, to, open)),
            Again::Step(top, s, around) => self.git_step(top, s, false, around),
            Again::Switch(top, to, changes) => self.git_switch(top, to, changes),
            Again::Stash(top, what) => self.git_stash(top, what),
        }
    }

    // ------------------------------------------------------------------ clone

    pub(super) fn clone_dialog(&mut self, folder: Option<PathBuf>, url: Option<String>) {
        self.with_git(move |app, _| {
            let clipboard = url.is_none().then(|| {
                // comes as a paste a moment later
                app.ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                Instant::now()
            });
            app.git.sync.cloning = Some(Cloning { url: url.unwrap_or_default(), folder, name: String::new(), named: false, open: false, web: false, focus: true, clipboard, looked: None });
        });
    }

    /// To the tab that shows it already, or a new one.
    fn to_folder(&self, p: PathBuf) -> Act {
        match self.tabs.iter().position(|t| t.dir() == Some(&p)) {
            Some(i) => Act::SwitchTab(i),
            None => Act::NavigateNewTab(Loc::Dir(p)),
        }
    }

    /// What the browser's helper has for this window. It has looked at it already, and it's looked at again.
    pub(super) fn git_offered(&mut self, what: Offer) {
        match what {
            Offer::Torrent(_) => {}
            Offer::Server(host, kind) => {
                if self.settings.add_git_server(&host, &kind) {
                    self.save_settings();
                }
            }
            Offer::Show(p, gone) => {
                self.away(&p.clone(), "git-show", move || (p.is_dir(), p), |app, (is_dir, p)| {
                    app.acts.push(match p.parent() {
                        Some(dir) if !is_dir => Act::OpenAt(dir.to_path_buf(), Some(file_name(&p))),
                        _ => app.to_folder(p),
                    });
                });
                if let Some(git::Gone { path, wanted, here }) = gone {
                    let (path, wanted, here) = (git::plain(&path), git::plain(&wanted), git::plain(&here));
                    let text = if wanted.is_empty() || wanted == here {
                        trf!("{branch} is checked out in your copy, and doesn't have it. A pull may bring it.", branch = here)
                    } else {
                        trf!("The page is about {wanted}, and in your copy {branch} is checked out.", wanted = wanted, branch = here)
                    };
                    self.note(trf!("{path} isn't here", path = path), text);
                }
            }
            Offer::Clone(url) => {
                let Ok(a) = Address::read(&url) else { return };
                // clicked more than once
                let asked = self.git.sync.cloning.as_ref().and_then(|c| Address::read(&c.url).ok()).is_some_and(|c| c.key == a.key);
                if asked || self.git.sync.busy(&Of::Clone(a.key.clone())) {
                    return;
                }
                self.with_git(move |app, program| {
                    let to = app.settings.clone_folder(app.home().as_deref(), &a).join(&a.name);
                    let (key, at, projects) = (a.key.clone(), to.clone(), app.projects_folder());
                    let known = known_servers(&app.settings).iter().any(|(h, _)| git::no_port(h) == a.host);
                    app.aside("git-find", move || (git::find(&key, &projects), at.symlink_metadata().is_ok()), move |app, (there, taken)| {
                        if let Some(p) = there {
                            app.acts.push(app.to_folder(p));
                        } else if known && !taken {
                            app.clone_now(program, a, to, true);
                        } else {
                            app.git.sync.cloning = Some(Cloning { url: a.url, folder: None, name: a.name, named: false, open: true, web: !known, focus: false, clipboard: None, looked: None });
                        }
                    });
                });
            }
        }
    }

    fn clone_now(&mut self, program: git::Git, a: Address, to: PathBuf, open: bool) {
        let of = Of::Clone(a.key.clone());
        if self.git.sync.busy(&of) {
            return self.toast(trf!("{name} is being cloned already", name = a.name), false);
        }
        let name = file_name(&to);
        let (id, stop, tell, busy) = self.begin(trf!("Cloning {name}", name = name), of, false);
        let (from, at) = (a.clone(), to.clone());
        let job = move || {
            let _busy = busy.wait();
            // another window may be at it
            let Some(_mine) = git::claim(&from.key) else { return None };
            let done = program.clone_to(&from.url, &at, &stop, tell);
            if done.is_ok() {
                git::remember(&at, &from.key);
            }
            Some(done)
        };
        self.aside("git-clone", job, move |app, done| {
            app.git.sync.end(id);
            match done {
                None => app.toast(trf!("{name} is being cloned already", name = a.name), false),
                Some(Ok(())) if open || app.settings.activity => {
                    app.went(Some(id), I_BRANCH, trf!("{name} is cloned", name = name), Some(to.clone()));
                    if open {
                        app.acts.push(Act::NavigateNewTab(Loc::Dir(to)));
                    }
                }
                Some(Ok(())) => {
                    let n = app.note(trf!("{name} is cloned", name = name), "");
                    (n.open, n.until) = (Some(to), Some(Instant::now() + Duration::from_secs(20)));
                }
                Some(Err(why)) => app.git_stopped(trf!("{name} wasn't cloned", name = name), why, Again::Clone(a, to, open)),
            }
        });
    }

    fn clone_window(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.git.sync.cloning.take() else { return };
        if c.clipboard.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
            c.clipboard = None;
        } else if c.clipboard.is_some() {
            // anything else on the clipboard stays out of the field
            let got = ctx.input_mut(|i| {
                let at = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_)))?;
                if let egui::Event::Paste(t) = i.events.remove(at) { Some(t) } else { None }
            });
            if let Some(t) = got {
                c.clipboard = None;
                if let (true, Some(a)) = (c.url.is_empty(), self.repository_at(&t)) {
                    c.url = a.url;
                }
            }
        }
        let read = Address::read(&c.url);
        if let (Ok(a), false) = (&read, c.named) {
            c.name.clone_from(&a.name);
        }
        let folder = c.folder.clone().unwrap_or_else(|| read.as_ref().map_or_else(|_| self.projects_folder(), |a| self.settings.clone_folder(self.home().as_deref(), a)));
        let bad_name = !c.name.is_empty() && !is_a_name(&c.name);
        let to = folder.join(&c.name);
        if read.is_ok() && !c.name.is_empty() && !bad_name && c.looked.as_ref().is_none_or(|(p, _)| *p != to) {
            c.looked = Some((to.clone(), None));
            let at = to.clone();
            self.away(&to, "git-target", move || (at.symlink_metadata().is_ok(), at), |app, (there, at)| {
                if let Some((_, l)) = app.git.sync.cloning.as_mut().and_then(|c| c.looked.as_mut()).filter(|(p, _)| *p == at) {
                    *l = Some(there);
                }
            });
        }
        let taken = c.looked.as_ref().is_some_and(|(p, l)| *p == to && *l == Some(true));
        let free = c.looked.as_ref().is_some_and(|(p, l)| *p == to && *l == Some(false));
        let (mut go, mut cancel, mut pick) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("clone")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(360.0, 560.0));
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            ui.label(egui::RichText::new(tr("Clone repository")).size(16.0).strong());
            if let (true, Ok(a)) = (c.web, &read) {
                ui.add_space(6.0);
                ui.label(trf!("A website asks for this. Daleris hasn't met the server {host} before, so only go on if you know it.", host = a.host));
            }
            ui.add_space(12.0);
            let label_w = [tr("Address"), tr("Folder"), tr("Name")].iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
            let line = |ui: &mut Ui, label: &str, control: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(vec2(label_w - 8.0, by_look(30.0, 32.0)), Sense::hover());
                    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                    control(ui);
                });
                ui.add_space(4.0);
            };
            let field = |ui: &mut Ui, text: &mut String, name: &str, bad: Option<&str>| {
                let mut edit = egui::TextEdit::singleline(text).desired_width(ui.available_width()).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER);
                if bad.is_some() {
                    edit = edit.text_color(WARN());
                }
                let r = ui.add(edit);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                match bad {
                    Some(why) => r.on_hover_text(why),
                    None => r,
                }
            };
            line(ui, tr("Address"), &mut |ui| {
                let bad = read.as_ref().err().filter(|_| !c.url.trim().is_empty()).map(|b| b.words());
                let r = field(ui, &mut c.url, tr("Address"), bad);
                if std::mem::take(&mut c.focus) {
                    r.request_focus();
                }
            });
            line(ui, tr("Folder"), &mut |ui| {
                let name = truncated(ui, &file_name(&folder), FontId::proportional(13.5), TEXT(), ui.available_width() - 60.0);
                let name = name.rows.first().map(|r| r.text()).unwrap_or_default();
                pick = button(ui, Some(I_FOLDER), &name, true).on_hover_text(folder.display().to_string()).clicked();
            });
            line(ui, tr("Name"), &mut |ui| {
                let why = if bad_name { Some(tr("A folder can't have this name")) } else { taken.then_some(tr("There's something with this name in the folder already")) };
                if field(ui, &mut c.name, tr("Name"), why).changed() {
                    c.named = !c.name.is_empty();
                }
            });
            ui.add_space(10.0);
            let ready = read.is_ok() && free;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                // one that comes up by itself isn't said yes to with a key that was meant for something else
                let enter = !c.open && enter_says_yes(ui);
                go = ui.add_enabled(ready, primary_button(tr("Clone"), ready)).clicked() || (ready && enter);
            });
        });
        if let (true, Ok(a)) = (go, read) {
            let open = c.open;
            return self.with_git(move |app, program| app.clone_now(program, a, to, open));
        }
        if cancel || modal.should_close() {
            return;
        }
        self.git.sync.cloning = Some(c);
        if pick {
            self.pick_folder(|app, p| {
                if let Some(c) = &mut app.git.sync.cloning {
                    c.folder = Some(p);
                }
            });
        }
    }

    // ------------------------------------------------------------------ questions and answers

    pub(super) fn git_dialogs(&mut self, ctx: &egui::Context) {
        self.clone_window(ctx);
        self.git_question(ctx);
        self.git_note(ctx);
    }

    fn git_question(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.git.sync.ask.take() else { return };
        let (mut yes, mut no) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("git_question")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(320.0, 460.0));
            let title = |ui: &mut Ui, s: String| {
                ui.label(egui::RichText::new(s).size(16.0).strong());
                ui.add_space(6.0);
            };
            let ready = match &ask {
                Ask::Host { host, key, .. } => {
                    title(ui, trf!("First time at {host}", host = host));
                    ui.label(tr("SSH hasn't connected to this server before. This is how it identifies itself. Its website or whoever runs it can say whether that's right."));
                    ui.add_space(8.0);
                    code_box(ui, |ui| match key {
                        Some(k) => drop(ui.label(egui::RichText::new(&k.print).monospace().size(12.0))),
                        None => {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                            chrome::shimmer(ui, Rect::from_center_size(r.center(), vec2(160.0, 3.0)));
                        }
                    });
                    key.is_some()
                }
                Ask::Programs { asks, .. } => {
                    title(ui, tr("This repository has its own way to the server").into());
                    ui.label(tr("Its settings decide which programs Git starts to sign in and to connect, or which server it really is. Only say yes if you know where the repository is from."));
                    ui.add_space(8.0);
                    git_ui::programs_box(ui, asks);
                    true
                }
                Ask::Delete { title: name, branch, .. } => {
                    title(ui, tr("Delete this stash?").into());
                    ui.label(trf!("{name}, from {branch}. The changes in it are gone then. This can't be undone.", name = name, branch = branch));
                    true
                }
            };
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                no = ui.add(secondary_button(tr("Cancel"))).clicked();
                let label = match ask {
                    Ask::Host { .. } => tr("Trust this server"),
                    Ask::Programs { .. } => tr("Trust this repository"),
                    Ask::Delete { .. } => tr("Delete"),
                };
                let mut go = primary_button(label, ready);
                if matches!(ask, Ask::Delete { .. }) {
                    go.0 = go.0.fill(DANGER());
                }
                yes = ui.add_enabled(ready, go).clicked();
            });
        });
        if no || modal.should_close() {
            return;
        }
        if !yes {
            self.git.sync.ask = Some(ask);
            return;
        }
        match ask {
            Ask::Host { host, key: Some(key), again } => {
                self.git.sync.hosts.push(host);
                self.aside("git-host", move || key.trust(), move |app, done| match done {
                    Ok(()) => app.git_again(again),
                    Err(e) => drop(app.note(tr("The server's key couldn't be kept"), e.to_string())),
                });
            }
            Ask::Host { .. } => {}
            Ask::Delete { top, id, .. } => self.git_stash(top, Aside::Delete(id)),
            Ask::Programs { top, asks, again } => {
                self.settings.git_trusted.insert(net_key(&top), esc(Path::new(&git::trust(&asks))));
                self.save_settings();
                self.git_again(again);
            }
        }
    }

    fn git_note(&mut self, ctx: &egui::Context) {
        let Some(n) = &self.git.sync.note else { return };
        if let Some(until) = n.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.git.sync.note = None;
                return;
            }
            ctx.request_repaint_after(left);
        }
        let (mut close, mut open) = (false, None);
        egui::Area::new(egui::Id::unique("git_note")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -42.0)).show(ctx, |ui| {
            egui::Frame::new().fill(RAISED()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(R_CARD()).inner_margin(14).show(ui, |ui| {
                ui.set_width(360.0_f32.min(ctx.content_rect().width() - 60.0));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.label(egui::RichText::new(&n.title).strong());
                if !n.text.is_empty() {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| ui.label(&n.text));
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for (label, tip, way) in &n.ways {
                        if button(ui, None, label, true).on_hover_text(*tip).clicked() {
                            open = Some(Act::Git(way.clone()));
                        }
                    }
                    if let Some(p) = &n.open {
                        if button(ui, Some(I_FOLDER), tr("Open"), true).clicked() {
                            open = Some(Act::NavigateNewTab(Loc::Dir(p.clone())));
                        }
                    }
                    if let Some((label, url)) = n.link {
                        if button(ui, Some(I_WEB), label, true).clicked() {
                            shell::open_url(url);
                            close = true;
                        }
                    }
                    close |= button(ui, None, tr("Close"), true).clicked();
                });
            });
        });
        if close || open.is_some() {
            self.git.sync.note = None;
            self.acts.extend(open);
        }
    }

    // ------------------------------------------------------------------ the server, and branches

    fn trusted(&self, top: &Path) -> (Option<String>, Option<String>) {
        let of = |k: String| self.settings.git_trusted.get(&k).map(|t| unesc(t).to_string_lossy().into_owned());
        (of(esc(top)), of(net_key(top)))
    }

    /// `around`: a pull for which what's changed goes into a stash, and out of it again.
    pub(super) fn git_step(&mut self, top: PathBuf, what: Step, quiet: bool, around: bool) {
        let of = Of::Repo(top.clone());
        let Some(program) = self.git_program().filter(|_| !self.git.sync.busy(&of)) else { return };
        let name = file_name(&top);
        let (label, title) = match what {
            Step::Fetch => (trf!("Fetching {name}", name = name), tr("Nothing was fetched")),
            Step::Pull => (trf!("Pulling {name}", name = name), tr("Not pulled")),
            Step::Push => (trf!("Pushing {name}", name = name), tr("Not pushed")),
        };
        let (own, net) = self.trusted(&top);
        let (id, stop, tell, busy) = self.begin(label, of, quiet);
        if let Some(j) = self.git.sync.jobs.last_mut() {
            j.gives_way = quiet;
        }
        let at = top.clone();
        let job = move || {
            let _busy = busy.wait();
            if around {
                return program.pull_around(&at, own.as_deref(), net.as_deref(), &stop, tell);
            }
            program.step(&at, what, own.as_deref(), net.as_deref(), quiet, &stop, tell).map(|()| None)
        };
        self.aside("git-step", job, move |app, done| {
            app.git.sync.end(id);
            app.git_changed(&top);
            app.git.sync.next_fetch.insert(top.clone(), Instant::now() + if done.is_ok() || (quiet && done == Err(Stop::Ended)) { EACH } else { AFTER_FAIL });
            if done.is_ok() && !quiet {
                let title = match what {
                    Step::Fetch => trf!("{name} fetched", name = name),
                    Step::Pull => trf!("{name} pulled", name = name),
                    Step::Push => trf!("{name} pushed", name = name),
                };
                app.went(Some(id), I_BRANCH, title, Some(top.clone()));
            }
            match done {
                Ok(None) => {}
                Ok(Some(s)) => app.git_say(s),
                Err(why) if quiet => log::debug!("nothing fetched for {}: {why:?}", crate::logging::private(&top)),
                Err(why) => app.git_stopped(title.into(), why, Again::Step(top, what, around)),
            }
        });
    }

    /// Fetches by itself now and then, where that's switched on. Called for the repositories on screen.
    pub(super) fn git_fetch_by_itself(&mut self, ctx: &egui::Context, top: &Path) {
        if !self.settings.git_fetch || !self.was_focused || self.git.sync.jobs.iter().any(|j| matches!(&j.of, Of::Repo(t) if t == top)) {
            return;
        }
        let left = self.git.sync.next_fetch.get(top).map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()));
        if left.is_zero() {
            self.git_step(top.to_path_buf(), Step::Fetch, true, false);
        } else {
            ctx.request_repaint_after(left);
        }
    }

    pub(super) fn git_switch(&mut self, top: PathBuf, to: To, changes: Changes) {
        let of = Of::Repo(top.clone());
        let Some(program) = self.git_program().filter(|_| !self.git.sync.busy(&of)) else { return };
        let (To::New(name) | To::Branch(Branch { name, .. })) = &to;
        let name = git::plain(name);
        let (own, net) = self.trusted(&top);
        // not ended halfway, so nothing to stop
        let (id, _, _, busy) = self.begin(trf!("Switching to {branch}", branch = name), of, true);
        let (at, goal) = (top.clone(), to.clone());
        let job = move || {
            let _busy = busy.wait();
            program.switch_with(&at, &goal, changes, own.as_deref(), net.as_deref())
        };
        self.aside("git-switch", job, move |app, done| {
            app.git.sync.end(id);
            app.git_changed(&top);
            match done {
                Ok(None) => {}
                Ok(Some(s)) => app.git_say(s),
                Err(why) => app.git_stopped(trf!("Not switched to {branch}", branch = name), why, Again::Switch(top, to, changes)),
            }
        });
    }

    /// Asks for the branches of a repository, once for each look at it.
    pub(super) fn git_branches(&mut self, top: &Path, known: &Arc<git::Known>, look: &Arc<git::Status>) {
        let m = &mut self.git.sync.menu;
        if m.is_of(top, look) {
            return;
        }
        // those of the same one stay until the new ones are here
        if m.of.as_ref().is_none_or(|o| o.0 != top) {
            m.all = None;
        }
        let (top, look) = (top.to_path_buf(), look.clone());
        m.of = Some((top.clone(), look.clone()));
        let Some(program) = self.git_program() else { return };
        let known = known.clone();
        self.aside("git-branches", move || program.branches(&known).unwrap_or_default(), move |app, all| {
            let m = &mut app.git.sync.menu;
            if m.is_of(&top, &look) {
                m.all = Some(all);
            }
        });
    }

    /// The menu of the branch: its stashes, the branches with a field to find or name one, and what there is to do with the
    /// server. False when it shows something about a stash instead.
    pub(super) fn branch_menu(&mut self, ui: &mut Ui, top: &Path, known: &Arc<git::Known>, status: &git::Status) -> bool {
        let head = &status.head;
        const ROW: f32 = 28.0;
        ui.set_width(300.0_f32.min(ui.ctx().content_rect().width() - 40.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        let now = ui.ctx().cumulative_frame_nr();
        let busy = self.git.sync.busy(&Of::Repo(top.to_path_buf()));
        let m = &mut self.git.sync.menu;
        let fresh = m.seen + 1 < now;
        m.seen = now;
        if fresh {
            (m.text, m.at, m.page) = (String::new(), None, stash::Page::default());
        }
        if self.stash_page(ui, top, known, status, busy) {
            return false;
        }
        let above = self.stash_lines(ui, known, status, busy);
        let m = &mut self.git.sync.menu;
        let mut act = None;

        let r = ui.add(egui::TextEdit::singleline(&mut m.text).hint_text(tr("Find or name a branch")).desired_width(f32::INFINITY).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Find or name a branch")));
        if fresh || !ui.ctx().egui_wants_keyboard_input() {
            r.request_focus();
        }
        if r.changed() {
            m.at = (!m.text.trim().is_empty()).then_some(0);
        }
        ui.add_space(4.0);
        let typed = m.text.trim().to_string();
        let part = typed.to_lowercase();
        let empty = Vec::new();
        let all = m.all.as_ref().unwrap_or(&empty);
        // the one that's checked out comes first, or it's hard to find among many
        let is_current = |b: &&Branch| b.remote.is_none() && head.branch.as_ref() == Some(&b.name);
        let sorted = all.iter().filter(is_current).chain(all.iter().filter(|b| !is_current(b)));
        let mut found: Vec<&Branch> = sorted.filter(|b| b.name.to_lowercase().contains(&part)).collect();
        found.sort_by_cached_key(|b| how_far(&b.name, &typed));
        let mut lines: Vec<To> = found.into_iter().cloned().map(To::Branch).collect();
        if !typed.is_empty() && !all.iter().any(|b| b.name == typed) {
            lines.push(To::New(typed.clone()));
        }
        let moved = ui.input(|i| i.num_presses(Key::ArrowDown) as i32 - i.num_presses(Key::ArrowUp) as i32);
        if moved != 0 {
            m.at = Some(m.at.map_or(0, |a| (a as i32 + moved).max(0) as usize));
        }
        m.at = m.at.map(|a| a.min(lines.len().saturating_sub(1)));
        if enter_says_yes(ui) && !busy {
            act = m.at.and_then(|a| lines.get(a)).cloned();
        }
        // as high as with all of them, so that nothing moves while they get fewer, with room for a new one
        // as far as the window has room below the ribbon bar for the rest of the menu too
        let room = ((ui.ctx().content_rect().height() - 385.0 - above) / ROW).clamp(2.0, 9.0) as usize;
        let high = ROW * (all.len() + 1).min(room) as f32;
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), high));
        ui.allocate_rect(area, Sense::hover());
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
        if m.all.is_none() {
            chrome::shimmer(&inner, Rect::from_center_size(area.center(), vec2(160.0, 3.0)));
        }
        let mut list = egui::ScrollArea::vertical().id_salt("branches").auto_shrink([false, false]);
        if fresh {
            list = list.vertical_scroll_offset(0.0);
        } else if let (true, Some(at)) = (moved != 0, m.at) {
            list = list.vertical_scroll_offset((at as f32 * ROW - high / 2.0).max(0.0));
        }
        list.show_rows(&mut inner, ROW, lines.len(), |ui, range| {
            for i in range {
                let (glyph, label, right, tip) = match &lines[i] {
                    To::New(n) => (I_ADD, trf!("New branch {name}", name = n), String::new(), tr("From what's checked out now")),
                    To::Branch(Branch { name, remote: None }) if head.branch.as_ref() == Some(name) => (I_CHECK, git::plain(name), String::new(), tr("Checked out now")),
                    To::Branch(Branch { name, remote: None }) => (" ", git::plain(name), String::new(), ""),
                    To::Branch(Branch { name, remote: Some(r) }) => (I_CLOUD, git::plain(name), git::plain(r), tr("Only on the server. Switching to it makes one here that follows it.")),
                };
                let current = glyph == I_CHECK;
                if menu_line(ui, glyph, &label, &right, !busy, m.at == Some(i), tip).clicked() && !busy {
                    act = Some(lines[i].clone());
                    if current {
                        ui.close();
                    }
                }
            }
        });
        // the one that's there already
        let act = act.filter(|a| !matches!(a, To::Branch(Branch { name, remote: None }) if head.branch.as_ref() == Some(name)));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);

        let remote = known.remote(head.branch.as_deref()).map(git::plain);
        let count = |n: u32| if n > 0 { fmt_count(n as usize) } else { String::new() };
        let up = head.upstream.as_deref().map(git::plain);
        let no_server = || tr("This repository isn't connected to a server").to_string();
        let steps = [
            (Step::Fetch, I_REFRESH, tr("Fetch"), String::new(), remote.is_some(), remote.as_ref().map_or_else(no_server, |r| trf!("Looks for what's new on {remote}. Your files stay as they are.", remote = r))),
            (
                Step::Pull,
                I_DOWN,
                tr("Pull"),
                count(head.behind),
                remote.is_some() && up.is_some() && head.branch.is_some(),
                match &up {
                    _ if remote.is_none() => no_server(),
                    None => tr("The server has no such branch yet").into(),
                    Some(u) if head.behind > 0 => trn!(head.behind as usize, "{n} commit in {branch} that isn't here", "{n} commits in {branch} that aren't here", branch = u),
                    Some(u) => trf!("Gets what's new in {branch}", branch = u),
                },
            ),
            (
                Step::Push,
                I_UP,
                tr("Push"),
                count(head.ahead),
                remote.is_some() && head.branch.is_some() && head.commit.is_some() && (up.is_none() || head.ahead > 0),
                match (&up, &remote) {
                    (_, None) => no_server(),
                    _ if head.branch.is_none() => tr("No branch is checked out").into(),
                    _ if head.commit.is_none() => tr("There's no commit here yet").into(),
                    (None, Some(r)) => trf!("The server has no such branch yet. This makes {branch} on {remote}, with all that's in it.", branch = head.name(), remote = r),
                    (Some(u), _) if head.ahead > 0 => trn!(head.ahead as usize, "{n} commit that {branch} doesn't have", "{n} commits that {branch} doesn't have", branch = u),
                    (Some(u), _) => trf!("{branch} has all there is here", branch = u),
                },
            ),
        ];
        for (step, glyph, label, right, on, tip) in steps {
            let on = on && !busy;
            if menu_line(ui, glyph, label, &right, on, false, &tip).clicked() && on {
                self.acts.push(Act::Git(Do::Step(top.to_path_buf(), step)));
                ui.close();
            }
        }
        if let Some(to) = act {
            let changes = if self.settings.git_stay { Changes::WithBranch } else { Changes::Stay };
            self.acts.push(Act::Git(Do::Switch(top.to_path_buf(), to, changes)));
            ui.close();
        }
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        true
    }
}

/// What a yes to a repository's own way to the server is kept under. `esc` leaves no such line in a path.
fn net_key(top: &Path) -> String {
    format!("{}|net", esc(top))
}

/// The box for what's to be read letter by letter.
pub(super) fn code_box<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal().code_bg)
        .corner_radius(by_look(6, 8))
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A line of the branch menu, like `menu_item`, that can be off, lit by the keyboard, and cut off where it's too long.
fn menu_line(ui: &mut Ui, glyph: &'static str, label: &str, right: &str, on: bool, lit: bool, tip: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), by_look(28.0, 32.0)), if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, label));
    if on && (resp.hovered() || resp.has_focus() || lit) {
        ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), if lit { SEL() } else { HOVER() });
    }
    let (strong, weak) = if on { (TEXT(), DIM()) } else { (OFF(), OFF()) };
    live::on(&resp, || command(ui.painter(), r.left_center() + vec2(14.0, 0.0), glyph, 14.0, weak, on));
    let mut end = r.right() - 10.0;
    if !right.is_empty() {
        let g = truncated(ui, right, FontId::proportional(12.0), weak, r.width() / 3.0);
        end -= g.size().x;
        ui.painter().galley(pos2(end, r.center().y - g.size().y / 2.0), g, weak);
        end -= 10.0;
    }
    let g = truncated(ui, label, FontId::proportional(13.5), strong, end - r.left() - 32.0);
    let cut = g.elided;
    ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, strong);
    match (cut, tip.is_empty()) {
        (false, true) => resp,
        (true, true) => resp.on_hover_text(label),
        (false, false) => resp.on_hover_text(tip),
        (true, false) => resp.on_hover_text(format!("{label}\n{tip}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_clone_goes() {
        let mut s = Settings::defaults();
        let home = Path::new("/home/me");
        let a = Address::read("ssh://git@git.example.org:2222/group/sub/name.git").unwrap();
        assert!(!s.git_sorted && !s.git_fetch && !s.git_stay, "off to begin with");
        assert_eq!(s.clone_folder(Some(home), &a), home.join("Projects"));
        assert!(s.set_value("git_sorted", "1"));
        assert_eq!(s.clone_folder(Some(home), &a), home.join("Projects/git.example.org/group/sub"));
        for (name, fine) in [("name", true), (".github", true), ("a.b-c_d", true), ("", false), (".", false), ("..", false), (".git", false), ("a/b", false), ("a\\b", false), ("a:b", false), ("nul", false), ("end.", false)] {
            assert_eq!(is_a_name(name), fine, "{name:?}");
        }
    }

    #[test]
    fn the_name_that_was_typed_comes_first() {
        let sorted = |typed: &str| {
            let mut all = ["fix-main-menu", "main-old", "Main", "main"];
            all.sort_by_cached_key(|b| how_far(b, typed));
            all
        };
        assert_eq!(sorted("main"), ["main", "Main", "main-old", "fix-main-menu"]);
        assert_eq!(sorted("MAIN"), ["Main", "main", "main-old", "fix-main-menu"]);
        assert_eq!(sorted("mai"), ["main-old", "Main", "main", "fix-main-menu"], "the rest stays by date");
    }

    #[test]
    fn a_later_look_is_never_taken_for_the_one_the_list_is_of() {
        let top = Path::new("/srv/a");
        let mut look = Arc::new(git::Status::default());
        for _ in 0..50 {
            let m = BranchMenu { of: Some((top.to_path_buf(), look.clone())), ..Default::default() };
            assert!(m.is_of(top, &look) && !m.is_of(Path::new("/srv/b"), &look));
            // as each look at the repository does
            for _ in 0..3 {
                look = Arc::new(git::Status::default());
                assert!(!m.is_of(top, &look));
            }
        }
    }

    #[test]
    fn a_fetch_nobody_asked_for_gives_way() {
        let of = |p: &str| Of::Repo(p.into());
        let job = |id: u64, p: &str, gives_way: bool| Job { id, label: String::new(), of: of(p), quiet: true, gives_way, stop: Default::default(), told: Default::default(), busy: Default::default() };
        let mut s = Sync { jobs: vec![job(1, "/a", true), job(2, "/b", true), job(3, "/c", false)], ..Default::default() };
        assert_eq!(["/a", "/b", "/c"].map(|p| s.busy(&of(p))), [false, false, true]);
        let (stop, theirs) = (s.jobs[0].stop.clone(), s.jobs[0].busy.clone());
        let before = s.make_way(&of("/a"));
        assert!(stop.load(Ordering::Relaxed) && s.make_way(&of("/c")).is_empty());
        assert_eq!(s.jobs.iter().map(|j| (j.id, j.stop.load(Ordering::Relaxed))).collect::<Vec<_>>(), [(2, false), (3, false)]);
        // nothing begins before it has ended
        let ended = Arc::new(AtomicBool::new(false));
        let e = ended.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            e.store(true, Ordering::Relaxed);
            drop(theirs);
        });
        Turn { busy: Arc::new(()), before }.wait();
        assert!(ended.load(Ordering::Relaxed));
        t.join().unwrap();
    }

    #[test]
    fn a_server_said_in_the_browser_goes_on_the_list() {
        let mut s = Settings::defaults();
        assert!(s.add_git_server("git.example.org", "forgejo") && !s.add_git_server("git.example.org", "forgejo"));
        assert!(s.add_git_server("git.example.org", "gitlab") && !s.add_git_server("x.example", "nonsense") && !s.add_git_server("", "gitlab"));
        assert_eq!(s.git_servers, [("git.example.org".to_string(), Some(Kind::GitLab))]);
        let all = known_servers(&s);
        assert_eq!((all.len(), all[0].1, all[1].clone()), (4, Kind::GitLab, ("github.com".to_string(), Kind::GitHub)));
    }

    #[test]
    fn a_yes_to_the_way_is_apart_from_one_to_the_programs() {
        let mut s = Settings::defaults();
        let top = Path::new("/srv/a|b");
        let asks = git::trust(&[("core.sshcommand".into(), "x \"y\"\tz".into())]);
        s.git_trusted.insert(net_key(top), esc(Path::new(&asks)));
        let back = Settings::load_from(Some(s.body()));
        assert_eq!(back.git_trusted.get(&net_key(top)).map(|t| unesc(t).to_string_lossy().into_owned()), Some(asks));
        assert!(!back.git_trusted.contains_key(&esc(top)));
    }
}
