//! The navigation sidebar: built-in sections (Quick access, Cloud drives, This PC,
//! Network) and the person's own sections. Every section and item can be hidden,
//! reordered (drag or right-click) and folders can be pinned by dragging them in.

use super::*;
use crate::motion;

pub(super) struct SideItem {
    pub key: String,
    pub label: String,
    /// None = an action row (Map network drive…)
    pub loc: Option<Loc>,
    pub usage: Option<f32>,
    pub visible: bool,
    pub pinned: bool,
    pub net: Option<char>,
    /// a drive that can be taken out
    pub eject: Option<char>,
    /// a saved search, whose id is the key
    pub search: bool,
    pub tip: Option<String>,
}

pub(super) struct SideSection {
    pub id: String,
    pub title: String,
    pub custom: bool,
    pub visible: bool,
    pub collapsed: bool,
    pub accepts_pins: bool,
    pub items: Vec<SideItem>,
}

/// Payload when dragging a sidebar entry to reorder it.
#[derive(Clone)]
struct SideDrag {
    section: String,
    key: String,
}

/// Hover text for a drive: where it comes from, and whether it's a FUSE mount.
fn drive_tip(d: &Drive) -> Option<String> {
    if d.locked {
        return Some(tr("Locked by BitLocker. Click to unlock it").into());
    }
    let fuse = d.is_fuse().then(|| trf!("FUSE mount ({fs})", fs = d.fs));
    match (d.remote.clone(), fuse) {
        (Some(r), Some(f)) => Some(format!("{r}\n{f}")),
        (r, f) => r.or(f),
    }
}

impl SideItem {
    /// Is this the entry for that folder?
    pub fn is_for(&self, p: &Path) -> bool {
        matches!(&self.loc, Some(Loc::Dir(d)) if fsx::same_path(d, p))
    }
}

pub(super) fn side_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    let key = s.trim_end_matches('\\');
    // elsewhere Work and work are two folders
    if cfg!(any(windows, target_os = "macos")) { key.to_lowercase() } else { key.to_string() }
}

/// Up to version 0.0.9 the settings file had these keys in lower case on Linux too. An entry with such a line keeps that
/// key, unless it's another entry's own.
fn use_old_keys(items: &mut [SideItem], section: &str, hidden: &HashSet<String>, order: &[String]) {
    for i in 0..items.len() {
        let old = items[i].key.to_lowercase();
        if items.iter().any(|o| o.key == old) {
            continue;
        }
        let hides = hidden.contains(&format!("{section}|{old}"));
        if hides || order.contains(&old) {
            items[i].visible &= !hides;
            items[i].key = old;
        }
    }
}

/// Reorder `items` so the ones named in `order` follow that order, while items
/// the order doesn't mention keep their natural place.
pub(super) fn apply_order<T>(items: &mut Vec<T>, order: &[String], key: impl Fn(&T) -> &str) {
    if order.is_empty() {
        return;
    }
    let rank = |k: &str| order.iter().position(|o| o == k);
    let slots: Vec<usize> = (0..items.len()).filter(|&i| rank(key(&items[i])).is_some()).collect();
    let mut taken: Vec<(usize, T)> = Vec::new();
    for &i in slots.iter().rev() {
        let item = items.remove(i);
        taken.push((rank(key(&item)).unwrap(), item));
    }
    taken.sort_by_key(|(r, _)| *r);
    for (slot, (_, item)) in slots.into_iter().zip(taken) {
        items.insert(slot, item);
    }
}

/// The entry `key` is right before after `by` steps, past the next one shown whatever is hidden between them, or None
/// after the last. None altogether when it isn't shown itself.
fn steps_before<'a>(items: &'a [SideItem], key: &str, by: i32) -> Option<Option<&'a str>> {
    let shown: Vec<&str> = items.iter().filter(|i| i.visible && i.key != key).map(|i| i.key.as_str()).collect();
    let at = items.iter().filter(|i| i.visible).position(|i| i.key == key)?;
    let to = (at as i32 + by).clamp(0, shown.len() as i32) as usize;
    Some(shown.get(to).copied())
}

