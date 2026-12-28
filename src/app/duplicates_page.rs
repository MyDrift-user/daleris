//! The Duplicates tab: the folders looked through, and the files in them that are the same, with a tick for each that
//! goes to the Recycle Bin or Trash. How they're found is in `crate::duplicates`.
//!
//! One copy of each always stays: the last one without a tick can't be given one, and right before anything goes, the
//! ones that stay are looked at again, see `crate::duplicates::last_look`.

use super::menu::{MEntry, G_ORG};
use super::ops::{file_name, Erase};
use super::settings_page::{self, button};
use super::*;
use crate::duplicates::{self, Found, Keep, Place, Plan, Scan, Stage};

const HEAD: f32 = 38.0;
const ITEM: f32 = 46.0;

struct Item {
    f: Found,
    tick: bool,
    /// on its way out
    leaving: bool,
    gone: bool,
}

impl Item {
    fn stays(&self) -> bool {
        !self.tick && !self.leaving && !self.gone
    }
}

type Same = Vec<Item>;

/// How many of a group are still there.
fn there(g: &Same) -> usize {
    g.iter().filter(|i| !i.gone).count()
}

/// What a group takes up more than it has to.
fn spare(g: &Same) -> u64 {
    g.first().map_or(0, |i| i.f.size) * (there(g) as u64).saturating_sub(1)
}

/// Whether one can have a tick: only while another one stays.
fn may_tick(g: &Same, at: usize) -> bool {
    g.iter().enumerate().any(|(k, i)| k != at && i.stays())
}

fn choose(g: &mut Same, keep: &Keep) {
    let there: Vec<usize> = (0..g.len()).filter(|&i| !g[i].gone && !g[i].leaving).collect();
    let files: Vec<Found> = there.iter().map(|&i| g[i].f.clone()).collect();
    for (i, go) in there.into_iter().zip(duplicates::to_go(&files, keep)) {
        g[i].tick = go;
    }
}

enum Line {
    Head(usize),
    File(usize, usize),
}

/// Of what's shown, for the bottom bar and the button.
#[derive(Default, Clone, Copy)]
struct Sums {
    groups: usize,
    spare: u64,
    ticked: usize,
    size: u64,
}

#[derive(Default)]
pub(super) struct DuplicatesView {
    folders: Vec<PathBuf>,
    scan: Option<Scan>,
    groups: Vec<Same>,
    /// what of them is shown, and the search text that was made for
    lines: Vec<Line>,
    made_for: Option<String>,
    sums: Sums,
    keep: Option<Keep>,
    /// the one that's selected
    at: Option<PathBuf>,
    /// bring it into view
    scroll: bool,
    /// clicked, and shown in its folder unless a second click makes it a double-click
    clicked: Option<(PathBuf, Instant)>,
    /// some are on their way out. Until that's over nothing else goes: what stays could be what's going.
    moving: bool,
    /// the job that deletes for good, where there's no bin
    job: Option<(u64, Vec<PathBuf>)>,
}

impl DuplicatesView {
    fn all(&mut self) -> impl Iterator<Item = &mut Item> {
        self.made_for = None;
        self.groups.iter_mut().flatten()
    }

    /// What the search found since the last frame.
    fn take(&mut self) {
        let new = self.scan.as_ref().map(Scan::take).unwrap_or_default();
        if new.is_empty() {
            return;
        }
        for g in new {
            let mut g: Same = g.into_iter().map(|f| Item { f, tick: false, leaving: false, gone: false }).collect();
            if let Some(keep) = &self.keep {
                choose(&mut g, keep);
            }
            self.groups.push(g);
        }
        self.groups.sort_by_key(|g| std::cmp::Reverse(g[0].f.size * (g.len() as u64 - 1)));
        self.made_for = None;
    }

