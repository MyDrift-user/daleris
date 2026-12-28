//! Saved searches: naming the one that's on, opening, renaming, changing and deleting them. They stand in the sidebar in
//! a section of their own; how the settings file has them is in `crate::saved_search`.

use super::*;
use crate::saved_search::{SavedSearch, Switches};

/// The sidebar's section with them.
pub(super) const SECTION: &str = "searches";

/// The saved search a tab shows, until its search box is empty again.
pub(super) struct Opened {
    pub id: String,
    pub switches: Switches,
    /// the filter panel's choices it came with, and the tab's own from before, which come back afterwards
    filter: ListFilter,
    before: ListFilter,
    /// its folder couldn't be opened: it's searched once it can be
    failed: bool,
}

/// A name being typed for the search in a tab.
pub(super) struct Naming {
    tab: u64,
    name: String,
    fresh: bool,
}

fn place_of(folder: Option<&Path>) -> String {
    folder.map_or_else(|| tr("All drives").to_string(), |p| Loc::Dir(p.to_path_buf()).title())
}

/// What the tooltip in the sidebar says: what's looked for, and where.
pub(super) fn about(s: &SavedSearch) -> String {
    format!("{}\n{}", s.text, s.folder.as_deref().map_or_else(|| tr("All drives").to_string(), fsx::readable))
}

impl App {
    /// The search box's switches as they count for this tab: its saved search's, unless a policy fixes one, or else
    /// those in Settings.
    pub(super) fn switches(&self, t: &Tab) -> Switches {
        // on a server nothing is looked into, whatever is switched on
        let may = !self.searches_server(t);
        let set = Switches { subfolders: self.settings.nested_search, regex: self.settings.regex_search, inside: self.settings.search_inside && may };
        let Some(own) = t.saved.as_ref().map(|o| o.switches) else { return set };
        let pick = |key: &str, own: bool, set: bool| if policy::is_fixed(key) { set } else { own };
        Switches {
            subfolders: pick("nested_search", own.subfolders, set.subfolders),
            regex: pick("regex_search", own.regex, set.regex),
            inside: pick("search_inside", own.inside, set.inside) && may,
        }
    }

    /// The search that's on in a tab, without a name.
    pub(super) fn search_now(&self, t: &Tab) -> Option<SavedSearch> {
        let text = t.query.trim();
        if text.is_empty() || t.loc.is_page() {
            return None;
        }
        let folder = t.dir().filter(|_| t.scope != Scope::AllDrives).map(|p| match p.to_str().filter(|s| s.contains("://")) {
            Some(address) => crate::recent::without_password(address).map_or_else(|| p.to_path_buf(), PathBuf::from),
            None => p.to_path_buf(),
        });
        Some(SavedSearch { text: text.to_string(), folder, switches: self.switches(t), filter: t.filter.clone(), ..Default::default() })
    }

    /// Whether a saved search is another one than `now`.
    pub(super) fn search_differs(&self, id: &str, now: &SavedSearch) -> bool {
        self.settings.searches.iter().any(|s| s.id == id && *s != SavedSearch { id: s.id.clone(), name: s.name.clone(), ..now.clone() })
    }

    pub(super) fn can_save_search(&self, t: &Tab) -> bool {
        self.picker.is_none() && !t.loc.is_page() && !t.query.trim().is_empty() && !policy::current().section_hidden(SECTION)
    }

    fn search_named(&self, name: &str) -> Option<&SavedSearch> {
        let name = name.trim().to_lowercase();
        self.settings.searches.iter().find(|s| s.name.to_lowercase() == name)
    }

    /// Asks for a name, with one filled in: the open saved search's own, or what's looked for.
    pub(super) fn ask_search_name(&mut self, t: &Tab) {
        let Some(now) = self.search_now(t).filter(|_| self.can_save_search(t)) else { return };
        let open = t.saved.as_ref().and_then(|o| self.settings.searches.iter().find(|s| s.id == o.id));
        let name = match open {
            Some(s) => s.name.clone(),
            None if self.search_named(&now.text).is_some() => trf!("{text} in {place}", text = now.text, place = place_of(now.folder.as_deref())),
            None => now.text,
        };
        self.naming = Some(Naming { tab: t.id, name, fresh: true });
    }