impl App {
    pub(super) fn sidebar_model(&self) -> Vec<SideSection> {
        let mut out = Vec::new();
        for sec in &self.settings.sections {
            let searches = sec.id == saved_searches::SECTION;
            if searches && self.settings.searches.is_empty() {
                continue;
            }
            let mut items: Vec<SideItem> = Vec::new();
            let mut push = |key: String, label: String, loc: Option<Loc>, usage, pinned, net, tip| {
                items.push(SideItem { visible: !self.settings.side_hidden.contains(&format!("{}|{key}", sec.id)), key, label, loc, usage, pinned, net, eject: None, search: searches, tip });
            };
            match sec.id.as_str() {
                "quick" => {
                    for p in &self.places {
                        push(side_key(&p.path), tr_dyn(&p.name), Some(Loc::Dir(p.path.clone())), None, false, None, None);
                    }
                }
                "cloud" => {
                    for c in &self.clouds {
                        push(side_key(&c.path), tr_dyn(&c.name), Some(Loc::Dir(c.path.clone())), None, false, None, None);
                    }
                }
                "pc" => {
                    push("thispc".into(), tr("This PC").into(), Some(Loc::ThisPc), None, false, None, None);
                    for d in self.drives.iter().filter(|d| d.kind != DriveKind::Network) {
                        let usage = (d.ready && d.total > 0).then(|| 1.0 - d.free as f32 / d.total.max(1) as f32);
                        push(side_key(&d.root), d.title(), Some(Loc::Dir(d.root.clone())), usage, false, None, drive_tip(d));
                    }
                    // phones and cameras, which have no drive letter
                    for d in fsx::devices() {
                        push(side_key(&d.root), d.name.clone(), Some(Loc::Dir(d.root.clone())), None, false, None, Some(tr("Portable device").to_string()));
                    }
                }
                "network" => {
                    for d in self.drives.iter().filter(|d| d.kind == DriveKind::Network) {
                        let tip = if self.drive_offline(d) {
                            Some(trf!("Not available right now. Click to try again.\n{remote}", remote = d.remote.clone().unwrap_or_default()))
                        } else {
                            drive_tip(d)
                        };
                        push(side_key(&d.root), d.title(), Some(Loc::Dir(d.root.clone())), None, false, Some(d.letter), tip);
                    }
                    // an app that asks for a file couldn't read one on these
                    for p in self.settings.servers.iter().filter(|_| self.picker.is_none()) {
                        push(side_key(&p.at), p.name.clone(), Some(Loc::Dir(p.at.clone())), None, false, None, Some(crate::remote::shown(&p.at)));
                    }
                }
                saved_searches::SECTION => {
                    for s in &self.settings.searches {
                        push(s.id.clone(), s.name.clone(), None, None, false, None, Some(saved_searches::about(s)));
                    }
                }
                _ => {}
            }
            for p in sec.pins.iter().filter(|_| !searches) {
                let name = Loc::Dir(p.clone()).title();
                if self.settings.hides_dotfiles() && fsx::is_dot_name(&name) {
                    continue;
                }
                push(side_key(p), name, Some(Loc::Dir(p.clone())), None, true, None, Some(p.display().to_string()));
            }
            if sec.id == "pc" {
                for d in self.drives.iter().filter(|d| crate::eject::ejectable(d)) {
                    if let Some(i) = items.iter_mut().find(|i| i.key == side_key(&d.root)) {
                        i.eject = Some(d.letter);
                    }
                }
            }
            let order = self.settings.side_order.get(&sec.id).map_or(&[][..], |o| o);
            use_old_keys(&mut items, &sec.id, &self.settings.side_hidden, order);
            apply_order(&mut items, order, |i| i.key.as_str());
            out.push(SideSection {
                id: sec.id.clone(),
                title: sec.title.clone(),
                custom: !sec.builtin(),
                visible: sec.visible && !policy::current().section_hidden(&sec.id),
                collapsed: sec.collapsed,
                accepts_pins: sec.accepts_pins(),
                items,
            });
        }
        // only shown that way: the person's own order stays in the settings
        if let Some(v) = policy::current().fixed_value(policy::SIDEBAR_ORDER) {
            let order = policy::list(v);
            out.sort_by_key(|s| order.iter().position(|id| *id == s.id).unwrap_or(order.len()));
        }
        out
    }

