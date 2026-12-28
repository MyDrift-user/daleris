//! The sidebar and ribbon bar editors in Settings, each a picture of the thing itself to drag things about in, with a
//! tray for what isn't shown. The right-click menu's is in `menu`.

use super::arrange::{self, Dragging, Dropped, Run, Slot};
use super::settings_page::{self, button};
use super::sidebar::{side_key, SideItem, SideSection};
use super::*;

/// How tall a row is in the sidebar's editor and in the trays.
const ROW: f32 = 30.0;
const TRAY: &str = "tray";

/// Two columns, the thing itself and its tray, or one under the other when there's no room for both.
pub(super) fn two_columns(ui: &mut Ui, mut draw: impl FnMut(&mut Ui, bool)) {
    let w = ui.available_width();
    if w < 540.0 {
        draw(ui, true);
        ui.add_space(14.0);
        draw(ui, false);
        return;
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let left = ((w - 14.0) * 0.56).floor();
        for (first, width) in [(true, left), (false, w - 14.0 - left)] {
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.x = 8.0;
                draw(ui, first);
            });
        }
    });
}

/// The frame around a zone, lit up while what's held would land in it. `raised` for the thing itself, plain for a tray.
pub(super) fn zone_frame(ui: &mut Ui, drag: &mut Dragging, zone: &str, raised: bool, add: impl FnOnce(&mut Ui, &mut Dragging)) {
    let lit = drag.over(zone);
    let r = egui::Frame::new()
        .fill(if raised { CARD() } else { WELL() })
        .stroke(Stroke::new(1.0_f32, if lit { ACCENT() } else { by_look(LINE(), Color32::TRANSPARENT) }))
        .corner_radius(R_CARD())
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui, drag);
        })
        .response
        .rect;
    drag.drawn(zone, r);
}

/// A column's title.
pub(super) fn column_title(ui: &mut Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(13.0).color(DIM()));
    ui.add_space(4.0);
}

/// Says in the middle of an empty tray what it's for.
pub(super) fn empty_tray(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), FAINT());
}

/// The id of a section or of a thing in one, as the editor's zones know it.
fn sec_key(id: &str) -> String {
    format!("sec:{id}")
}
fn item_key(sec: &str, key: &str) -> String {
    format!("item:{sec}|{key}")
}

/// What's to be done, collected while the sections are drawn.
enum Do {
    HideSection(String),
    ShowSection(String),
    DeleteSection(String),
    AddFolder(String),
    Rename(String, String),
    /// hide it, or show it again
    Toggle(String, String),
    Unpin(String, PathBuf),
    DeleteSearch(String),
    MoveSection(String, i32),
    MoveItem(String, String, i32),
}

impl App {
    // ------------------------------------------------------------------ sidebar

    pub(super) fn page_sidebar(&mut self, ui: &mut Ui, title: &str) {
        let locked = policy::current().sidebar_locked();
        settings_page::page_title(ui, title, tr("Drag sections and places to where you want them, or to \"Not shown\". With the keyboard, Ctrl with the up and down arrows moves what has the focus, and Delete hides it. Folders can also be dragged from the file list onto a section of the sidebar."), locked);
        ui.add_enabled_ui(!locked, |ui| self.sidebar_editor(ui));
    }

