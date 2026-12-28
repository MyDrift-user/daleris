//! What the window shows of the copies, moves and deletes it started (see `transfers`), a check before anything is
//! deleted for good, and Ctrl+Z.

use super::*;
use super::settings_page::button;
use super::transfers::TransferNews;
use crate::fileops::{Answer, Back, Hand, Job, Kind, Progress, Stage};

/// Renames, as `(from, to)`, into the history, and to the shelf, which follows them.
pub(super) fn note_renames(steps: &[(PathBuf, PathBuf)]) {
    let done = steps.to_vec();
    bg::spawn("shelf-renames", move || shelf::follow_renames(&done));
    let (from, to) = steps.iter().cloned().unzip();
    crate::history::note_aside(crate::history::Deed::Rename, from, to);
}

/// Takes renames back, and tells the shelf, the open searches and the history of those that went.
pub(super) fn take_back_renames(steps: &[(PathBuf, PathBuf)], tx: &Sender<Msg>) -> Back<(PathBuf, PathBuf)> {
    let back = crate::fileops::rename_back(steps);
    let went: Vec<_> = back.done.iter().map(|(from, to)| (to.clone(), from.clone())).collect();
    shelf::follow_renames(&went);
    let _ = tx.send(Msg::Then(Box::new(move |app| app.search_follows(Vec::new(), went))));
    crate::history::note(crate::history::Deed::Undo, &back.done.iter().map(|s| s.0.clone()).collect::<Vec<_>>(), &[], "");
    back
}

/// Out of the Recycle Bin again, and into the history.
pub(super) fn take_back_recycled(paths: &[PathBuf]) -> Back<PathBuf> {
    let back = crate::recycled::restore(paths);
    crate::history::note(crate::history::Deed::Restore, &back.done, &[], "");
    back
}

/// Says how it went after Ctrl+Z. What's left is the next thing it takes back: `did` makes that of it.
fn taken_back<T>(back: Back<T>, did: impl FnOnce(Vec<T>) -> Did, tx: &Sender<Msg>, ctx: &egui::Context) {
    let _ = tx.send(Msg::OpDone(back.result()));
    if !back.left.is_empty() {
        let left = did(back.left);
        let _ = tx.send(Msg::Then(Box::new(move |app| app.did(left))));
    }
    ctx.request_repaint();
}

/// Without what's in a folder that's among them: that goes along with it when it's moved or deleted.
pub(super) fn without_inner(mut files: Vec<PathBuf>) -> Vec<PathBuf> {
    let all: HashSet<String> = files.iter().map(|p| folder_key(p)).collect();
    files.retain(|p| !p.ancestors().skip(1).any(|a| all.contains(&folder_key(a))));
    files
}

/// Something the person did that Ctrl+Z takes back.
pub(super) enum Did {
    /// a copy or move, by its number
    Transfer(u64),
    /// `from`, `to`, in the order they were done
    Rename(Vec<(PathBuf, PathBuf)>),
    /// to the Recycle Bin
    Recycle(Vec<PathBuf>),
    /// deleted on a share whose server keeps it
    Kept(crate::recycle::Server, Vec<PathBuf>),
}

/// What's asked about before it's deleted for good.
#[derive(Default)]
pub(super) struct Erase {
    pub paths: Vec<PathBuf>,
    /// the server has a bin of its own, and which of them can be found in there afterwards
    pub server: Option<(crate::recycle::Server, Vec<PathBuf>)>,
    /// for duplicates: the copies that stay, looked at again before these go
    pub copies: Option<crate::duplicates::Plan>,
}

impl Erase {
    /// Looks whether the server has a bin. Not for the window's thread.
    pub fn on_its_drive(paths: Vec<PathBuf>) -> Erase {
        let server = paths.first().and_then(|p| crate::recycle::Server::of(p)).map(|s| {
            let free = paths.iter().filter(|p| s.is_free(p)).cloned().collect();
            (s, free)
        });
        Erase { paths, server, copies: None }
    }
}

impl App {
    /// Starts a copy, move or delete in the process for those.
    pub(super) fn start_job(&mut self, kind: Kind, files: Vec<PathBuf>, dest: Option<PathBuf>) -> Option<u64> {
        self.start_job_from(kind, files, dest, false)
    }

    /// `shelf`: the files are from the shelf, which those that are moved leave.
    pub(super) fn start_job_from(&mut self, kind: Kind, files: Vec<PathBuf>, dest: Option<PathBuf>, shelf: bool) -> Option<u64> {
        self.start_job_as(kind, files, dest, shelf, Default::default())
    }

