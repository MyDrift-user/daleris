//! The lists under the address bar and the search box while they're typed in: where the person was and what they looked
//! for lately, and for an address also the folders that complete it. What's remembered, and how, is in `crate::recent`.

use super::*;
use crate::recent::{self, Recent, What};

fn row_h() -> f32 {
    by_look(28.0, 32.0)
}
/// As many lines show before the list scrolls.
const SHOWN: f32 = 11.0;
/// A folder counts as gone to once it was open that long: those clicked through on the way don't.
const STAYED: Duration = Duration::from_secs(2);

const PLACES: &str = "recent-places";
const SEARCHES: &str = "recent-searches";

pub(super) struct Line {
    text: String,
    /// remembered, so it can be forgotten; or else a folder that completes what's typed
    known: bool,
    /// what's shown for it, when that's not the text: a repository that can be cloned
    clone: Option<String>,
}

/// What was done in the list, with the line it was done to.
enum Picked {
    Take(usize),
    /// into the field, to go on typing
    Complete(usize),
    Forget(usize),
}

/// The keys the list takes before the field sees them.
#[derive(Default)]
pub(super) struct Keys {
    by: i32,
    tab: bool,
    enter: bool,
    esc: bool,
}

/// One field's list, from frame to frame. The keyboard stays in the field all the while.
#[derive(Default)]
pub(super) struct Offer {
    pub(super) open: bool,
    /// put away, until something else is typed
    shut: bool,
    at: Option<usize>,
    /// the line Tab takes
    tab_to: Option<usize>,
    text: String,
}

#[derive(Default)]
pub(super) struct Recents {
    pub list: Recent,
    pub address: Offer,
    pub search: Offer,
    /// the address when it began to be edited: nothing is looked for by that
    began: String,
    below: Below,
    /// the folder that was remembered last
    here: Option<PathBuf>,
    /// asked whether to really forget all of it
    forgetting: bool,
    read: bool,
    /// how often the list was changed here, and how many of these changes aren't in the file yet
    changes: u32,
    saving: u32,
    /// it's to be read once they are
    read_after: bool,
}

/// The folders in the folder being typed, each with whether it shows without being asked for by name.
#[derive(Default)]
struct Below {
    dir: String,
    names: Vec<(String, bool)>,
    cancel: Arc<AtomicBool>,
}

/// The line after `at` in a list of `n`, `by` 1 or -1. Past an end it's none, which is the field itself.
fn step(at: Option<usize>, by: i32, n: usize) -> Option<usize> {
    let to = match (at, by) {
        (None, b) if b < 0 => n as i32 - 1,
        (None, _) => 0,
        (Some(a), b) => a as i32 + b,
    };
    usize::try_from(to).ok().filter(|t| *t < n)
}

fn popup_id(name: &str) -> egui::Id {
    egui::Id::unique(("offer", name))
}

/// Selects from one letter to another in a text field.
pub(super) fn select(ctx: &egui::Context, field: egui::Id, from: usize, to: usize) {
    let mut st = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(from), egui::text::CCursor::new(to))));
    st.store(ctx, field);
}

impl Offer {
    /// Before the field is drawn. `esc`: Esc only closes the list.
    pub(super) fn keys(&self, ui: &Ui, esc: bool) -> Keys {
        if !self.open || ui.input(|i| i.modifiers.any()) {
            return Keys::default();
        }
        ui.input_mut(|i| {
            let mut hit = |k| i.consume_key(egui::Modifiers::NONE, k);
            Keys { by: i32::from(hit(Key::ArrowDown)) - i32::from(hit(Key::ArrowUp)), tab: self.tab_to.is_some() && hit(Key::Tab), enter: self.at.is_some() && hit(Key::Enter), esc: esc && hit(Key::Escape) }
        })
    }

