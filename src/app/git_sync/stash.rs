//! Stashes in the menu of the branch: the ones of the branch in front, those of others a step further, what's in one, and
//! a field to make one. The menu shows one page at a time, in the same place.

use super::*;
use crate::git::{Aside, Changes, Kept, Known, Say, Stash, Status};

const ROW: f32 = 28.0;
/// Rows of stashes above the branches before they scroll.
const FEW: usize = 3;

#[derive(Default, Clone, PartialEq)]
pub(super) enum Page {
    #[default]
    Branches,
    /// the name for a new one, as it's being typed
    New(String),
    Others,
    /// what's in one, by its commit
    One(String),
}

/// What's in each stash that was shown, by its commit: that never changes.
#[derive(Default)]
pub(super) struct Contents {
    known: HashMap<String, Arc<Vec<Kept>>>,
    asking: bool,
}

/// What a stash is called here.
fn title(s: &Stash) -> String {
    if s.name.is_empty() { git_ui::date(s.at) } else { git::plain(&s.name) }
}

fn whose(s: &Stash) -> String {
    s.branch.as_deref().map_or_else(|| tr("Without a branch").to_string(), git::plain)
}

/// The line at the top of a page, with the way back. Whether that was clicked.
fn head(ui: &mut Ui, label: &str) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let back = icon_button_sized(ui, I_BACK, vec2(28.0, ROW), tr("Back"), true).clicked();
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let g = truncated(ui, label, FontId::proportional(13.5), TEXT(), r.width() - 6.0);
        let cut = g.elided;
        ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, TEXT());
        if cut {
            let _ = resp.on_hover_text(label);
        }
        back
    })
    .inner
}

fn line_between(ui: &mut Ui) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