    /// `packing`: for `Kind::Pack`.
    pub(super) fn start_job_as(&mut self, kind: Kind, files: Vec<PathBuf>, dest: Option<PathBuf>, shelf: bool, packing: crate::archive::Packing) -> Option<u64> {
        let files = if matches!(kind, Kind::Move | Kind::Delete) { without_inner(files) } else { files };
        let sites: HashSet<crate::remote::Site> = files.iter().chain(dest.iter()).filter(|p| fsx::is_remote(p)).filter_map(|p| Some(crate::remote::of(p)?.0)).collect();
        // Daleris's own copy can't reach a phone or camera: Windows does it, with its own progress
        #[cfg(windows)]
        if crate::shellpath::needs_shell_op(&files, dest.as_deref()) {
            if !sites.is_empty() {
                self.toast(tr("Between a phone and a server, copy it to this PC first"), true);
                return None;
            }
            use crate::shellns::ShellOp;
            let op = match kind {
                Kind::Copy => ShellOp::Copy,
                Kind::Move => ShellOp::Move,
                Kind::Delete => ShellOp::Delete,
                Kind::Undo | Kind::Pack => return None,
            };
            let tx = self.tx.clone();
            let leaving = if shelf && kind == Kind::Move { files.clone() } else { Vec::new() };
            crate::shellns::file_op(op, files, dest, move |r| {
                if !leaving.is_empty() {
                    super::shelf::left(&leaving);
                }
                let _ = tx.send(Msg::OpDone(r));
            });
            return None;
        }
        // the password people gave here already isn't asked for a second time
        let archive = files.first().and_then(|f| crate::archive::of(f)).map(|(file, _)| file);
        if let Some((file, word)) = archive.and_then(|f| Some((f.clone(), crate::archive::password(&f)?))) {
            self.transfers.password(&file, &word, &self.tx, &self.ctx);
        }
        // nor how to get into a server
        for s in sites {
            self.transfers.access(&s, &self.tx, &self.ctx);
        }
        match self.transfers.start(kind, files, dest, packing, self.settings.share_marks, shelf, !["float", "none"].contains(&self.settings.transfer_window.as_str()), &self.tx, &self.ctx) {
            Ok(id) => Some(id),
            Err(e) => {
                log::error!("the process for file transfers didn't start: {e}");
                self.toast(trf!("Couldn't start it: {error}", error = e), true);
                None
            }
        }
    }

    /// True while a check is up, so the list's shortcuts stay out of its way.
    pub(super) fn op_dialog_open(&self) -> bool {
        self.confirm_delete.is_some() || self.reset_asked || self.rename_many.is_some() || self.compressing.is_some() || self.password_asked.is_some() || self.downloads.dialog_open() || self.servers.adding.is_some() || self.servers.asked.is_some() || !self.servers.back.is_empty() || self.git.sync.dialog_open()
    }

    pub(super) fn transfer_news(&mut self, news: Option<TransferNews>) {
        let Some(news) = news else {
            let lost = self.transfers.gone();
            if !lost.is_empty() {
                self.transfers_lost(&lost);
                self.toast(tr("The file transfer ended unexpectedly. What was done already stays done."), true);
            }
            self.did.retain(|d| !matches!(d, Did::Transfer(_)));
            self.duplicates_erased(None);
            return;
        };
        if news.took_back() {
            // what that was only the other process knows
            self.indexes.iter().for_each(|i| i.stale.store(true, Ordering::Relaxed));
            return self.search_follows(Vec::new(), Vec::new());
        }
        let Some(f) = self.transfers.hear(news) else { return };
        let left = if matches!(f.kind, Kind::Move | Kind::Delete) { f.sources.clone() } else { Vec::new() };
        self.search_follows(left.into_iter().chain(f.dest.clone()).collect(), Vec::new());
        self.duplicates_erased(Some(f.id));
        // copies, moves and deletes change folder sizes
        self.sizer.clear();
        self.reload_servers();
        let to_open = self.file_came(f.id);
        if f.can_undo && !to_open {
            self.did(Did::Transfer(f.id));
        }
        self.transfer_over(&f, to_open);
        if let (Kind::Pack, true, Some(to)) = (f.kind, f.can_undo, &f.dest) {
            self.show_packed(to, &f.sources);
        }
        if let Some(i) = self.kept_by_server.iter().position(|k| k.0 == f.id) {
            let (_, server, paths) = self.kept_by_server.remove(i);
            if f.failed == 0 {
                self.did(Did::Kept(server, paths));
            }
        }
        if f.failed == 0 {
            return;
        }
        let (n, first) = (f.failed, &f.first);
        let text = match (f.kind, n) {
            (Kind::Copy, 1) => trf!("Couldn't copy {name}", name = first),
            (Kind::Move, 1) => trf!("Couldn't move {name}", name = first),
            (Kind::Delete, 1) => trf!("Couldn't delete {name}", name = first),
            (Kind::Copy, _) => trn!(n, "{n} item couldn't be copied: {first}", "{n} items couldn't be copied. The first: {first}", first = first),
            (Kind::Move, _) => trn!(n, "{n} item couldn't be moved: {first}", "{n} items couldn't be moved. The first: {first}", first = first),
            (Kind::Delete, _) => trn!(n, "{n} item couldn't be deleted: {first}", "{n} items couldn't be deleted. The first: {first}", first = first),
            (Kind::Pack, 1) => trf!("Couldn't compress {name}", name = first),
            (Kind::Pack, _) => trn!(n, "{n} item isn't in the archive: {first}", "{n} items aren't in the archive. The first: {first}", first = first),
            (Kind::Undo, _) => crate::fileops::not_undone(n, first),
        };
        self.toast(text, true);
    }

