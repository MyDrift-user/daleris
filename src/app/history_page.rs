//! Settings > History: what was done to files, by day, to look through, to find a file again, and to take back what can
//! be. What's written down and where is in `crate::history`.

use super::ops::file_name;
use super::settings_page::{self, button, small_btn};
use super::*;
use crate::history::{self, Deed, Entry};

/// What the page shows, one kind at a time or all.
const KINDS: [(&str, &[Deed]); 6] = [
    (tx("Everything"), &[]),
    (tx("Renamed"), &[Deed::Rename]),
    (tx("Copied and moved"), &[Deed::Copy, Deed::Move, Deed::Pack, Deed::Undo]),
    (tx("Deleted"), &[Deed::Recycle, Deed::Erase, Deed::Restore]),
    (tx("Saved and new"), &[Deed::Save, Deed::New]),
    (tx("Downloaded"), &[Deed::Download]),
];

/// How long it's kept, in days; 0 is for good.
pub(super) const DAYS: [u32; 4] = [30, 90, 365, 0];

enum Line {
    Day(String),
    Item(usize),
}

#[derive(Default)]
pub(super) struct HistoryView {
    /// newest first
    pub entries: Vec<Entry>,
    /// some of them are written down, so there's something to clear
    written: bool,
    /// what the entries were read from, and when that was looked at
    of: Option<std::time::SystemTime>,
    looked: Option<Instant>,
    /// when the page was last on the screen
    drawn: Option<Instant>,
    loading: bool,
    pub query: String,
    kind: usize,
    /// what of them is shown, and what that was made for
    lines: Vec<Line>,
    made_for: Option<(String, usize, usize, u64)>,
    clearing: bool,
}

pub(super) fn filetime(ms: u64) -> u64 {
    (ms / 1000 + crate::fscommon::UNIX_EPOCH_AS_FILETIME_SECS) * 10_000_000
}

/// What was done, in a sentence.
pub(super) fn sentence(e: &Entry) -> String {
    let n = e.count;
    let name = e.from.first().map(|p| file_name(p)).unwrap_or_default();
    let to = e.to.first().map(|p| file_name(p)).unwrap_or_default();
    match (e.deed, n) {
        (Deed::Rename, 1) => trf!("{old} renamed to {new}", old = name, new = to),
        (Deed::Rename, _) => trn!(n, "{n} item renamed", "{n} items renamed"),
        (Deed::Copy, 1) => trf!("{name} copied to {folder}", name = name, folder = to),
        (Deed::Copy, _) => trn!(n, "{n} item copied to {folder}", "{n} items copied to {folder}", folder = to),
        (Deed::Move, 1) => trf!("{name} moved to {folder}", name = name, folder = to),
        (Deed::Move, _) => trn!(n, "{n} item moved to {folder}", "{n} items moved to {folder}", folder = to),
        (Deed::Recycle, 1) => trf!("{name} deleted", name = name),
        (Deed::Recycle, _) => trn!(n, "{n} item deleted", "{n} items deleted"),
        (Deed::Erase, 1) => trf!("{name} deleted for good", name = name),
        (Deed::Erase, _) => trn!(n, "{n} item deleted for good", "{n} items deleted for good"),
        (Deed::Pack, 1) => trf!("{name} compressed to {zip}", name = name, zip = to),
        (Deed::Pack, _) => trn!(n, "{n} item compressed to {zip}", "{n} items compressed to {zip}", zip = to),
        (Deed::New, _) => trf!("{name} created", name = name),
        (Deed::Save, 1) if !e.by.is_empty() => trf!("{name} saved by {app}", name = name, app = e.by),
        (Deed::Save, 1) => trf!("{name} saved", name = name),
        (Deed::Save, _) => trn!(n, "{n} item saved", "{n} items saved"),
        (Deed::Undo, 1) => trf!("{name}: taken back", name = name),
        (Deed::Undo, _) => trn!(n, "{n} item: taken back", "{n} items: taken back"),
        (Deed::Restore, 1) => trf!("{name} restored", name = name),
        (Deed::Restore, _) => trn!(n, "{n} item restored", "{n} items restored"),
        // a torrent has a name rather than a site, mostly the one the file has now
        (Deed::Download, _) if e.by == name => trf!("{name} downloaded", name = name),
        (Deed::Download, _) if !e.by.contains("://") => trf!("{name} downloaded from {site}", name = name, site = e.by),
        (Deed::Download, _) => trf!("{name} downloaded from {site}", name = name, site = history::site(&e.by)),
    }
}