    /// The lines to show: whole groups, with one in them that `query` is about.
    fn lay_out(&mut self, query: &str) {
        if self.made_for.as_deref() == Some(query) {
            return;
        }
        let low = query.to_lowercase();
        let words: Vec<&str> = low.split_whitespace().collect();
        let about = |i: &Item| words.is_empty() || { let p = i.f.path.to_string_lossy().to_lowercase(); words.iter().all(|w| p.contains(w)) };
        self.lines.clear();
        self.sums = Sums::default();
        for (n, g) in self.groups.iter().enumerate() {
            if there(g) < 2 || !g.iter().any(|i| !i.gone && about(i)) {
                continue;
            }
            self.lines.push(Line::Head(n));
            self.lines.extend((0..g.len()).filter(|&i| !g[i].gone).map(|i| Line::File(n, i)));
            let ticked = g.iter().filter(|i| i.tick && !i.leaving && !i.gone).count();
            self.sums.groups += 1;
            self.sums.spare += spare(g);
            self.sums.ticked += ticked;
            self.sums.size += ticked as u64 * g[0].f.size;
        }
        self.made_for = Some(query.to_string());
    }

    /// Of what's shown: the ticked ones, each group with those that stay.
    fn plan(&self) -> Plan {
        let part = |l: &Line| {
            let Line::Head(n) = l else { return None };
            let g = &self.groups[*n];
            let go: Vec<Found> = g.iter().filter(|i| i.tick && !i.leaving && !i.gone).map(|i| i.f.clone()).collect();
            let stay: Vec<Found> = g.iter().filter(|i| i.stays()).map(|i| i.f.clone()).collect();
            (!go.is_empty() && !stay.is_empty()).then_some((stay, go))
        };
        self.lines.iter().filter_map(part).collect()
    }

    fn item(&self, path: &Path) -> Option<&Found> {
        self.groups.iter().flatten().map(|i| &i.f).find(|f| f.path == path)
    }

    /// The selected one, as the quick preview takes it.
    pub fn row(&self) -> Option<Row> {
        let f = self.item(self.at.as_ref()?)?;
        let name = file_name(&f.path);
        Some(Row { key: f.path.to_string_lossy().into_owned(), ext: ext_of(&name, false), name, is_dir: false, size: f.size, mtime: f.mtime, ctime: f.mtime, attrs: 0, path: f.path.clone(), folder: None })
    }

    fn running(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| s.progress().stage != Stage::Over)
    }

    fn places(&self) -> String {
        self.folders.iter().map(|f| Loc::Dir(f.clone()).title()).collect::<Vec<_>>().join(", ")
    }

    /// For the activity center: what's looked through, and how far that is.
    pub fn under_way(&self) -> Option<(String, duplicates::Progress)> {
        let p = self.scan.as_ref()?.progress();
        (p.stage != Stage::Over).then(|| (trf!("Looking for duplicates in {folder}", folder = self.places()), p))
    }

    pub fn stop(&self) {
        self.scan.iter().for_each(Scan::cancel);
    }

    /// What a search that went to its end found, in a few words.
    pub fn found(&mut self) -> Option<String> {
        self.scan.as_ref().filter(|s| !s.stopped())?;
        self.take();
        let n = self.groups.iter().filter(|g| there(g) > 1).count();
        Some(if n == 0 { trf!("No duplicates in {folder}", folder = self.places()) } else { trn!(n, "{n} file with duplicates in {folder}", "{n} files with duplicates in {folder}", folder = self.places()) })
    }
}

/// Whether there's something to look through in there: a folder on a disk or a share. On a server Daleris speaks to
/// itself every file would have to be fetched for it, and what goes there is gone for good.
pub(super) fn may_look_in(p: &Path) -> bool {
    !fsx::is_shell(p) && !fsx::is_remote(p) && crate::archive::of(p).is_none() && fsx::is_server_root(p).is_none()
}

impl App {
    /// "Find duplicates" for the right-click menu.
    pub(super) fn duplicates_entry(&self, folders: Vec<PathBuf>) -> Option<MEntry> {
        let fine = self.picker.is_none() && !folders.is_empty() && folders.iter().all(|f| may_look_in(f));
        fine.then(|| MEntry::act("app:duplicates", I_SAME, tr("Find duplicates"), "", G_ORG, Act::Duplicates(folders)))
    }

    /// Looks through these folders, or goes on showing what it found in them.
    pub(super) fn find_duplicates(&mut self, mut folders: Vec<PathBuf>) {
        folders.retain(|f| may_look_in(f));
        let v = &mut self.duplicates;
        if folders.is_empty() || (folders == v.folders && v.scan.is_some()) {
            return;
        }
        v.folders = folders;
        self.look_for_duplicates();
    }