    pub(super) fn did(&mut self, d: Did) {
        self.did.push(d);
        if self.did.len() > 20 {
            self.did.remove(0);
        }
    }

    /// Ctrl+Z: takes back the last thing done to files in this window.
    pub(super) fn undo(&mut self) {
        let last = self.did.pop();
        last.iter().for_each(|d| self.activity.took_back(d));
        match last {
            None => {}
            Some(Did::Transfer(id)) => self.transfers.undo(id),
            Some(Did::Rename(steps)) => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                let lane = steps[0].0.clone();
                bg::submit(&lane, "undo", move || taken_back(take_back_renames(&steps, &tx), Did::Rename, &tx, &ctx));
            }
            Some(Did::Recycle(paths)) => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                bg::spawn("undo", move || taken_back(take_back_recycled(&paths), Did::Recycle, &tx, &ctx));
            }
            Some(Did::Kept(server, paths)) => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                bg::spawn("undo", move || taken_back(server.restore(&paths), |left| Did::Kept(server, left), &tx, &ctx));
            }
        }
    }

    pub(super) fn ask_delete(&mut self, paths: Vec<PathBuf>) {
        if !paths.is_empty() {
            self.confirm_delete = Some(Erase { paths, ..Default::default() });
        }
    }

    /// Deleting for good can't be undone, so it's asked first.
    pub(super) fn delete_check(&mut self, ctx: &egui::Context) {
        let Some(erase) = self.confirm_delete.take() else { return };
        let paths = &erase.paths;
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("delete_check")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new(tr("Delete for good?")).size(16.0).strong());
            ui.add_space(6.0);
            let far = paths.iter().any(|p| fsx::is_remote(p));
            let text = match (paths.as_slice(), cfg!(windows)) {
                ([one], _) if far => trf!("Daleris deletes \"{name}\" on the server, which has no Recycle Bin. This can't be undone.", name = fsx::parent_of(one).map_or_else(|| file_name(one), |_| crate::remote::title(one))),
                (more, _) if far => trf!("Daleris deletes these {count} items on the server, which has no Recycle Bin. This can't be undone.", count = more.len()),
                ([one], _) if erase.server.is_some() => trf!("There's no Recycle Bin for this folder. Daleris deletes \"{name}\" on the server.", name = file_name(one)),
                (more, _) if erase.server.is_some() => trf!("There's no Recycle Bin for this folder. Daleris deletes these {count} items on the server.", count = more.len()),
                ([one], true) => trf!("Daleris deletes \"{name}\" without putting it in the Recycle Bin. This can't be undone.", name = file_name(one)),
                ([one], false) => trf!("Daleris deletes \"{name}\" without putting it in the Trash. This can't be undone.", name = file_name(one)),
                (more, true) => trf!("Daleris deletes these {count} items without putting them in the Recycle Bin. This can't be undone.", count = more.len()),
                (more, false) => trf!("Daleris deletes these {count} items without putting them in the Trash. This can't be undone.", count = more.len()),
            };
            ui.label(text);
            if let Some((server, _)) = &erase.server {
                ui.add_space(4.0);
                ui.label(trf!("The server has a bin of its own, the folder {bin} at the top of the share, and may keep them there for a while.", bin = server.bin));
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = chrome::plain_button(ui, tr("Cancel")).clicked();
                let delete = egui::Button::new(egui::RichText::new(tr("Delete")).color(by_look(Color32::WHITE, on_accent(pal().dark)))).corner_radius(by_look(R_BUTTON(), R_FIELD())).min_size(by_look(egui::Vec2::ZERO, vec2(96.0, 32.0)));
                go = ui.add(chrome::Filled(delete, DANGER())).clicked() || enter_says_yes(ui);
            });
        });
        if go && erase.copies.is_some() {
            self.erase_duplicates(erase);
        } else if go {
            self.erase(erase);
        } else if !cancel && !modal.should_close() {
            self.confirm_delete = Some(erase);
        } else if erase.copies.is_some() {
            self.duplicates_over(erase.paths);
        }
    }

    /// Deletes for good, once that was said yes to. The number of the job that does.
    pub(super) fn erase(&mut self, erase: Erase) -> Option<u64> {
        let id = self.start_job(Kind::Delete, erase.paths, None);
        if let (Some(id), Some((server, free))) = (id, erase.server) {
            if !free.is_empty() {
                self.kept_by_server.push((id, server, free));
            }
        }
        id
    }
}