    fn sidebar_editor(&mut self, ui: &mut Ui) {
        let model = self.sidebar_model();
        let mut drag = std::mem::take(&mut self.arrange);
        let mut todo: Vec<Do> = Vec::new();
        two_columns(ui, |ui, first| {
            if first {
                column_title(ui, tr("Shown"));
                self.sidebar_shown(ui, &mut drag, &model, &mut todo);
            } else {
                column_title(ui, tr("Not shown"));
                self.sidebar_tray(ui, &mut drag, &model, &mut todo);
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if button(ui, Some(I_ADD), tr("New section"), true).clicked() {
                        let id = self.new_section(None);
                        // named here rather than in the sidebar
                        self.renaming_section = None;
                        drag.renaming = Some((id, tr("New section").to_string()));
                    }
                    if button(ui, None, tr("Reset sidebar"), true).clicked() {
                        self.reset_sidebar();
                    }
                });
            }
        });
        let held = drag.held().map(|h| h.key.clone());
        let dropped = drag.finish(ui, |ui, rect| {
            for sec in &model {
                if held.as_deref() == Some(sec_key(&sec.id).as_str()) {
                    section_look(ui, rect, sec);
                }
                for i in sec.items.iter().filter(|i| held.as_deref() == Some(item_key(&sec.id, &i.key).as_str())) {
                    self.place_look(ui, rect, i, None, 26.0);
                }
            }
        });
        self.arrange = drag;
        if let Some(d) = dropped {
            self.sidebar_dropped(&model, d);
        }
        for d in todo {
            self.sidebar_do(d);
        }
    }

    /// The sidebar, a section at a time, each a block that moves as one.
    fn sidebar_shown(&mut self, ui: &mut Ui, drag: &mut Dragging, model: &[SideSection], todo: &mut Vec<Do>) {
        let held = drag.held().map(|h| h.key.clone()).unwrap_or_default();
        let held_pin = model.iter().any(|s| s.items.iter().any(|i| i.pinned && held == item_key(&s.id, &i.key)));
        zone_frame(ui, drag, "side", true, |ui, drag| {
            let shown: Vec<&SideSection> = model.iter().filter(|s| s.visible).collect();
            let keys: Vec<(String, Vec<String>)> = shown.iter().map(|s| (sec_key(&s.id), s.items.iter().filter(|i| i.visible).map(|i| item_key(&s.id, &i.key)).collect())).collect();
            let zone_of = |id: &str| format!("side:{id}");
            let rows: Vec<Vec<Slot>> = keys.iter().map(|(_, items)| items.iter().map(|key| Slot { key, lead: 0.0, size: ROW, takes_in: false }).collect()).collect();
            let blocks: Vec<Slot> = shown.iter().enumerate().map(|(n, s)| Slot { key: &keys[n].0, lead: if n > 0 { 6.0 } else { 0.0 }, size: ROW + drag.length(&zone_of(&s.id), Run::Down, &rows[n]), takes_in: false }).collect();
            let len = drag.length("side", Run::Down, &blocks).max(ROW);
            let len = drag.steady("side", len);
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), len), Sense::hover());
            let tops = drag.lay_out(ui, "side", area.min, Run::Down, &blocks, held.starts_with("sec:"));
            for (n, sec) in shown.iter().enumerate() {
                if drag.holds(&keys[n].0) {
                    continue;
                }
                let head = Rect::from_min_size(area.min + vec2(0.0, tops[n]), vec2(area.width(), ROW));
                self.section_head(ui, drag, sec, head, todo);
                let zone = zone_of(&sec.id);
                let at = head.left_bottom();
                let takes = held.starts_with(&item_key(&sec.id, "")) || (held_pin && sec.accepts_pins);
                let tops = drag.lay_out(ui, &zone, at, Run::Down, &rows[n], takes);
                drag.drawn(&zone, Rect::from_min_size(head.min, vec2(area.width(), blocks[n].size)));
                for (i, item) in sec.items.iter().filter(|i| i.visible).enumerate() {
                    let key = &keys[n].1[i];
                    if drag.holds(key) {
                        continue;
                    }
                    let r = Rect::from_min_size(at + vec2(0.0, tops[i]), vec2(area.width(), ROW));
                    if item.search && name_field(ui, drag, &item.key, r, |id, name| todo.push(Do::Rename(id, name))) {
                        continue;
                    }
                    let resp = ui.interact(r, ui.scope_id().with(key), Sense::click_and_drag());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), &item.label));
                    arrange::grabbable(ui, &resp, r, R_BUTTON());
                    self.place_look(ui, r, item, None, if item.search { 84.0 } else if item.pinned { 58.0 } else { 32.0 });
                    let lit = resp.contains_pointer();
                    drag.pick_up(&resp, key, r, false);
                    if arrange::end_button(ui, r, 0, I_HIDE, tr("Hide"), lit) {
                        todo.push(Do::Toggle(sec.id.clone(), item.key.clone()));
                    }
                    if let (true, Some(Loc::Dir(p))) = (item.pinned, &item.loc) {
                        if arrange::end_button(ui, r, 1, I_CLOSE, tr("Unpin"), lit) {
                            todo.push(Do::Unpin(sec.id.clone(), p.clone()));
                        }
                    }
                    if item.search {
                        if arrange::end_button(ui, r, 1, I_RENAME, tr("Rename"), lit) || resp.double_clicked() {
                            drag.renaming = Some((item.key.clone(), item.label.clone()));
                        }
                        if arrange::end_button(ui, r, 2, I_DELETE, tr("Delete"), lit) {
                            todo.push(Do::DeleteSearch(item.key.clone()));
                        }
                    }
                    let (by, gone) = Dragging::keys(&resp, false);
                    if by != 0 {
                        todo.push(Do::MoveItem(sec.id.clone(), item.key.clone(), by));
                    }
                    if gone {
                        todo.push(Do::Toggle(sec.id.clone(), item.key.clone()));
                    }
                    if let Some(tip) = &item.tip {
                        resp.on_hover_text(tip);
                    }
                }
            }
        });
    }

    fn section_head(&mut self, ui: &mut Ui, drag: &mut Dragging, sec: &SideSection, r: Rect, todo: &mut Vec<Do>) {
        if name_field(ui, drag, &sec.id, r, |id, name| todo.push(Do::Rename(id, name))) {
            return;
        }
        let key = sec_key(&sec.id);
        let resp = ui.interact(r, ui.scope_id().with(&key), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), tr_dyn(&sec.title)));
        arrange::grabbable(ui, &resp, r, R_BUTTON());
        section_look(ui, r, sec);
        drag.pick_up(&resp, &key, r, false);
        let lit = resp.contains_pointer();
        let id = || sec.id.clone();
        let mut nth = 0;
        let mut end = |ui: &mut Ui, glyph, tip: &str| {
            nth += 1;
            arrange::end_button(ui, r, nth - 1, glyph, tip, lit)
        };
        if end(ui, I_HIDE, tr("Hide section")) {
            todo.push(Do::HideSection(id()));
        }
        if sec.accepts_pins && end(ui, I_ADD, tr("Add folder…")) {
            todo.push(Do::AddFolder(id()));
        }
        if sec.custom {
            if end(ui, I_RENAME, tr("Rename section")) || resp.double_clicked() {
                drag.renaming = Some((id(), sec.title.clone()));
            }
            if end(ui, I_DELETE, tr("Delete section")) {
                todo.push(Do::DeleteSection(id()));
            }
        }
        let (by, gone) = Dragging::keys(&resp, false);
        if by != 0 {
            todo.push(Do::MoveSection(id(), by));
        }
        if gone {
            todo.push(Do::HideSection(id()));
        }
    }

    fn sidebar_tray(&mut self, ui: &mut Ui, drag: &mut Dragging, model: &[SideSection], todo: &mut Vec<Do>) {
        zone_frame(ui, drag, TRAY, false, |ui, drag| {
            // a hidden section first, then what's hidden in the ones that are shown
            let mut rows: Vec<(String, &SideSection, Option<&SideItem>)> = model.iter().filter(|s| !s.visible).map(|s| (sec_key(&s.id), s, None)).collect();
            for s in model.iter().filter(|s| s.visible) {
                rows.extend(s.items.iter().filter(|i| !i.visible).map(|i| (item_key(&s.id, &i.key), s, Some(i))));
            }
            let slots: Vec<Slot> = rows.iter().map(|(key, ..)| Slot { key, lead: 0.0, size: ROW, takes_in: false }).collect();
            let len = drag.length(TRAY, Run::Down, &slots);
            if len == 0.0 {
                empty_tray(ui, tr("Drag here to hide"));
                drag.lay_out(ui, TRAY, ui.cursor().min, Run::Down, &slots, true);
                return;
            }
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), drag.steady(TRAY, len.max(64.0))), Sense::hover());
            let tops = drag.lay_out(ui, TRAY, area.min, Run::Down, &slots, true);
            for ((key, sec, item), top) in rows.iter().zip(tops) {
                if drag.holds(key) {
                    continue;
                }
                let r = Rect::from_min_size(area.min + vec2(0.0, top), vec2(area.width(), ROW));
                let resp = ui.interact(r, ui.scope_id().with(key), Sense::click_and_drag());
                arrange::grabbable(ui, &resp, r, R_BUTTON());
                match item {
                    Some(i) => self.place_look(ui, r, i, Some(&tr_dyn(&sec.title)), 32.0),
                    None => section_look(ui, r, sec),
                }
                // one the organization hides stays hidden
                if item.is_none() && policy::current().section_hidden(&sec.id) {
                    ui.painter().text(r.right_center() - vec2(15.0, 0.0), Align2::CENTER_CENTER, ic(I_LOCK), icon_font(11.0), DIM());
                    resp.on_hover_text(tr(settings_page::MANAGED));
                    continue;
                }
                drag.pick_up(&resp, key, r, false);
                if arrange::end_button(ui, r, 0, I_ADD, tr("Show"), true) {
                    todo.push(match item {
                        Some(i) => Do::Toggle(sec.id.clone(), i.key.clone()),
                        None => Do::ShowSection(sec.id.clone()),
                    });
                }
            }
        });
    }

    /// A place as the sidebar draws it, `keep` free at its right end; with `under`, the section it belongs to.
    fn place_look(&mut self, ui: &mut Ui, r: Rect, item: &SideItem, under: Option<&str>, keep: f32) {
        self.side_icon(ui, Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(18.0, 18.0)), item);
        let label = if item.pinned || item.search { item.label.clone() } else { tr_dyn(&item.label) };
        let label = match under {
            Some(s) => trf!("{item}   (in {submenu})", item = label, submenu = s),
            None => label,
        };
        let gal = truncated(ui, &label, FontId::proportional(13.5), TEXT(), r.width() - 38.0 - keep);
        ui.painter().galley(pos2(r.left() + 38.0, r.center().y - gal.size().y / 2.0), gal, TEXT());
    }

    fn sidebar_do(&mut self, what: Do) {
        match what {
            Do::HideSection(id) => self.set_section(&id, |s| s.visible = false),
            Do::ShowSection(id) => self.set_section(&id, |s| s.visible = true),
            Do::DeleteSection(id) => {
                self.settings.sections.retain(|s| s.id != id);
                self.save_settings();
            }
            Do::AddFolder(id) => self.pick_folder(move |app, p| app.pin_to(&id, p)),
            Do::Rename(id, title) => {
                if !self.rename_search(&id, &title) {
                    self.set_section(&id, |s| s.title = title);
                }
            }
            Do::DeleteSearch(id) => self.delete_search(&id),
            Do::Toggle(sec, key) => self.toggle_side_item(&sec, &key),
            Do::Unpin(sec, pin) => self.set_section(&sec, |s| s.pins.retain(|p| !fsx::same_path(p, &pin))),
            Do::MoveSection(id, by) => self.move_section(&id, by),
            Do::MoveItem(sec, key, by) => self.move_side_item(&sec, &key, None, by),
        }
    }

    fn set_section(&mut self, id: &str, change: impl FnOnce(&mut SectionCfg)) {
        if let Some(s) = self.settings.section_mut(id) {
            change(s);
        }
        self.save_settings();
    }

    fn sidebar_dropped(&mut self, model: &[SideSection], d: Dropped) {
        if let Some(id) = d.key.strip_prefix("sec:") {
            if d.zone == TRAY {
                self.set_section(id, |s| s.visible = false);
                return;
            }
            let before = model.iter().filter(|s| s.visible && s.id != id).nth(d.index).map(|s| s.id.clone());
            let secs = &mut self.settings.sections;
            let Some(from) = secs.iter().position(|s| s.id == id) else { return };
            let mut s = secs.remove(from);
            s.visible = true;
            let to = before.and_then(|b| secs.iter().position(|s| s.id == b)).unwrap_or(secs.len());
            secs.insert(to, s);
            self.save_settings();
            return;
        }
        let Some((sec, key)) = d.key.strip_prefix("item:").and_then(|k| k.split_once('|')) else { return };
        let hidden = format!("{sec}|{key}");
        let Some(to) = d.zone.strip_prefix("side:") else {
            self.settings.side_hidden.insert(hidden);
            self.save_settings();
            return;
        };
        self.settings.side_hidden.remove(&hidden);
        let before = model.iter().find(|s| s.id == to).and_then(|s| s.items.iter().filter(|i| i.visible && !(sec == to && i.key == key)).nth(d.index)).map(|i| i.key.clone());
        let mut key = key.to_string();
        if sec != to {
            // a pinned folder goes along to another section
            let Some(item) = model.iter().find(|s| s.id == sec).and_then(|s| s.items.iter().find(|i| i.key == key)) else { return };
            let Some(from) = self.settings.section_mut(sec) else { return };
            let Some(n) = from.pins.iter().position(|p| item.is_for(p)) else { return };
            let pin = from.pins.remove(n);
            key = side_key(&pin);
            self.pin_to(to, pin);
        }
        self.place_side_item(to, &key, before.as_deref());
    }

    fn reset_sidebar(&mut self) {
        let pins: Vec<(String, Vec<PathBuf>)> = self.settings.sections.iter().map(|s| (s.id.clone(), s.pins.clone())).collect();
        // the person's own stay, below the others, as nothing could bring them back
        let fixed = default_sections();
        let own: Vec<SectionCfg> = std::mem::take(&mut self.settings.sections).into_iter().filter(|s| !fixed.iter().any(|f| f.id == s.id)).map(|s| SectionCfg { visible: true, ..s }).collect();
        self.settings.sections = fixed;
        self.settings.sections.extend(own);
        for (id, p) in pins {
            if let Some(s) = self.settings.section_mut(&id) {
                s.pins = p;
            }
        }
        self.settings.side_hidden.clear();
        self.settings.side_order.clear();
        self.save_settings();
    }

    // ------------------------------------------------------------------ ribbon bar

    pub(super) fn page_ribbon(&mut self, ui: &mut Ui, title: &str) {
        let locked = policy::current().ribbon_locked();
        settings_page::page_title(ui, title, tr("Drag commands along the bar, to its other end, or to \"Not shown\". Right-click one for the same. With the keyboard, Ctrl with the left and right arrows moves what has the focus, and Delete hides it."), locked);
        self.dress_bar();
        ui.add_enabled_ui(!locked, |ui| self.ribbon_editor(ui));
        ui.add_space(14.0);
        self.colours_card(ui);
        ui.add_space(22.0);
        let pol = policy::current();
        let fixed = pol.no_custom_commands || pol.has_fixed(policy::COMMANDS);
        settings_page::section_title(ui, tr("Your own commands"), tr(super::menu::BAR_COMMANDS), fixed);
        if !fixed {
            settings_page::group(ui, |ui| ui.add_enabled_ui(!locked, |ui| self.custom_commands_editor(ui, true)));
        } else if !self.bar_commands.is_empty() {
            settings_page::group(ui, |ui| {
                for cmd in self.settings.commands().into_iter().filter(|c| c.on_bar()) {
                    settings_page::row(ui, 0.0, &cmd.label, Some(egui::RichText::new(&cmd.command).monospace().size(12.0).color(DIM())), "", |ui| settings_page::managed_lock(ui));
                }
            });
        }
    }

    /// On the ribbon bar's page and on the right-click menu's, as it's one switch for both.
    pub(super) fn colours_card(&mut self, ui: &mut Ui) {
        settings_page::group(ui, |ui| {
            if settings_page::switch_row(ui, 0.0, &mut self.settings.ribbon_colours, "ribbon_colours", tr("Commands in colour"), tr("A part of each icon in the accent colour, as File Explorer has them, in the ribbon bar and in the right-click menu"), None) {
                self.save_settings();
            }
        });
    }

    /// What a side of the bar shows in the editor: every divider too, also one the bar itself leaves out at an end.
    fn ribbon_side(&self, left: bool) -> Vec<String> {
        let side = if left { &self.settings.ribbon_left } else { &self.settings.ribbon_right };
        side.iter().filter(|id| !self.settings.ribbon_hidden.contains(*id) && on_this_system(id)).cloned().collect()
    }

    /// A command as the bar draws it. How wide it is, or with `at` drawn there.
    fn command_look(&self, ui: &Ui, id: &str, words: bool, at: Option<Rect>) -> f32 {
        let word = match id {
            "new" => tr("New"),
            "sort" => by_look(tr("Sort: Name"), tr("Name")),
            "filter" if own() => tr("Filter"),
            "view" => tr("View"),
            _ if id.starts_with("sep") => {
                if let Some(r) = at {
                    ui.painter().vline(r.center().x, r.center().y - 11.0..=r.center().y + 11.0, edge());
                }
                return 20.0;
            }
            _ => "",
        };
        if let Some(e) = self.bar_commands.iter().find(|e| e.key == id) {
            if let Some(r) = at {
                super::menu::entry_icon(ui.painter(), r.center(), e, 15.0, TEXT(), true);
            }
            return 34.0;
        }
        let glyph = RIBBON_ITEMS.iter().find(|(k, ..)| *k == id).map_or(I_MORE, |(_, g, _)| *g);
        if word.is_empty() || !words {
            if let Some(r) = at {
                command(ui.painter(), r.center(), glyph, 15.0, TEXT(), true);
            }
            return 34.0;
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(ic(glyph), 0.0, egui::TextFormat::simple(icon_font(13.5), Color32::TRANSPARENT));
        job.append(&format!("  {word}"), 0.0, egui::TextFormat::simple(icon_font(13.5), TEXT()));
        let g = ui.fonts_mut(|f| f.layout_job(job));
        let w = g.size().x + 16.0;
        if let Some(r) = at {
            let left = r.center().x - g.size().x / 2.0;
            ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
            command(ui.painter(), pos2(left + 13.5 / 2.0, r.center().y), glyph, 13.5, TEXT(), true);
        }
        w
    }

    fn ribbon_editor(&mut self, ui: &mut Ui) {
        let mut drag = std::mem::take(&mut self.arrange);
        let sides = [self.ribbon_side(true), self.ribbon_side(false)];
        // the words go first when the window is too narrow for all of it
        let total: f32 = sides.iter().flatten().map(|id| self.command_look(ui, id, true, None)).sum();
        let words = total + 40.0 < ui.available_width();
        let mut act: Option<(String, i32, bool)> = None;
        let mut across: Option<(String, bool)> = None;

        column_title(ui, tr("Shown"));
        let lit = drag.over("left") || drag.over("right");
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        ui.painter().rect_filled(bar, CornerRadius::same(R_CARD()), CARD());
        ui.painter().rect_stroke(bar, CornerRadius::same(R_CARD()), Stroke::new(1.0_f32, if lit { ACCENT() } else { by_look(LINE(), Color32::TRANSPARENT) }), StrokeKind::Inside);
        let slots = sides.each_ref().map(|s| s.iter().map(|id| Slot { key: id, lead: 0.0, size: self.command_look(ui, id, words, None), takes_in: false }).collect::<Vec<_>>());
        let ends = [pos2(bar.left() + 6.0, bar.top() + 5.0), pos2(bar.right() - 6.0, bar.top() + 5.0)];
        // the free room between the two ends is shared by them
        let free = (ends[0].x + drag.length("left", Run::Right, &slots[0]) + ends[1].x - drag.length("right", Run::Left, &slots[1])) / 2.0;
        // a little above and below counts too, so a hand needn't be steady
        let reach = bar.expand2(vec2(0.0, 10.0));
        drag.drawn("left", reach.with_max_x(free));
        drag.drawn("right", reach.with_min_x(free));
        for (n, (zone, run)) in [("left", Run::Right), ("right", Run::Left)].into_iter().enumerate() {
            let at = drag.lay_out(ui, zone, ends[n], run, &slots[n], true);
            let divides = |i: Option<usize>| i.and_then(|i| slots[n].get(i)).is_none_or(|s| s.key.starts_with("sep"));
            for (i, (s, x)) in slots[n].iter().zip(at).enumerate() {
                if drag.holds(s.key) {
                    continue;
                }
                let r = Rect::from_min_size(ends[n] + vec2(x, 0.0), vec2(s.size, 34.0));
                if own() && !divides(Some(i)) {
                    // the groups of the bar itself. Its right side counts from the end
                    let (before, after) = if n == 0 { (i.checked_sub(1), Some(i + 1)) } else { (Some(i + 1), i.checked_sub(1)) };
                    let (w, e) = (if divides(before) { 15 } else { 4 }, if divides(after) { 15 } else { 4 });
                    ui.painter().rect_filled(r.shrink2(vec2(1.0, 2.0)), CornerRadius { nw: w, sw: w, ne: e, se: e }, by_look(FIELD(), WELL()));
                }
                let resp = ui.interact(r, ui.scope_id().with(("command", s.key)), Sense::click_and_drag());
                let name = self.ribbon_name(s.key);
                let name = name.as_str();
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), name));
                arrange::grabbable(ui, &resp, r.shrink2(vec2(1.0, 2.0)), R_BUTTON());
                self.command_look(ui, s.key, words, Some(r));
                drag.pick_up(&resp, s.key, r, false);
                let (by, gone) = Dragging::keys(&resp, true);
                if by != 0 || gone {
                    act = Some((s.key.to_string(), by, gone));
                }
                glass::context_menu(&resp, |ui| {
                    if menu_item(ui, I_HIDE, tr("Hide"), "") {
                        act = Some((s.key.to_string(), 0, true));
                    }
                    let (glyph, label) = if n == 0 { (I_FWD, tr("Move to the right side")) } else { (I_BACK, tr("Move to the left side")) };
                    if menu_item(ui, glyph, label, "") {
                        across = Some((s.key.to_string(), n == 1));
                    }
                });
                if drag.held().is_none() {
                    resp.on_hover_text(name);
                }
            }
        }
        ui.add_space(14.0);
        column_title(ui, tr("Not shown"));
        let hidden: Vec<String> = RIBBON_ITEMS.iter().map(|i| i.0.to_string()).chain(self.bar_commands.iter().map(|e| e.key.clone())).filter(|id| self.settings.ribbon_hidden.contains(id) && on_this_system(id)).collect();
        let mut show = None;
        zone_frame(ui, &mut drag, TRAY, false, |ui, drag| {
            if hidden.is_empty() || (hidden.len() == 1 && drag.holds(&hidden[0])) {
                empty_tray(ui, tr("Drag here to hide"));
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(64.0);
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for id in &hidden {
                        if drag.holds(id) {
                            continue;
                        }
                        let label = self.ribbon_name(id);
                        let gal = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), FontId::proportional(13.0), TEXT()));
                        let (r, resp) = ui.allocate_exact_size(vec2(gal.size().x + 68.0, ROW), Sense::click_and_drag());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), &label));
                        ui.painter().rect_filled(r, CornerRadius::same(arrange::r_tile()), if own() && !pal().dark { KNOB() } else { CONTROL() });
                        arrange::grabbable(ui, &resp, r, arrange::r_tile());
                        let at = pos2(r.left() + 18.0, r.center().y);
                        match (self.bar_commands.iter().find(|e| e.key == *id), RIBBON_ITEMS.iter().find(|(k, ..)| k == id)) {
                            (Some(e), _) => super::menu::entry_icon(ui.painter(), at, e, 14.0, DIM(), true),
                            (_, Some((_, glyph, _))) => command(ui.painter(), at, glyph, 14.0, DIM(), true),
                            _ => {}
                        }
                        ui.painter().galley(pos2(r.left() + 34.0, r.center().y - gal.size().y / 2.0), gal, TEXT());
                        // what follows the pointer is what the bar will show, taken by its middle
                        let look = Rect::from_center_size(ui.input(|i| i.pointer.press_origin()).unwrap_or(r.center()), vec2(self.command_look(ui, id, words, None), 34.0));
                        drag.pick_up(&resp, id, look, false);
                        if arrange::end_button(ui, r, 0, I_ADD, tr("Show"), true) {
                            show = Some(id.to_string());
                        }
                    }
                });
            }
            // the tray keeps its own order
            drag.lay_out(ui, TRAY, ui.max_rect().min, Run::Down, &[], true);
        });
        ui.add_space(12.0);
        let (reset, divider) = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // dragged onto the bar, or clicked for one at the end of its left side
                let gal = ui.fonts_mut(|f| f.layout_no_wrap(tr("Divider").to_string(), FontId::proportional(13.5), TEXT()));
                let (r, resp) = ui.allocate_exact_size(vec2(gal.size().x + 50.0, 30.0), Sense::click_and_drag());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tr("Divider")));
                ui.painter().rect_filled(r, CornerRadius::same(arrange::r_tile()), CONTROL());
                ui.painter().rect_stroke(r, CornerRadius::same(arrange::r_tile()), by_look(Stroke::new(1.0_f32, LINE()), Stroke::NONE), StrokeKind::Inside);
                arrange::grabbable(ui, &resp, r, arrange::r_tile());
                ui.painter().text(pos2(r.left() + 18.0, r.center().y), Align2::CENTER_CENTER, ic(I_ADD), icon_font(13.0), DIM());
                ui.painter().galley(pos2(r.left() + 34.0, r.center().y - gal.size().y / 2.0), gal, TEXT());
                let look = Rect::from_center_size(ui.input(|i| i.pointer.press_origin()).unwrap_or(r.center()), vec2(20.0, 34.0));
                drag.pick_up(&resp, NEW_DIVIDER, look, false);
                let add = resp.clicked();
                if drag.held().is_none() {
                    resp.on_hover_text(tr("Drag it between two items, or click to add one"));
                }
                (button(ui, None, tr("Reset ribbon bar"), true).clicked(), add)
            })
            .inner;
        if divider {
            self.place_command(NEW_DIVIDER, true, usize::MAX);
        }
        if reset {
            let d = Settings::baseline();
            self.settings.ribbon_left = d.ribbon_left;
            self.settings.ribbon_right = d.ribbon_right;
            self.settings.ribbon_hidden = d.ribbon_hidden;
            self.settings.fix_ribbon();
            self.save_settings();
        }
        let held = drag.held().map(|h| h.key.clone()).unwrap_or_default();
        let dropped = drag.finish(ui, |ui, r| {
            self.command_look(ui, &held, words, Some(r));
        });
        self.arrange = drag;
        if let Some(id) = show {
            self.settings.ribbon_hidden.remove(&id);
            self.save_settings();
        }
        if let Some((id, to_left)) = across {
            // to the end nearest the side it came from
            let index = if to_left { usize::MAX } else { 0 };
            self.place_command(&id, to_left, index);
        }
        match act {
            Some((id, _, true)) => self.hide_command(id),
            Some((id, by, _)) => {
                let left = sides[0].contains(&id);
                let at = sides[if left { 0 } else { 1 }].iter().position(|x| *x == id).unwrap_or(0) as i32;
                self.place_command(&id, left, (at + by).max(0) as usize);
            }
            None => {}
        }
        if let Some(d) = dropped {
            if d.zone == TRAY {
                self.hide_command(d.key);
            } else {
                self.place_command(&d.key, d.zone == "left", d.index);
            }
        }
    }

    /// What a command of the bar is called.
    fn ribbon_name(&self, id: &str) -> String {
        let own = self.bar_commands.iter().find(|e| e.key == id).map(|e| e.label.clone());
        own.unwrap_or_else(|| RIBBON_ITEMS.iter().find(|(k, ..)| *k == id).map_or(if is_bar_divider(id) { tr("Divider") } else { "" }, |(_, _, l)| tr(l)).to_string())
    }

    /// Takes a command off the bar. A divider that was added is gone then.
    fn hide_command(&mut self, id: String) {
        if id == NEW_DIVIDER {
            return;
        }
        if RIBBON_ITEMS.iter().any(|(k, ..)| *k == id) || self.bar_commands.iter().any(|e| e.key == id) {
            self.settings.ribbon_hidden.insert(id);
        } else {
            self.settings.ribbon_left.retain(|k| *k != id);
            self.settings.ribbon_right.retain(|k| *k != id);
        }
        self.save_settings();
    }

    /// Shows a command on a side of the bar, before the `index`th of the others shown there.
    fn place_command(&mut self, id: &str, left: bool, index: usize) {
        let new = (id == NEW_DIVIDER).then(|| {
            let all: Vec<&String> = self.settings.ribbon_left.iter().chain(&self.settings.ribbon_right).collect();
            (1..).map(|n| format!("sep{n}")).find(|k| !all.contains(&k)).unwrap_or_default()
        });
        let id = new.as_deref().unwrap_or(id);
        self.settings.ribbon_hidden.remove(id);
        self.settings.ribbon_left.retain(|k| k != id);
        self.settings.ribbon_right.retain(|k| k != id);
        let before = self.ribbon_side(left).get(index).cloned();
        let side = if left { &mut self.settings.ribbon_left } else { &mut self.settings.ribbon_right };
        let to = before.and_then(|b| side.iter().position(|k| *k == b)).unwrap_or(side.len());
        side.insert(to, id.to_string());
        self.save_settings();
    }
}