    /// The button in the search box at `r`, and under the box `bar` the name to save it by.
    pub(super) fn save_search_ui(&mut self, ui: &Ui, t: &mut Tab, bar: Rect, r: Rect) {
        let tip = self.keys.tip(tr("Save this search"), "savesearch");
        let b = ui.interact(r, ui.scope_id().with("save-search"), Sense::click());
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
        if b.hovered() || self.naming.is_some() {
            ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), HOVER());
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_SAVE), icon_font(12.0), DIM());
        if b.on_hover_text(tip).clicked() {
            if self.naming.take().is_none() {
                self.ask_search_name(t);
            }
        }
        let Some(mut n) = self.naming.take().filter(|n| n.tab == t.id) else { return };
        let (mut open, mut save) = (true, false);
        let width = bar.width().max(320.0);
        let frame = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(10));
        let popup = egui::Popup::new(egui::Id::unique("name-search"), ui.ctx().clone(), bar, ui.layer_id()).align(egui::RectAlign::BOTTOM_END).align_alternatives(&[]).width(width).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).open_bool(&mut open);
        let form = |ui: &mut Ui| {
            ui.set_width(width - 22.0);
            let v = ui.visuals_mut();
            v.extreme_bg_color = FIELD();
            v.widgets.inactive.bg_stroke = edge();
            v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, DIM());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ready = !n.name.trim().is_empty();
                // one of that name is there: this takes its place
                let label = if self.search_named(&n.name).is_some() { tr("Replace") } else { tr("Save") };
                save = ui.add_enabled(ready, primary_button(label, ready)).clicked();
                let field = ui.add(egui::TextEdit::singleline(&mut n.name).hint_text(tr("Name")).desired_width(ui.available_width()).min_size(vec2(0.0, 32.0)).align(Align2::LEFT_CENTER));
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Name")));
                if std::mem::take(&mut n.fresh) {
                    field.request_focus();
                    recents::select(ui.ctx(), field.id, 0, n.name.chars().count());
                }
                save |= ready && field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
        };
        if own() {
            glass::show_hung_in(popup, ui.ctx(), bar, frame, form);
        } else {
            glass::show_in(popup, ui.ctx(), frame, form);
        }
        if save {
            self.save_search(t, n.name.trim());
        } else if open {
            self.naming = Some(n);
        }
    }

    /// Keeps the search that's on under `name`, in the place of one that has it.
    fn save_search(&mut self, t: &mut Tab, name: &str) {
        let Some(now) = self.search_now(t) else { return };
        let id = self.search_named(name).map_or_else(|| format!("search{}", crate::history::now()), |s| s.id.clone());
        self.put_search(t, SavedSearch { id: id.clone(), name: name.to_string(), ..now });
        // where it can be seen
        self.settings.side_hidden.remove(&format!("{SECTION}|{id}"));
        if let Some(s) = self.settings.section_mut(SECTION) {
            (s.visible, s.collapsed) = (true, false);
        }
        self.save_settings();
    }

    /// The search that's on takes the place of a saved one, which keeps its name.
    pub(super) fn change_search(&mut self, t: &mut Tab, id: &str) {
        let Some(name) = self.settings.searches.iter().find(|s| s.id == id).map(|s| s.name.clone()) else { return };
        if let Some(now) = self.search_now(t) {
            self.put_search(t, SavedSearch { id: id.to_string(), name, ..now });
            self.save_settings();
        }
    }

    /// Into the list, and from now on it's what the tab shows. Its filter was chosen in the tab, so it stays there.
    fn put_search(&mut self, t: &mut Tab, s: SavedSearch) {
        t.saved = Some(Opened { id: s.id.clone(), switches: s.switches, filter: s.filter.clone(), before: s.filter.clone(), failed: false });
        match self.settings.searches.iter_mut().find(|o| o.id == s.id) {
            Some(o) => *o = s,
            None => self.settings.searches.push(s),
        }
    }

    /// Whether there was one to rename.
    pub(super) fn rename_search(&mut self, id: &str, name: &str) -> bool {
        let Some(s) = self.settings.searches.iter_mut().find(|s| s.id == id) else { return false };
        s.name = name.to_string();
        self.save_settings();
        true
    }

    pub(super) fn delete_search(&mut self, id: &str) {
        self.settings.searches.retain(|s| s.id != id);
        self.settings.side_hidden.remove(&format!("{SECTION}|{id}"));
        if let Some(order) = self.settings.side_order.get_mut(SECTION) {
            order.retain(|k| k != id);
        }
        self.save_settings();
    }

    /// Runs a saved search in a tab, with its own folder, switches and filter.
    pub(super) fn open_search(&mut self, t: &mut Tab, id: &str) {
        let Some(s) = self.settings.searches.iter().find(|s| s.id == id).cloned() else { return };
        self.leave_search(t);
        let loc = s.folder.map_or(Loc::ThisPc, Loc::Dir);
        if t.loc != loc {
            self.navigate(t, loc);
        }
        let before = std::mem::replace(&mut t.filter, s.filter.clone());
        t.saved = Some(Opened { id: s.id, switches: s.switches, filter: s.filter, before, failed: false });
        t.scope = if self.switches(t).subfolders { Scope::Subfolders } else { Scope::ThisFolder };
        t.query = s.text;
        t.dirty = true;
        self.query_changed(t);
        // what was read a while ago isn't what's there now
        let old = t.search.as_ref().map(|s| s.index.clone()).filter(|i| i.is_done() && i.started.elapsed() > Duration::from_secs(5));
        if let Some(old) = old {
            self.forget_indexes(|i| Arc::ptr_eq(i, &old));
            self.query_changed(t);
        }
    }

    /// The same in a tab of its own, or a window for those who want no tabs.
    pub(super) fn open_search_apart(&mut self, id: &str) {
        let Some(loc) = self.settings.searches.iter().find(|s| s.id == id).map(|s| s.folder.clone().map_or(Loc::ThisPc, Loc::Dir)) else { return };
        if self.settings.no_tabs {
            self.new_window_with(&loc, None, Some(id));
            return;
        }
        self.open_tab(loc, true);
        let mut t = std::mem::replace(&mut self.tabs[self.active], Tab::new(0, Loc::ThisPc));
        self.open_search(&mut t, id);
        let at = self.active;
        self.tabs[at] = t;
    }

    /// Every frame, for the tabs that are drawn: a saved search is over once its text is gone, and waits for a folder
    /// that can't be opened.
    pub(super) fn follow_search(&mut self, t: &mut Tab) {
        let Some(o) = &mut t.saved else { return };
        if t.query.trim().is_empty() {
            self.leave_search(t);
        } else if t.error.is_some() {
            o.failed = true;
            t.search = None;
        } else if o.failed && !t.loading {
            o.failed = false;
            // what was crawled while the folder couldn't be opened has nothing in it
            if let Loc::Dir(p) = &t.loc {
                let p = std::slice::from_ref(p);
                self.forget_indexes(|i| crate::search::roots_equal(&i.roots, p));
            }
            self.query_changed(t);
        }
    }

    fn leave_search(&mut self, t: &mut Tab) {
        // a filter changed meanwhile is the person's own
        if let Some(o) = t.saved.take().filter(|o| o.filter == t.filter) {
            t.filter = o.before;
            t.dirty = true;
        }
    }

    /// The field for a new name in the place of a saved search's row in the sidebar. False when none is being typed.
    pub(super) fn search_name_field(&mut self, ui: &mut Ui, r: Rect, id: &str) -> bool {
        let Some((_, name)) = self.renaming_section.as_mut().filter(|(i, _)| i == id) else { return false };
        // over the row, which keeps its height, so nothing below moves
        let mut place = ui.new_child(egui::UiBuilder::new().max_rect(r));
        place.spacing_mut().interact_size.y = 0.0;
        let field = place.put(r.shrink2(vec2(4.0, 2.0)), egui::TextEdit::singleline(name).font(FontId::proportional(13.0)).align(Align2::LEFT_CENTER));
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Name")));
        if !field.has_focus() && !field.lost_focus() {
            field.request_focus();
            recents::select(ui.ctx(), field.id, 0, name.chars().count());
        }
        if field.lost_focus() {
            let name = self.renaming_section.take().map(|(_, n)| n.trim().to_string()).unwrap_or_default();
            if !name.is_empty() && !ui.input(|i| i.key_pressed(Key::Escape)) {
                self.rename_search(id, &name);
            }
        }
        true
    }

    /// Whether what's done opens something that was found, so the search was worth remembering.
    pub(super) fn opens_found(&self, a: &Act, t: &Tab) -> bool {
        if t.query.trim().is_empty() || t.loc.is_page() || t.saved.is_some() {
            return false;
        }
        match a {
            Act::Open(_) | Act::OpenMany(_) | Act::OpenWith(_) | Act::OpenLocation(_) => true,
            Act::Navigate(Loc::Dir(p)) | Act::NavigateNewTab(Loc::Dir(p)) => !t.sel.is_empty() && self.selected_paths(t).contains(p),
            _ => false,
        }
    }
}