    /// Move `key` within a section: before `target`, or by `delta` places among those shown.
    pub(super) fn move_side_item(&mut self, section: &str, key: &str, target: Option<&str>, delta: i32) {
        if policy::current().sidebar_locked() {
            return;
        }
        let model = self.sidebar_model();
        let Some(sec) = model.iter().find(|s| s.id == section) else { return };
        let Some(target) = target else {
            if let Some(before) = steps_before(&sec.items, key, delta) {
                self.place_side_item(section, key, before);
            }
            return;
        };
        let mut keys: Vec<String> = sec.items.iter().map(|i| i.key.clone()).collect();
        let Some(from) = keys.iter().position(|k| k == key) else { return };
        let k = keys.remove(from);
        let to = keys.iter().position(|x| x == target).unwrap_or(keys.len());
        keys.insert(to, k);
        self.settings.side_order.insert(section.to_string(), keys);
        self.save_settings();
    }

    /// Puts `key` right before `before` in its section, or after the last one shown.
    pub(super) fn place_side_item(&mut self, section: &str, key: &str, before: Option<&str>) {
        let model = self.sidebar_model();
        let Some(sec) = model.iter().find(|s| s.id == section) else { return };
        let others: Vec<&SideItem> = sec.items.iter().filter(|i| i.key != key).collect();
        let to = match before {
            Some(b) => others.iter().position(|i| i.key == b),
            None => others.iter().rposition(|i| i.visible).map(|i| i + 1),
        };
        let mut keys: Vec<String> = others.iter().map(|i| i.key.clone()).collect();
        keys.insert(to.unwrap_or(keys.len()), key.to_string());
        self.settings.side_order.insert(section.to_string(), keys);
        self.save_settings();
    }

    pub(super) fn move_section(&mut self, id: &str, delta: i32) {
        if policy::current().sidebar_locked() {
            return;
        }
        // past the next one that's there: hidden ones, and searches while there are none, would only take the step
        let there: Vec<String> = self.sidebar_model().into_iter().filter(|s| s.visible).map(|s| s.id).collect();
        let secs = &mut self.settings.sections;
        let Some(i) = secs.iter().position(|s| s.id == id) else { return };
        let mut j = i as i32 + delta;
        while secs.get(j as usize).is_some_and(|s| !there.contains(&s.id)) {
            j += delta;
        }
        if (0..secs.len() as i32).contains(&j) {
            let s = secs.remove(i);
            secs.insert(j as usize, s);
            self.save_settings();
        }
    }

    pub(super) fn toggle_side_item(&mut self, section: &str, key: &str) {
        if policy::current().sidebar_locked() {
            return;
        }
        let k = format!("{section}|{key}");
        if !self.settings.side_hidden.remove(&k) {
            self.settings.side_hidden.insert(k);
        }
        self.save_settings();
    }