    /// Keys that would take the keyboard away from the field, and don't while the list is there for them.
    pub(super) fn filter(&self, esc: bool) -> egui::EventFilter {
        egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: self.open && self.tab_to.is_some(), escape: self.open && esc }
    }

    /// Draws the field with `add`. A click on the list, or on `also`, leaves the keyboard in it.
    pub(super) fn hold(&self, ui: &Ui, name: &str, also: Option<Rect>, add: impl FnOnce() -> Response) -> Response {
        let layer = egui::LayerId::new(egui::PopupKind::Popup.order(), popup_id(name));
        let mine = ui.ctx().pointer_interact_pos().is_some_and(|p| also.is_some_and(|a| a.contains(p)) || (self.open && ui.ctx().layer_id_at(p) == Some(layer)));
        if !mine {
            return add();
        }
        let before = ui.ctx().options(|o| o.input_options.surrender_focus_on);
        ui.ctx().options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);
        let r = add();
        ui.ctx().options_mut(|o| o.input_options.surrender_focus_on = before);
        r
    }

    /// The list, flush under `field`, while the field has the keyboard and there's something to offer.
    fn show(&mut self, ui: &Ui, name: &str, field: Rect, text: &str, lines: &[Line], keys: &Keys, focused: bool) -> Option<Picked> {
        if self.text != text {
            self.text = text.to_string();
            self.at = None;
            self.shut = false;
        }
        self.shut |= keys.esc;
        self.open = focused && !self.shut && !lines.is_empty();
        if !self.open {
            (self.at, self.tab_to) = (None, None);
            return None;
        }
        // keys pressed for the lines as they were
        let mut picked = self.tab_to.filter(|i| keys.tab && *i < lines.len()).map(Picked::Complete);
        if let (true, Some(i)) = (keys.enter, self.at.filter(|i| *i < lines.len())) {
            self.open = false;
            return Some(Picked::Take(i));
        }
        self.at = if keys.by != 0 { step(self.at, keys.by, lines.len()) } else { self.at.filter(|a| *a < lines.len()) };
        self.tab_to = self.at.or_else(|| lines.iter().position(|l| !l.known)).filter(|i| lines[*i].clone.is_none());
        // said, as it would otherwise stay as low as it was with fewer lines
        let high = row_h() * (lines.len() as f32).min(SHOWN);
        let popup = egui::Popup::new(popup_id(name), ui.ctx().clone(), field, ui.layer_id()).align(egui::RectAlign::BOTTOM_START).align_alternatives(&[]).width(field.width()).open(true);
        let list = |ui: &mut Ui| {
            ui.set_width(field.width() - by_look(14.0, 10.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().min_scrolled_height(high).max_height(high).auto_shrink([false, true]).show(ui, |ui| {
                for (i, l) in lines.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h()), Sense::click());
                    let shown = l.clone.as_ref().unwrap_or(&l.text);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, self.at == Some(i), shown));
                    if self.at == Some(i) {
                        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), SEL());
                    } else if resp.contains_pointer() {
                        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), glass::hover());
                    }
                    if self.at == Some(i) && keys.by != 0 {
                        resp.scroll_to_me(None);
                    }
                    ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, ic(if l.clone.is_some() { I_BRANCH } else if l.known { I_HISTORY } else { I_FOLDER }), icon_font(13.0), DIM());
                    let room = r.width() - 30.0 - if l.known { 30.0 } else { 8.0 };
                    let g = ending(ui, shown, room);
                    ui.painter().galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, TEXT());
                    if l.known && arrange::end_button(ui, r, 0, I_CLOSE, tr("Forget"), resp.contains_pointer() || self.at == Some(i)) {
                        picked = Some(Picked::Forget(i));
                    } else if resp.clicked() {
                        picked = Some(Picked::Take(i));
                    }
                }
            });
        };
        if own() {
            glass::show_hung(popup, ui.ctx(), field, list);
        } else {
            glass::show(popup, ui.ctx(), list);
        }
        picked
    }
}

/// A text on one line, with its start cut off when it's too long: what an address ends with tells it apart.
fn ending(ui: &Ui, text: &str, room: f32) -> Arc<egui::Galley> {
    let lay = |s: String| ui.fonts_mut(|f| f.layout_no_wrap(s, FontId::proportional(13.5), TEXT()));
    let g = lay(text.to_string());
    if g.size().x <= room {
        return g;
    }
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    let fits = starts.partition_point(|&i| lay(format!("…{}", &text[i..])).size().x > room);
    lay(format!("…{}", starts.get(fits).map_or("", |&i| &text[i..])))
}

impl App {
    /// Whether this process reads and writes what's remembered: test runs and a window nobody sees yet don't.
    fn has_recents_file(&self) -> bool {
        self.writes_settings() || (self.picker.is_some() && self.shot.is_none())
    }