impl App {
    /// The ones of the branch in front.
    pub(in crate::app) fn own_stashes<'a>(&self, s: &'a Status) -> Vec<&'a Stash> {
        let old = self.git_program().is_some_and(|g| g.old.is_some());
        let Some(b) = &s.head.branch else { return Vec::new() };
        s.stashes.iter().filter(|t| t.is_of(b, old)).collect()
    }

    /// Does something with a stash, and says what came of it when there's something to say.
    pub(in crate::app) fn git_stash(&mut self, top: PathBuf, what: Aside) {
        let of = Of::Repo(top.clone());
        let Some(program) = self.git_program().filter(|_| !self.git.sync.busy(&of)) else { return };
        let title = match &what {
            Aside::Put(_) => tr("Not stashed"),
            Aside::Back(_) | Aside::Copy(_) => tr("Not brought back"),
            Aside::Delete(_) => tr("The stash wasn't deleted"),
        };
        // from another branch: said once it's done, as it's hard to see
        let moved = match &what {
            Aside::Back(id) | Aside::Copy(id) => self.git_state(&top).and_then(|s| {
                let from = s.stashes.iter().find(|t| t.id == *id)?;
                (!self.own_stashes(&s).contains(&from)).then(|| trf!("The changes from {from} are on {branch} now", from = whose(from), branch = s.head.name()))
            }),
            _ => None,
        };
        let (own, net) = self.trusted(&top);
        let (id, _, _, busy) = self.begin(String::new(), of, true);
        let (at, job) = (top.clone(), what.clone());
        let job = move || {
            let _busy = busy.wait();
            program.stash(&at, &job, own.as_deref(), net.as_deref())
        };
        self.aside("git-stash", job, move |app, done| {
            app.git.sync.end(id);
            app.git_changed(&top);
            match done {
                Ok(None) => {
                    if let Some(m) = moved {
                        app.toast(m, false);
                    }
                }
                Ok(Some(s)) => app.git_say(s),
                Err(why) => app.git_stopped(title.into(), why, Again::Stash(top, what)),
            }
        });
    }

    pub(super) fn git_say(&mut self, s: Say) {
        self.note(s.title, s.text);
    }

    /// What there is to do about changes that would be lost.
    pub(super) fn ways_out(again: &Again, along: bool) -> Vec<(&'static str, &'static str, Do)> {
        match again {
            Again::Switch(top, to, _) => {
                let go = |c| Do::Switch(top.clone(), to.clone(), c);
                let mut all = vec![(tr("Stash and switch"), tr("The changes stay in a stash of the branch you leave"), go(Changes::Stash))];
                if along {
                    all.push((tr("Take them along"), tr("They fit onto the other branch without a conflict"), go(Changes::Along)));
                }
                all
            }
            Again::Step(top, Step::Pull, false) => vec![(tr("Stash, pull, bring back"), tr("Where both sides changed the same lines, you choose afterwards"), Do::PullAround(top.clone()))],
            _ => Vec::new(),
        }
    }

    /// Asks what's in the ones that weren't shown yet.
    fn look_into_stashes(&mut self, known: &Arc<Known>, s: &Status) {
        let c = &mut self.git.sync.contents;
        let new: Vec<Stash> = s.stashes.iter().filter(|t| !c.known.contains_key(&t.id)).cloned().collect();
        if new.is_empty() || c.asking {
            return;
        }
        let Some(program) = self.git_program() else { return };
        self.git.sync.contents.asking = true;
        let k = known.clone();
        let job = move || {
            let found = program.in_stashes(&k, &new).unwrap_or_else(|e| {
                log::debug!("nothing said about stashes: {e:?}");
                Vec::new()
            });
            (new, found)
        };
        self.aside("git-stashes", job, |app, (new, found)| {
            let c = &mut app.git.sync.contents;
            c.asking = false;
            // a long day in many repositories doesn't add up
            if c.known.len() > 2000 {
                c.known.clear();
            }
            let mut found = found.into_iter();
            c.known.extend(new.into_iter().map(|s| (s.id, Arc::new(found.next().unwrap_or_default()))));
        });
    }

    fn stash_row(&mut self, ui: &mut Ui, s: &Stash) {
        let n = self.git.sync.contents.known.get(&s.id).map_or(0, |f| f.len());
        let files = if n > 0 { trn!(n, "{n} file", "{n} files") } else { String::new() };
        let tip = if s.by_itself { trf!("From {date}, when the branch was left", date = git_ui::date(s.at)) } else if s.name.is_empty() { String::new() } else { trf!("From {date}", date = git_ui::date(s.at)) };
        if menu_line(ui, I_STASH, &title(s), &files, true, false, &tip).clicked() {
            self.git.sync.menu.page = Page::One(s.id.clone());
        }
    }

    /// Above the branches: a way to stash what's changed, the stashes of this branch, and the way to the others. How high
    /// that is.
    pub(super) fn stash_lines(&mut self, ui: &mut Ui, known: &Arc<Known>, s: &Status, busy: bool) -> f32 {
        self.look_into_stashes(known, s);
        let start = ui.cursor().top();
        if s.changes > 0 {
            let no = if s.head.commit.is_none() {
                tr("There's no commit here yet, and a stash is made on one. Make the first commit, then it works.")
            } else if s.head.doing.is_some_and(|d| d != git::Doing::Bisect) {
                tr("Something begun here isn't finished, such as a merge. Finish it or give it up first, in a Git client or a terminal.")
            } else {
                ""
            };
            let on = no.is_empty() && !busy;
            let tip = if no.is_empty() { tr("Puts everything that's changed aside, new files too, and leaves the folder as in the last commit") } else { no };
            if menu_line(ui, I_ADD, tr("Stash changes…"), "", on, false, tip).clicked() && on {
                self.git.sync.menu.page = Page::New(String::new());
            }
        }
        let own: Vec<Stash> = self.own_stashes(s).into_iter().cloned().collect();
        if !own.is_empty() {
            egui::ScrollArea::vertical().id_salt("stashes").max_height(ROW * FEW as f32).auto_shrink([false, true]).show_rows(ui, ROW, own.len(), |ui, range| {
                for i in range {
                    self.stash_row(ui, &own[i]);
                }
            });
        }
        let others = s.stashes.len() - own.len();
        if others > 0 && menu_line(ui, " ", tr("Stashes of other branches"), &fmt_count(others), true, false, "").clicked() {
            self.git.sync.menu.page = Page::Others;
        }
        if ui.cursor().top() > start {
            line_between(ui);
        }
        ui.cursor().top() - start
    }

    /// The menu while it doesn't show the branches. False when it does.
    pub(super) fn stash_page(&mut self, ui: &mut Ui, top: &Path, known: &Arc<Known>, s: &Status, busy: bool) -> bool {
        let page = self.git.sync.menu.page.clone();
        if page == Page::Branches {
            return false;
        }
        self.look_into_stashes(known, s);
        let mut to = page.clone();
        let mut act = None;
        match page {
            Page::Branches => {}
            Page::New(mut name) => {
                if head(ui, tr("Stash changes")) {
                    to = Page::Branches;
                } else {
                    ui.add_space(4.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut name).hint_text(tr("Name, if you like")).char_limit(200).desired_width(f32::INFINITY).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Name")));
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    if !ui.ctx().egui_wants_keyboard_input() {
                        r.request_focus();
                    }
                    ui.add_space(8.0);
                    let line = vec2(ui.available_width(), 32.0);
                    let go = ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add_enabled(!busy, primary_button(tr("Stash"), !busy)).on_hover_text(tr("New files go too, ignored ones stay")).clicked()).inner;
                    if (go || enter) && !busy {
                        act = Some(Do::Stash(top.to_path_buf(), Aside::Put(name.clone())));
                    }
                    to = Page::New(name);
                }
            }
            Page::Others => {
                let own = self.own_stashes(s);
                let mut groups: Vec<(Option<&str>, Vec<&Stash>)> = Vec::new();
                for t in s.stashes.iter().filter(|t| !own.contains(t)) {
                    match groups.iter_mut().find(|g| g.0 == t.branch.as_deref()) {
                        Some(g) => g.1.push(t),
                        None => groups.push((t.branch.as_deref(), vec![t])),
                    }
                }
                let rows: Vec<(bool, &Stash)> = groups.into_iter().flat_map(|(_, all)| std::iter::once((true, all[0])).chain(all.into_iter().map(|t| (false, t)))).collect();
                if head(ui, tr("Stashes of other branches")) || rows.is_empty() {
                    to = Page::Branches;
                }
                line_between(ui);
                let most = ((ui.ctx().content_rect().height() - 130.0) / ROW).clamp(3.0, 14.0).floor();
                egui::ScrollArea::vertical().id_salt("others").max_height(ROW * most).auto_shrink([false, true]).show_rows(ui, ROW, rows.len(), |ui, range| {
                    for (is_head, t) in &rows[range] {
                        if *is_head {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                            let g = truncated(ui, &whose(t), FontId::proportional(12.0), DIM(), r.width() - 20.0);
                            let cut = g.elided;
                            ui.painter().galley(pos2(r.left() + 7.0, r.center().y - g.size().y / 2.0), g, DIM());
                            if cut {
                                let _ = resp.on_hover_text(whose(t));
                            }
                        } else {
                            self.stash_row(ui, t);
                        }
                    }
                });
                if let Page::One(id) = &self.git.sync.menu.page {
                    to = Page::One(id.clone());
                }
            }
            Page::One(id) => {
                let Some(t) = s.stashes.iter().find(|t| t.id == id) else {
                    // brought back or deleted meanwhile
                    self.git.sync.menu.page = Page::Branches;
                    ui.ctx().request_repaint();
                    return true;
                };
                let own = self.own_stashes(s).contains(&t);
                if head(ui, &title(t)) {
                    to = if own { Page::Branches } else { Page::Others };
                }
                let about = if t.name.is_empty() { whose(t) } else { format!("{}, {}", git_ui::date(t.at), whose(t)) };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                let g = truncated(ui, &about, FontId::proportional(12.0), DIM(), r.width() - 38.0);
                let cut = g.elided;
                ui.painter().galley(pos2(r.left() + 32.0, r.top()), g, DIM());
                if cut {
                    let _ = resp.on_hover_text(about);
                }
                line_between(ui);
                self.stash_files(ui, &t.id);
                line_between(ui);
                let here = s.head.name();
                let back = if own { tr("Bring back").to_string() } else { trf!("Bring back onto {branch}", branch = here) };
                let from = || trf!("It was made on {from}. Its changes come to {branch}.", from = whose(t), branch = here);
                let tip = |s: &str| if own { s.to_string() } else { format!("{}\n{s}", from()) };
                for (glyph, label, tip, what) in [
                    (I_UNDO, back.as_str(), tip(tr("The changes are in the folder again, and the stash is gone once all of them are")), Aside::Back(t.id.clone())),
                    (I_COPY, tr("Apply"), tip(tr("The changes are in the folder again, and the stash stays")), Aside::Copy(t.id.clone())),
                ] {
                    if menu_line(ui, glyph, label, "", !busy, false, &tip).clicked() && !busy {
                        act = Some(Do::Stash(top.to_path_buf(), what));
                    }
                }
                if menu_line(ui, I_DELETE, tr("Delete…"), "", !busy, false, "").clicked() && !busy {
                    self.git.sync.ask = Some(Ask::Delete { top: top.to_path_buf(), id: t.id.clone(), title: title(t), branch: whose(t) });
                    ui.close();
                }
            }
        }
        self.git.sync.menu.page = to;
        if let Some(a) = act {
            self.acts.push(Act::Git(a));
            ui.close();
        }
        true
    }

    /// The files in a stash, each with its mark.
    fn stash_files(&self, ui: &mut Ui, id: &str) {
        const FILE: f32 = 24.0;
        let most = ((ui.ctx().content_rect().height() - 300.0) / FILE).clamp(2.0, 10.0).floor();
        let Some(files) = self.git.sync.contents.known.get(id) else {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), FILE), Sense::hover());
            chrome::shimmer(ui, Rect::from_center_size(r.center(), vec2(160.0, 3.0)));
            return;
        };
        egui::ScrollArea::vertical().id_salt(("in-stash", id)).max_height(FILE * most).auto_shrink([false, true]).show_rows(ui, FILE, files.len(), |ui, range| {
            for f in &files[range] {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), FILE), Sense::hover());
                let gone = f.mark == 0;
                let colour = if gone { DIM() } else { TEXT() };
                git_ui::draw_mark(ui.painter(), pos2(r.left() + 14.0, r.center().y), f.mark);
                let mut end = r.right() - 10.0;
                if gone {
                    let g = truncated(ui, tr("Gone"), FontId::proportional(12.0), DIM(), 90.0);
                    end -= g.size().x;
                    ui.painter().galley(pos2(end, r.center().y - g.size().y / 2.0), g, DIM());
                    end -= 10.0;
                }
                let path = git::plain(&String::from_utf8_lossy(&f.path));
                // the name is at the end of a path
                let g = shelf::both_ends(ui, &path, FontId::proportional(13.0), colour, end - r.left() - 32.0, 7);
                ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, colour);
                let _ = resp.on_hover_text(path);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_refused_step_offers() {
        let top = PathBuf::from("/srv/a");
        let to = To::Branch(Branch { name: "side".into(), remote: None });
        let n = |a: Again, along| App::ways_out(&a, along).len();
        assert_eq!((n(Again::Switch(top.clone(), to.clone(), Changes::Stay), true), n(Again::Switch(top.clone(), to, Changes::Stay), false)), (2, 1));
        assert_eq!((n(Again::Step(top.clone(), Step::Pull, false), false), n(Again::Step(top, Step::Push, false), false)), (1, 0));
    }
}