    /// From the beginning, in the folders there are now.
    pub(super) fn look_for_duplicates(&mut self) {
        let places: Vec<Place> = self
            .duplicates
            .folders
            .iter()
            .map(|p| Place { path: p.clone(), lanes: self.lanes_for(p), skip: self.settings.search_skip(&policy::current()).from(std::slice::from_ref(p)) })
            .collect();
        let v = &mut self.duplicates;
        let scan = (!places.is_empty()).then(|| Scan::start(places, self.settings.show_hidden, !self.settings.hides_dotfiles(), self.ctx.clone()));
        *v = DuplicatesView { folders: std::mem::take(&mut v.folders), scan, moving: v.moving, job: v.job.take(), ..Default::default() };
    }

    /// Nothing is kept once the tab is closed. One that another place was opened in still leads back.
    pub(super) fn tend_duplicates(&mut self) {
        let v = &self.duplicates;
        if (v.scan.is_some() || !v.folders.is_empty()) && !self.tabs.iter().any(|t| t.back.iter().chain(&t.fwd).chain([&t.loc]).any(|l| *l == Loc::Duplicates)) {
            self.duplicates = DuplicatesView { moving: v.moving, job: self.duplicates.job.take(), ..Default::default() };
        }
    }

    // ------------------------------------------------------------------ throwing away

    fn recycle_duplicates(&mut self) {
        let plan = self.duplicates.plan();
        let go: HashSet<PathBuf> = plan.iter().flat_map(|(_, go)| go).map(|f| f.path.clone()).collect();
        if go.is_empty() || self.duplicates.moving {
            return;
        }
        // the rule has done its part: one that comes back isn't ticked by it
        (self.duplicates.moving, self.duplicates.keep) = (true, None);
        self.duplicates.all().filter(|i| go.contains(&i.f.path)).for_each(|i| i.leaving = true);
        self.recycle(Vec::new(), Some(plan));
    }

    /// What became of files that were to go to the bin, these or others the list has.
    pub(super) fn duplicates_recycled(&mut self, mut asked: Vec<PathBuf>, left: Vec<PathBuf>, no_bin: &Erase) {
        self.duplicates_left(left);
        if no_bin.copies.is_some() && !no_bin.paths.is_empty() {
            // these are asked about first
            let waits: HashSet<&PathBuf> = no_bin.paths.iter().collect();
            asked.retain(|p| !waits.contains(p));
        } else if no_bin.copies.is_some() {
            self.duplicates.moving = false;
        }
        self.look_at_duplicates(asked);
    }

    /// Deletes duplicates for good, where there's no bin and the person said yes. That can have taken any time, so the
    /// copies that stay are looked at once more.
    pub(super) fn erase_duplicates(&mut self, mut erase: Erase) {
        let plan = duplicates::only(&erase.copies.take().unwrap_or_default(), &erase.paths);
        self.aside("duplicates-check", move || duplicates::last_look(&plan), move |app, (may, left)| {
            app.duplicates_left(left);
            if let Some((_, free)) = &mut erase.server {
                free.retain(|p| may.contains(p));
            }
            erase.paths = may.clone();
            let job = if may.is_empty() { None } else { app.erase(erase) };
            match job {
                Some(id) => app.duplicates.job = Some((id, may)),
                None => app.duplicates_over(may),
            }
        });
    }

    /// A job is done, or with None all of them, as the process that does them is gone.
    pub(super) fn duplicates_erased(&mut self, id: Option<u64>) {
        if let Some((_, paths)) = self.duplicates.job.take_if(|j| id.is_none_or(|id| id == j.0)) {
            self.duplicates_over(paths);
        }
    }

    /// Nothing is on its way out any more.
    pub(super) fn duplicates_over(&mut self, paths: Vec<PathBuf>) {
        self.duplicates.moving = false;
        self.look_at_duplicates(paths);
    }

    /// Files that didn't go, as they or the copies that were to stay aren't what they were.
    fn duplicates_left(&mut self, left: Vec<PathBuf>) {
        if left.is_empty() {
            return;
        }
        let n = left.len();
        self.toast(trn!(n, "{n} file was left alone: it changed since it was compared, or its copy did", "{n} files were left alone: they changed since they were compared, or their copies did"), true);
        let paths: HashSet<&PathBuf> = left.iter().collect();
        self.duplicates.all().filter(|i| paths.contains(&i.f.path)).for_each(|i| i.tick = false);
        self.look_at_duplicates(left);
    }