/// What failed, all in one list, once the rest is done.
pub(super) fn errors(ui: &mut Ui, kind: Kind, count: usize, shown: &[(PathBuf, String)], needs_admin: bool) -> Option<Answer> {
    let mut answer = None;
    let title = match (kind, shown) {
        (Kind::Copy | Kind::Pack, [(one, _)]) => trf!("Couldn't copy \"{name}\"", name = file_name(one)),
        (Kind::Move, [(one, _)]) => trf!("Couldn't move \"{name}\"", name = file_name(one)),
        (Kind::Delete | Kind::Undo, [(one, _)]) => trf!("Couldn't delete \"{name}\"", name = file_name(one)),
        (Kind::Copy | Kind::Pack, _) => trn!(count, "{n} item couldn't be copied", "{n} items couldn't be copied"),
        (Kind::Move, _) => trn!(count, "{n} item couldn't be moved", "{n} items couldn't be moved"),
        (Kind::Delete | Kind::Undo, _) => trn!(count, "{n} item couldn't be deleted", "{n} items couldn't be deleted"),
    };
    ui.add(egui::Label::new(egui::RichText::new(title).strong()).truncate());
    ui.add_space(4.0);
    if let [(path, why)] = shown {
        ui.label(egui::RichText::new(why).color(DIM())).on_hover_text(path.display().to_string());
    } else {
        egui::ScrollArea::vertical().id_salt("op_errors").max_height(132.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (path, why) in shown {
                ui.add(egui::Label::new(file_name(path)).truncate()).on_hover_text(path.display().to_string());
                ui.add(egui::Label::new(egui::RichText::new(why).small().color(DIM())).truncate());
                ui.add_space(4.0);
            }
            if count > shown.len() {
                ui.label(egui::RichText::new(trn!(count - shown.len(), "and {n} more", "and {n} more")).color(DIM()));
            }
        });
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if button(ui, None, tr("Try again"), true).clicked() {
            answer = Some(Answer::Retry);
        }
        if needs_admin && button(ui, None, tr("Let Windows do it"), true).on_hover_text(tr("This place may need administrator rights. Windows can do the rest and ask for them.")).clicked() {
            answer = Some(Answer::HandOff);
        }
        if button(ui, None, tr("Skip"), true).clicked() {
            answer = Some(Answer::Skip);
        }
    });
    answer
}

/// Enter does what a dialog is for, from anywhere in it but from another button, a switch and the like: with the keyboard
/// on Cancel, Enter is for Cancel alone, which hears it by itself.
pub(super) fn enter_says_yes(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(Key::Enter)) && (ui.memory(|m| m.focused().is_none()) || ui.ctx().text_edit_focused())
}

pub(super) fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.global_style()).fill(RAISED()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(R_SHEET()).inner_margin(20)
}

pub(super) fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// What the card shows about how far along a job is, each in its own place.
pub(super) struct Readout {
    /// None while that isn't known yet
    pub frac: Option<f32>,
    /// "1.2 GB of 4.8 GB", or "3 of 12 files"
    pub amount: String,
    /// "file 3 of 12", beside the name being worked on
    pub count: String,
    pub speed: Option<String>,
    pub left: Option<String>,
}

pub(super) fn readout(kind: Kind, p: &Progress) -> Readout {
    let n = |v: u64| crate::util::fmt_count(v as usize);
    // only worth saying when there's more than one
    let count = if p.files_total > 1 { trf!("file {done} of {total}", done = n((p.files_done + 1).min(p.files_total)), total = n(p.files_total)) } else { String::new() };
    if p.stage == Stage::Counting {
        // the first files are on their way already
        let amount = if p.bytes_done > 0 { crate::util::fmt_size(p.bytes_done) } else { tr("Finding out how much there is").into() };
        return Readout { frac: None, amount, count: String::new(), speed: None, left: None };
    }
    if matches!(kind, Kind::Delete | Kind::Undo) || p.bytes_total == 0 {
        if p.files_total == 0 {
            // only folders, or nothing that could be started on
            return Readout { frac: Some(0.0), amount: String::new(), count: String::new(), speed: None, left: None };
        }
        let frac = p.files_done as f32 / p.files_total as f32;
        let amount = if p.files_total == 1 { trf!("{done} of {total} file", done = n(p.files_done), total = n(p.files_total)) } else { trf!("{done} of {total} files", done = n(p.files_done), total = n(p.files_total)) };
        return Readout { frac: Some(frac), amount, count: String::new(), speed: None, left: None };
    }
    let frac = (p.bytes_done as f32 / p.bytes_total as f32).clamp(0.0, 1.0);
    let amount = trf!("{done} of {total}", done = crate::util::fmt_size(p.bytes_done), total = crate::util::fmt_size(p.bytes_total));
    let speed = p.speed.filter(|s| s.0 >= 1.0).map(|(bytes, _)| format!("{}/s", crate::util::fmt_size(bytes as u64)));
    let left = p.speed.and_then(|s| secs_left(p, s)).map(time_left);
    Readout { frac: Some(frac), amount, count, speed, left }
}