    /// Reads it again, as another window may have added to it.
    fn read_recents(&mut self) {
        self.recents.read = true;
        if !self.has_recents_file() {
            return;
        }
        // the file only has it all once the last change is in it
        if self.recents.saving > 0 {
            self.recents.read_after = true;
            return;
        }
        let changes = self.recents.changes;
        self.aside("recent", recent::read, move |app, r| {
            if app.recents.changes == changes {
                app.recents.list = r;
            } else {
                app.read_recents();
            }
        });
    }

    /// Changes the file beside the window.
    fn change_recents(&mut self, change: impl FnOnce() + Send + 'static) {
        self.recents.changes += 1;
        if self.has_recents_file() {
            self.recents.saving += 1;
            self.aside("recent", change, |app, ()| {
                app.recents.saving -= 1;
                if app.recents.saving == 0 && std::mem::take(&mut app.recents.read_after) {
                    app.read_recents();
                }
            });
        }
    }

    /// Remembers an address or a search, or with `keep` off forgets it.
    fn put_recent(&mut self, what: What, text: &str, keep: bool) {
        if keep && !self.settings.recents {
            return;
        }
        self.recents.list.put(what, text, keep);
        let text = text.to_string();
        self.change_recents(move || recent::save(what, &text, keep));
    }

    pub(super) fn remember_place(&mut self, address: &str) {
        self.put_recent(What::Place, address, true);
    }

    pub(super) fn remember_search(&mut self, t: &Tab) {
        if !t.loc.is_page() && self.intro.is_none() {
            self.put_recent(What::Search, &t.query, true);
        }
    }