pub(super) fn glyph(d: Deed) -> &'static str {
    match d {
        Deed::Rename => I_RENAME,
        Deed::Copy => I_COPY,
        Deed::Move => I_FWD,
        Deed::Recycle | Deed::Erase => I_DELETE,
        Deed::Pack => I_FOLDER,
        Deed::New => I_ADD,
        Deed::Save => I_SAVE,
        Deed::Undo | Deed::Restore => I_UNDO,
        Deed::Download => I_DOWNLOAD,
    }
}

/// Whether the page can take it back: only what's known whole, and never by deleting something.
pub(super) fn can_undo(e: &Entry) -> bool {
    let known = match e.deed {
        Deed::Rename | Deed::Recycle => true,
        // by the folder alone it could be somebody else's file of that name
        Deed::Move => e.to.len() == e.from.len() + 1,
        _ => false,
    };
    known && e.count == e.from.len() && !e.from.is_empty()
}

/// Of what was moved, as from where and to where: what got another name there, such as a number, goes back under the one
/// it had, by a rename. Gives back those, and the others, which a move has to bring under the name they have.
#[allow(clippy::type_complexity)]
fn by_name(pairs: Vec<(PathBuf, PathBuf)>) -> (Vec<(PathBuf, PathBuf)>, Vec<(PathBuf, PathBuf)>) {
    pairs.into_iter().partition(|(from, to)| from.file_name() != to.file_name() && crate::fileops::rename_no_replace(to, from).is_ok())
}

/// Whether an entry is about `words`, all in lower case.
fn about(e: &Entry, words: &[String]) -> bool {
    let has = |w: &String| {
        let path = |p: &PathBuf| p.to_string_lossy().to_lowercase().contains(w.as_str());
        e.from.iter().any(path) || e.to.iter().any(path) || e.by.to_lowercase().contains(w.as_str())
    };
    words.iter().all(has)
}