    /// Looks which of these are still there, of those the list has.
    fn look_at_duplicates(&mut self, paths: Vec<PathBuf>) {
        let known: HashSet<&PathBuf> = self.duplicates.groups.iter().flatten().map(|i| &i.f.path).collect();
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| known.contains(p)).collect();
        if paths.is_empty() {
            return;
        }
        let look = move || paths.into_iter().map(|p| { let gone = std::fs::symlink_metadata(&p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound); (p, gone) }).collect::<HashMap<_, _>>();
        self.aside("duplicates-look", look, |app, seen| {
            for i in app.duplicates.all() {
                if let Some(&gone) = seen.get(&i.f.path) {
                    // one that came back starts without a tick
                    i.tick &= !gone && !i.gone;
                    (i.gone, i.leaving) = (gone, false);
                }
            }
        });
    }

    /// Something was taken back, maybe one of those that went.
    pub(super) fn duplicates_back(&mut self) {
        let gone = self.duplicates.groups.iter().flatten().filter(|i| i.gone).map(|i| i.f.path.clone()).collect();
        self.look_at_duplicates(gone);
    }

    // ------------------------------------------------------------------ the tab

    pub(super) fn duplicates_ui(&mut self, ui: &mut Ui, t: &mut Tab) {
        self.duplicates.take();
        self.duplicates.lay_out(t.query.trim());
        if self.duplicates.running() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        self.show_clicked(ui);
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 4, top: 12, bottom: 0 }).show(ui, |ui| {
            self.duplicates_bar(ui);
            ui.add_space(8.0);
            self.duplicates_folders(ui);
            self.duplicates_progress(ui);
            if self.duplicates.lines.is_empty() {
                let v = &self.duplicates;
                let text = if v.folders.is_empty() {
                    tr("Add a folder to look for duplicates in it.")
                } else if v.running() {
                    tr("Looking for duplicates.")
                } else if v.sums.groups == 0 && t.query.trim().is_empty() {
                    tr("No duplicates here.")
                } else {
                    tr("No duplicate like that.")
                };
                let r = ui.available_rect_before_wrap();
                ui.painter().text(pos2(r.center().x, r.top() + 60.0), Align2::CENTER_CENTER, text, FontId::proportional(13.5), DIM());
                return;
            }
            self.duplicates_list(ui);
        });
    }

    fn duplicates_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // as far from the edge as the rows under it
            let room = ui.available_width() - 12.0;
            let running = self.duplicates.running();
            let again = if running { (I_STOP, tr("Stop")) } else { (I_REFRESH, tr("Search again")) };
            let bin = if cfg!(windows) { tr("Move to the Recycle Bin") } else { tr("Move to the Trash") };
            let words = |label: &str| text_w(ui, label, 13.5) + 48.0;
            // with too little room they're their icons alone, the first one last
            let whole = words(tr("Add folder")) + words(tr("Search again")).max(words(tr("Stop"))) + words(bin) + 200.0 < room;
            let add = if whole || words(tr("Add folder")) + 250.0 < room { button(ui, Some(I_ADD), tr("Add folder"), true) } else { icon_button(ui, I_ADD, tr("Add folder"), true) };
            if add.clicked() {
                self.pick_folder(|app, p| {
                    if !app.duplicates.folders.contains(&p) && may_look_in(&p) {
                        app.duplicates.folders.push(p);
                        app.look_for_duplicates();
                    }
                });
            }
            let any = !self.duplicates.folders.is_empty();
            let b = if whole { button(ui, Some(again.0), again.1, any) } else { icon_button(ui, again.0, again.1, any) };
            if b.clicked() {
                match &self.duplicates.scan {
                    Some(s) if running => s.cancel(),
                    _ => self.look_for_duplicates(),
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                let on = self.duplicates.sums.ticked > 0 && !self.duplicates.moving;
                let b = if whole { button(ui, Some(I_DELETE), bin, on) } else { icon_button(ui, I_DELETE, bin, on) };
                if b.clicked() {
                    self.recycle_duplicates();
                }
                self.duplicates_keep(ui, if whole { 190.0 } else { 150.0 });
            });
        });
    }

    /// Ticks by a rule: all but the newest, the oldest or those in one of the folders.
    fn duplicates_keep(&mut self, ui: &mut Ui, width: f32) {
        let v = &self.duplicates;
        let mut rules = vec![None, Some(Keep::Newest), Some(Keep::Oldest)];
        if v.folders.len() > 1 {
            rules.extend(v.folders.iter().map(|f| Some(Keep::In(f.clone()))));
        }
        // chosen from a file's right-click menu
        if matches!(&v.keep, Some(Keep::In(_))) && !rules.contains(&v.keep) {
            rules.push(v.keep.clone());
        }
        let label = |k: &Option<Keep>| match k {
            None => tr("Keep all").to_string(),
            Some(Keep::Newest) => tr("Keep newest").to_string(),
            Some(Keep::Oldest) => tr("Keep oldest").to_string(),
            Some(Keep::In(p)) => trf!("Keep the ones in {folder}", folder = Loc::Dir(p.clone()).title()),
        };
        let items: Vec<(String, bool)> = rules.iter().map(|k| (label(k), true)).collect();
        // ticked one by one is no rule
        let at = if v.keep.is_none() && v.groups.iter().flatten().any(|i| i.tick && !i.leaving && !i.gone) { None } else { rules.iter().position(|k| *k == v.keep) };
        let current = at.map_or(tr("Own choice"), |i| &items[i].0);
        let (field, picked) = field_dropdown(ui, "duplicates-keep", width, current, &items, at, !v.groups.is_empty());
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr("Which copies to keep")));
        field.on_hover_text(tr("Which copies to keep. The others get a tick."));
        if let Some(i) = picked {
            self.keep_duplicates(rules.swap_remove(i));
        }
    }

    fn keep_duplicates(&mut self, keep: Option<Keep>) {
        let v = &mut self.duplicates;
        for g in &mut v.groups {
            match &keep {
                Some(k) => choose(g, k),
                None => g.iter_mut().filter(|i| !i.leaving).for_each(|i| i.tick = false),
            }
        }
        (v.keep, v.made_for) = (keep, None);
    }

    fn duplicates_folders(&mut self, ui: &mut Ui) {
        let mut out = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (i, f) in self.duplicates.folders.iter().enumerate() {
                let chip = settings_page::rule_chip(ui, &Loc::Dir(f.clone()).title(), false, None);
                chip.response.on_hover_text(f.display().to_string());
                if chip.inner {
                    out = Some(i);
                }
            }
        });
        if let Some(i) = out {
            self.duplicates.folders.remove(i);
            self.look_for_duplicates();
        }
    }

    /// How far it is, on a line whose room is always there.
    fn duplicates_progress(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, 3.0), Sense::hover());
        let Some(p) = self.duplicates.scan.as_ref().map(Scan::progress) else { return };
        match p.stage {
            Stage::Looking => chrome::shimmer(ui, r),
            Stage::Comparing => {
                let done = if p.total == 0 { 1.0 } else { (p.done as f64 / p.total as f64).min(1.0) as f32 };
                ui.painter().rect_filled(r, CornerRadius::same(2), TRACK());
                ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * done), CornerRadius::same(2), ACCENT());
            }
            Stage::Over => {}
        }
    }

    /// In the bottom bar: what it's doing, what was found, and what's ticked.
    pub(super) fn duplicates_status(&mut self, ui: &mut Ui) {
        let small = |s: String| egui::RichText::new(s).size(12.0).color(DIM());
        let v = &self.duplicates;
        let Some(p) = v.scan.as_ref().map(Scan::progress) else { return };
        match p.stage {
            Stage::Looking => {
                ui.label(small(trn!(p.files, "{n} file seen", "{n} files seen")));
            }
            Stage::Comparing => {
                ui.label(small(trf!("{done} of {total} compared", done = fmt_size(p.done), total = fmt_size(p.total))));
            }
            Stage::Over => {
                ui.label(small(trn!(p.files, "{n} file looked through", "{n} files looked through")));
            }
        }
        if v.sums.groups > 0 {
            ui.add_space(14.0);
            ui.label(small(trf!("{size} taken up by copies", size = fmt_size(v.sums.spare))));
        }
        if v.sums.ticked > 0 {
            ui.add_space(14.0);
            ui.label(small(format!("{}  {}", trn!(v.sums.ticked, "{n} file ticked", "{n} files ticked"), fmt_size(v.sums.size))));
        }
        if p.unread > 0 {
            ui.add_space(14.0);
            ui.label(small(trn!(p.unread, "{n} file couldn't be read", "{n} files couldn't be read")));
        }
        if p.cloud > 0 {
            ui.add_space(14.0);
            ui.label(small(trn!(p.cloud, "{n} file only online", "{n} files only online"))).on_hover_text(tr("Files that are only in the cloud aren't compared, as that would download them"));
        }
    }

    // ------------------------------------------------------------------ the list

    /// A click shows the item in its folder, once it can't become a double-click any more.
    fn show_clicked(&mut self, ui: &Ui) {
        let Some((_, at)) = &self.duplicates.clicked else { return };
        let wait = Duration::from_secs_f64(ui.ctx().options(|o| o.input_options.max_double_click_delay)) + Duration::from_millis(30);
        if at.elapsed() < wait {
            ui.ctx().request_repaint_after(wait.saturating_sub(at.elapsed()));
        } else if let Some((p, _)) = self.duplicates.clicked.take() {
            self.show_duplicate(&p);
        }
    }

    fn show_duplicate(&mut self, p: &Path) {
        if let Some(dir) = p.parent() {
            self.acts.push(Act::OpenAt(dir.to_path_buf(), Some(file_name(p))));
        }
    }

    /// Keys for the list. True when it has a use for this one.
    pub(super) fn duplicates_key(&mut self, ev: &egui::Event) -> bool {
        let egui::Event::Key { key, pressed: true, modifiers, .. } = ev else { return false };
        if modifiers.any() {
            return false;
        }
        let v = &mut self.duplicates;
        let files: Vec<&PathBuf> = v.lines.iter().filter_map(|l| if let Line::File(g, i) = l { Some(&v.groups[*g][*i].f.path) } else { None }).collect();
        let Some(last) = files.len().checked_sub(1) else { return false };
        let at = v.at.as_ref().and_then(|p| files.iter().position(|f| *f == p));
        let to = match key {
            Key::ArrowDown => at.map_or(0, |a| (a + 1).min(last)),
            Key::ArrowUp => at.map_or(0, |a| a.saturating_sub(1)),
            Key::PageDown => at.map_or(0, |a| (a + 10).min(last)),
            Key::PageUp => at.map_or(0, |a| a.saturating_sub(10)),
            Key::Home => 0,
            Key::End => last,
            Key::Enter => {
                if let Some(a) = at {
                    let p = files[a].clone();
                    self.quick_look = None;
                    self.acts.push(Act::Open(p));
                }
                return true;
            }
            _ => return false,
        };
        (v.at, v.scroll) = (Some(files[to].clone()), true);
        true
    }

    fn duplicates_list(&mut self, ui: &mut Ui) {
        let groups = std::mem::take(&mut self.duplicates.groups);
        let lines = std::mem::take(&mut self.duplicates.lines);
        let high = |l: &Line| if matches!(l, Line::Head(_)) { HEAD } else { ITEM };
        let mut flip = None;
        let mut keep = None;
        egui::ScrollArea::vertical().id_salt("duplicates").auto_shrink([false, false]).show(ui, |ui| {
            // the scroll bar floats over the right edge
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, lines.iter().map(high).sum()), Sense::hover());
            let to = self.duplicates.at.clone().filter(|_| std::mem::take(&mut self.duplicates.scroll));
            // only what's on the screen is drawn
            let view = ui.clip_rect();
            let mut y = area.top();
            for l in &lines {
                let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), high(l)));
                y += r.height();
                if let (Line::File(g, i), Some(to)) = (l, &to) {
                    if groups[*g][*i].f.path == *to {
                        ui.scroll_to_rect(r, None);
                    }
                }
                if r.bottom() < view.top() || r.top() > view.bottom() {
                    continue;
                }
                match l {
                    Line::Head(g) => head(ui, r, &groups[*g], r.top() > area.top()),
                    Line::File(g, i) => {
                        if self.duplicate_row(ui, r, &groups[*g], *i, &mut keep) {
                            flip = Some((*g, *i));
                        }
                    }
                }
            }
        });
        (self.duplicates.groups, self.duplicates.lines) = (groups, lines);
        if let Some((g, i)) = flip {
            let v = &mut self.duplicates;
            if v.groups[g][i].tick || may_tick(&v.groups[g], i) {
                v.groups[g][i].tick ^= true;
                (v.keep, v.made_for) = (None, None);
            }
        }
        if keep.is_some() {
            self.keep_duplicates(keep);
        }
    }

    /// One copy. True when its box was clicked.
    fn duplicate_row(&mut self, ui: &mut Ui, r: Rect, g: &Same, at: usize, keep: &mut Option<Keep>) -> bool {
        let it = &g[at];
        let (path, name) = (&it.f.path, file_name(&it.f.path));
        let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let resp = ui.interact(r, ui.scope_id().with(("duplicate", path)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, format!("{name}, {folder}")));
        let lit = r.shrink2(vec2(0.0, 1.0));
        if self.duplicates.at.as_ref() == Some(path) {
            ui.painter().rect_filled(lit, CornerRadius::same(R_PART()), ROW_SEL());
        } else if resp.contains_pointer() || resp.has_focus() {
            ui.painter().rect_filled(lit, CornerRadius::same(R_PART()), ROW_HOVER());
        }

        let mut on = it.tick || it.leaving;
        let free = !it.leaving && (it.tick || may_tick(g, at));
        let room = Rect::from_min_size(pos2(r.left() + 8.0, r.top()), vec2(26.0, r.height()));
        // a click on a tick that can't be set, or right beside one, isn't meant for the row, which would open the folder
        ui.interact(room, ui.scope_id().with(("duplicate-room", path)), Sense::click());
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(("duplicate-tick", path)).max_rect(room).layout(egui::Layout::left_to_right(egui::Align::Center)));
        // an empty one is seen too
        let looks = &mut inner.visuals_mut().widgets;
        [&mut looks.inactive, &mut looks.hovered, &mut looks.active].into_iter().for_each(|w| w.bg_stroke = Stroke::new(1.0_f32, FAINT()));
        let boxed = inner.add_enabled(free, egui::Checkbox::without_text(&mut on));
        boxed.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, free, on, &name));
        let flipped = boxed.changed();
        boxed.on_disabled_hover_text(if it.leaving { tr("On its way out") } else { tr("The last copy always stays. Take the tick off another one first.") });

        self.draw_icon(ui, Rect::from_center_size(pos2(r.left() + 50.0, r.center().y), vec2(22.0, 22.0)), path, &ext_of(&name, false), false, 0);
        let date = ui.painter().layout_no_wrap(fmt_filetime(it.f.mtime), FontId::proportional(12.0), DIM());
        let (left, mut right) = (r.left() + 72.0, r.right() - 10.0 - date.size().x);
        ui.painter().galley(pos2(right, r.center().y - date.size().y / 2.0), date, DIM());
        // the line above says it as well, where there's no room for it here
        if r.width() > 560.0 {
            let size = ui.painter().layout_no_wrap(fmt_size(it.f.size), FontId::proportional(12.0), DIM());
            ui.painter().galley(pos2(right - 20.0 - size.size().x, r.center().y - size.size().y / 2.0), size, DIM());
            right -= 90.0;
        }
        let colour = if it.leaving { FAINT() } else { TEXT() };
        let t = truncated(ui, &name, FontId::proportional(13.5), colour, right - 14.0 - left);
        ui.painter().galley(pos2(left, r.top() + 15.0 - t.size().y / 2.0), t, colour);
        let p = truncated(ui, &folder, FontId::proportional(12.0), DIM(), right - 14.0 - left);
        ui.painter().galley(pos2(left, r.top() + 32.0 - p.size().y / 2.0), p, DIM());

        if resp.clicked() || resp.secondary_clicked() {
            self.duplicates.at = Some(path.clone());
        }
        if resp.double_clicked() {
            self.duplicates.clicked = None;
            self.acts.push(Act::Open(path.clone()));
        } else if resp.clicked() {
            self.duplicates.clicked = Some((path.clone(), Instant::now()));
        }
        glass::context_menu(&resp, |ui| {
            if menu_item(ui, I_OPENFILE, tr("Open"), "") {
                self.acts.push(Act::Open(path.clone()));
            }
            if menu_item(ui, I_FOLDER, tr("Show in its folder"), "") {
                self.show_duplicate(path);
            }
            if menu_item(ui, I_PATH, tr("Copy as path"), "") {
                shell::clipboard_set_text(&path.display().to_string());
            }
            ui.separator();
            if menu_item(ui, I_CHECK, tr("Keep the ones in this folder"), "") {
                *keep = path.parent().map(|p| Keep::In(p.to_path_buf()));
            }
        });
        resp.on_hover_text(path.display().to_string());
        flipped
    }
}