/// A divider for the ribbon bar that's still to be made.
const NEW_DIVIDER: &str = "sep";

/// The three dots open Windows's own menu, which only Windows has.
fn on_this_system(id: &str) -> bool {
    id != "more" || cfg!(windows)
}

/// The field for a new name at `r`, while the section, saved search or group `id` is being given one. False when it isn't.
pub(super) fn name_field(ui: &mut Ui, drag: &mut Dragging, id: &str, r: Rect, named: impl FnOnce(String, String)) -> bool {
    let Some((_, text)) = drag.renaming.as_mut().filter(|(i, _)| i == id) else { return false };
    let mut place = ui.new_child(egui::UiBuilder::new().max_rect(r));
    place.spacing_mut().interact_size.y = 0.0;
    let field = place.put(r.shrink2(vec2(4.0, 2.0)), egui::TextEdit::singleline(text).font(FontId::proportional(13.0)).align(Align2::LEFT_CENTER));
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Name")));
    if !field.has_focus() && !field.lost_focus() {
        field.request_focus();
        // all of it, to type a name right over it
        recents::select(ui.ctx(), field.id, 0, text.chars().count());
    }
    if field.lost_focus() {
        let (id, text) = drag.renaming.take().unwrap_or_default();
        if !ui.input(|i| i.key_pressed(Key::Escape)) && !text.trim().is_empty() {
            named(id, text.trim().to_string());
        }
    }
    true
}

/// A section's title as the sidebar draws it.
fn section_look(ui: &mut Ui, r: Rect, sec: &SideSection) {
    ui.painter().text(r.left_center() + vec2(9.0, 0.0), Align2::CENTER_CENTER, ic(I_CHEV_D), icon_font(8.0), DIM());
    let gal = truncated(ui, &tr_dyn(&sec.title), FontId::proportional(12.5), DIM(), r.width() - 24.0);
    ui.painter().galley(pos2(r.left() + 20.0, r.center().y - gal.size().y / 2.0), gal, DIM());
}