    /// At the start of each frame: the folder in front, once someone stayed in it.
    pub(super) fn remember_stay(&mut self) {
        if self.intro.is_some() {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else { return };
        let Loc::Dir(p) = &t.loc else { return };
        if t.loading || t.error.is_some() || t.opened.elapsed() < STAYED || self.recents.here.as_ref() == Some(p) {
            return;
        }
        let p = p.clone();
        // a phone's address is nothing to read, or to type
        if fsx::is_remote(&p) {
            self.remember_place(&crate::remote::shown(&p));
        } else if let Some(address) = p.to_str().filter(|_| !fsx::is_shell(&p)) {
            self.remember_place(address);
        }
        self.recents.here = Some(p);
    }

    // ------------------------------------------------------------------ the address bar

    pub(super) fn begin_address(&mut self) {
        self.end_address();
        self.recents.began = self.editing_address.clone().unwrap_or_default();
        self.read_recents();
    }

    fn end_address(&mut self) {
        self.recents.address = Offer::default();
        self.recents.below.cancel.store(true, Ordering::Relaxed);
        self.recents.below = Below::default();
    }

    /// The arrow at the right end of the address bar.
    pub(super) fn address_arrow(&self, ui: &Ui, bar: Rect) -> Option<Response> {
        self.settings.recents.then(|| {
            let r = Rect::from_center_size(pos2(bar.right() - 16.0, bar.center().y), vec2(24.0, 24.0));
            let resp = ui.interact(r, ui.scope_id().with("address-arrow"), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Recent addresses")));
            if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), HOVER());
            }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_CHEV_D), icon_font(10.0), DIM());
            resp.on_hover_text(tr("Recent addresses"))
        })
    }

    /// The address bar while it's typed in. `one`: it's drawn as one shape with its list.
    pub(super) fn edit_address(&mut self, ui: &mut Ui, t: &Tab, bar: Rect, one: bool) {
        let Some(mut buf) = self.editing_address.take() else { return };
        if !one {
            ui.painter().rect_stroke(bar, CornerRadius::same(R_FIELD()), Stroke::new(by_look(1.0_f32, 2.0), ACCENT()), StrokeKind::Inside);
        }
        let arrow = self.address_arrow(ui, bar);
        // as tall as the bar, with its text in the middle, where the path was before
        let mut field = bar.shrink2(vec2(by_look(12.0, 16.0), 2.0));
        if let Some(a) = &arrow {
            field.max.x = a.rect.left() - 4.0;
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field));
        child.spacing_mut().interact_size.y = 0.0;
        let keys = self.recents.address.keys(ui, true);
        let te = egui::TextEdit::singleline(&mut buf)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .min_size(field.size())
            .desired_width(field.width())
            .hint_text(tr("Type a path, e.g. C:\\Users, %APPDATA% or \\\\server\\share"))
            .font(FontId::proportional(13.5))
            .event_filter(self.recents.address.filter(true));
        let r = self.recents.address.hold(ui, PLACES, arrow.as_ref().map(|a| a.rect), || child.add(te));
        // while its right-click menu is open, the typing goes on
        let menu = chrome::text_menu(ui, &r, &mut buf);
        if std::mem::take(&mut self.focus_address) {
            r.request_focus();
            select(ui.ctx(), r.id, 0, buf.chars().count());
        }
        if arrow.is_some_and(|a| a.clicked()) {
            self.recents.address.shut = self.recents.address.open;
        }
        let lines = self.address_lines(t, &buf);
        match self.recents.address.show(ui, PLACES, bar, &buf, &lines, &keys, r.has_focus() && !menu) {
            Some(Picked::Take(i)) => {
                r.surrender_focus();
                self.end_address();
                self.go_to_typed(&lines[i].text);
                return;
            }
            Some(Picked::Complete(i)) => {
                buf.clone_from(&lines[i].text);
                if !buf.ends_with(std::path::MAIN_SEPARATOR) {
                    buf.push(std::path::MAIN_SEPARATOR);
                }
                let end = buf.chars().count();
                select(ui.ctx(), r.id, end, end);
                ui.ctx().request_repaint();
            }
            Some(Picked::Forget(i)) => self.put_recent(What::Place, &lines[i].text, false),
            None if r.lost_focus() && !menu => {
                self.end_address();
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.go_to_typed(&expand_env(buf.trim().trim_matches('"')));
                }
                return;
            }
            None => {}
        }
        self.editing_address = Some(buf);
    }

    /// What there is to offer for an address: those remembered with it in them, then the folders that complete it.
    fn address_lines(&mut self, t: &Tab, typed: &str) -> Vec<Line> {
        let typed = typed.trim().trim_matches('"');
        let all = typed.is_empty() || typed == self.recents.began;
        let text = expand_env(typed);
        let same = |p: &str| fsx::same_path(Path::new(p), Path::new(&text));
        let mut out: Vec<Line> = Vec::new();
        if let Some(a) = self.repository_at(typed) {
            out.push(Line { clone: Some(trf!("Clone {name}", name = a.name)), text: a.url, known: false });
        }
        if self.settings.recents {
            let part = if cfg!(windows) { text.replace('/', "\\") } else { text.clone() }.to_lowercase();
            let fits = |p: &&String| !same(p) && (all || p.to_lowercase().contains(&part));
            out.extend(self.recents.list.places.iter().filter(fits).take(if all { recent::MOST } else { 8 }).map(|p| Line { text: p.clone(), known: true, clone: None }));
        }
        if all {
            return out;
        }
        if let Some((dir, name)) = recent::completes(&text, cfg!(windows)) {
            self.look_below(t, &dir);
            let name = name.to_lowercase();
            // what's hidden comes once its name is begun
            let below = self.recents.below.names.iter().filter(|(n, plain)| (*plain || !name.is_empty()) && n.to_lowercase().starts_with(&name)).map(|(n, _)| format!("{dir}{n}"));
            let below: Vec<String> = below.filter(|p| !out.iter().any(|l| fsx::same_path(Path::new(&l.text), Path::new(p)))).take(recent::MOST).collect();
            out.extend(below.into_iter().map(|text| Line { text, known: false, clone: None }));
        }
        out
    }

    /// Lists the folders in `dir` beside the window, unless that's done or a server would have to be woken for it.
    fn look_below(&mut self, t: &Tab, dir: &str) {
        if self.recents.below.dir == dir {
            return;
        }
        self.recents.below.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.recents.below = Below { dir: dir.to_string(), names: Vec::new(), cancel: cancel.clone() };
        let path = PathBuf::from(dir);
        if fsx::is_network_path(&path) && !self.share_is_open(t, &path) {
            return;
        }
        let (show_hidden, hide_dots) = (self.settings.show_hidden, self.settings.hides_dotfiles());
        let (dir, from) = (dir.to_string(), path.clone());
        let job = move || {
            let mut names: Vec<(String, bool)> = Vec::new();
            let _ = fsx::list_dir(&from, &cancel, |batch| {
                names.extend(batch.iter().filter(|e| e.is_dir && e.raw.is_none()).map(|e| (e.name.to_string(), listing::is_visible(e.hidden(), e.is_dotfile(), show_hidden, hide_dots))));
            });
            names.sort_by(|a, b| natural_cmp(&a.0.to_lowercase(), &b.0.to_lowercase()));
            names
        };
        self.away(&path, "complete", job, move |app, names| {
            if app.recents.below.dir == dir {
                app.recents.below.names = names;
            }
        });
    }

    /// Whether a tab shows something on the share `path` is on, so the server is there and awake.
    fn share_is_open(&self, t: &Tab, path: &Path) -> bool {
        let Some(share) = self.remote_of(path) else { return false };
        std::iter::once(t).chain(&self.tabs).any(|o| !o.loading && !o.stalled && o.error.is_none() && o.dir().and_then(|d| self.remote_of(d)).is_some_and(|s| s.eq_ignore_ascii_case(&share)))
    }

    // ------------------------------------------------------------------ the search box

    /// After the search box `r` is drawn, in the frame `bar`.
    pub(super) fn offer_searches(&mut self, ui: &Ui, t: &mut Tab, r: &Response, bar: Rect, keys: &Keys) {
        if r.gained_focus() {
            self.recents.search = Offer::default();
            self.read_recents();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.remember_search(t);
        }
        let typed = t.query.trim().to_lowercase();
        let lines: Vec<Line> = if !self.settings.recents || t.loc.is_page() || t.query_error.is_some() {
            Vec::new()
        } else {
            let fits = |s: &&String| typed.is_empty() || (s.to_lowercase().contains(&typed) && s.to_lowercase() != typed);
            self.recents.list.searches.iter().filter(fits).take(if typed.is_empty() { recent::MOST } else { 5 }).map(|s| Line { text: s.clone(), known: true, clone: None }).collect()
        };
        let focused = r.has_focus() && self.naming.is_none();
        match self.recents.search.show(ui, SEARCHES, bar, &t.query, &lines, keys, focused) {
            Some(Picked::Take(i)) => {
                t.query.clone_from(&lines[i].text);
                self.query_changed(t);
                self.remember_search(t);
                r.surrender_focus();
            }
            Some(Picked::Complete(i)) => {
                t.query.clone_from(&lines[i].text);
                self.query_changed(t);
                let end = t.query.chars().count();
                select(ui.ctx(), r.id, end, end);
            }
            Some(Picked::Forget(i)) => self.put_recent(What::Search, &lines[i].text, false),
            None => {}
        }
    }

    pub(super) fn search_keys(&self, ui: &Ui) -> Keys {
        self.recents.search.keys(ui, false)
    }

    pub(super) fn hold_search(&self, ui: &Ui, add: impl FnOnce() -> Response) -> Response {
        self.recents.search.hold(ui, SEARCHES, None, add)
    }

    // ------------------------------------------------------------------ Settings > History

    pub(super) fn recents_rows(&mut self, ui: &mut Ui) {
        if !self.recents.read {
            self.read_recents();
        }
        if settings_page::switch_row(ui, 0.0, &mut self.settings.recents, "recents", tr("Remember addresses and searches"), tr("The last 50 of each, for the lists under the address bar and the search box. They stay on this PC, and passwords in addresses aren't kept."), None) {
            self.save_settings();
        }
        let asked = self.recents.forgetting;
        let mut clear = false;
        settings_page::row(ui, 0.0, tr("Forget addresses and searches"), None, "", |ui| {
            let b = settings_page::button(ui, None, if asked { tr("Really forget them?") } else { tr("Forget them") }, self.recents.list != Recent::default());
            clear = b.clicked();
            if asked && !b.contains_pointer() && ui.input(|i| i.pointer.any_pressed()) {
                self.recents.forgetting = false;
            }
            b
        });
        if clear && asked {
            self.recents.list = Recent::default();
            self.recents.forgetting = false;
            self.change_recents(recent::clear);
        } else if clear {
            self.recents.forgetting = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_go_round_by_the_field() {
        assert_eq!([step(None, 1, 3), step(Some(0), 1, 3), step(Some(2), 1, 3)], [Some(0), Some(1), None]);
        assert_eq!([step(None, -1, 3), step(Some(0), -1, 3), step(Some(2), -1, 3)], [Some(2), None, Some(1)]);
    }
}