    pub(super) fn new_section(&mut self, with: Option<PathBuf>) -> String {
        let id = format!("custom{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
        let title = tr("New section").to_string();
        self.settings.sections.push(SectionCfg { id: id.clone(), title: title.clone(), visible: true, collapsed: false, pins: with.into_iter().collect() });
        self.renaming_section = Some((id.clone(), title));
        self.save_settings();
        id
    }

    pub(super) fn pin_to(&mut self, section: &str, p: PathBuf) {
        if policy::current().sidebar_locked() {
            return;
        }
        if let Some(sec) = self.settings.section_mut(section) {
            if !sec.pins.iter().any(|x| fsx::same_path(x, &p)) {
                sec.pins.push(p);
            }
            sec.visible = true;
        }
        self.save_settings();
    }

    pub(super) fn sidebar(&mut self, root: &mut Ui, t: &Tab) {
        let frame = if own() { shapes::side_sheet(egui::Margin { left: 8, right: 0, top: 4, bottom: 8 }).outer_margin(egui::Margin { left: 8, right: 4, top: 8, bottom: if self.picker.is_some() { 8 } else { 0 } }) } else { egui::Frame::new().fill(SIDE()).inner_margin(egui::Margin { left: 8, right: 6, top: 2, bottom: 8 }) };
        let (usual, least, most) = by_look((236.0, 140.0, 420.0), (224.0, 152.0, 432.0));
        let panel = egui::Panel::left("sidebar").default_size(if self.picker.is_some() { 190.0 } else { usual }).size_range(least..=most).frame(frame);
        let in_dialog = self.picker.is_some();
        let body = |ui: &mut Ui| {
            intro::spot(ui.ctx(), "sidebar", ui.max_rect());
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = by_look(1.0, 0.0);
                // the bar has a place of its own beside the rows
                ui.set_max_width(ui.available_width() - by_look(0.0, 8.0));
                let mut folds = shapes::Folds::default();
                // what's open: a saved search, or else the place
                let cur = match &t.saved {
                    Some(o) => Err(o.id.as_str()),
                    None => Ok(&t.loc),
                };
                let now = self.search_now(t);
                let model = self.sidebar_model();
                let visible: Vec<&SideSection> = model.iter().filter(|s| s.visible).collect();
                let n = visible.len();
                for (si, sec) in visible.into_iter().enumerate() {
                    if sec.items.iter().all(|i| !i.visible) && !sec.custom && !sec.accepts_pins && sec.id != "network" {
                        continue; // e.g. no cloud drives on this PC
                    }
                    folds.next(ui, &sec.id, sec.collapsed);
                    self.side_header(ui, sec, si, n);
                    folds.head(ui);
                    if sec.collapsed {
                        continue;
                    }
                    let shown: Vec<&SideItem> = sec.items.iter().filter(|i| i.visible).collect();
                    if shown.is_empty() && sec.accepts_pins {
                        ui.label(egui::RichText::new(format!("   {}", tr("Drag folders here to pin them"))).size(11.5).color(FAINT()));
                    }
                    let count = shown.len();
                    for (ii, item) in shown.into_iter().enumerate() {
                        self.side_row(ui, sec, item, cur, now.as_ref(), ii, count);
                    }
                }
                folds.end(ui);
            });
        };
        if own() {
            shapes::divided(root, panel, "sidebar", true, in_dialog, body);
        } else {
            panel.resizable(true).show_separator_line(false).show(root, body);
        }
    }

    /// What the sidebar and its page in Settings show before an entry's name.
    pub(super) fn side_icon(&mut self, ui: &Ui, r: Rect, item: &SideItem) {
        match &item.loc {
            Some(Loc::ThisPc) => self.draw_this_pc(ui, r),
            Some(Loc::Dir(p)) => self.draw_icon(ui, r, p, "", true, fsx::A_READONLY),
            None if item.search => {
                command(ui.painter(), r.center(), I_SEARCH, 14.0, DIM(), true);
            }
            _ => {}
        }
    }

    fn side_header(&mut self, ui: &mut Ui, sec: &SideSection, index: usize, count: usize) {
        ui.add_space(if index == 0 { by_look(8.0, 0.0) } else { 8.0 });
        if let Some((id, buf)) = &mut self.renaming_section {
            if *id == sec.id {
                let r = ui.add(egui::TextEdit::singleline(buf).desired_width(ui.available_width() - 8.0).font(FontId::proportional(12.0)));
                if !r.has_focus() && !r.lost_focus() {
                    r.request_focus();
                }
                if r.lost_focus() {
                    let (id, title) = self.renaming_section.take().unwrap();
                    let cancel = ui.input(|i| i.key_pressed(Key::Escape));
                    if !cancel && !title.trim().is_empty() {
                        if let Some(s) = self.settings.section_mut(&id) {
                            s.title = title.trim().to_string();
                        }
                        self.save_settings();
                    }
                }
                return;
            }
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), by_look(22.0, 32.0)), Sense::click());
        // only folders can be pinned, and only once
        let pinned = |p: &PathBuf| self.settings.sections.iter().any(|s| s.id == sec.id && s.pins.iter().any(|x| fsx::same_path(x, p)));
        let pins: Vec<PathBuf> = resp.dnd_hover_payload::<DragFiles>().filter(|_| sec.accepts_pins && !policy::current().sidebar_locked()).map(|d| d.2.iter().filter(|p| !pinned(p)).cloned().collect()).unwrap_or_default();
        if !pins.is_empty() {
            self.pin_hint = Some(tr_dyn(&sec.title).to_string());
            ui.painter().rect_stroke(rect, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
        }
        let chev = if sec.collapsed { I_CHEV_R } else { I_CHEV_D };
        let col = if own() { if resp.hovered() { TEXT() } else { DIM() } } else if resp.hovered() { DIM() } else { FAINT() };
        // in Daleris's own look the icons are under the arrows, and the names under the titles
        let (arrow_x, name_x) = by_look((7.0, 16.0), (19.0, 38.0));
        if own() {
            let turned = motion::part(ui.ctx(), egui::Id::unique(("side-arrow", &sec.id)), sec.collapsed, motion::MOVE);
            shapes::arrow(ui.painter(), rect.left_center() + vec2(arrow_x, 0.0), turned, col);
        } else {
            ui.painter().text(rect.left_center() + vec2(arrow_x, 0.0), Align2::CENTER_CENTER, ic(chev), icon_font(8.0), col);
        }
        let name = truncated(ui, &tr_dyn(&sec.title), FontId::proportional(by_look(11.5, 12.0)), col, rect.width() - name_x - 6.0);
        let cut = name.elided;
        ui.painter().galley(rect.left_center() + vec2(name_x, -name.size().y / 2.0), name, col);
        focus_ring(ui, rect, R_BUTTON(), &resp);
        if resp.clicked() {
            if let Some(s) = self.settings.section_mut(&sec.id) {
                s.collapsed = !s.collapsed;
            }
            self.save_settings();
        }
        if sec.custom && resp.double_clicked() && !policy::current().sidebar_locked() {
            self.renaming_section = Some((sec.id.clone(), sec.title.clone()));
        }
        if !pins.is_empty() && resp.dnd_release_payload::<DragFiles>().is_some() {
            pins.into_iter().for_each(|p| self.pin_to(&sec.id, p));
        }
        let id = sec.id.clone();
        let (custom, title) = (sec.custom, sec.title.clone());
        let locked = policy::current().sidebar_locked();
        // mapping a drive lives on the section, not as an entry in it
        let network = id == "network";
        let whole = if cut { tr_dyn(&title) } else { String::new() };
        let tip = [whole.as_str(), if network { tr("Right-click to add a server or a network drive") } else { "" }].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
        glass::context_menu(&resp, |ui| {
            if network {
                if menu_item(ui, I_NETDRIVE, tr("Add a network place…"), "") {
                    self.acts.push(Act::AddPlace);
                }
                ui.separator();
            }
            if menu_item(ui, if sec.collapsed { I_CHEV_D } else { I_CHEV_R }, if sec.collapsed { tr("Expand") } else { tr("Collapse") }, "") {
                if let Some(s) = self.settings.section_mut(&id) {
                    s.collapsed = !s.collapsed;
                }
                self.save_settings();
            }
            // a sidebar managed by the organization only opens and closes
            if locked {
                return;
            }
            if custom && menu_item(ui, I_RENAME, tr("Rename section"), "") {
                self.renaming_section = Some((id.clone(), title.clone()));
            }
            if index > 0 && menu_item(ui, I_UP, tr("Move section up"), "") {
                self.move_section(&id, -1);
            }
            if index + 1 < count && menu_item(ui, I_DOWN, tr("Move section down"), "") {
                self.move_section(&id, 1);
            }
            if menu_item(ui, I_HIDE, tr("Hide section"), "") {
                if let Some(s) = self.settings.section_mut(&id) {
                    s.visible = false;
                }
                self.save_settings();
                self.toast(tr("Section hidden. Show it again in Settings > Sidebar"), false);
            }
            if custom && menu_item(ui, I_DELETE, tr("Delete section"), "") {
                self.settings.sections.retain(|s| s.id != id);
                self.save_settings();
            }
            ui.separator();
            if menu_item(ui, I_ADD, tr("New section"), "") {
                self.new_section(None);
            }
            if menu_item(ui, I_SETTINGS, tr("Customize sidebar…"), "") {
                self.acts.push(Act::OpenSettings(Some(settings_page::Page::Sidebar)));
            }
        });
    }

    /// `cur`: the place that's open, or the id of the saved search. `now`: what's looked for in the tab.
    #[allow(clippy::too_many_arguments)]
    fn side_row(&mut self, ui: &mut Ui, sec: &SideSection, item: &SideItem, cur: Result<&Loc, &str>, now: Option<&crate::saved_search::SavedSearch>, index: usize, count: usize) {
        // a drive that's just come and is still being looked at: a place for its bar, so nothing jumps when it's known
        let loading = matches!(&item.loc, Some(Loc::Dir(p)) if self.drives.iter().any(|d| !d.checked && d.kind != DriveKind::Network && fsx::same_path(&d.root, p)));
        let h = if item.usage.is_some() || loading { by_look(38.0, 40.0) } else { by_look(28.0, 32.0) };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        if item.search && self.search_name_field(ui, rect, &item.key) {
            return;
        }
        let active = match cur {
            Ok(loc) => item.loc.as_ref() == Some(loc),
            Err(id) => item.search && item.key == id,
        };
        let files_hover = item.loc.as_ref().is_some_and(|l| matches!(l, Loc::Dir(_))) && resp.dnd_hover_payload::<DragFiles>().is_some();
        let reorder_hover = resp.dnd_hover_payload::<SideDrag>().is_some_and(|d| d.section == sec.id && d.key != item.key);
        if own() {
            shapes::place(ui, rect, egui::Id::unique(("side-row", &sec.id, &item.key)), resp.hovered() || files_hover, active);
        } else if active {
            ui.painter().rect_filled(rect, CornerRadius::same(R_BUTTON()), ROW_SEL());
            glass::rim(ui.painter(), rect, R_BUTTON());
        } else if resp.hovered() || files_hover {
            ui.painter().rect_filled(rect, CornerRadius::same(R_BUTTON()), SIDE_HOVER());
        }
        if let (true, Some(Loc::Dir(d))) = (files_hover, &item.loc) {
            let ok = self.drop_look(ui.ctx(), d);
            list::drop_mark(ui.painter(), rect, R_BUTTON(), ok);
        }
        if reorder_hover {
            ui.painter().line_segment([rect.left_top(), rect.right_top()], Stroke::new(2.0_f32, ACCENT()));
        }
        let (icon_x, name_x, bar_y) = by_look((18.0, 36.0, 27.0), (19.0, 38.0, 31.0));
        let ic_c = pos2(rect.left() + icon_x, rect.top() + by_look(14.0, 16.0));
        let ic_r = Rect::from_center_size(ic_c, vec2(18.0, 18.0));
        self.side_icon(ui, ic_r, item);
        let offline = item.net.is_some_and(|l| self.drives.iter().any(|d| d.letter == l && self.drive_offline(d)));
        let col = if offline {
            by_look(FAINT(), DIM())
        } else if active {
            TEXT()
        } else {
            by_look(TEXT().gamma_multiply(0.88), TEXT())
        };
        if offline {
            // over the icon: this one isn't there at the moment
            let at = ic_c + vec2(6.0, 6.0);
            ui.painter().circle_filled(at, 4.5, PANEL());
            ui.painter().circle_filled(at, 3.0, WARN());
        }
        let gal = truncated(ui, &item.label, FontId::proportional(13.5), col, rect.width() - if item.eject.is_some() { 66.0 } else { 44.0 });
        ui.painter().galley(pos2(rect.left() + name_x, ic_c.y - gal.size().y / 2.0), gal, col);
        if loading {
            chrome::shimmer(ui, Rect::from_min_size(pos2(rect.left() + name_x, rect.top() + bar_y), vec2(rect.width() - 48.0, 4.0)));
        }
        if let Some(u) = item.usage {
            let bar = Rect::from_min_size(pos2(rect.left() + name_x, rect.top() + bar_y), vec2(rect.width() - 48.0, 4.0));
            ui.painter().rect_filled(bar, CornerRadius::same(2), TRACK());
            let fill = Rect::from_min_size(bar.min, vec2(bar.width() * u.clamp(0.0, 1.0), 4.0));
            ui.painter().rect_filled(fill, CornerRadius::same(2), if u > by_look(0.9, 0.95) { WARN() } else { USED() });
        }
        if let Some(letter) = item.eject {
            self.eject_button(ui, Rect::from_center_size(pos2(rect.right() - 18.0, ic_c.y), vec2(24.0, 22.0)), letter);
        }
        focus_ring(ui, rect, R_BUTTON(), &resp);
        if resp.clicked() {
            self.acts.push(match &item.loc {
                Some(l) => Act::Navigate(l.clone()),
                None if item.search => Act::OpenSearch(item.key.clone(), false),
                None => Act::AddPlace,
            });
        }
        if resp.middle_clicked() && item.search {
            self.acts.push(Act::OpenSearch(item.key.clone(), true));
        }
        if let (true, Some(l)) = (resp.middle_clicked(), &item.loc) {
            self.acts.push(Act::NavigateNewTab(l.clone()));
        }
        // drag to reorder within the section; drop files to move/copy them into the folder
        if resp.drag_started() {
            resp.dnd_set_drag_payload(SideDrag { section: sec.id.clone(), key: item.key.clone() });
        }
        // egui hands over whatever is being dragged to the first one asking, so only ask for what it is
        let reordering = egui::DragAndDrop::has_payload_of_type::<SideDrag>(ui.ctx());
        if let Some(d) = if reordering { resp.dnd_release_payload::<SideDrag>() } else { None } {
            if d.section == sec.id {
                self.move_side_item(&sec.id, &d.key, Some(&item.key), 0);
            }
        }
        if let Some(Loc::Dir(dir)) = &item.loc {
            self.drop_zone(ui, &resp, dir);
        }
        let resp = match &item.tip {
            Some(tip) => resp.on_hover_text(tip),
            None => resp,
        };
        let (sid, key, loc, pinned, net, eject) = (sec.id.clone(), item.key.clone(), item.loc.clone(), item.pinned, item.net, item.eject);
        let pin_sections: Vec<(String, String)> = self.settings.sections.iter().filter(|s| s.accepts_pins() && s.id != sid).map(|s| (s.id.clone(), s.title.clone())).collect();
        let locked = policy::current().sidebar_locked();
        glass::context_menu(&resp, |ui| {
            if let Some(l) = &loc {
                if self.open_apart_item(ui) {
                    self.acts.push(Act::NavigateNewTab(l.clone()));
                }
            }
            if item.search {
                if self.open_apart_item(ui) {
                    self.acts.push(Act::OpenSearch(key.clone(), true));
                }
                if menu_item(ui, I_RENAME, tr("Rename"), "") {
                    self.renaming_section = Some((key.clone(), item.label.clone()));
                }
                if now.is_some_and(|n| self.search_differs(&key, n)) && menu_item(ui, I_SAVE, tr("Replace with the current search"), "") {
                    self.acts.push(Act::ChangeSearch(key.clone()));
                }
                if menu_item(ui, I_DELETE, tr("Delete"), "") {
                    self.delete_search(&key);
                }
            }
            if locked {
                // a sidebar managed by the organization can't be rearranged
            } else if pinned {
                if menu_item(ui, I_PIN, tr("Unpin"), "") {
                    if let Some(s) = self.settings.section_mut(&sid) {
                        s.pins.retain(|p| !item.is_for(p));
                    }
                    self.save_settings();
                }
            } else if let Some(Loc::Dir(p)) = &loc {
                if !pin_sections.is_empty() {
                    submenu(ui, I_PIN, tr("Pin to"), |ui| {
                        for (id, title) in &pin_sections {
                            if menu_item(ui, I_PIN, &tr_dyn(title), "") {
                                self.pin_to(id, p.clone());
                            }
                        }
                    });
                }
            }
            if !locked && index > 0 && menu_item(ui, I_UP, tr("Move up"), "") {
                self.move_side_item(&sid, &key, None, -1);
            }
            if !locked && index + 1 < count && menu_item(ui, I_DOWN, tr("Move down"), "") {
                self.move_side_item(&sid, &key, None, 1);
            }
            if !locked && menu_item(ui, I_HIDE, tr("Hide from sidebar"), "") {
                self.toggle_side_item(&sid, &key);
                self.toast(tr("Hidden. Show it again in Settings > Sidebar"), false);
            }
            if let (Some(Loc::Dir(p)), "network", false) = (&loc, sid.as_str(), pinned) {
                if fsx::is_remote(p) {
                    self.place_items(ui, p);
                }
            }
            if let Some(l) = net {
                if menu_item(ui, I_CLOSE, tr("Disconnect"), "") {
                    self.acts.push(Act::Disconnect(l));
                }
            }
            if let Some(l) = eject {
                if menu_item(ui, I_EJECT, tr("Eject"), "") {
                    self.acts.push(Act::Eject(l));
                }
            }
            if let Some(Loc::Dir(p)) = &loc {
                if menu_item(ui, I_INFO, tr("Properties"), "") {
                    self.acts.push(Act::Properties(p.clone()));
                }
            }
            ui.separator();
            if menu_item(ui, I_SETTINGS, tr("Customize sidebar…"), "") {
                self.acts.push(Act::OpenSettings(Some(settings_page::Page::Sidebar)));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn folders_that_differ_in_case_are_two_entries() {
        let entry = |p: &str| SideItem { key: side_key(Path::new(p)), label: String::new(), loc: Some(Loc::Dir(p.into())), usage: None, visible: true, pinned: true, net: None, eject: None, search: false, tip: None };
        let (upper, lower) = (entry("/srv/Work"), entry("/srv/work"));
        assert_ne!(upper.key, lower.key);
        assert!(upper.is_for(Path::new("/srv/Work")) && !upper.is_for(Path::new("/srv/work")), "unpinning one leaves the other");
        // hidden and moved in 0.0.9, which wrote both in lower case
        let old = HashSet::from(["quick|/srv/work".to_string()]);
        let mut alone = [entry("/srv/Work"), entry("/srv/Music")];
        use_old_keys(&mut alone, "quick", &old, &["/srv/music".into(), "/srv/work".into()]);
        assert!(!alone[0].visible && alone[1].visible, "it stays hidden");
        assert_eq!([&alone[0].key, &alone[1].key], ["/srv/work", "/srv/music"], "and in its place");
        let mut both = [upper, lower];
        use_old_keys(&mut both, "quick", &old, &[]);
        assert!(both[0].visible && both[0].key == "/srv/Work", "the line is the other's");
    }

    #[test]
    fn a_step_goes_past_what_is_hidden() {
        let item = |key: &str, visible: bool| SideItem { key: key.into(), label: key.into(), loc: None, usage: None, visible, pinned: false, net: None, eject: None, search: false, tip: None };
        let items = [item("home", true), item("documents", false), item("pictures", true), item("music", true)];
        assert_eq!((steps_before(&items, "pictures", -1), steps_before(&items, "home", 1)), (Some(Some("home")), Some(Some("music"))));
        assert_eq!((steps_before(&items, "pictures", 1), steps_before(&items, "home", -1)), (Some(None), Some(Some("pictures"))), "to the end, and no further than the start");
        assert_eq!(steps_before(&items, "documents", 1), None);
    }
}