/// The line over a group.
fn head(ui: &Ui, r: Rect, g: &Same, line: bool) {
    if line {
        ui.painter().hline(r.x_range(), r.top() + 6.0, Stroke::new(1.0_f32, LINE()));
    }
    let y = r.bottom() - 13.0;
    let n = there(g);
    let end = ui.painter().layout_no_wrap(trf!("{size} taken up by copies", size = fmt_size(spare(g))), FontId::proportional(12.0), DIM());
    let x = r.right() - 10.0 - end.size().x;
    ui.painter().galley(pos2(x, y - end.size().y / 2.0), end, DIM());
    let t = truncated(ui, &trn!(n, "{n} copy of {size}", "{n} copies of {size}", size = fmt_size(g[0].f.size)), FontId::proportional(12.5), TEXT(), x - r.left() - 24.0);
    ui.painter().galley(pos2(r.left() + 10.0, y - t.size().y / 2.0), t, TEXT());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_on_a_server_is_not_looked_through() {
        assert!(may_look_in(Path::new("/srv/data")));
        for no in ["sftp://me@nas/data", "sftp://me@nas/", "davs://cloud/x", "ftpes://nas:2121/x"] {
            assert!(!may_look_in(Path::new(no)), "{no}");
        }
    }

    /// real groups, as the search gives them
    fn view(name: &str) -> (PathBuf, DuplicatesView) {
        let d = std::env::temp_dir().join(format!("daleris-duppage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for n in ["a/1", "b/2", "b/3"] {
            std::fs::create_dir_all(d.join(n).parent().unwrap()).unwrap();
            std::fs::write(d.join(n), "hello").unwrap();
        }
        let place = Place { path: d.clone(), lanes: search::Lanes::ONE, skip: Default::default() };
        let mut v = DuplicatesView { scan: Some(Scan::start(vec![place], false, false, egui::Context::default())), ..Default::default() };
        while v.running() {
            std::thread::sleep(Duration::from_millis(2));
        }
        v.take();
        (d, v)
    }

    #[test]
    fn the_last_copy_never_gets_a_tick() {
        let (d, mut v) = view("tick");
        let _ = std::fs::remove_dir_all(d);
        let g = &mut v.groups[0];
        assert!((0..3).all(|i| !g[i].tick && may_tick(g, i)), "nothing is ticked to begin with");
        g[0].tick = true;
        g[1].tick = true;
        assert!(!may_tick(g, 2));
        // one on its way out, or gone, is none that stays
        (g[1].tick, g[1].leaving) = (false, true);
        assert!(!may_tick(g, 2));
        (g[1].leaving, g[1].gone) = (false, true);
        assert!(!may_tick(g, 2));
        // a rule counts only those that are there
        choose(g, &Keep::Newest);
        assert_eq!(g.iter().filter(|i| i.stays()).count(), 1);
    }

    #[test]
    fn only_what_is_shown_goes_and_each_with_one_that_stays() {
        let (d, mut v) = view("plan");
        let _ = std::fs::remove_dir_all(d);
        choose(&mut v.groups[0], &Keep::Oldest);
        v.made_for = None;
        v.lay_out("nowhere to be found");
        assert!(v.plan().is_empty() && v.lines.is_empty() && v.sums.ticked == 0);
        v.lay_out("DUPPAGE");
        let plan = v.plan();
        assert_eq!((plan.len(), plan[0].0.len(), plan[0].1.len(), v.sums.ticked, v.sums.size), (1, 1, 2, 2, 10));
        // with a tick on all of them, however that came about, none goes
        v.groups[0].iter_mut().for_each(|i| i.tick = true);
        assert!(v.plan().is_empty());
        // a group of which one is left is none any more
        v.groups[0].iter_mut().skip(1).for_each(|i| i.gone = true);
        v.made_for = None;
        v.lay_out("");
        assert!(v.lines.is_empty());
    }
}