/// What's left takes as long as its bytes, or, when it's small files, as their number if that's more: those are slow
/// however few bytes they have.
pub(super) fn secs_left(p: &Progress, (bytes, files): (f64, f64)) -> Option<f64> {
    let part = |left: u64, speed: f64| if left == 0 { Some(0.0) } else { (speed > 0.0).then(|| left as f64 / speed) };
    let (bytes_left, files_left) = (p.bytes_total.saturating_sub(p.bytes_done), p.files_total.saturating_sub(p.files_done));
    let a = part(bytes_left, bytes)?;
    // that no file finished lately says nothing when they're big
    let b = if bytes_left < files_left << 20 { part(files_left, files).unwrap_or(0.0) } else { 0.0 };
    Some(a.max(b)).filter(|s| *s < 100.0 * 3600.0)
}

pub(super) fn time_left(secs: f64) -> String {
    match secs as u64 {
        0..=4 => tr("almost done").into(),
        s @ 5..=59 => trf!("about {s} s left", s = s),
        s @ 60..=3599 => trf!("about {m} min left", m = s.div_ceil(60)),
        s => trf!("about {h} h {m} min left", h = s / 3600, m = (s % 3600) / 60),
    }
}

/// What a copy, move or delete is doing to an item the list shows: this window's own, another person's, or a write
/// from anywhere, guessed from the item changing size.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Transit {
    pub way: Way,
    pub kind: Kind,
    /// how far along this item is, when it's the one being worked on
    pub frac: Option<f32>,
    /// someone else, by the note they left; None for this window's own
    pub who: Option<String>,
    /// the folder at the other end: where it comes from or goes to, when this window is doing it
    pub there: Option<PathBuf>,
    pub info: Info,
}