impl App {
    /// Reads the history again when it changed, beside the window; looked at every other second while it's on screen.
    pub(super) fn follow_history(&mut self) {
        let v = &mut self.history;
        // just opened, or back from another tab: what happened meanwhile is there at once
        if v.drawn.replace(Instant::now()).is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            v.looked = None;
        }
        if v.loading || v.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        (v.loading, v.looked) = (true, Some(Instant::now()));
        let (days, before) = (self.settings.history_days, self.history.of);
        let first = self.history.made_for.is_none();
        let folder = self.places.iter().find(|p| p.name == "Downloads").map(|p| p.path.clone()); // i18n-ignore: a place name the code compares
        self.aside(
            "history-read",
            move || {
                let of = history::changed();
                let came = folder.as_deref().and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
                let of = of.max(came);
                if of == before && !first {
                    return (of, None);
                }
                let mut all = history::read(days);
                let written = !all.is_empty();
                let since = if days == 0 { 0 } else { history::now().saturating_sub(u64::from(days) * 86_400_000) };
                // those Daleris fetched itself are written down, and in the folder as well
                let noted: HashSet<PathBuf> = all.iter().filter(|e| e.deed == Deed::Download).flat_map(|e| e.from.clone()).collect();
                all.extend(folder.map(|f| history::downloads(&f)).unwrap_or_default().into_iter().filter(|e| e.at >= since && !e.from.iter().any(|p| noted.contains(p))));
                all.sort_by_key(|e| std::cmp::Reverse(e.at));
                (of, Some((all, written)))
            },
            |app, (of, all)| {
                let v = &mut app.history;
                (v.loading, v.of) = (false, of);
                if let Some((all, written)) = all {
                    (v.entries, v.written, v.made_for) = (all, written, None);
                }
            },
        );
    }

    pub(super) fn page_history(&mut self, ui: &mut Ui) {
        self.follow_history();
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        let mut ch = false;
        settings_page::group(ui, |ui| {
            ch |= settings_page::switch_row(ui, 0.0, &mut self.settings.history, "history", tr("Keep a history"), tr("What's done to files in Daleris, and what other programs save through its file dialog. It stays on this PC. Files in the Downloads folder say themselves where they're from."), None);
            let names = [30, 90].map(|n: usize| trn!(n, "{n} day", "{n} days"));
            let options = [names[0].as_str(), names[1].as_str(), tr("A year"), tr("For good")];
            let at = DAYS.iter().position(|d| *d == self.settings.history_days).unwrap_or(1);
            if let Some(i) = settings_page::choice_row(ui, "history_days", tr("Keep it for"), "", &options, at) {
                self.settings.history_days = DAYS[i];
                self.history.looked = None;
                self.history.of = None;
                ch = true;
            }
            let mut clear = false;
            let asked = self.history.clearing;
            settings_page::row(ui, 0.0, tr("Clear the history"), None, tr("Forgets all of it. The files stay as they are."), |ui| {
                let b = button(ui, None, if asked { tr("Really clear it?") } else { tr("Clear it") }, self.history.written);
                clear = b.clicked();
                if asked && !b.contains_pointer() && ui.input(|i| i.pointer.any_pressed()) {
                    self.history.clearing = false;
                }
                b
            });
            if clear && asked {
                history::clear();
                self.history = HistoryView { query: std::mem::take(&mut self.history.query), kind: self.history.kind, ..Default::default() };
            } else if clear {
                self.history.clearing = true;
            }
        });
        if ch {
            self.save_settings();
        }
        ui.add_space(14.0);
        settings_page::group(ui, |ui| self.recents_rows(ui));
        ui.add_space(22.0);

        // looking through it
        ui.horizontal(|ui| {
            let items: Vec<(String, bool)> = KINDS.iter().map(|(l, _)| (tr(l).to_string(), true)).collect();
            let w = 190.0;
            let field = ui.add(egui::TextEdit::singleline(&mut self.history.query).hint_text(tr("Search the history")).desired_width((ui.available_width() - w - ui.spacing().item_spacing.x).max(80.0)).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Search the history")));
            let kind = self.history.kind;
            if let (_, Some(i)) = picker::field_dropdown(ui, "history-kind", w, &items[kind].0, &items, Some(kind), true) {
                self.history.kind = i;
            }
        });
        ui.add_space(8.0);
        self.history_lines();
        if self.history.lines.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
            let text = if !self.history.query.trim().is_empty() || self.history.kind != 0 { tr("Nothing like that in the history.") } else if self.settings.history { tr("Nothing yet.") } else { tr("No history is kept.") };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.5), DIM());
            return;
        }
        self.history_list(ui);
    }

    /// What's shown: the entries that fit, with a title for each day.
    fn history_lines(&mut self) {
        let v = &mut self.history;
        let day = |ms: u64| crate::util::filetime_local(filetime(ms));
        let today = history::now();
        let key = (v.query.trim().to_lowercase(), v.kind, v.entries.len(), today / 60_000);
        if v.made_for.as_ref() == Some(&key) {
            return;
        }
        let words: Vec<String> = key.0.split_whitespace().map(str::to_string).collect();
        let kinds = KINDS[v.kind].1;
        let date = |t: &crate::util::LocalTime| (t.year, t.month, t.day);
        let (now, before) = (date(&day(today)), date(&day(today.saturating_sub(86_400_000))));
        let mut last = None;
        v.lines.clear();
        for (i, e) in v.entries.iter().enumerate() {
            if !(kinds.is_empty() || kinds.contains(&e.deed)) || !about(e, &words) {
                continue;
            }
            let d = date(&day(e.at));
            if last != Some(d) {
                last = Some(d);
                let whole = crate::util::fmt_filetime(filetime(e.at));
                v.lines.push(Line::Day(if d == now { tr("Today").into() } else if d == before { tr("Yesterday").into() } else { whole.split(' ').next().unwrap_or_default().to_string() }));
            }
            v.lines.push(Line::Item(i));
        }
        v.made_for = Some(key);
    }

    fn history_list(&mut self, ui: &mut Ui) {
        const DAY: f32 = 36.0;
        const ITEM: f32 = 46.0;
        let high = |l: &Line| if matches!(l, Line::Day(_)) { DAY } else { ITEM };
        let total: f32 = self.history.lines.iter().map(high).sum();
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
        // only what's on the screen is drawn: a history can be long
        let view = ui.clip_rect();
        let mut y = area.top();
        let (mut open, mut undo) = (None, None);
        let lines = std::mem::take(&mut self.history.lines);
        for l in &lines {
            let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), high(l)));
            y += r.height();
            if r.bottom() < view.top() {
                continue;
            }
            if r.top() > view.bottom() {
                break;
            }
            let i = match l {
                Line::Day(d) => {
                    ui.painter().text(pos2(r.left() + 2.0, r.bottom() - 8.0), Align2::LEFT_BOTTOM, d, FontId::proportional(12.5), DIM());
                    continue;
                }
                Line::Item(i) => *i,
            };
            let Some(e) = self.history.entries.get(i) else { continue };
            let resp = ui.interact(r, ui.scope_id().with(("history", e.at, i)), Sense::click());
            let title = sentence(e);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &title));
            let lit = resp.contains_pointer();
            if lit || resp.has_focus() {
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), CornerRadius::same(R_PART()), HOVER());
            }
            sign(ui.painter(), pos2(r.left() + 20.0, r.center().y), glyph(e.deed), 14.0, DIM());
            let whole = crate::util::fmt_filetime(filetime(e.at));
            let time = whole.split(' ').nth(1).unwrap_or_default();
            ui.painter().text(pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, time, FontId::proportional(12.0), DIM());
            let back = can_undo(e);
            let room = r.width() - 40.0 - 56.0 - if back { 30.0 } else { 0.0 };
            let t = truncated(ui, &title, FontId::proportional(13.5), TEXT(), room);
            ui.painter().galley(pos2(r.left() + 40.0, r.top() + 15.0 - t.size().y / 2.0), t, TEXT());
            let place = e.folder().map(|f| f.display().to_string()).unwrap_or_default();
            let p = truncated(ui, &place, FontId::proportional(12.0), DIM(), room);
            ui.painter().galley(pos2(r.left() + 40.0, r.top() + 32.0 - p.size().y / 2.0), p, DIM());
            if back && lit {
                let mut at = ui.new_child(egui::UiBuilder::new().id_salt(("history-undo", i)).max_rect(Rect::from_center_size(pos2(r.right() - 64.0, r.center().y), vec2(26.0, 26.0))));
                if small_btn(&mut at, I_UNDO, tr("Take it back")) {
                    undo = Some(e.clone());
                }
            }
            if resp.clicked() {
                open = e.result().or_else(|| e.folder()).map(|p| (p, e.result().is_some()));
            }
            glass::context_menu(&resp, |ui| {
                if let Some(p) = e.result() {
                    if menu_item(ui, I_FOLDER, tr("Show in its folder"), "") {
                        open = Some((p.clone(), true));
                    }
                    if menu_item(ui, I_PATH, tr("Copy as path"), "") {
                        shell::clipboard_set_text(&p.display().to_string());
                    }
                } else if let Some(f) = e.folder() {
                    if menu_item(ui, I_FOLDER, tr("Open its folder"), "") {
                        open = Some((f, false));
                    }
                }
                if e.deed == Deed::Download && e.by.contains("://") && menu_item(ui, I_COPY, tr("Copy the download address"), "") {
                    shell::clipboard_set_text(&e.by);
                }
                if back && menu_item(ui, I_UNDO, tr("Take it back"), "") {
                    undo = Some(e.clone());
                }
            });
            // each by its whole path, as the row has the name of only one
            let mut tip: Vec<String> = Vec::new();
            for (k, f) in e.from.iter().take(12).enumerate() {
                tip.push(match (e.deed, e.to.get(k)) {
                    (Deed::Rename, Some(t)) => trf!("{old} renamed to {new}", old = f.display(), new = file_name(t)),
                    _ => f.display().to_string(),
                });
            }
            if e.count > tip.len() {
                let more = e.count - tip.len();
                tip.push(trn!(more, "and {n} more", "and {n} more"));
            }
            if e.deed == Deed::Download {
                tip.push(e.by.clone());
            }
            resp.on_hover_text(tip.join("\n"));
        }
        self.history.lines = lines;
        if let Some((p, select)) = open {
            let (dir, name) = if select { (p.parent().map(Path::to_path_buf), p.file_name().map(|n| n.to_string_lossy().into_owned())) } else { (Some(p.clone()), None) };
            if let Some(dir) = dir {
                self.acts.push(Act::OpenAt(dir, name));
            }
        }
        if let Some(e) = undo {
            self.take_back(e);
        }
    }

    /// Takes back what an entry says, the way Ctrl+Z does: never over something that's there now.
    pub(super) fn take_back(&mut self, e: Entry) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        match e.deed {
            Deed::Move => {
                let Some(lane) = e.to.first().cloned() else { return };
                let pairs = e.from.into_iter().zip(e.to.into_iter().skip(1)).collect();
                let rename = move || {
                    let (home, rest) = by_name(pairs);
                    shelf::follow_move(&home.iter().map(|(from, to)| (to.clone(), from.clone())).collect::<Vec<_>>(), false);
                    history::note(Deed::Undo, &home.into_iter().map(|p| p.0).collect::<Vec<_>>(), &[], "");
                    rest
                };
                self.away(&lane, "undo", rename, |app, rest| {
                    app.sizer.clear();
                    // each back to the folder it was in
                    let mut by_folder: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
                    for (from, now) in rest {
                        let Some(dir) = from.parent() else { continue };
                        match by_folder.iter_mut().find(|(d, _)| d == dir) {
                            Some((_, v)) => v.push(now),
                            None => by_folder.push((dir.to_path_buf(), vec![now])),
                        }
                    }
                    for (dir, files) in by_folder {
                        app.start_job(crate::fileops::Kind::Move, files, Some(dir));
                    }
                });
            }
            Deed::Rename => {
                let lane = e.from[0].clone();
                bg::submit(&lane, "undo", move || {
                    let steps: Vec<(PathBuf, PathBuf)> = e.from.into_iter().zip(e.to).collect();
                    let _ = tx.send(Msg::OpDone(ops::take_back_renames(&steps, &tx).result()));
                    ctx.request_repaint();
                });
            }
            Deed::Recycle => {
                bg::spawn("undo", move || {
                    let _ = tx.send(Msg::OpDone(ops::take_back_recycled(&e.from).result()));
                    ctx.request_repaint();
                });
            }
            _ => {}
        }
        self.history.looked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(deed: Deed, from: &[&str], to: &[&str], count: usize) -> Entry {
        let v = |s: &[&str]| s.iter().map(PathBuf::from).collect();
        Entry { at: 0, deed, count, from: v(from), to: v(to), by: "https://www.example.org/x".into() }
    }

    #[test]
    fn only_what_is_known_whole_can_be_taken_back() {
        assert!(can_undo(&entry(Deed::Rename, &["/a"], &["/b"], 1)));
        assert!(can_undo(&entry(Deed::Move, &["/x/a", "/x/b"], &["/y", "/y/a (2)", "/y/b"], 2)));
        assert!(!can_undo(&entry(Deed::Move, &["/x/a"], &["/y", "/y/a"], 5000)), "not all of them are in the history");
        assert!(!can_undo(&entry(Deed::Move, &["/x/a"], &["/y"], 1)), "/y/a can be somebody else's");
        for d in [Deed::Copy, Deed::Erase, Deed::New, Deed::Save, Deed::Download] {
            assert!(!can_undo(&entry(d, &["/a"], &["/b"], 1)), "{d:?}");
        }
    }

    #[test]
    fn what_got_a_number_goes_back_under_its_own_name() {
        let d = std::env::temp_dir().join(format!("daleris-by-name-{}", std::process::id()));
        std::fs::create_dir_all(d.join("x")).unwrap();
        std::fs::create_dir_all(d.join("y")).unwrap();
        for (n, text) in [("y/a", "another"), ("y/a (2)", "mine"), ("y/b", "b"), ("y/c (2)", "c"), ("x/c", "in use")] {
            std::fs::write(d.join(n), text).unwrap();
        }
        let p = |from: &str, to: &str| (d.join(from), d.join(to));
        let (home, rest) = by_name(vec![p("x/a", "y/a (2)"), p("x/b", "y/b"), p("x/c", "y/c (2)")]);
        assert_eq!((home, rest), (vec![p("x/a", "y/a (2)")], vec![p("x/b", "y/b"), p("x/c", "y/c (2)")]));
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
        assert_eq!((read("x/a").as_str(), read("y/a").as_str(), read("x/c").as_str()), ("mine", "another", "in use"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn it_is_found_by_any_name_folder_or_site() {
        let e = entry(Deed::Move, &["/home/me/Invoice 7.pdf"], &["/srv/Archive"], 1);
        for w in ["invoice", "archive", "example.org", "me/inv"] {
            assert!(about(&e, &[w.to_string()]), "{w}");
        }
        assert!(!about(&e, &["invoice".into(), "holiday".into()]));
        assert_eq!(sentence(&e), "Invoice 7.pdf moved to Archive");
    }
}