/// The details the tooltip shows, as far as they're known.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Info {
    /// this item's bytes done and in all; for one being written, its size now
    pub done: Option<u64>,
    pub total: Option<u64>,
    /// bytes a second
    pub speed: Option<u64>,
    pub left: Option<Duration>,
    /// how long ago it started, or was first seen changing
    pub since: Option<Duration>,
    /// how long ago the other person's note was written, or the item last changed
    pub heard: Option<Duration>,
    /// which of how many items chosen together
    pub place: Option<(usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Way {
    /// coming into the folder it's shown in
    Arriving,
    /// going away from it, moved or deleted
    Leaving,
    /// being read for a copy; it stays where it is
    Source,
    /// changing as it's looked at, by someone or some app; nothing more is known
    Writing,
}

impl App {
    /// Whether a copy, move or delete is working on the item at `path`, and how: this window's own first, then what
    /// other people's notes in `t`'s folder say, then whether it has been changing.
    pub(super) fn transit(&self, t: &Tab, path: &Path) -> Option<Transit> {
        for j in &self.transfers.jobs {
            let info = |h: &Hand, working: bool| {
                let speed = j.speed.filter(|_| working);
                Info {
                    done: working.then_some(h.done),
                    total: working.then_some(h.total),
                    speed,
                    left: speed.map(|s| Duration::from_secs_f64((h.total - h.done) as f64 / s as f64)),
                    since: Some(j.started.elapsed()),
                    heard: None,
                    place: (h.count > 1).then_some((h.index + 1, h.count)),
                }
            };
            if let Some(h) = j.arriving(path) {
                let there = h.src.parent().map(Path::to_path_buf);
                return Some(Transit { way: Way::Arriving, kind: j.kind, frac: Some(h.frac()), who: None, there, info: info(&h, true) });
            }
            if let Some((h, working)) = j.leaving(path) {
                let way = if matches!(j.kind, Kind::Copy | Kind::Pack) { Way::Source } else { Way::Leaving };
                return Some(Transit { way, kind: j.kind, frac: working.then(|| h.frac()), who: None, there: j.dest.clone(), info: info(&h, working) });
            }
        }
        if t.dir().is_some_and(|d| path.parent().is_some_and(|p| fsx::same_path(p, d))) {
            let key = path.file_name()?.to_string_lossy().to_lowercase();
            if let Some(m) = t.marks.get(&key) {
                let way = match m.way {
                    crate::marks::Way::Arriving => Way::Arriving,
                    crate::marks::Way::Leaving => Way::Leaving,
                    // open items are kept apart, so never here
                    crate::marks::Way::Source | crate::marks::Way::Open => Way::Source,
                };
                let kind = match m.kind {
                    'm' => Kind::Move,
                    'd' => Kind::Delete,
                    _ => Kind::Copy,
                };
                let now = crate::marks::now();
                let heard = now.saturating_sub(m.at);
                let info = Info {
                    done: m.done,
                    total: m.total,
                    speed: None,
                    left: m.left.map(|l| Duration::from_secs(l.saturating_sub(heard))),
                    since: Some(Duration::from_secs(now.saturating_sub(m.started))),
                    heard: Some(Duration::from_secs(heard)),
                    place: None,
                };
                return Some(Transit { way, kind, frac: m.frac, who: Some(m.who.clone()), there: None, info });
            }
            // once isn't being written: it was moved here, or saved in one go
            if let Some(g) = t.growing.get(&key).filter(|g| g.last > g.first && g.last.elapsed() < GROWING_FOR) {
                let span = g.last.duration_since(g.first).as_secs_f64();
                let info = Info {
                    done: Some(g.size),
                    speed: (span > 0.5 && g.size > g.first_size).then(|| ((g.size - g.first_size) as f64 / span) as u64),
                    since: Some(g.first.elapsed()),
                    heard: Some(g.last.elapsed()),
                    ..Info::default()
                };
                return Some(Transit { way: Way::Writing, kind: Kind::Copy, frac: None, who: None, there: None, info });
            }
        }
        None
    }
}

/// How long an item that changed size counts as being written.
const GROWING_FOR: Duration = Duration::from_secs(8);

impl Transit {
    /// What's happening, in a few words, as the tooltip's title.
    fn title(&self) -> &'static str {
        match (self.way, self.kind) {
            (Way::Writing, _) => tr("Being written"),
            (Way::Arriving, Kind::Move) => tr("Moving here"),
            (Way::Arriving, _) => tr("Copying here"),
            (Way::Leaving, Kind::Delete) => tr("Deleting"),
            (Way::Leaving, _) => tr("Moving away"),
            (Way::Source, _) => tr("Copying from here"),
        }
    }

    /// What it means for the item, below the details.
    fn note(&self) -> &'static str {
        match (self.way, self.kind) {
            (Way::Writing, _) => tr("Its size changed while you were looking. Wait before opening or changing it."),
            (Way::Arriving, Kind::Move) => tr("It's all here once it's done."),
            (Way::Arriving, _) => tr("Wait until it's done before opening it."),
            (Way::Leaving, Kind::Delete) => tr("It's gone for good once it's done."),
            (Way::Leaving, _) => tr("It's gone from here once it's done."),
            (Way::Source, _) => tr("It stays here and can still be used."),
        }
    }

    /// The tooltip: a title, then progress, the other end and who, each on its own row, then what it means.
    pub(super) fn tip_ui(&self, ui: &mut Ui) {
        ui.set_max_width(320.0);
        ui.label(egui::RichText::new(self.title()).strong().color(self.colour()));
        ui.add_space(4.0);
        let key = |ui: &mut Ui, k: &str| {
            ui.label(egui::RichText::new(k).color(DIM()));
        };
        egui::Grid::new("transit_tip").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
            if let Some(f) = self.frac {
                key(ui, tr("Progress"));
                ui.horizontal(|ui| {
                    ui.add(egui::ProgressBar::new(f).fill(SEL_STRONG()).desired_width(120.0).desired_height(6.0));
                    ui.label(format!("{:.0} %", f * 100.0));
                });
                ui.end_row();
            }
            if let Some(p) = &self.there {
                key(ui, if self.way == Way::Arriving { tr("From") } else { tr("To") });
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                ui.label(name).on_hover_text(p.display().to_string());
                ui.end_row();
            }
            let i = &self.info;
            let size = crate::util::fmt_size;
            match (i.done, i.total) {
                (Some(d), Some(t)) if self.way != Way::Writing => {
                    key(ui, tr("Size"));
                    ui.label(trf!("{done} of {total}", done = size(d), total = size(t)));
                    ui.end_row();
                }
                (Some(d), _) if self.way == Way::Writing => {
                    key(ui, tr("Size"));
                    ui.label(trf!("{size} so far", size = size(d)));
                    ui.end_row();
                }
                _ => {}
            }
            if let Some(s) = i.speed {
                key(ui, if self.way == Way::Writing { tr("Growing") } else { tr("Speed") });
                ui.label(format!("{}/s", size(s)));
                ui.end_row();
            }
            if let Some(l) = i.left {
                key(ui, tr("Time left"));
                ui.label(time_left(l.as_secs_f64()));
                ui.end_row();
            }
            if let Some((n, of)) = i.place {
                key(ui, tr("Item"));
                ui.label(trf!("{index} of {count} chosen together", index = n, count = of));
                ui.end_row();
            }
            key(ui, tr("By"));
            ui.label(match (&self.who, self.way) {
                (Some(who), _) => who.clone(),
                (None, Way::Writing) => tr("Someone, or an app").into(),
                (None, _) => tr("You, in this window").into(),
            });
            ui.end_row();
            if let Some(d) = i.since {
                key(ui, if self.way == Way::Writing { tr("Noticed") } else { tr("Started") });
                ui.label(ago(d));
                ui.end_row();
            }
            if let Some(d) = i.heard {
                key(ui, if self.way == Way::Writing { tr("Last change") } else { tr("Last heard") });
                ui.label(ago(d));
                ui.end_row();
            }
        });
        ui.add_space(4.0);
        ui.label(egui::RichText::new(self.note()).small().color(DIM()));
    }

    /// The colour of its name: greyed while it arrives or is written, fainter while it leaves, as usual while it's only
    /// read.
    pub(super) fn text(&self) -> Color32 {
        match self.way {
            Way::Arriving | Way::Writing => DIM(),
            Way::Leaving => FAINT(),
            Way::Source => TEXT(),
        }
    }

    /// The accent for this window's own work; orange for other people's, so a clash is seen coming.
    fn colour(&self) -> Color32 {
        if self.who.is_some() || self.way == Way::Writing {
            return CAUTION();
        }
        match self.way {
            Way::Arriving => ACCENT(),
            Way::Leaving => FAINT(),
            _ => DIM(),
        }
    }

    /// Around the item's own icon: a ring that fills with its progress (turning while that isn't known), dotted for a
    /// copy's source; and in the corner a badge, an arrow in, an arrow out, or two sheets for a copy's source.
    pub(super) fn draw(&self, ui: &Ui, icon: Rect) {
        let p = ui.painter();
        let c = icon.center();
        let radius = icon.width().max(icon.height()) * 0.5 + 3.0;
        let colour = self.colour();
        let arc = |from: f32, to: f32, stroke: Stroke| {
            let n = (((to - from).abs() / std::f32::consts::TAU) * 48.0).ceil().max(2.0) as usize;
            let pts: Vec<egui::Pos2> = (0..=n).map(|k| from + (to - from) * k as f32 / n as f32).map(|a| c + radius * vec2(a.cos(), a.sin())).collect();
            p.add(egui::Shape::line(pts, stroke));
        };
        let top = -std::f32::consts::FRAC_PI_2;
        let t = ui.input(|i| i.time) as f32;
        if self.way == Way::Source {
            // dotted, turning slowly
            for k in 0..12 {
                let a = top + t * 0.8 + k as f32 / 12.0 * std::f32::consts::TAU;
                p.circle_filled(c + radius * vec2(a.cos(), a.sin()), 1.1, colour);
            }
        } else {
            p.circle_stroke(c, radius, Stroke::new(1.5_f32, LINE()));
            match self.frac {
                Some(f) if f > 0.0 => arc(top, top + f * std::f32::consts::TAU, Stroke::new(2.0_f32, colour)),
                _ => arc(top + t * 4.0, top + t * 4.0 + 1.4, Stroke::new(2.0_f32, colour)),
            }
        }
        // the badge, on the icon's bottom right
        // a little inside the corner, so it stays within a compact row
        let b = icon.right_bottom() + vec2(1.0, -1.5);
        p.circle_filled(b, 5.5, BG());
        p.circle_stroke(b, 5.5, Stroke::new(1.0_f32, colour));
        let s = Stroke::new(1.3_f32, colour);
        match self.way {
            Way::Arriving | Way::Leaving => {
                // down-right into the corner for arriving, up-right out of it for leaving
                let (from, to) = if self.way == Way::Arriving { (b + vec2(-2.4, -2.4), b + vec2(2.0, 2.0)) } else { (b + vec2(-2.0, 2.0), b + vec2(2.4, -2.4)) };
                p.line_segment([from, to], s);
                let back = (from - to).normalized() * 2.4;
                let side = vec2(-back.y, back.x);
                p.line_segment([to, to + back + side * 0.9], s);
                p.line_segment([to, to + back - side * 0.9], s);
            }
            Way::Source => {
                p.rect_stroke(Rect::from_min_size(b + vec2(-2.8, -2.8), vec2(3.6, 3.6)), CornerRadius::ZERO, s, StrokeKind::Middle);
                p.rect_stroke(Rect::from_min_size(b + vec2(-0.8, -0.8), vec2(3.6, 3.6)), CornerRadius::ZERO, s, StrokeKind::Middle);
            }
            Way::Writing => {
                // the pencil from the icon font, which reads at this size where a drawn one doesn't
                p.circle_filled(b, 7.0, BG());
                p.circle_stroke(b, 7.0, Stroke::new(1.0_f32, colour));
                p.text(b, Align2::CENTER_CENTER, ic(I_EDIT), icon_font(9.0), colour);
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }

}

/// Keeps this job's notes in the shared folders it touches up to date until it's done, then takes them away. A note is
/// written again only when its progress moved on by 5 %, or every 15 seconds, so other people's folders don't reload
/// all the time.
pub(super) fn note_job(job: &Job) {
    use crate::marks::{self, Mark};
    static JOBS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let file = marks::file_name(JOBS.fetch_add(1, Ordering::Relaxed));
    let who = marks::who();
    let kind = match job.kind {
        Kind::Copy | Kind::Pack => 'c',
        Kind::Move => 'm',
        Kind::Delete => 'd',
        Kind::Undo => return,
    };
    let mut written: HashMap<PathBuf, (Instant, Option<f32>)> = HashMap::new();
    loop {
        let done = job.finished();
        let mut by_dir: HashMap<PathBuf, Vec<Mark>> = HashMap::new();
        let hands = job.hands();
        // the details other people's tooltips show: when it started, and each item's bytes and time left
        let started = marks::now().saturating_sub(job.started.elapsed().as_secs());
        let speed = job.speed().map(|s| s.0).filter(|s| *s > 0.0);
        let p = job.progress();
        let frac_now = (p.bytes_total > 0).then(|| p.bytes_done as f32 / p.bytes_total as f32);
        if !done {
            let at = marks::now();
            let mut note = |path: &Path, way: marks::Way, h: Option<&Hand>| {
                if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                    if fsx::is_network_path(path) && !fsx::is_remote(path) {
                        let left = h.zip(speed).map(|(h, s)| ((h.total - h.done) as f64 / s) as u64);
                        let m = Mark { name: name.to_string_lossy().into_owned(), way, kind, frac: h.map(Hand::frac), who: who.clone(), at, started, done: h.map(|h| h.done), total: h.map(|h| h.total), left, app: None };
                        by_dir.entry(dir.to_path_buf()).or_default().push(m);
                    }
                }
            };
            for h in &hands {
                if let Some(dst) = &h.dst {
                    note(dst, marks::Way::Arriving, Some(h));
                }
            }
            for s in &job.sources {
                note(s, if matches!(job.kind, Kind::Copy | Kind::Pack) { marks::Way::Source } else { marks::Way::Leaving }, hands.iter().find(|h| h.src == *s));
            }
        }
        for (dir, list) in &by_dir {
            let due = written.get(dir).is_none_or(|(when, f)| when.elapsed() >= Duration::from_secs(15) || (frac_now.unwrap_or(0.0) - f.unwrap_or(0.0)).abs() >= 0.05);
            if due && marks::write(dir, &file, list, None).is_ok() {
                written.insert(dir.clone(), (Instant::now(), frac_now));
            }
        }
        // a folder nothing is happening in any more loses its note
        let gone: Vec<PathBuf> = written.keys().filter(|d| !by_dir.contains_key(*d)).cloned().collect();
        for d in gone {
            marks::remove(&d, &file);
            written.remove(&d);
        }
        if done {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// "just now", "12 s ago", "3 min ago", "2 h ago", in the language shown.
pub(super) fn ago(d: Duration) -> String {
    match d.as_secs() {
        0..=2 => tr("just now").into(),
        s @ 3..=59 => trf!("{s} s ago", s = s),
        s @ 60..=3599 => trf!("{m} min ago", m = s / 60),
        s => trf!("{h} h ago", h = s / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_in_a_chosen_folder_goes_along_with_it() {
        let d = if cfg!(windows) { Path::new(r"C:\w") } else { Path::new("/w") };
        let all = ["x/node_modules", "x/node_modules/a/node_modules", "x/node_modules2", "b.txt", "x/node_modules/c.txt"].map(|p| d.join(p)).to_vec();
        assert_eq!(without_inner(all), ["x/node_modules", "x/node_modules2", "b.txt"].map(|p| d.join(p)));
    }

    #[test]
    fn says_how_long_is_left_in_plain_words() {
        assert_eq!(time_left(2.0), "almost done");
        assert_eq!(time_left(40.0), "about 40 s left");
        assert_eq!(time_left(61.0), "about 2 min left");
        assert_eq!(time_left(3700.0), "about 1 h 1 min left");
    }

    #[test]
    fn many_small_files_take_as_long_as_their_number_says() {
        let p = Progress { stage: Stage::Working, files_total: 1001, files_done: 1, bytes_total: 2000, bytes_done: 1000, current: String::new(), speed: None, skipped: 0, failed: vec![], handed_off: vec![], cancelled: false };
        assert_eq!(secs_left(&p, (1000.0, 100.0)), Some(10.0));
        assert_eq!(secs_left(&p, (10.0, 1000.0)), Some(100.0));
        assert_eq!(secs_left(&p, (0.0, 0.0)), None, "nothing to go by");
        let p = Progress { files_total: 4, files_done: 3, bytes_total: 6000 << 20, bytes_done: 5000 << 20, ..p };
        assert_eq!(secs_left(&p, ((100 << 20) as f64, 0.01)), Some(10.0), "one big file left");
    }
}
