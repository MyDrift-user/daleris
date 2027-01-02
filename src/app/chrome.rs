//! Window chrome: tab strip, navigation + address bar, search box, command bar,
//! status bar, sidebar and the "This PC" page.

use super::fused::Toggles;
use super::shapes::{part_button, word_button, Part};
use super::*;
use crate::motion;

/// How long dragged files are held over a tab before it opens.
const TAB_OPENS_AFTER: Duration = Duration::from_millis(600);

/// How wide a button of the window is, how tall, and how far the last one is from the window's edge. On Windows as
/// measured on File Explorer: at the top of the strip, and not as tall as it.
const WINDOW_BUTTON: f32 = if cfg!(windows) { 47.0 } else { 46.0 };
const WINDOW_BUTTON_H: f32 = if cfg!(windows) { 30.0 } else { 40.0 };
const WINDOW_BUTTON_EDGE: f32 = if cfg!(windows) { 1.0 } else { 0.0 };

/// How high the title bar is, Daleris's own.
pub(super) fn title_h() -> f32 {
    by_look(40.0, 44.0)
}

/// What's drawn in a button of the title bar.
enum TitleSign {
    Glyph(&'static str),
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// How wide the buttons for pages are where the title bar is the system's.
const PAGE_BUTTON: f32 = 32.0;

/// A button in the title bar, at the top of it. Close turns red under the pointer, and `edge` reaches to the window's.
/// It's `k` times as large as usual, see `intro`.
fn title_button(ui: &mut Ui, sign: TitleSign, tip: &str, edge: bool, k: f32) -> Response {
    let more = if edge { WINDOW_BUTTON_EDGE } else { 0.0 };
    let (slot, _) = ui.allocate_exact_size(vec2(WINDOW_BUTTON + more, title_h()) * k, Sense::hover());
    let r = Rect::from_min_size(slot.min, vec2(WINDOW_BUTTON, if cfg!(windows) { WINDOW_BUTTON_H } else { title_h() }) * k);
    let lit = r.with_max_x(slot.right());
    let resp = ui.interact(lit, ui.scope_id().with(("title-button", tip)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let red = matches!(sign, TitleSign::Close) && resp.hovered();
    if resp.hovered() {
        ui.painter().rect_filled(lit, CornerRadius::ZERO, if red { Color32::from_rgb(0xc4, 0x2b, 0x1c) } else { GROUND_HOVER() });
    }
    // greyed while another window is in front, as every window's are
    let front = ui.input(|i| i.viewport().focused).unwrap_or(true);
    let col = if red { Color32::WHITE } else if front || resp.hovered() { TEXT() } else { TEXT().gamma_multiply(0.45) };
    live::on(&resp, || {
        if let TitleSign::Glyph(g) = sign {
            crate::theme::sign(ui.painter(), r.center(), g, 12.5, col);
        } else {
            window_sign(ui, r, &sign, col, k);
        }
    });
    focus_ring(ui, lit, 0, &resp);
    if k == 1.0 { resp.on_hover_text(tip) } else { resp }
}

/// A window's own signs, drawn on whole pixels: from a font they'd be between them, blurred and a size too large. They
/// move as icons do (see `live`), and the one window turns into two.
fn window_sign(ui: &Ui, r: Rect, sign: &TitleSign, col: Color32, k: f32) {
    let ppp = ui.ctx().pixels_per_point();
    // ten points, in whole pixels, with lines as thin as the screen's scale makes them
    let line = (k * ppp).floor().max(1.0);
    let side = (10.0 * k * ppp).floor();
    let at = |v: f32| (v * ppp).round();
    let (x, y) = (at(r.center().x) - (side / 2.0).floor(), at(r.center().y) - (side / 2.0).floor());
    let area = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x / ppp, y / ppp), vec2(w / ppp, h / ppp));
    let p = ui.painter();
    let stroke = Stroke::new(line / ppp, col);
    let name = match sign {
        TitleSign::Glyph(_) => return,
        TitleSign::Minimize => "minimize", // i18n-ignore: told apart by it
        TitleSign::Maximize => "maximize", // i18n-ignore: told apart by it
        TitleSign::Restore => "restore", // i18n-ignore: told apart by it
        TitleSign::Close => "close", // i18n-ignore: told apart by it
    };
    let pose = live::pose(ui.ctx(), name, false);
    // a little larger under the pointer, and more with a click
    let (go, turned) = pose.map_or((0.0, 1.0), |p| (p.out(), p.was.map_or(1.0, |w| w.1)));
    let less = -0.12 * side * go;
    match sign {
        TitleSign::Glyph(_) => {}
        TitleSign::Minimize => {
            p.rect_filled(area(x + less.max(0.0), y + (side / 2.0).floor() - 2.0 * less.min(0.0), side - 2.0 * less.max(0.0), line), CornerRadius::ZERO, col);
        }
        TitleSign::Maximize | TitleSign::Restore => {
            // how much there are two: the one behind comes out of the one in front
            let two = if matches!(sign, TitleSign::Restore) { turned } else { 1.0 - turned };
            let back = if pose.is_some() { side * 0.2 * two * (1.0 + 0.5 * go) } else { (side * 0.2).round() * two };
            let less = less * (1.0 - two);
            p.rect_stroke(area(x + less, y + back + less, side - back - 2.0 * less, side - back - 2.0 * less), CornerRadius::same(1), stroke, StrokeKind::Inside);
            if two > 0.0 {
                // of the one behind, what shows above and to the right
                let col = col.gamma_multiply(two);
                p.rect_filled(area(x + back, y, side - back, line), CornerRadius::ZERO, col);
                p.rect_filled(area(x + side - line, y, line, side - back), CornerRadius::ZERO, col);
            }
        }
        TitleSign::Close => {
            let (a, b) = (0.5 * line + less, side - 0.5 * line - less);
            let c = |dx: f32, dy: f32| pos2((x + dx) / ppp, (y + dy) / ppp);
            p.line_segment([c(a, a), c(b, b)], stroke);
            p.line_segment([c(a, b), c(b, a)], stroke);
        }
    }
}

/// Where on the zoom slider `percent` is, from 0 to 1: 100 % in the middle, as there's far more room above it than below.
fn slider_place(percent: u16, (min, max): (u16, u16)) -> f32 {
    let (z, min, max) = (f32::from(percent), f32::from(min), f32::from(max));
    if z <= 100.0 { (z - min) / (100.0 - min) * 0.5 } else { 0.5 + (z - 100.0) / (max - 100.0) * 0.5 }
}

/// The percent at a place on the slider, in steps of five; near the middle it's 100 %.
fn slider_value(at: f32, (min, max): (u16, u16)) -> u16 {
    let (at, lo, hi) = (at.clamp(0.0, 1.0), f32::from(min), f32::from(max));
    if (at - 0.5).abs() < 0.04 {
        return 100;
    }
    let z = if at < 0.5 { lo + at * 2.0 * (100.0 - lo) } else { 100.0 + (at - 0.5) * 2.0 * (hi - 100.0) };
    ((z / 5.0).round() * 5.0) as u16
}


/// A command's icon in front of the word on a button in the ribbon bar: out of sight when `command_before` draws it.
fn room_for(glyph: &'static str) -> egui::RichText {
    let t = egui::RichText::new(ic(glyph)).font(icon_font(13.5));
    if is_drawn(glyph) { t.color(Color32::TRANSPARENT) } else { t }
}

fn worded(word: &str) -> egui::RichText {
    egui::RichText::new(format!(" {word}")).font(icon_font(13.5))
}

/// How high the buttons in the ribbon bar are, of its 40.
pub(super) const BAR_BUTTON_H: f32 = 33.0;

/// How far below the ribbon bar what its buttons open is.
pub(super) const BAR_GAP: f32 = 2.0;

/// A button's place in the ribbon bar, as high as the bar: the buttons aren't all alike, and what they open is on one line.
pub(super) fn under_bar(button: Rect) -> Rect {
    if own() {
        return button;
    }
    Rect::from_x_y_ranges(button.x_range(), button.center().y - 20.0..=button.center().y + 20.0)
}

/// A button in the ribbon bar that opens a menu.
fn bar_menu<'a>(ui: &mut Ui, label: impl egui::IntoAtoms<'a>, add: impl FnOnce(&mut Ui)) -> Response {
    // the id the button gets, and with it that of its menu
    let open = egui::Popup::is_id_open(ui.ctx(), ui.next_auto_id().with("popup"));
    let b = glass::button(ui, open, egui::Button::new(label));
    debug_assert_eq!(open, egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&b)));
    bar_list(ui, &b, add);
    b
}

/// The list a button in the ribbon bar opens.
fn bar_list(ui: &Ui, b: &Response, add: impl FnOnce(&mut Ui)) {
    let popup = egui::Popup::menu(b).anchor(under_bar(b.rect)).align(egui::RectAlign::BOTTOM_START).align_alternatives(&[egui::RectAlign::BOTTOM_END]);
    if own() {
        return glass::show_hung(popup, ui.ctx(), b.rect, add);
    }
    glass::show(popup.gap(BAR_GAP), ui.ctx(), add);
}

/// Such a button of Daleris's own look: a word in a group of commands, `widest` as wide as it can be, with an arrow for a
/// list below it.
fn part_menu(ui: &mut Ui, part: Part<'_>, glyph: &'static str, word: &str, widest: f32, arrow: Option<&'static str>, add: impl FnOnce(&mut Ui)) -> Response {
    let b = word_button(ui, part, glyph, word, widest, arrow, false, false);
    bar_list(ui, &b, add);
    b
}

/// A line of a menu to choose with: a dot before the one of several that's on, or with `many` a tick before each that is.
fn choice(ui: &mut Ui, on: bool, many: bool, glyph: Option<&'static str>, label: &str, shortcut: &str, enabled: bool) -> bool {
    let start = if glyph.is_some() { 56.0 } else { 30.0 };
    let need = start + text_w(ui, label, 13.5) + if shortcut.is_empty() { 14.0 } else { 34.0 + text_w(ui, shortcut, 12.0) };
    let w = if ui.is_sizing_pass() { need.max(140.0) } else { ui.available_width().max(need) };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, by_look(28.0, 32.0)), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::selected(if many { egui::Role::CheckBox } else { egui::Role::RadioButton }, enabled, on, label));
    if enabled && (resp.hovered() || resp.has_focus()) {
        ui.painter().rect_filled(rect, CornerRadius::same(R_ROW()), glass::hover());
    }
    let (strong, weak) = if enabled { (TEXT(), DIM()) } else { (OFF(), OFF()) };
    let at = |x: f32| rect.left_center() + vec2(x, 0.0);
    if on && many {
        ui.painter().text(at(14.0), Align2::CENTER_CENTER, ic(I_CHECK), icon_font(12.0), strong);
    } else if on {
        ui.painter().circle_filled(at(14.0), 2.5, strong);
    }
    if let Some(g) = glyph {
        live::on(&resp, || command(ui.painter(), at(38.0), g, 14.0, weak, enabled));
    }
    ui.painter().text(at(start), Align2::LEFT_CENTER, label, FontId::proportional(13.5), strong);
    if !shortcut.is_empty() {
        ui.painter().text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, shortcut, FontId::proportional(12.0), FAINT());
    }
    resp.clicked()
}

/// Words in a menu that aren't a line to choose, in Daleris's own look as far in as those begin.
fn menu_text(ui: &mut Ui, text: &str) {
    let side = by_look(0, 10);
    egui::Frame::new().inner_margin(egui::Margin { left: side, right: side, top: side / 2, bottom: side / 5 }).show(ui, |ui| {
        // the lines of a menu fill its width, which would pull these words apart
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(DIM())).wrap()));
    });
}

/// Whether one of these tabs has a search in this index.
fn waits_for(tabs: &[Tab], index: &Arc<Index>) -> bool {
    tabs.iter().any(|t| t.search.as_ref().is_some_and(|s| Arc::ptr_eq(&s.index, index)))
}

fn command_before(ui: &Ui, button: &Response, glyph: &'static str, on: bool) {
    if is_drawn(glyph) {
        let at = pos2(button.rect.left() + ui.spacing().button_padding.x + 13.5 / 2.0, button.rect.center().y);
        live::on(button, || command(ui.painter(), at, glyph, 13.5, OFF(), on));
    }
}

impl App {
    pub(super) fn tab_bar(&mut self, root: &mut Ui, t: &mut Tab) {
        let ctx = &root.ctx().clone();
        self.front_tab = None;
        let custom = self.settings.title_custom;
        // without tabs, the bar says which folder this is. Tabs from before that was chosen stay until they're closed
        let strip = !self.settings.no_tabs || self.tabs.len() > if self.panes.is_some() { 2 } else { 1 };
        if !strip && !custom && self.settings.title_glyphs().next().is_none() {
            if own() {
                egui::Panel::top("above-sheet").exact_size(shapes::GAP).frame(egui::Frame::NONE).show_separator_line(false).show(root, |_| {});
            }
            return; // the system's title bar says it already
        }
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        // a button in the corner reaches into it, as the pointer does
        let left = if custom && !buttons.0.is_empty() { 0 } else { 8 };
        let frame = egui::Frame::new().fill(if own() { Color32::TRANSPARENT } else { CHROME() }).inner_margin(egui::Margin { left, right: if custom { 0 } else { 8 }, top: if custom { 0 } else { 6 }, bottom: 0 });
        egui::Panel::top("tabs").exact_size(if custom { title_h() } else { 6.0 + tab_h() }).frame(frame).show_separator_line(false).show(root, |ui| {
            // anywhere but a tab or a button is title bar: drag to move, double-click to maximize, right-click for
            // Windows's window menu. Under everything else, so they keep their own clicks.
            let bg = ui.interact(ui.max_rect(), ui.scope_id().with("titlebar_bg"), Sense::click_and_drag());
            let mut window_menu = custom && bg.secondary_clicked();
            if custom {
                self.title_drag(ui, &bg);
            }
            // a row is as high as its first things, and the tabs are cut off at that
            let usual = std::mem::replace(&mut ui.spacing_mut().interact_size.y, if custom { title_h() } else { tab_h() });
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = usual;
                if custom && !buttons.0.is_empty() {
                    self.window_buttons(ui, &buttons.0, false, 1.0);
                    ui.add_space(8.0);
                }
                ui.spacing_mut().item_spacing.x = 2.0;
                // title-bar parts (each can be switched off in Settings > Appearance)
                let mut left_w = 0.0;
                // standing in for the settings button, the logo and name are Settings's tab: it has none in the strip
                let brand_tab = self.settings.brand_opens_settings();
                let mut brand_rect: Option<Rect> = None;
                if custom && (self.settings.shows_logo() || self.settings.shows_name()) {
                    let name_w = if self.settings.shows_name() { ui.fonts_mut(|f| f.layout_no_wrap(daleris_integration::app::NAME.into(), FontId::proportional(13.0), TEXT()).size().x) + 10.0 } else { 0.0 }; // i18n-ignore: the app's name
                    // the logo in the middle between the edge and the first tab, or the name after it
                    let logo_w = if !self.settings.shows_logo() { 0.0 } else if self.settings.shows_name() { 30.0 } else { 26.0 };
                    let (r, resp) = ui.allocate_exact_size(vec2(logo_w + name_w + by_look(8.0, if buttons.0.is_empty() { 20.0 } else { 12.0 }), title_h()), Sense::click_and_drag());
                    window_menu |= custom && resp.secondary_clicked();
                    let button = brand_tab;
                    // as Settings's tab: shaped and lit like a tab, in front while Settings is
                    let tab_r = Rect::from_min_max(pos2(r.left() - by_look(4.0, 0.0), r.bottom() - tab_h()), pos2(r.right() - 2.0, r.bottom()));
                    let open = matches!(t.loc, Loc::Settings);
                    if button && strip {
                        brand_rect = Some(tab_r);
                        if open && own() {
                            self.front_tab = Some((tab_r, 1.0));
                        } else if open {
                            ui.painter().rect_filled(tab_r, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, TOP());
                        } else if resp.hovered() {
                            let fill = if own() { GROUND_HOVER() } else if resp.is_pointer_button_down_on() { HOVER() } else { HOVER().gamma_multiply(0.6) };
                            ui.painter().rect_filled(tab_hover_box(tab_r), CornerRadius::same(r_tab_hover()), fill);
                        }
                    } else if button && (open || resp.hovered()) {
                        ui.painter().rect_filled(tab_hover_box(tab_r).translate(vec2(0.0, r.center().y - tab_r.center().y)), CornerRadius::same(r_tab_hover()), if own() { GROUND_HOVER() } else if open { SEL() } else { HOVER().gamma_multiply(0.6) });
                    }
                    let cy = if button && strip { tab_r.center().y } else { r.center().y };
                    if self.settings.shows_logo() {
                        paint_logo(ui.painter(), Rect::from_center_size(pos2(r.left() + by_look(14.0, 20.0), cy), vec2(18.0, 18.0)));
                    }
                    if self.settings.shows_name() {
                        ui.painter().text(pos2(r.left() + logo_w + by_look(0.0, 8.0), cy), Align2::LEFT_CENTER, daleris_integration::app::NAME, FontId::proportional(13.0), if button && (resp.hovered() || open) { TEXT() } else { DIM() }); // i18n-ignore: the app's name
                    }
                    if button {
                        if resp.clicked() {
                            self.acts.push(Act::OpenSettings(None));
                        }
                        // closed like any tab
                        if strip && resp.middle_clicked() {
                            let settings_at = (0..self.tabs.len()).find(|&i| (if i == self.active { &t.loc } else { &self.tabs[i].loc }) == &Loc::Settings);
                            if let Some(i) = settings_at {
                                self.acts.push(Act::CloseTab(i));
                            }
                        }
                        // still moves the window when dragged
                        if resp.drag_started_by(egui::PointerButton::Primary) {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        let _ = resp.on_hover_text(self.keys.tip(tr("Settings"), "settings"));
                    } else {
                        self.title_drag(ui, &resp);
                    }
                    left_w = r.width();
                }
                let right_w = if custom { WINDOW_BUTTON * buttons.1.len() as f32 + WINDOW_BUTTON_EDGE } else { 0.0 } + if custom { WINDOW_BUTTON } else { PAGE_BUTTON } * self.settings.title_glyphs().count() as f32;
                let tab_y = if custom { 8.0 } else { 0.0 };
                let count = self.tabs.len();
                let settings_tab = (0..count).find(|&i| (if i == self.active { &t.loc } else { &self.tabs[i].loc }) == &Loc::Settings);
                let hidden = if brand_tab { settings_tab } else { None };
                let shown = (count - usize::from(hidden.is_some())).max(1);
                let avail = ui.available_width() - 40.0 - right_w - 24.0;
                let _ = left_w;
                let w = tab_width(avail, shown);
                // closing one after the other, the next cross comes under the pointer
                let w = if own() { self.held_tab_width(ui, w) } else { w };
                // room for its icon alone: the cross takes that place on the tab in front, the others close with the middle button
                let small = w < 56.0;
                let mut tab_under_drag = None;
                // where each tab sits, so a tab dragged along the strip knows where it would land
                let mut slots: Vec<Rect> = Vec::with_capacity(count);
                // the tab in front comes into view when it's another one, or has another place
                let place = (t.id, count, avail as i32);
                let moved = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default(egui::Id::unique("tab-in-front")), place)) != place;
                ui.style_mut().always_scroll_the_only_direction = true;
                if own() {
                    ui.spacing_mut().item_spacing.x = 0.0;
                }
                // more tabs than fit scroll with the wheel, so that what's right of them stays in the window
                let area = egui::ScrollArea::horizontal().id_salt("tabs").max_width(avail.max(TAB_LEAST)).animated(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL);
                let seen = strip.then(|| area.show(ui, |ui| {
                    for i in 0..count {
                        // Settings's tab is the logo: here it takes no room, but keeps its place in the order for dragging
                        if hidden == Some(i) {
                            let at = ui.cursor().min;
                            slots.push(Rect::from_min_max(pos2(at.x, at.y + tab_y), pos2(at.x, at.y + tab_y + tab_h())));
                            continue;
                        }
                        // the tab is only what's drawn of it: the strip above it is title bar
                        let (slot, _) = ui.allocate_exact_size(vec2(w, tab_h() + tab_y), Sense::hover());
                        slots.push(Rect::from_min_max(slot.min + vec2(0.0, tab_y), slot.max));
                    }
                    let drawn = if own() { self.tabs_on_their_way(ui, t.id, &slots, avail) } else { slots.clone() };
                    // one that's dragged is over the others
                    let mut order: Vec<usize> = (0..count).filter(|i| hidden != Some(*i)).collect();
                    order.sort_by_key(|i| own() && self.tab_drag == Some(*i));
                    for i in order {
                    let (loc, loading) = if i == self.active { (t.loc.clone(), t.waits()) } else { (self.tabs[i].loc.clone(), self.tabs[i].waits()) };
                    let active = i == self.active;
                    // what can be clicked is there at once, what's drawn comes after
                    let (place, rect) = (slots[i], drawn[i]);
                    let resp = ui.interact(place, ui.scope_id().with(("tab", i)), Sense::click_and_drag());
                    let whole_clip = ui.clip_rect();
                    if own() {
                        ui.set_clip_rect(whole_clip.intersect(rect));
                    }
                    if active && moved {
                        ui.scroll_to_rect(place, None);
                    }
                    if resp.drag_started() {
                        self.tab_drag = Some(i);
                        let from = ui.input(|i| i.pointer.press_origin()).map_or(0.0, |p| p.x - place.left());
                        ui.data_mut(|d| d.insert_temp(tab_grip_id(), from));
                    }
                    if own() {
                        // it comes out of what lit up under the pointer, and goes back into the ground
                        let up = self.tab_up(ui, if active { t.id } else { self.tabs[i].id }, active);
                        let over = resp.hovered() || self.tab_drag == Some(i);
                        let (col, there) = if active { (GROUND_HOVER(), if over { 1.0 - up } else { 0.0 }) } else { (TOP(), up) };
                        ui.painter().rect_filled(tab_hover_box(rect), CornerRadius::same(r_tab_hover()), col.gamma_multiply(there));
                    }
                    if active && own() {
                        // a part of the front sheet, which is drawn below everything. Over the others while it's dragged
                        if self.tab_drag == Some(i) && TOP().is_opaque() {
                            ui.painter().rect_filled(rect, CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, TOP());
                        }
                    } else if active {
                        ui.painter().rect_filled(rect, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, TOP());
                        // it goes on into the bar below
                        if !pal().explorer {
                            glass::rim(&ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())), rect.with_max_y(rect.bottom() + 8.0), CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 });
                        }
                    } else if resp.hovered() || (own() && self.tab_drag == Some(i)) {
                        ui.painter().rect_filled(tab_hover_box(rect), CornerRadius::same(r_tab_hover()), if own() { GROUND_HOVER() } else { HOVER().gamma_multiply(0.6) });
                    }
                    let icon_r = Rect::from_center_size(rect.left_center() + vec2(18.0, 0.0), vec2(16.0, 16.0));
                    if !(small && active) {
                        self.place_icon(ui, icon_r, &loc);
                    }
                    let title = if active && t.searching() { trf!("Search: {query}", query = t.query) } else { loc_title(&loc) };
                    // with less room only the dots would be left of the name
                    if w >= 92.0 {
                        let gal = truncated(ui, &title, FontId::proportional(13.0), if active { TEXT() } else { DIM() }, w - 64.0);
                        ui.painter().galley(pos2(rect.left() + 32.0, rect.center().y - gal.size().y / 2.0), gal, TEXT());
                    }
                    if loading && w >= 72.0 {
                        let c = rect.right_center() - vec2(36.0, 0.0);
                        let a = ui.input(|i| i.time) as f32 * 6.0;
                        ui.painter().circle_filled(c + vec2(a.cos(), a.sin()) * 3.0, 1.6, ACCENT());
                        ctx.request_repaint_after(Duration::from_millis(30));
                    }
                    let close_r = Rect::from_center_size(if small { rect.center() } else { rect.right_center() - vec2(by_look(16.0, 18.0), 0.0) }, vec2(20.0, 20.0));
                    let close_at = close_r.translate(place.min - rect.min + vec2(if small { 0.0 } else { place.width() - rect.width() }, 0.0));
                    let has_cross = !small || active;
                    let close = ui.interact(close_at, ui.scope_id().with(("close", i)), if has_cross { Sense::click() } else { Sense::hover() });
                    if has_cross && (resp.hovered() || active || close.hovered() || close.has_focus()) {
                        if close.hovered() {
                            ui.painter().rect_filled(close_r, CornerRadius::same(R_ROW()), HOVER());
                        }
                        live::on(&close, || letter(ui.painter(), close_r.center(), I_CLOSE, 10.0, DIM()));
                    }
                    focus_ring(ui, tab_hover_box(rect), r_tab_hover(), &resp);
                    focus_ring(ui, close_r, R_ROW(), &close);
                    ui.set_clip_rect(whole_clip);
                    if close.clicked() || resp.middle_clicked() {
                        ui.data_mut(|d| d.insert_temp(tab_held_id(), w));
                        self.acts.push(Act::CloseTab(i));
                    } else if resp.clicked() {
                        self.acts.push(Act::SwitchTab(i));
                    }
                    // files dropped on a tab go into its folder; held over it, it opens, so they can go deeper
                    if resp.dnd_hover_payload::<DragFiles>().is_some() {
                        tab_under_drag = Some(i);
                        if let Loc::Dir(d) = &loc {
                            let ok = self.drop_zone(ui, &resp, d).unwrap_or(list::DropLook::Fine);
                            list::drop_mark(ui.painter(), tab_hover_box(rect), r_tab_hover(), ok);
                        }
                        match self.drag_tab_hover {
                            Some((at, since)) if at == i => {
                                if !active && since.elapsed() >= TAB_OPENS_AFTER {
                                    self.acts.push(Act::SwitchTab(i));
                                }
                            }
                            _ => self.drag_tab_hover = Some((i, Instant::now())),
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    } else if let Loc::Dir(d) = &loc {
                        self.drop_zone(ui, &resp, d);
                    }
                    resp.on_hover_text(match &loc {
                        Loc::Dir(p) => p.to_string_lossy().to_string(),
                        other => loc_title(other),
                    });
                    }
                }).inner_rect).unwrap_or(Rect::NOTHING);
                if tab_under_drag.is_none() {
                    self.drag_tab_hover = None;
                }
                // Explorer's look: a line under the strip that rises around the tab in front
                if pal().explorer {
                    // as much of it as is in view, when they're scrolled
                    let front = if hidden == Some(self.active) { brand_rect } else { slots.get(self.active).map(|r| r.intersect(seen)).filter(|r| r.width() > 16.0) };
                    if let Some(r) = front {
                        tab_outline(ui, r, ctx.content_rect().x_range());
                    } else {
                        let y = ui.max_rect().top() + tab_y + tab_h() - 0.5;
                        ui.ctx().layer_painter(ui.layer_id()).hline(ctx.content_rect().x_range(), y, Stroke::new(1.0_f32, LINE()));
                    }
                }
                if let Some((r, up)) = self.front_tab.filter(|_| own() && hidden != Some(self.active)) {
                    // as much of it as is in view, when they're scrolled
                    self.front_tab = Some((r.intersect(seen), up)).filter(|r| r.0.width() > 16.0);
                }
                self.tab_dragging(ui, &slots, seen);
                ui.add_space(by_look(2.0, 5.0));
                if !self.settings.no_tabs {
                    ui.vertical(|ui| {
                        // its hover the same height as an inactive tab's, clear of the line under the strip
                        ui.add_space(tab_y + tab_inset());
                        let tip = [(tr("New tab"), "newtab"), (tr("With Shift: the same folder again"), "sametab"), (tr("Reopen the last closed tab"), "reopentab")].map(|(name, id)| self.keys.tip(name, id)).join("\n");
                        let r = icon_button_sized(ui, I_ADD, vec2(32.0, tab_h() - 2.0 * tab_inset()), &tip, true);
                        intro::spot(ui.ctx(), "newtab", r.rect);
                        if r.clicked() {
                            self.acts.push(Act::NewTab { same: ui.input(|i| i.modifiers.shift) });
                        }
                    });
                }
                // empty title-bar space: drag to move the window, double-click to maximise
                // nothing between it and the buttons, or they'd be pushed over the window's edge
                ui.spacing_mut().item_spacing.x = 0.0;
                let free = (ui.available_width() - right_w).max(0.0);
                let (free_r, rest) = ui.allocate_exact_size(vec2(free, if custom { title_h() } else { tab_h() }), Sense::click_and_drag());
                if !strip {
                    self.place_name(ui, t, free_r);
                }
                if custom {
                    self.title_drag(ui, &rest);
                    window_menu |= rest.secondary_clicked();
                } else if rest.double_clicked() {
                    self.acts.push(Act::NewTab { same: false });
                }
                let pages: Vec<&'static str> = self.settings.title_glyphs().collect();
                for (n, &g) in pages.iter().enumerate() {
                    let (tip, act) = if g == I_SETTINGS { (self.keys.tip(tr("Settings"), "settings"), Act::OpenSettings(None)) } else { (self.keys.tip(tr("Downloads"), "downloads"), Act::Downloads) };
                    // beside the window's buttons it's one of them: as large, and its icon on their line
                    let from = ui.cursor().min;
                    let clicked = if custom {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        title_button(ui, TitleSign::Glyph(g), &tip, buttons.1.is_empty() && n + 1 == pages.len(), 1.0).clicked()
                    } else {
                        // on the tabs' line, as high as what lights up on them
                        ui.vertical(|ui| {
                            ui.add_space(tab_y + tab_inset());
                            icon_button_sized(ui, g, vec2(PAGE_BUTTON, tab_h() - 2.0 * tab_inset()), &tip, true).clicked()
                        })
                        .inner
                    };
                    intro::spot(ui.ctx(), if g == I_SETTINGS { "settings" } else { "downloads" }, Rect::from_min_size(from, vec2(32.0, tab_h())));
                    if clicked {
                        self.acts.push(act);
                    }
                }
                if custom {
                    self.window_buttons(ui, &buttons.1, true, 1.0);
                }
            });
            if window_menu {
                shell::window_menu();
            }
        });
    }

    /// The title bar of `window` with nothing but the window's buttons in it, in `k` times the points.
    pub(super) fn bare_title(&mut self, ui: &mut Ui, window: Rect, k: f32) {
        self.resize_grips(ui.ctx(), window, k);
        if !self.settings.title_custom {
            return;
        }
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        let bar = window.with_max_y(window.top() + title_h() * k);
        let bg = ui.interact(bar, ui.scope_id().with("bare-title"), Sense::click_and_drag());
        self.title_drag(ui, &bg);
        for (which, right) in [(&buttons.0, false), (&buttons.1, true)] {
            let w = WINDOW_BUTTON * which.len() as f32 + if right { WINDOW_BUTTON_EDGE } else { 0.0 };
            let x = if right { bar.right() - w * k } else { bar.left() };
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, bar.top()), vec2(w * k, bar.height()))).layout(egui::Layout::left_to_right(egui::Align::Min)));
            self.window_buttons(&mut ui, which, right, k);
        }
    }

    /// Buttons of the window, at one end of the title bar.
    fn window_buttons(&mut self, ui: &mut Ui, which: &[crate::theme::WindowButton], right: bool, k: f32) {
        use crate::theme::WindowButton as B;
        ui.spacing_mut().item_spacing.x = 0.0;
        self.maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        let mut n = 0;
        for b in which {
            let (sign, tip, command) = match b {
                B::Minimize => (TitleSign::Minimize, tr("Minimize"), egui::ViewportCommand::Minimized(true)),
                B::Maximize if self.maximized => (TitleSign::Restore, tr("Restore"), egui::ViewportCommand::Maximized(false)),
                B::Maximize => (TitleSign::Maximize, tr("Maximize"), egui::ViewportCommand::Maximized(true)),
                B::Close => (TitleSign::Close, tr("Close"), egui::ViewportCommand::Close),
            };
            n += 1;
            let resp = title_button(ui, sign, tip, right && n == which.len(), k);
            if resp.clicked() {
                ui.ctx().send_viewport_cmd(command);
            }
        }
    }

    pub(super) fn place_icon(&mut self, ui: &mut Ui, r: Rect, loc: &Loc) {
        match loc {
            Loc::ThisPc => {
                self.draw_this_pc(ui, r);
            }
            Loc::Settings => {
                command(ui.painter(), r.center(), I_SETTINGS, 14.0, DIM(), true);
            }
            Loc::Downloads => {
                command(ui.painter(), r.center(), I_DOWNLOAD, 14.0, DIM(), true);
            }
            Loc::Duplicates => {
                command(ui.painter(), r.center(), I_SAME, 14.0, DIM(), true);
            }
            Loc::Dir(path) => {
                self.draw_icon(ui, r, path, "", true, 0);
            }
        }
    }

    /// The place this window shows, in its title bar where the tabs would be.
    fn place_name(&mut self, ui: &mut Ui, t: &Tab, r: Rect) {
        self.place_icon(ui, Rect::from_center_size(r.left_center() + vec2(14.0, 0.0), vec2(16.0, 16.0)), &t.loc);
        let title = if t.searching() { trf!("Search: {query}", query = t.query) } else { loc_title(&t.loc) };
        let gal = truncated(ui, &title, FontId::proportional(13.0), TEXT(), (r.width() - 36.0).max(0.0));
        ui.painter().galley(pos2(r.left() + 28.0, r.center().y - gal.size().y / 2.0), gal, TEXT());
    }

    /// At the right of a drive that can be taken out. Fainter while that's under way.
    pub(super) fn eject_button(&mut self, ui: &mut Ui, r: Rect, letter: char) {
        let busy = self.ejecting.contains(&letter);
        let resp = ui.interact(r, ui.scope_id().with(("eject", letter)), if busy { Sense::hover() } else { Sense::click() });
        if resp.hovered() && !busy {
            ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), if resp.is_pointer_button_down_on() { SEL() } else { HOVER() });
        }
        let col = if busy { OFF() } else if resp.hovered() { TEXT() } else { DIM() };
        // a triangle over a bar, drawn here as not every version of Windows's icon font has it
        let c = r.center();
        let stroke = Stroke::new(1.2_f32, col);
        ui.painter().add(egui::Shape::closed_line(vec![c + vec2(0.0, -4.5), c + vec2(5.0, 1.0), c + vec2(-5.0, 1.0)], stroke));
        ui.painter().line_segment([c + vec2(-5.0, 4.5), c + vec2(5.0, 4.5)], stroke);
        focus_ring(ui, r, R_ROW(), &resp);
        if resp.clicked() {
            self.acts.push(Act::Eject(letter));
        }
        resp.on_hover_text(tr("Eject"));
    }

    /// "Open in new tab" in a right-click menu, or in a new window for those who want no tabs. True when it's clicked.
    pub(super) fn open_apart_item(&self, ui: &mut Ui) -> bool {
        if self.settings.no_tabs {
            menu_item(ui, I_PANE, tr("Open in new window"), "")
        } else {
            menu_item(ui, I_ADD, tr("Open in new tab"), "")
        }
    }

    fn title_drag(&mut self, ui: &Ui, resp: &Response) {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
    }

    /// Without the Windows frame we provide our own resize edges.
    pub(super) fn resize_grips(&mut self, ctx: &egui::Context, r: Rect, k: f32) {
        if !self.settings.title_custom || self.maximized {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let m = 5.0 * k;
        let (l, rt, tp, bt) = (pos.x <= r.left() + m, pos.x >= r.right() - m, pos.y <= r.top() + m, pos.y >= r.bottom() - m);
        use egui::viewport::ResizeDirection as D;
        let dir = match (l, rt, tp, bt) {
            (true, _, true, _) => D::NorthWest,
            (_, true, true, _) => D::NorthEast,
            (true, _, _, true) => D::SouthWest,
            (_, true, _, true) => D::SouthEast,
            (true, ..) => D::West,
            (_, true, ..) => D::East,
            (_, _, true, _) => D::North,
            (.., true) => D::South,
            _ => return,
        };
        ctx.set_cursor_icon(match dir {
            D::West | D::East => egui::CursorIcon::ResizeHorizontal,
            D::North | D::South => egui::CursorIcon::ResizeVertical,
            D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
            _ => egui::CursorIcon::ResizeNeSw,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    pub(super) fn toolbar(&mut self, root: &mut Ui, t: &mut Tab) {
        if own() {
            return self.front_bar(root, t);
        }
        let frame = egui::Frame::new().fill(TOP()).inner_margin(egui::Margin::symmetric(8, 7));
        egui::Panel::top("toolbar").exact_size(46.0).frame(frame).show_separator_line(false).show(root, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, I_BACK, &self.keys.tip(tr("Back"), "back"), !t.back.is_empty()).clicked() {
                    self.acts.push(Act::Back);
                }
                if icon_button(ui, I_FWD, &self.keys.tip(tr("Forward"), "forward"), !t.fwd.is_empty()).clicked() {
                    self.acts.push(Act::Forward);
                }
                if icon_button(ui, I_UP, &self.keys.tip(tr("Up one folder"), "up"), t.dir().is_some()).clicked() {
                    self.acts.push(Act::Up);
                }
                if icon_button(ui, I_REFRESH, &self.keys.tip(tr("Refresh"), "refresh"), true).clicked() {
                    self.acts.push(Act::Refresh);
                }
                ui.add_space(6.0);
                let search_w = (ui.available_width() * 0.32).clamp(246.0, 420.0);
                let addr_w = ui.available_width() - search_w - if self.settings.activity { 48.0 } else { 8.0 };
                self.address_bar(ui, t, addr_w);
                ui.add_space(8.0);
                self.search_box(ui, t, search_w);
                if self.settings.activity {
                    ui.add_space(6.0);
                    self.activity_button(ui);
                }
            });
        });
    }

    /// Back, forward, up and refresh, as one group.
    fn ways(&mut self, ui: &mut Ui, t: &Tab) {
        let can_up = t.dir().is_some();
        for (n, (glyph, name, id, can, act)) in [(I_BACK, tr("Back"), "back", !t.back.is_empty(), Act::Back), (I_FWD, tr("Forward"), "forward", !t.fwd.is_empty(), Act::Forward), (I_UP, tr("Up one folder"), "up", can_up, Act::Up), (I_REFRESH, tr("Refresh"), "refresh", true, Act::Refresh)].into_iter().enumerate() {
            let part = Part { bar: "ways", n, first: n == 0, last: n == 3, toggles: None };
            if part_button(ui, part, 32.0, &self.keys.tip(name, id), can, false, |p, c, col| command(p, c, glyph, 15.0, col, can)).clicked() {
                self.acts.push(act);
            }
        }
    }

    /// The first row of the front sheet: the ways to go, the address, the search, and what's going on.
    fn front_bar(&mut self, root: &mut Ui, t: &mut Tab) {
        let frame = egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 8 });
        egui::Panel::top("toolbar").exact_size(48.0).frame(frame).show_separator_line(false).show(root, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal_centered(|ui| {
                self.ways(ui, t);
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(6.0);
                // at the right end, the place of the activity button
                let activity = if self.settings.activity { 40.0 } else { 0.0 };
                let room = ui.available_width() - activity - 8.0;
                let search_w = (room * 0.284).clamp(214.0, 420.0).round();
                self.address_bar(ui, t, room - search_w);
                ui.add_space(8.0);
                self.search_box(ui, t, search_w);
                if self.settings.activity {
                    ui.add_space(8.0);
                    self.activity_button(ui);
                }
            });
        });
    }

    fn address_bar(&mut self, ui: &mut Ui, t: &mut Tab, width: f32) {
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let one = text_field_with(ui, rect, self.editing_address.is_some() && self.recents.address.open);
        if self.editing_address.is_some() {
            self.edit_address(ui, t, rect, one);
            return;
        }
        let arrow = self.address_arrow(ui, rect);
        let rect = arrow.as_ref().map_or(rect, |a| rect.with_max_x(a.rect.left()));
        // breadcrumbs
        let mut crumbs: Vec<(String, Loc)> = if t.loc.is_page() { vec![(loc_title(&t.loc), t.loc.clone())] } else { vec![(tr("This PC").into(), Loc::ThisPc)] };
        if let Some(p) = t.dir().filter(|p| fsx::is_shell(p)).map(Path::to_path_buf) {
            // a phone or camera: its name, then its folders, as Explorer shows them
            let device = crate::shellpath::title(&crate::shellpath::root_of(&p).unwrap_or_default(), tr("Portable device"));
            crumbs.extend(crate::shellpath::crumbs(&p, &device).into_iter().map(|(l, d)| (l, Loc::Dir(d))));
        } else if let Some(p) = t.dir().filter(|p| fsx::is_remote(p)) {
            crumbs.extend(crate::remote::crumbs(p).into_iter().map(|(l, d)| (l, Loc::Dir(d))));
        } else if let Loc::Dir(p) = &t.loc {
            let mut acc = PathBuf::new();
            for c in p.components() {
                acc.push(c.as_os_str());
                let label = match c {
                    std::path::Component::RootDir => continue,
                    std::path::Component::Prefix(pre) => {
                        let s = pre.as_os_str().to_string_lossy().to_string();
                        acc.push("\\");
                        self.drives.iter().find(|d| s.eq_ignore_ascii_case(&format!("{}:", d.letter))).map(|d| d.title()).unwrap_or(s)
                    }
                    other => other.as_os_str().to_string_lossy().to_string(),
                };
                crumbs.push((label, Loc::Dir(acc.clone())));
            }
        }
        let inner = rect.shrink2(vec2(by_look(6.0, 8.0), 2.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = 0.0;
        child.spacing_mut().button_padding.x = 8.0;
        child.set_clip_rect(rect);
        // when the path is too long, show its tail
        let widths: Vec<f32> = crumbs.iter().map(|(l, _)| child.fonts_mut(|f| f.layout_no_wrap(l.clone(), FontId::proportional(13.5), TEXT()).size().x) + 30.0).collect();
        let mut first = 0;
        while first + 1 < crumbs.len() && widths[first..].iter().sum::<f32>() > rect.width() - 40.0 {
            first += 1;
        }
        if first > 0 {
            child.label(egui::RichText::new("…  ").color(DIM()));
        }
        for (i, (label, loc)) in crumbs.iter().enumerate().skip(first) {
            if i > first {
                child.label(egui::RichText::new(ic(I_CHEV_R)).font(icon_font(9.0)).color(FAINT()));
            }
            let b = child.add(egui::Button::new(egui::RichText::new(label).size(13.5)).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 26.0)));
            if b.clicked() {
                self.acts.push(Act::Navigate(loc.clone()));
            }
            if b.middle_clicked() {
                self.acts.push(Act::NavigateNewTab(loc.clone()));
            }
            // each part of the path takes dropped files into that folder
            if let Loc::Dir(d) = loc {
                if let Some(ok) = self.drop_zone(ui, &b, d) {
                    list::drop_mark(child.painter(), b.rect, R_ROW(), ok);
                }
            }
        }
        if resp.clicked() || arrow.is_some_and(|a| a.clicked()) {
            self.start_address_edit(t);
        }
    }

    pub(super) fn go_to_typed(&mut self, text: &str) {
        let lower = text.to_lowercase();
        if let Some(a) = self.repository_at(text) {
            self.acts.push(Act::Git(git_ui::Do::Clone(None, Some(a.url))));
            return;
        }
        // a server Daleris speaks to itself. When it can't say yet what this is, going there says why
        if let Some(p) = crate::remote::find(text).filter(|_| self.picker.is_none()) {
            self.visit_server(p);
            return;
        }
        // smb://, nfs://, afp://: the desktop connects to these (Linux/macOS)
        if !cfg!(windows) && ["smb://", "nfs://", "afp://"].iter().any(|s| lower.starts_with(s)) {
            self.remember_place(text);
            self.acts.push(Act::ConnectServer(text.to_string(), String::new(), String::new()));
            return;
        }
        if lower == "settings" || lower == tr("Settings").to_lowercase() { // i18n-ignore: what's typed in the address bar
            self.acts.push(Act::Navigate(Loc::Settings));
            return;
        }
        if lower == "this pc" || lower == tr("This PC").to_lowercase() || lower.is_empty() { // i18n-ignore: what's typed in the address bar
            self.acts.push(Act::Navigate(Loc::ThisPc));
            return;
        }
        // a phone or camera, by its names as the address bar shows them
        if let Some(p) = crate::shellpath::parse_address(text, &["This PC", tr("This PC")], &fsx::devices()) { // i18n-ignore: what's typed in the address bar
            self.acts.push(Act::Navigate(Loc::Dir(p)));
            return;
        }
        let p = if text.len() == 2 && text.ends_with(':') { PathBuf::from(format!("{text}\\")) } else { PathBuf::from(text) };
        // on into an archive, or something in one
        if let Some((_, inside)) = crate::archive::of(&p).filter(|(_, i)| !i.is_empty() || self.settings.open_archives) {
            self.acts.push(if inside.is_empty() || fsx::stat(&p).is_none_or(|e| e.is_dir) { Act::Navigate(Loc::Dir(p)) } else { Act::Open(p) });
            return;
        }
        // no answer yet may be a server that's down: going there says what's wrong, without stopping here to find out
        let kind = if fsx::is_server_root(&p).is_some() { target::PathKind::Dir } else { target::kind_within(&p, Duration::from_millis(200)) };
        if kind != target::PathKind::Missing {
            self.remember_place(&p.to_string_lossy());
        }
        match kind {
            target::PathKind::Dir | target::PathKind::Unknown => self.acts.push(Act::Navigate(Loc::Dir(p))),
            target::PathKind::File => self.acts.push(Act::Open(p)),
            target::PathKind::Missing => self.toast(trf!("Can't find '{text}'", text = text), true),
        }
    }

    fn search_box(&mut self, ui: &mut Ui, t: &mut Tab, width: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
        intro::spot(ui.ctx(), "search", rect);
        let help_id = egui::Id::unique("search-help");
        let one = text_field_with(ui, rect, self.recents.search.open || self.naming.is_some() || egui::Popup::is_id_open(ui.ctx(), help_id));
        let cy = rect.center().y;
        sign(ui.painter(), pos2(rect.left() + 16.0, cy), I_SEARCH, 13.0, DIM());

        // right side, from the edge inwards: help (?), regex (.*), inside files, subfolders, clear (×); each but the last
        // can be switched off in Settings, and the rest move up
        let mut edge = rect.right() - by_look(3.0, 5.0);
        let mut slot = |show: bool, gap: f32| {
            show.then(|| {
                let r = Rect::from_center_size(pos2(edge - gap, cy), vec2(24.0, 24.0));
                edge = r.left();
                r
            })
        };
        // none of them has a say in what's found in Settings or among the downloads
        let files = !t.loc.is_page();
        let help_r = slot(files && !self.settings.search_hide_help, 12.0);
        let regex_r = slot(files && !self.settings.search_hide_regex, if help_r.is_some() { 13.0 } else { 12.0 });
        let inside_r = slot(files && !self.settings.search_hide_inside, if help_r.is_some() || regex_r.is_some() { 14.0 } else { 12.0 });
        let chip_r = slot(files && !self.settings.search_hide_sub, if help_r.is_some() || regex_r.is_some() || inside_r.is_some() { 14.0 } else { 12.0 });
        let clear_r = Rect::from_center_size(pos2(edge - 14.0, cy), vec2(20.0, 20.0));
        let in_dir = matches!(t.loc, Loc::Dir(_));
        let on = self.switches(t);
        let nested = on.subfolders;
        // beside clear, and like it only there with a text
        let save_r = self.can_save_search(t).then(|| clear_r.translate(vec2(-22.0, 0.0)));
        let text_right = if t.query.is_empty() { edge - 6.0 } else { save_r.unwrap_or(clear_r).left() - 2.0 };

        // the text field fills the bar's height and centres its text, so it lines up with the icon
        let edit_r = Rect::from_min_max(pos2(rect.left() + 30.0, rect.top() + 2.0), pos2(text_right, rect.bottom() - 2.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_r));
        child.spacing_mut().interact_size.y = 0.0;
        let place = match (&t.loc, t.scope) {
            (_, Scope::AllDrives) | (Loc::ThisPc, _) => tr("Search all drives").to_string(),
            (Loc::Dir(_), Scope::ThisFolder) => trf!("Filter {place}", place = loc_title(&t.loc)),
            _ => trf!("Search {place}", place = loc_title(&t.loc)),
        };
        let te = egui::TextEdit::singleline(&mut t.query)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .min_size(edit_r.size())
            .desired_width(edit_r.width())
            .font(FontId::proportional(13.5))
            .hint_text(egui::RichText::new(place).color(FAINT()))
            .id_salt("search");
        let keys = self.search_keys(ui);
        let r = self.hold_search(ui, || child.add(te.event_filter(self.recents.search.filter(false))));
        let before = t.query.clone();
        text_menu(ui, &r, &mut t.query);
        if t.query != before {
            self.query_changed(t);
        }
        if self.focus_search {
            r.request_focus();
            self.focus_search = false;
        }
        if r.has_focus() {
            if !one {
                ui.painter().rect_stroke(rect, CornerRadius::same(R_FIELD()), Stroke::new(by_look(1.0_f32, 2.0), ACCENT()), StrokeKind::Inside);
            }
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                t.query.clear();
                self.query_changed(t);
            }
            if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                r.surrender_focus();
            }
        }
        if r.changed() {
            self.query_changed(t);
        }
        self.offer_searches(ui, t, &r, rect, &keys);
        match save_r {
            Some(save_r) => self.save_search_ui(ui, t, rect, save_r),
            None => self.naming = None,
        }
        if !t.query.is_empty() {
            let x = ui.interact(clear_r, ui.scope_id().with("clear-search"), Sense::click());
            if x.hovered() {
                ui.painter().rect_filled(clear_r, CornerRadius::same(R_ROW()), HOVER());
            }
            live::on(&x, || letter(ui.painter(), clear_r.center(), I_CLOSE, 10.0, DIM()));
            if x.clicked() {
                t.query.clear();
                self.query_changed(t);
            }
        }

        // square switch: search subfolders too (on = this folder and every folder below it)
        let tip = if !in_dir {
            tr("Searching every drive")
        } else if nested {
            tr("Subfolders: on. Searches this folder and every folder below it. Click to search only this folder.")
        } else {
            tr("Subfolders: off. Only filters what's in this folder. Click to also search every folder below it.")
        };
        let sub_fixed = policy::is_fixed("nested_search");
        let tip = if sub_fixed { format!("{tip}\n\n{}", tr(settings_page::MANAGED)) } else { tip.to_string() };
        // one setting for every tab, like the regex switch next to it; only "all drives" is a tab's own
        let all_drives = t.scope == Scope::AllDrives;
        let switches = own().then(|| Toggles::new(ui, "search", 0));
        let among = |n: usize| switches.as_ref().map(|s| (s, n));
        let sub_clicked = chip_r.is_some_and(|chip_r| square_toggle(ui, chip_r, "nested-search", among(0), nested || all_drives, !sub_fixed && !all_drives, &tip, |p, r, col| {
            miniatures::subfolders_sign(p, r.center(), col);
        }));
        // square switch: the text of files too
        let on_server = self.searches_server(t);
        let in_tip = if on_server {
            tr("Inside files: off here. On a server only names are searched, as every file would have to be fetched.")
        } else if on.inside {
            tr("Inside files: on. Finds words in names and in the text of files. Files that are only in the cloud aren't opened. Click to search names only.")
        } else {
            tr("Inside files: off. Click to find words in the text of files too. You can also write content:word in a normal search.")
        };
        let in_fixed = policy::is_fixed("search_inside");
        let in_tip = if in_fixed { format!("{in_tip}\n\n{}", tr(settings_page::MANAGED)) } else { in_tip.to_string() };
        if inside_r.is_some_and(|r| square_toggle(ui, r, "search-inside", among(1), on.inside, !in_fixed && !on_server, &in_tip, |p, r, col| miniatures::inside_sign(p, r.center(), col))) {
            match &mut t.saved {
                Some(o) => o.switches.inside = !on.inside,
                None => {
                    self.settings.search_inside = !on.inside;
                    self.save_settings();
                }
            }
            self.query_changed(t);
        }
        // square switch: regular expressions
        let rx_tip = match &t.query_error {
            Some(e) if on.regex => trf!("Regular expression: on\n\nInvalid: {e}", e = e),
            Some(e) => trf!("Regular expression: off\n\nInvalid: {e}", e = e),
            None if on.regex => tr("Regular expression: on. The whole search is a regex (case-insensitive), e.g. ^img_\\d+\\.jpg$").into(),
            None => tr("Regular expression: off. Click to treat the search as a regex. You can also write re:pattern or /pattern/ in a normal search.").into(),
        };
        let rx_fixed = policy::is_fixed("regex_search");
        let rx_tip = if rx_fixed { format!("{rx_tip}\n\n{}", tr(settings_page::MANAGED)) } else { rx_tip };
        if regex_r.is_some_and(|regex_r| square_toggle(ui, regex_r, "regex-search", among(2), on.regex, !rx_fixed, &rx_tip, |p, r, col| {
            p.text(r.center() + vec2(0.0, -1.0), Align2::CENTER_CENTER, ".*", FontId::monospace(15.0), col);
        })) {
            match &mut t.saved {
                Some(o) => o.switches.regex = !on.regex,
                None => {
                    self.settings.regex_search = !on.regex;
                    self.save_settings();
                }
            }
            self.query_changed(t);
        }
        if let Some(s) = switches {
            s.end(ui);
        }
        if let Some(e) = t.query_error.clone().filter(|_| !t.query.trim().is_empty()) {
            ui.painter().rect_stroke(rect, CornerRadius::same(R_FIELD()), Stroke::new(by_look(1.0_f32, 2.0), WARN()), StrokeKind::Inside);
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("search-err")));
            tip_box(&painter, trf!("Invalid regex: {e}", e = e), FontId::proportional(12.0), Color32::WHITE, rect.left_bottom() + vec2(0.0, 4.0), WARN());
        }
        if sub_clicked {
            match &mut t.saved {
                Some(o) => o.switches.subfolders = !nested,
                None => {
                    self.settings.nested_search = !nested;
                    self.save_settings();
                }
            }
            self.follow_subfolder_setting(t);
        }

        // help: query syntax, all drives, rescan
        let Some(help_r) = help_r else { return };
        let before = t.scope;
        let own_scope = if self.switches(t).subfolders { Scope::Subfolders } else { Scope::ThisFolder };
        let mut rescan = false;
        let open = egui::Popup::is_id_open(ui.ctx(), help_id);
        let help = ui.interact(help_r, help_id.with("button"), Sense::click());
        help.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Help")));
        // as large as the switches beside it, and as round as the end of the box it's in
        let round = by_look(R_BUTTON(), 12);
        if open || help.hovered() {
            ui.painter().rect_filled(help_r, CornerRadius::same(round), if open { DOWN() } else { HOVER() });
        }
        ui.painter().text(help_r.center(), Align2::CENTER_CENTER, "?", FontId::proportional(12.5), if open { TEXT() } else { DIM() });
        focus_ring(ui, help_r, round, &help);
        let popup = egui::Popup::menu(&help).id(help_id).align(egui::RectAlign::BOTTOM_END);
        let list = |ui: &mut Ui| {
                ui.set_min_width(320.0);
                if in_dir {
                    let mut all = t.scope == Scope::AllDrives;
                    if choice(ui, all, true, by_look(Some(I_SEARCH), None), tr("Search all drives instead of this folder"), "", true) {
                        all = !all;
                        t.scope = if all { Scope::AllDrives } else { own_scope };
                    }
                    ui.separator();
                }
                ui.add_space(4.0);
                let lines = [
                    ("report 2024", tx("name contains both words")),
                    ("*.rs   img_??.png", tx("wildcards")),
                    ("\"exact name.txt\"", tx("exact name")), // i18n-ignore: an example query, typed as it is
                    ("-draft", tx("exclude a word")),
                    ("content:\"two words\"", tx("written inside the file")), // i18n-ignore: an example query, typed as it is
                    ("ext:pdf,docx", tx("by extension")),
                    ("kind:image", "video audio doc code archive app folder"), // i18n-ignore: the words kind: takes, typed as they are
                    ("size:>100mb", tx("also <1k or 1mb..1gb")),
                    ("modified:today", "yesterday week month year 2025 >2026-01-01"), // i18n-ignore: the words modified: takes, typed as they are
                    (r"re:^img_\d+   /^img_\d+/", tx("regular expression (or switch on .* for the whole search)")),
                ];
                // as wide as they are from the first frame on, which a grid only learns in it
                let wide = |ui: &Ui, s: &str, font: FontId| ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font, TEXT()).size().x);
                let [a, b] = lines.iter().fold([0.0_f32; 2], |[a, b], (q, d)| [a.max(wide(ui, q, FontId::monospace(12.5))), b.max(wide(ui, tr(d), FontId::proportional(12.5)))]);
                ui.set_min_width((a + b + 36.0).ceil());
                egui::Grid::new("search-syntax").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| for (q, d) in lines {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(q).monospace().size(12.5).color(TEXT()));
                    });
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(tr(d)).size(12.5).color(DIM()));
                        ui.add_space(10.0);
                    });
                    ui.end_row();
                });
                ui.add_space(4.0);
                if t.search.is_some() {
                    ui.separator();
                    rescan = menu_item(ui, I_REFRESH, tr("Rescan the index"), "");
                }
        };
        if own() {
            glass::show_hung(popup.anchor(rect).align_alternatives(&[]), ui.ctx(), rect, list);
        } else {
            glass::show(popup, ui.ctx(), list);
        }
        help.on_hover_text(tr("Search syntax and options"));
        if rescan {
            if let Some(s) = &t.search {
                let roots = s.index.roots.clone();
                self.forget_indexes(|i| search::roots_equal(&i.roots, &roots));
            }
            self.query_changed(t);
        } else if before != t.scope {
            self.query_changed(t);
        }
    }

    /// Puts a tab's search in line with "Search subfolders too", or with its saved search, unless the tab searches every
    /// drive.
    pub(super) fn follow_subfolder_setting(&mut self, t: &mut Tab) {
        self.follow_search(t);
        let wanted = if self.switches(t).subfolders { Scope::Subfolders } else { Scope::ThisFolder };
        if t.scope != Scope::AllDrives && t.scope != wanted {
            t.scope = wanted;
            self.query_changed(t);
        }
    }

    /// Whether what's typed in the search box is looked for on a server Daleris speaks to itself.
    pub(super) fn searches_server(&self, t: &Tab) -> bool {
        t.scope != Scope::AllDrives && t.dir().is_some_and(fsx::is_remote)
    }

    pub(super) fn query_changed(&mut self, t: &mut Tab) {
        let q = t.query.trim().to_string();
        let on = self.switches(t);
        let query = if on.regex { Query::regex_whole(&q, on.inside) } else { Query::parse(&q, on.inside) };
        t.query_error = query.error.clone().filter(|_| !t.loc.is_page());
        t.sel.clear();
        t.sel_info = (0, 0);
        t.cursor = None;
        t.anchor = None;
        t.scroll_to = Some(0);
        if t.loc.is_page() {
            t.search = None;
            return;
        }
        // Listing every folder below on a server loads it, and looks like ransomware to antivirus there, so on
        // network drives only this folder is searched unless that's switched on, or asked for this once.
        t.net_shallow = match (&t.loc, t.scope) {
            (Loc::Dir(p), Scope::Subfolders) => fsx::is_network_path(p) && !self.settings.nested_search_network && t.net_deep_for.as_ref().is_none_or(|d| !p.starts_with(d)),
            _ => false,
        };
        // a phone or camera is never crawled: its own list is what's searched
        let on_device = matches!(&t.loc, Loc::Dir(p) if fsx::is_shell(p));
        // nobody looks inside files there, so there's nothing to crawl for either
        if query.reads() && self.searches_server(t) {
            t.search = None;
            t.dirty = true;
            return;
        }
        // one folder's names are in its list already, but its files are read by the search
        let shallow = (t.scope == Scope::ThisFolder && t.loc != Loc::ThisPc) || t.net_shallow;
        if q.is_empty() || (shallow && !query.reads()) || on_device {
            t.search = None;
            t.dirty = true;
            return;
        }
        let roots: Vec<PathBuf> = match (&t.loc, t.scope) {
            (Loc::Dir(p), Scope::Subfolders | Scope::ThisFolder) => vec![p.clone()],
            // Linux/macOS: one tree from / (removable media live inside it)
            _ if !cfg!(windows) => vec![PathBuf::from("/")],
            _ => self.drives.iter().filter(|d| matches!(d.kind, DriveKind::Fixed | DriveKind::Removable)).map(|d| d.root.clone()).collect(),
        };
        // crawling a folder that can't be opened would only keep threads waiting for it
        if t.error.is_some() {
            t.search = None;
            return;
        }
        let index = self.index_for(roots, shallow, t.search.as_ref().map(|s| s.index.clone()));
        let panel = t.filter.is_active().then(|| t.filter.compile_now());
        let mut s = Search::new(index, &q, query, self.settings.show_hidden, self.settings.hides_dotfiles(), panel);
        s.pump();
        t.search = Some(s);
    }

    /// How hard searching may read `root`: gently on servers, USB sticks and hard disks.
    pub(super) fn lanes_for(&self, root: &Path) -> search::Lanes {
        if fsx::is_network_path(root) {
            return search::Lanes::NETWORK;
        }
        match self.drives.iter().find(|d| fsx::is_under(root, &d.root)).map(|d| d.kind) {
            Some(DriveKind::Network) => search::Lanes::NETWORK,
            Some(DriveKind::Removable | DriveKind::Optical) => search::Lanes::ONE,
            _ => search::Lanes::local(fsx::seek_penalty(root)),
        }
    }

    /// `before`: the index of the search that goes on with another letter or switch, none for one in an empty box.
    fn index_for(&mut self, roots: Vec<PathBuf>, shallow: bool, before: Option<Arc<Index>>) -> Arc<Index> {
        let mut skip = self.settings.search_skip(&policy::current());
        skip.shallow = shallow;
        let skip = skip.from(&roots);
        // an index built before what search never finds changed would still find it
        let fresh = |i: &Arc<Index>| search::roots_equal(&i.roots, &roots) && i.skip.key == skip.key && i.serves(before.as_ref().is_some_and(|b| Arc::ptr_eq(b, i)));
        if let Some(i) = self.indexes.iter().find(|i| fresh(i)) {
            return i.clone();
        }
        self.forget_indexes(|i| i.skip.shallow == shallow && search::roots_equal(&i.roots, &roots));
        let lanes: Vec<_> = roots.iter().map(|r| self.lanes_for(r)).collect();
        log::info!("crawling {:?} with {lanes:?}", roots.iter().map(crate::logging::private).collect::<Vec<_>>());
        let i = Index::build(roots, lanes, skip, self.ctx.clone());
        self.indexes.push(i.clone());
        while self.indexes.len() > 6 {
            let old = self.indexes[0].clone();
            self.forget_indexes(|i| Arc::ptr_eq(i, &old));
        }
        i
    }

    /// Lets go of indexes. One still being read stops, unless the search of another tab waits for it.
    pub(super) fn forget_indexes(&mut self, which: impl Fn(&Arc<Index>) -> bool) {
        let tabs = &self.tabs;
        self.indexes.retain(|i| {
            let go = which(i);
            if go && !waits_for(tabs, i) {
                i.cancel.store(true, Ordering::Relaxed);
            }
            !go
        });
    }

    /// A tab was closed: what its search was still reading is of no use, unless another tab waits for it too.
    pub(super) fn search_closed(&mut self, gone: &Tab) {
        if let Some(i) = gone.search.as_ref().map(|s| &s.index).filter(|i| !i.is_done() && !waits_for(&self.tabs, i)) {
            i.cancel.store(true, Ordering::Relaxed);
            self.indexes.retain(|x| !Arc::ptr_eq(x, i));
        }
    }

    /// Something was deleted, moved, made or put back at `touched`, or renamed. Open searches leave out what's gone and
    /// have the new names, and the next one that starts in an empty box reads everything anew. Not while a tab that
    /// may be searching is out of the list.
    pub(super) fn search_follows(&mut self, touched: Vec<PathBuf>, renamed: Vec<(PathBuf, PathBuf)>) {
        let mut all = self.indexes.clone();
        for s in self.tabs.iter().filter_map(|t| t.search.as_ref()) {
            if !all.iter().any(|i| Arc::ptr_eq(i, &s.index)) {
                all.push(s.index.clone());
            }
        }
        for i in &all {
            if touched.iter().chain(renamed.iter().map(|r| &r.0)).any(|p| i.roots.iter().any(|r| fsx::is_under(p, r))) {
                i.stale.store(true, Ordering::Relaxed);
            }
        }
        // one where nothing ever happened has nothing that could have come back either
        all.retain(|i| i.stale.load(Ordering::Relaxed));
        if all.is_empty() {
            return;
        }
        self.aside("search-follows", move || all.iter().flat_map(|i| i.follow(&touched, &renamed)).collect::<Vec<_>>(), |app, went| {
            let now: HashMap<String, &Path> = went.iter().filter_map(|(was, is)| Some((folder_key(was), is.as_deref()?))).collect();
            let gone: HashSet<String> = went.iter().filter(|(_, is)| is.is_none()).map(|(was, _)| folder_key(was)).collect();
            for t in &mut app.tabs {
                let Some(s) = &mut t.search else { continue };
                s.leave_out_gone();
                let last = s.results.len().checked_sub(1);
                (t.cursor, t.anchor) = (t.cursor.min(last), t.anchor.min(last));
                if went.is_empty() || t.sel.is_empty() {
                    continue;
                }
                let sel = std::mem::take(&mut t.sel).into_iter().filter(|k| !path_of_key(k).ancestors().any(|a| gone.contains(&folder_key(a))));
                t.sel = sel.map(|k| shelf::now_at(&path_of_key(&k), &now).map_or(k, |p| key_of(p.as_os_str()).into_owned())).collect();
                t.sel_info = (t.sel.len(), 0);
            }
        });
    }

    pub(super) fn command_bar(&mut self, root: &mut Ui, t: &mut Tab) {
        self.dress_bar();
        let git = self.has_git_button(t);
        let shown = |side: &[String]| self.settings.ribbon_shown(side).into_iter().filter(|id| git || id != "git").collect::<Vec<_>>();
        let (left, right) = (shown(&self.settings.ribbon_left), shown(&self.settings.ribbon_right));
        if left.is_empty() && right.is_empty() {
            return;
        }
        let frame = if own() { egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 8 }) } else { egui::Frame::new().fill(RIBBON()).inner_margin(egui::Margin { left: 8, right: 8, top: 3, bottom: 3 }) };
        egui::Panel::top("commands").exact_size(40.0).frame(frame).show_separator_line(false).show(root, |ui| {
            // right-click the empty part of the bar to customize it
            glass::context_menu(&ui.interact(ui.max_rect(), ui.scope_id().with("ribbon_bg"), Sense::click()), |ui| {
                if menu_item(ui, I_SETTINGS, tr("Customize ribbon bar…"), "") {
                    self.acts.push(Act::OpenSettings(Some(settings_page::Page::Ribbon)));
                }
            });
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // what lights up under the pointer is as far from the bar's edges as from the next button
                ui.spacing_mut().interact_size.y = BAR_BUTTON_H;
                // a group of commands is what's between two dividers
                let divides = |id: Option<&String>| id.is_none_or(|id| is_bar_divider(id));
                let toggles = own().then(|| [Toggles::new(ui, "left", left.len()), Toggles::new(ui, "right", right.len())]);
                let part = |bar: &'static str, side: &[String], n: usize| Part { bar, n, first: n == 0 || divides(side.get(n - 1)), last: divides(side.get(n + 1)), toggles: toggles.as_ref().map(|t| &t[usize::from(bar == "right")]) };
                self.git.room = (right.len() as f32) * 36.0 + 24.0;
                for (n, id) in left.iter().enumerate() {
                    self.ribbon_item(ui, t, id, part("left", &left, n));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    self.git.room = 8.0;
                    for (n, id) in right.iter().enumerate().rev() {
                        // in a narrow window, the ones next to the left side give way to it
                        let one = by_look(34.0, 46.0);
                        if ui.available_width() < one {
                            break;
                        }
                        let mut p = part("right", &right, n);
                        p.first |= own() && ui.available_width() < one + 36.0;
                        self.ribbon_item(ui, t, id, p);
                    }
                });
                for t in toggles.into_iter().flatten() {
                    t.end(ui);
                }
            });
        });
    }

    /// One item of the ribbon bar (see `RIBBON_ITEMS`).
    fn ribbon_item(&mut self, ui: &mut Ui, t: &mut Tab, id: &str, part: Part<'_>) {
        // what's in an archive can be opened and copied out, not changed
        let sealed = archives::in_archive(t);
        let in_dir = t.dir().is_some() && !t.searching() && !sealed;
        let has_sel = !t.sel.is_empty();
        let can_change = has_sel && !sealed;
        let lit = |ui: &mut Ui, glyph: &'static str, tip: &str, enabled: bool, on: bool| {
            if own() {
                return part_button(ui, part, 34.0, tip, enabled, on, |p, c, col| command(p, c, glyph, 15.0, col, enabled));
            }
            let r = icon_button_in(ui, glyph, vec2(32.0, BAR_BUTTON_H), tip, enabled, true);
            if on {
                ui.painter().rect_stroke(r.rect, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
            }
            r
        };
        let command = |ui: &mut Ui, glyph: &'static str, tip: &str, enabled: bool| lit(ui, glyph, tip, enabled, false);
        if let Some(e) = self.bar_commands.iter().find(|e| e.key == id) {
            // it runs in the folder that's open, so it needs one that's on this PC
            let on = !sealed && t.dir().is_some_and(|d| !fsx::is_remote(d) && !fsx::is_shell(d));
            let resp = if own() {
                part_button(ui, part, 34.0, &e.label, on, false, |p, c, col| menu::entry_icon(p, c, e, 15.0, col, on))
            } else {
                let (r, resp) = ui.allocate_exact_size(vec2(32.0, BAR_BUTTON_H), if on { Sense::click() } else { Sense::hover() });
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &e.label));
                if on && resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
                }
                menu::entry_icon(ui.painter(), r.center(), e, 15.0, if on { TEXT() } else { FAINT() }, on);
                resp
            };
            if let (true, menu::MKind::Act(a)) = (resp.on_hover_text(&e.label).clicked(), &e.kind) {
                self.acts.push(a.clone());
            }
            return;
        }
        match id {
            "new" => {
                ui.add_enabled_ui(in_dir, |ui| {
                    // the arrow says it opens a list, as Explorer's does
                    let label = (room_for(I_ADD), egui::RichText::new(format!(" {}", tr("New"))).font(icon_font(13.5)), egui::RichText::new(ic(I_CHEV_D)).font(icon_font(9.0)).color(DIM()));
                    let list = |ui: &mut Ui| {
                        ui.set_max_width(280.0);
                        if menu_item(ui, I_NEWFOLDER, tr("Folder"), &self.keys.text("newfolder")) {
                            self.acts.push(Act::NewFolder);
                        }
                        if menu_item(ui, I_NEWFILE, tr("Text document"), "") {
                            self.acts.push(Act::NewTextFile);
                        }
                        // what the system offers too: Explorer's list on Windows, the Templates folder on Linux
                        let more = self.new_items();
                        if !more.is_empty() {
                            ui.separator();
                        }
                        for (label, make) in more {
                            let icon = match &make {
                                Act::NewFrom(m) if matches!(m.how, crate::newitems::How::Shortcut) => I_LINK,
                                Act::NewFrom(m) if m.name.to_lowercase().ends_with(".zip") => I_ZIP,
                                Act::NewLikeWindows(k) if k == "v:newlink" => I_LINK,
                                Act::NewLikeWindows(k) if k == "v:.zip" => I_ZIP,
                                _ => I_NEWFILE,
                            };
                            if menu_item(ui, icon, &label, "") {
                                self.acts.push(make);
                            }
                        }
                    };
                    let b = if own() { part_menu(ui, part, I_ADD, tr("New"), 0.0, Some(I_CHEV_D), list) } else { bar_menu(ui, label, list) };
                    // asked before it's clicked, so that the list is there with what's new
                    if let Some(d) = t.dir().filter(|_| b.hovered() || b.clicked()) {
                        self.look_for_new_items(d);
                    }
                    if !own() {
                        command_before(ui, &b, I_ADD, in_dir);
                    }
                });
            }
            "cut" => {
                if command(ui, I_CUT, &self.keys.tip(tr("Cut"), "cut"), can_change).clicked() {
                    self.acts.push(Act::Cut);
                }
            }
            "copy" => {
                if command(ui, I_COPY, &self.keys.tip(tr("Copy"), "copy"), has_sel).clicked() {
                    self.acts.push(Act::Copy);
                }
            }
            "paste" => {
                if command(ui, I_PASTE, &self.keys.tip(tr("Paste"), "paste"), in_dir).clicked() {
                    self.acts.push(Act::Paste);
                }
            }
            "rename" => {
                if command(ui, I_RENAME, &self.keys.tip(tr("Rename"), "rename"), can_change).clicked() {
                    self.acts.push(Act::StartRename);
                }
            }
            "delete" => {
                let (mut tip, for_good) = (self.keys.tip(tr("Delete"), "delete"), self.keys.text("deleteperm"));
                if !for_good.is_empty() {
                    tip = trf!("{delete}. {keys} deletes permanently", delete = tip, keys = for_good);
                }
                if command(ui, I_DELETE, &tip, can_change).clicked() {
                    self.acts.push(Act::Delete(ui.input(|i| i.modifiers.shift)));
                }
            }
            // the downloads and duplicates have an order of their own
            "sort" => {
                ui.add_enabled_ui(!t.loc.is_page(), |ui| self.sort_button(ui, t, part));
            }
            "filter" => self.filter_button(ui, t, part),
            "view" => {
                let view_glyph = if self.settings.view == View::Details { I_LIST } else { I_GRID };
                let part = Part { first: part.first || (part.n > 0 && t.filter.is_active()), ..part };
                let list = |ui: &mut Ui| {
                    let free = |key: &str| !policy::is_fixed(key);
                    for (view, glyph, label, id) in [(View::Details, I_LIST, tr("Details"), "details"), (View::Icons, I_GRID, tr("Large icons"), "icons")] {
                        if choice(ui, self.settings.view == view, false, Some(glyph), label, &self.keys.text(id), free("view")) {
                            self.settings.view = view;
                        }
                    }
                    ui.separator();
                    if choice(ui, self.settings.show_preview, true, Some(I_PANE), tr("Preview pane"), &self.keys.text("preview"), free("preview")) {
                        self.settings.show_preview = !self.settings.show_preview;
                    }
                    if choice(ui, self.settings.show_hidden, true, Some(I_EYE), tr("Hidden items"), &if cfg!(windows) { String::new() } else { self.keys.text("dotfiles") }, free("hidden")) {
                        self.settings.show_hidden = !self.settings.show_hidden;
                        t.dirty = true;
                        self.tabs.iter_mut().for_each(|o| o.dirty = true);
                        if t.searching() {
                            self.query_changed(t);
                        }
                    }
                    if cfg!(windows) && choice(ui, !self.settings.hide_dotfiles, true, Some(I_DOTFILE), tr("Dotfiles"), &self.keys.text("dotfiles"), free("hide_dots")) {
                        self.acts.push(Act::ToggleDotfiles);
                    }
                    if choice(ui, self.settings.show_ext, true, Some(I_ENDING), tr("File name extensions"), "", free("ext")) {
                        self.settings.show_ext = !self.settings.show_ext;
                    }
                };
                if own() {
                    part_menu(ui, part, view_glyph, tr("View"), 0.0, Some(I_CHEV_D), list);
                } else {
                    let b = bar_menu(ui, (room_for(view_glyph), worded(tr("View"))), list);
                    command_before(ui, &b, view_glyph, true);
                }
            }
            "git" => self.git_button(ui, t, part),
            "more" => {
                let r = command(ui, I_MORE, tr("Menu for this folder"), t.dir().is_some());
                // a click on it while its menu is open only closes that
                let shut = ui.input(|i| i.time) - self.popup_shut < 0.4;
                if let (true, false, Some(dir)) = (r.clicked(), shut, t.dir().map(Path::to_path_buf)) {
                    let (extended, m) = (ui.input(|i| i.modifiers.shift), self.menu_ctx(t, None));
                    self.ask_for_popup(m, true, (Vec::new(), dir), extended, Some(pos2(r.rect.left(), under_bar(r.rect).bottom() + by_look(BAR_GAP, 0.0))));
                }
            }
            "terminal" => {
                if command(ui, I_TERMINAL, tr("Open in Terminal"), t.dir().is_some_and(|d| !fsx::is_remote(d))).clicked() {
                    self.acts.push(Act::Terminal);
                }
            }
            "hidden" => {
                let fixed = policy::is_fixed("hidden");
                let hid = lit(ui, I_EYE, if fixed { tr(settings_page::MANAGED) } else { tr("Show hidden items") }, !fixed, self.settings.show_hidden);
                if hid.clicked() {
                    self.settings.show_hidden = !self.settings.show_hidden;
                    self.tabs.iter_mut().for_each(|o| o.dirty = true);
                    t.dirty = true;
                    if t.searching() {
                        self.query_changed(t);
                    }
                }
            }
            "panes" => {
                let there = self.panes.is_some();
                let tip = match self.keys.text("pane") {
                    k if k.is_empty() => tr("Two panes").to_string(),
                    k => trf!("Two panes ({keys} goes to the other one)", keys = k),
                };
                let r = lit(ui, I_PANES, &tip, !t.loc.is_page(), there);
                if r.clicked() {
                    self.acts.push(Act::TwoPanes);
                }
            }
            "preview" => {
                let fixed = policy::is_fixed("preview");
                let pv = lit(ui, I_PANE, &if fixed { tr(settings_page::MANAGED).to_string() } else { self.keys.tip(tr("Preview pane"), "preview") }, !fixed, self.settings.show_preview);
                if pv.clicked() {
                    self.settings.show_preview = !self.settings.show_preview;
                }
            }
            "shelf" => {
                let name = self.keys.tip(tr("Shelf"), "shelf");
                let r = lit(ui, I_SHELF, &trf!("{shelf}: keeps files from several places at hand, to copy or move them together later", shelf = name), true, self.shelf.is_open());
                // files can be let go of on it while the shelf is closed
                let over = self.shelf_zone(ui.ctx(), &r);
                if over {
                    ui.painter().rect_stroke(r.rect, CornerRadius::same(R_FIELD().min(R_CARD())), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
                }
                self.shelf.button = Some(r.rect);
                if r.clicked() {
                    self.acts.push(Act::Shelf(shelf::Do::Toggle));
                }
            }
            "downloads" => {
                if command(ui, I_DOWNLOAD, &self.keys.tip(tr("Downloads"), "downloads"), true).clicked() {
                    self.acts.push(Act::Downloads);
                }
            }
            "duplicates" => {
                if command(ui, I_SAME, tr("Find duplicates"), true).clicked() {
                    // in the folders that are selected, or else in this one
                    let mut folders: Vec<PathBuf> = self.selected_kinds(t).into_iter().filter(|s| s.1).map(|s| s.0).collect();
                    if folders.is_empty() {
                        folders.extend(t.dir().map(Path::to_path_buf));
                    }
                    folders.retain(|f| duplicates_page::may_look_in(f));
                    self.acts.push(Act::Duplicates(folders));
                }
            }
            "clone" => {
                if command(ui, I_BRANCH, tr("Clone repository…"), true).clicked() {
                    self.acts.push(Act::Git(git_ui::Do::Clone(None, None)));
                }
            }
            _ => {
                // a divider shorter than the bar, centred, as a full-height one runs into the edges
                let (r, _) = ui.allocate_exact_size(vec2(by_look(11.0, 8.0), 20.0), Sense::hover());
                if own() {
                    return;
                }
                ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, LINE()));
            }
        }
    }

    /// The Sort menu: what by, which way round, whether folders stay on top, and whether this folder has its own.
    fn sort_button(&mut self, ui: &mut Ui, t: &mut Tab, part: Part<'_>) {
        let caret = if t.asc { I_CHEV_U } else { I_CHEV_D };
        let (sort, asc) = (t.sort, t.asc);
        let list = |ui: &mut Ui| {
            ui.set_min_width(250.0);
            ui.set_max_width(280.0);
            menu_text(ui, tr("Sort by"));
            for k in SortKey::ALL {
                if choice(ui, t.sort == k, false, None, tr(k.label()), "", true) {
                    self.acts.push(Act::Sort(k, None));
                }
            }
            ui.separator();
            let words = |asc: bool| tr(SortSpec { key: t.sort, asc, dirs_first: true }.direction());
            if choice(ui, t.asc, false, None, words(true), "", true) {
                self.acts.push(Act::Sort(t.sort, Some(true)));
            }
            if choice(ui, !t.asc, false, None, words(false), "", true) {
                self.acts.push(Act::Sort(t.sort, Some(false)));
            }
            ui.separator();
            if choice(ui, t.dirs_first, true, None, tr("Folders first"), "", true) {
                self.acts.push(Act::FoldersFirst(!t.dirs_first));
            }
            if t.dir().is_some() && !t.searching() {
                ui.separator();
                let own = self.folder_has_own_sort(t);
                let note = if own {
                    tr("This folder keeps this sort.")
                } else if t.dir().is_some_and(|d| self.places.iter().any(|p| p.name == "Downloads" && fsx::same_path(&p.path, d))) && self.settings.downloads_newest { // i18n-ignore: a place name the code compares
                    tr("Downloads opens newest first. Changing it here keeps your choice.")
                } else {
                    tr("This is your default. Changing it here keeps your choice for this folder.")
                };
                menu_text(ui, note);
                ui.add_space(2.0);
                if self::own() {
                    // begins where the note above it does
                    ui.spacing_mut().button_padding.x = 10.0;
                }
                if ui.add_enabled(own, egui::Button::new((tr("Reset this folder to default"), egui::Atom::grow())).min_size(vec2(0.0, by_look(0.0, 32.0)))).clicked() {
                    self.acts.push(Act::ResetSort);
                    ui.close();
                }
            }
        };
        let b = if own() {
            // as wide with any of them, so that nothing beside it moves
            let short = |k: SortKey| if matches!(k, SortKey::Modified | SortKey::Created) { tr("Date") } else { tr(k.label()) };
            let widest = SortKey::ALL.into_iter().filter(|k| *k != SortKey::Extension).map(|k| text_w(ui, short(k), 13.5)).fold(0.0, f32::max);
            part_menu(ui, part, I_SORT, short(sort), widest, Some(if asc { I_CHEV_U } else { I_CHEV_D }), list)
        } else {
            let b = bar_menu(ui, (room_for(I_SORT), worded(&format!("{}  {}", tr(sort.label()), ic(caret)))), list);
            command_before(ui, &b, I_SORT, ui.is_enabled());
            b
        };
        b.on_hover_text(tr("How this folder is sorted"));
    }

    /// The Filter button, and while something's filtered, how much of the folder is showing.
    fn filter_button(&mut self, ui: &mut Ui, t: &mut Tab, part: Part<'_>) {
        let n = t.filter.count();
        let label = if n > 0 { trf!("Filter ({n})", n = n) } else { tr("Filter").to_string() };
        // a saved search of all drives brings a filter to a tab without a folder
        let button = egui::Button::new((room_for(I_FILTER), worded(&label))).selected(t.filter_open || n > 0);
        let can = t.dir().is_some() || t.saved.is_some();
        let b = if own() {
            let part = Part { last: part.last || t.filter.is_active(), ..part };
            ui.add_enabled_ui(can, |ui| word_button(ui, part, I_FILTER, &label, 0.0, None, t.filter_open || n > 0, t.filter_open)).inner
        } else {
            let b = ui.scope(|ui| {
                chosen_look(ui);
                ui.add_enabled(can, button)
            });
            command_before(ui, &b.inner, I_FILTER, b.inner.enabled());
            b.inner
        };
        if b.clicked() {
            t.filter_open = !t.filter_open;
            // the panel offers what's in this folder
            t.dirty = true;
        }
        t.filter_anchor = Some(b.rect);
        let _ = b.on_hover_text(tr("Show only some of what's in this folder"));
        if t.filter.is_active() {
            ui.add_space(4.0);
            if t.filtered() {
                ui.label(egui::RichText::new(trf!("{shown} of {total} shown", shown = fmt_count(t.view.len()), total = fmt_count(t.shown_of))).size(12.5).color(ACCENT()));
            }
            let x = ui.add(egui::Button::new("").frame(false).min_size(vec2(22.0, 22.0))).on_hover_text(tr("Clear the filter"));
            live::on(&x, || letter(ui.painter(), x.rect.center(), I_CLOSE, 10.0, if x.hovered() { TEXT() } else { DIM() }));
            if x.clicked() {
                self.acts.push(Act::ClearFilter);
            }
        }
    }

    /// The filter panel: every choice a click away, and the list follows as they're made.
    pub(super) fn filter_panel(&mut self, ctx: &egui::Context, t: &mut Tab) {
        if !t.filter_open {
            return;
        }
        if t.dir().is_none() && t.saved.is_none() {
            t.filter_open = false;
            return;
        }
        let at = t.filter_anchor.map_or(pos2(200.0, 100.0), |r| pos2(r.left(), under_bar(r).bottom() + by_look(BAR_GAP, shapes::HANG)));
        let screen = ctx.content_rect();
        let width = 400.0_f32.min(screen.width() - 24.0);
        let at = pos2(at.x.min(screen.right() - width - 12.0).max(screen.left() + 12.0), at.y);
        let before = t.filter.clone();
        let in_git = self.in_git(t) && !t.searching();
        let id = egui::Id::unique(("filter_panel", t.id));
        let hung = t.filter_anchor.filter(|_| own()).map(|b| glass::Hung::new(ctx, id, b, R_SHEET()));
        let under = if hung.is_none() { glass::under_area(ctx, id) } else { None };
        let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            let frame = egui::Frame::new().fill(by_look(PANEL(), RAISED())).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(R_SHEET()).inner_margin(egui::Margin::same(14)).shadow(ui.visuals().popup_shadow);
            let frame = hung.as_ref().map_or_else(|| glass::thin(frame), |h| h.frame(frame, false));
            frame.show(ui, |ui| {
                ui.set_width(width - 28.0);
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                egui::ScrollArea::vertical().max_height((screen.height() - at.y - 80.0).max(160.0)).auto_shrink([false, true]).show(ui, |ui| {
                    let f = &mut t.filter;
                    section(ui, tr("Kind"));
                    ui.horizontal_wrapped(|ui| {
                        for (k, label) in listing::FILTER_KINDS {
                            if chip(ui, tr(label), f.kinds.contains(&k)) {
                                f.toggle_kind(k);
                            }
                        }
                    });
                    section(ui, tr("Extension"));
                    // what's in this folder, most common first, and whatever was chosen elsewhere
                    let mut seen: Vec<(String, usize)> = t.type_stats_all.clone();
                    seen.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    seen.truncate(14);
                    for e in &f.exts {
                        if !seen.iter().any(|(x, _)| x == e) {
                            seen.push((e.clone(), 0));
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        // the field is as high as the choices beside it
                        ui.spacing_mut().interact_size.y = by_look(26.0, 25.9);
                        for (e, _) in &seen {
                            if chip(ui, &format!(".{e}"), f.exts.contains(e)) {
                                f.toggle_ext(e);
                            }
                        }
                        let typed = ui.add(egui::TextEdit::singleline(&mut t.filter_ext).desired_width(70.0).hint_text(tr("other")));
                        if typed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            f.toggle_ext(&t.filter_ext);
                            t.filter_ext.clear();
                        }
                    });
                    section(ui, tr("Date modified"));
                    ui.horizontal_wrapped(|ui| {
                        for (d, label) in [(DateRange::Any, tr("Any time")), (DateRange::Today, tr("Today")), (DateRange::Week, tr("This week")), (DateRange::Month, tr("This month")), (DateRange::Custom, tr("Between…"))] {
                            if chip(ui, label, f.date == d) {
                                f.date = d;
                            }
                        }
                    });
                    if f.date == DateRange::Custom {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut f.date_from).desired_width(100.0).hint_text("2026-01-01"));
                            ui.label(tr("and"));
                            ui.add(egui::TextEdit::singleline(&mut f.date_to).desired_width(100.0).hint_text("2026-12-31"));
                        });
                        if let Some(e) = f.date_error() {
                            ui.label(egui::RichText::new(tr(e)).size(12.0).color(WARN()));
                        }
                    }
                    section(ui, tr("Size"));
                    ui.horizontal_wrapped(|ui| {
                        for (s, label) in [(SizeRange::Any, tr("Any size")), (SizeRange::Under1Mb, tr("Under 1 MB")), (SizeRange::Mb1To100, tr("1 to 100 MB")), (SizeRange::Mb100To1Gb, tr("100 MB to 1 GB")), (SizeRange::Over1Gb, tr("Over 1 GB")), (SizeRange::Custom, tr("Between…"))] {
                            if chip(ui, label, f.size == s) {
                                f.size = s;
                            }
                        }
                    });
                    if f.size == SizeRange::Custom {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut f.size_min).desired_width(90.0).hint_text("10 MB"));
                            ui.label(tr("and"));
                            ui.add(egui::TextEdit::singleline(&mut f.size_max).desired_width(90.0).hint_text("2 GB"));
                        });
                        if let Some(e) = f.size_error() {
                            ui.label(egui::RichText::new(tr(e)).size(12.0).color(WARN()));
                        }
                    }
                    section(ui, tr("Name contains"));
                    ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 5)));
                    if in_git {
                        section(ui, tr("Git"));
                        ui.horizontal_wrapped(|ui| {
                            if chip(ui, tr("Changed files only"), f.changed) {
                                f.changed = !f.changed;
                            }
                            let hide = self.settings.git_hide_ignored;
                            if ui.add_enabled_ui(!policy::is_fixed("git_hide_ignored"), |ui| chip(ui, tr("Hide ignored files"), hide)).inner {
                                self.settings.git_hide_ignored = !hide;
                                t.dirty = true;
                                self.refilter_tabs();
                                self.save_settings();
                            }
                        });
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(32.0);
                    let text = if t.search.is_some() {
                        tr("Applies to the search results").to_string()
                    } else {
                        trf!("{shown} of {total} shown", shown = fmt_count(t.view.len()), total = fmt_count(t.shown_of))
                    };
                    ui.label(egui::RichText::new(text).size(12.5).color(if t.filter.is_active() { ACCENT() } else { DIM() }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if action_button(ui, tr("Done"), false).clicked() {
                            t.filter_open = false;
                        }
                        if ui.add_enabled(t.filter.is_active(), egui::Button::new(tr("Clear")).min_size(vec2(64.0, 30.0))).clicked() {
                            t.filter = ListFilter::default();
                        }
                    });
                });
            });
        });
        if let Some(u) = under {
            u.lay(area.response.rect, CornerRadius::same(R_SHEET()));
        }
        match hung {
            Some(h) => h.end(area.response.rect),
            None => motion::grow(ctx, area.response.layer_id, area.response.rect),
        }
        if t.filter != before {
            t.dirty = true;
            if t.searching() {
                self.query_changed(t);
            }
        }
        // anywhere else closes it, as a menu would
        let clicked_away = ctx.input(|i| i.pointer.primary_clicked()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p) && t.filter_anchor.is_none_or(|a| !a.contains(p)));
        if clicked_away || ctx.input(|i| i.key_pressed(Key::Escape)) {
            t.filter_open = false;
        }
    }

    /// The top of a dialog: where it is, and how the list is arranged.
    pub(super) fn picker_top(&mut self, root: &mut Ui, t: &mut Tab) {
        let frame = if own() { egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 16, bottom: 8 }) } else { egui::Frame::new().fill(PANEL()).inner_margin(egui::Margin::symmetric(10, 8)) };
        egui::Panel::top("picker_top").exact_size(by_look(48.0, 56.0)).frame(frame).show_separator_line(!own()).show(root, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if own() {
                    self.ways(ui, t);
                } else {
                    if icon_button(ui, I_BACK, &self.keys.tip(tr("Back"), "back"), !t.back.is_empty()).clicked() {
                        self.acts.push(Act::Back);
                    }
                    if icon_button(ui, I_FWD, &self.keys.tip(tr("Forward"), "forward"), !t.fwd.is_empty()).clicked() {
                        self.acts.push(Act::Forward);
                    }
                    if icon_button(ui, I_UP, &self.keys.tip(tr("Up one folder"), "up"), t.dir().is_some()).clicked() {
                        self.acts.push(Act::Up);
                    }
                    if icon_button(ui, I_REFRESH, &self.keys.tip(tr("Refresh"), "refresh"), true).clicked() {
                        self.acts.push(Act::Refresh);
                    }
                }
                ui.add_space(6.0);
                // narrow windows lose the search box first: the address matters more
                let room = ui.available_width();
                let search_w = if room > 620.0 { (room * 0.26).clamp(150.0, 260.0) } else { 0.0 };
                let tools = by_look(190.0, 260.0);
                let addr_w = (room - search_w - tools - 16.0).max(120.0);
                self.address_bar(ui, t, addr_w);
                ui.add_space(6.0);
                self.sort_button(ui, t, Part { last: !own(), ..Part::alone("picker") });
                self.filter_button(ui, t, Part { bar: "picker", n: 1, first: !own(), last: true, toggles: None });
                let glyph = if self.settings.view == View::Details { I_GRID } else { I_LIST };
                if icon_button(ui, glyph, tr("Switch between details and large icons"), !policy::is_fixed("view")).clicked() {
                    let next = if self.settings.view == View::Details { View::Icons } else { View::Details };
                    self.acts.push(Act::SetView(next));
                }
                if search_w > 0.0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let free = ui.available_width();
                            ui.add_space((free - search_w).max(0.0));
                            self.search_box(ui, t, search_w.min(free));
                        });
                    });
                }
            });
        });
    }

    pub(super) fn sort_search(&self, t: &mut Tab) {
        let (sort, asc, first) = (t.sort, t.asc, t.dirs_first);
        if let Some(s) = &mut t.search {
            let data = s.index.data.read().unwrap();
            let ext = |i: u32| data.lower_name(i).rsplit_once('.').filter(|(name, _)| !name.is_empty()).map_or("", |(_, e)| e);
            // the arrow keys go on from the same items
            let on = [t.cursor, t.anchor].map(|at| at.and_then(|i| s.results.get(i).copied()));
            s.results.sort_by(|&a, &b| {
                let (x, y) = (&data.items[a as usize], &data.items[b as usize]);
                let (dx, dy) = (x.attrs & fsx::A_DIR != 0, y.attrs & fsx::A_DIR != 0);
                if first && dx != dy {
                    return dy.cmp(&dx);
                }
                let o = match sort {
                    SortKey::Name => natural_cmp(data.lower_name(a), data.lower_name(b)),
                    // the search index only has the one date
                    SortKey::Modified | SortKey::Created => x.mtime.cmp(&y.mtime),
                    SortKey::Size => x.size.cmp(&y.size),
                    SortKey::Type | SortKey::Extension => ext(a).cmp(ext(b)),
                };
                if asc {
                    o
                } else {
                    o.reverse()
                }
            });
            [t.cursor, t.anchor] = on.map(|ix| ix.and_then(|ix| s.results.iter().position(|&r| r == ix)));
            s.sorted = true;
        }
    }

    /// How large the files are drawn, to see and to set: while they aren't as they come, and for a moment after a zoom.
    /// Laid out from the right.
    fn zoom_slider(&mut self, ui: &mut Ui, t: &Tab) {
        /// how long it stays once the zoom is back at 100 %
        const STAYS: Duration = Duration::from_secs(4);
        let now = (self.settings.zoom() * 100.0).round() as u16;
        let left = self.zoomed_at.map_or(Duration::ZERO, |at| STAYS.saturating_sub(at.elapsed()));
        // This PC, Settings and the downloads have no files to zoom
        if t.loc.is_page() || (t.loc == Loc::ThisPc && !t.searching()) || (now == 100 && left.is_zero()) {
            return;
        }
        if now == 100 {
            ui.ctx().request_repaint_after(left + Duration::from_millis(50));
        }
        let free = !policy::is_fixed(self.settings.zoom_key());
        let mut to = None;
        ui.spacing_mut().item_spacing.x = 0.0;
        // the number, and the way back
        let (r, resp) = ui.allocate_exact_size(vec2(24.0, 18.0), if free && now != 100 { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, free, tr("Back to 100 %")));
        if now != 100 && free {
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), HOVER());
            }
            live::on(&resp, || letter(ui.painter(), r.center(), I_UNDO, 11.0, if resp.hovered() { TEXT() } else { DIM() }));
            if resp.on_hover_text(tr("Back to 100 %")).clicked() {
                to = Some(100);
            }
        }
        let (r, _) = ui.allocate_exact_size(vec2(44.0, 18.0), Sense::hover());
        ui.painter().text(r.right_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER, format!("{now} %"), FontId::proportional(12.0), DIM());
        // smaller on the left half, larger on the right one, 100 % in the middle, where it holds
        let (r, resp) = ui.allocate_exact_size(vec2(112.0, 18.0), if free { Sense::click_and_drag() } else { Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::slider(free, f64::from(now), tr("Zoom")));
        let line = r.shrink2(vec2(6.0, 0.0));
        let (y, mid) = (r.center().y, r.center().x);
        let p = ui.painter();
        p.rect_filled(Rect::from_x_y_ranges(line.x_range(), y - 1.0..=y + 1.0), CornerRadius::same(1), FAINT());
        p.rect_filled(Rect::from_center_size(pos2(mid, y), vec2(1.0, 8.0)), CornerRadius::ZERO, FAINT());
        let at = slider_place(now, ZOOM);
        let x = line.left() + line.width() * at;
        p.circle_filled(pos2(x, y), if resp.hovered() || resp.dragged() { 6.0 } else { 5.0 }, if free { ACCENT() } else { FAINT() });
        if resp.has_focus() {
            p.rect_stroke(r, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
            settings_page::keep_arrows(&resp, egui::EventFilter { horizontal_arrows: true, ..Default::default() });
            let by = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
            if by != 0 {
                to = Some((i32::from(now) + 10 * by).clamp(i32::from(ZOOM.0), i32::from(ZOOM.1)) as u16);
            }
        }
        if resp.double_clicked() {
            to = Some(100);
        } else if let (true, Some(m)) = (resp.dragged() || resp.clicked(), resp.interact_pointer_pos()) {
            to = Some(slider_value((m.x - line.left()) / line.width(), ZOOM));
        }
        let _ = resp.on_hover_text(tr("How large files are drawn. Over the files, Ctrl with the mouse wheel does the same."));
        if let Some(z) = to {
            self.zoomed_at = Some(Instant::now());
            if self.settings.zoom_to(z) {
                self.save_settings();
            }
        }
    }

    /// How far something is, in the bottom bar: its icon, a bar and the percent, and its speed for those that have one
    /// there. A bar with light moving along it while nobody knows how far.
    pub(super) fn bar_progress(ui: &mut Ui, glyph: &'static str, frac: Option<f32>, speed: Option<&str>, name: &str, about: &str) -> Response {
        // as wide with a slow one as with a fast one, so nothing beside it moves
        let (r, resp) = ui.allocate_exact_size(vec2(if speed.is_some() { 206.0 } else { 138.0 }, 18.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let y = r.center().y;
        let p = ui.painter();
        let col = if resp.hovered() { TEXT() } else { ACCENT() };
        p.text(pos2(r.left() + 7.0, y), Align2::CENTER_CENTER, ic(glyph), icon_font(12.0), ACCENT());
        let bar = Rect::from_min_size(pos2(r.left() + 20.0, y - 2.0), vec2(78.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), TRACK());
        match frac {
            // nothing to go by yet
            None => chrome::shimmer(ui, bar),
            Some(done) => {
                p.rect_filled(bar.with_max_x(bar.left() + bar.width() * done.clamp(0.0, 1.0)), CornerRadius::same(2), ACCENT());
                p.text(pos2(bar.right() + 8.0, y), Align2::LEFT_CENTER, format!("{:.0} %", done * 100.0), FontId::proportional(12.0), col);
            }
        }
        if let Some(s) = speed {
            p.text(pos2(bar.right() + if frac.is_some() { 48.0 } else { 8.0 }, y), Align2::LEFT_CENTER, s, FontId::proportional(12.0), col);
        }
        let resp = resp.on_hover_text(format!("{about}\n\n{name}")).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.add_space(14.0);
        resp
    }

    /// Every copy, move and delete that's going on, whichever window started it, and also when that one is gone.
    fn transfer_status(&mut self, ui: &mut Ui) {
        if !self.settings.transfer_bar {
            return;
        }
        let all = self.transfers.everywhere(&self.board.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        if all.is_empty() {
            return;
        }
        // one that's done goes by itself
        ui.ctx().request_repaint_after(transfers::LINGERS);
        let known: Vec<f32> = all.iter().filter_map(|r| r.frac).collect();
        let done = known.iter().sum::<f32>() / all.len() as f32;
        // each on its own, as the bar is all of them together
        let line = |r: &transfers::Running| {
            let mut s = r.title.clone();
            if let Some(f) = r.frac {
                s += &format!(": {:.0} %", f * 100.0);
            }
            if r.speed > 0 {
                s += &format!(", {}/s", fmt_size(r.speed));
            }
            s
        };
        let about = all.iter().map(line).collect::<Vec<_>>().join("\n");
        if App::bar_progress(ui, I_COPY, (!known.is_empty()).then_some(done), None, tr("Show the file transfers"), &about).clicked() {
            let mut pids: Vec<u32> = all.iter().map(|r| r.pid).collect();
            pids.dedup();
            self.transfers.show_all(pids.into_iter());
        }
    }

    pub(super) fn status_bar(&mut self, root: &mut Ui, t: &Tab) {
        let frame = if own() { egui::Frame::new().inner_margin(egui::Margin::symmetric(24, 0)) } else { egui::Frame::new().fill(STATUS()).inner_margin(egui::Margin::symmetric(12, 4)) };
        egui::Panel::bottom("status").exact_size(by_look(26.0, 32.0)).frame(frame).show_separator_line(false).show(root, |ui| {
            ui.horizontal_centered(|ui| {
                if !self.settings.activity {
                    self.transfer_status(ui);
                    self.download_status(ui);
                    self.git_status(ui, t);
                }
                let small = |s: String| egui::RichText::new(s).size(12.0).color(DIM());
                if let Some(s) = &t.search {
                    let idx = &s.index;
                    let found = s.results.len();
                    let results = if found >= search::MAX_RESULTS { trf!("{n}+ results", n = fmt_count(found)) } else { trn!(found, "{n} result", "{n} results") };
                    ui.label(small(results));
                    ui.add_space(14.0);
                    if let Some((done, of)) = s.looking().filter(|_| idx.is_done()) {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT()));
                        ui.label(small(trf!("Looking inside files… {done} of {total}", done = fmt_count(done), total = fmt_count(of))));
                    } else if idx.is_done() {
                        let took = idx.took.lock().unwrap().unwrap_or_default();
                        ui.label(small(trn!(idx.count(), "{n} item indexed in {time}", "{n} items indexed in {time}", time = fmt_duration(took))));
                        ui.add_space(14.0);
                        ui.label(egui::RichText::new(trf!("query {time}", time = fmt_duration(s.query_time))).size(12.0).color(GREEN()));
                    } else {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT()));
                        let secs = format!("{:.1}", idx.started.elapsed().as_secs_f32()).replace('.', &crate::i18n::decimal().to_string());
                        ui.label(small(trf!(
                            "Indexing… {items} in {folders} ({secs} s)",
                            items = trn!(idx.count(), "{n} item", "{n} items"),
                            folders = trn!(idx.dirs.load(Ordering::Relaxed), "{n} folder", "{n} folders"),
                            secs = secs
                        )));
                    }
                } else if t.loc == Loc::Downloads {
                    ui.label(small(trn!(self.downloads.count(), "{n} download", "{n} downloads")));
                } else if t.loc == Loc::Duplicates {
                    self.duplicates_status(ui);
                } else if t.loc == Loc::ThisPc {
                    ui.label(small(trn!(self.drives.len(), "{n} drive", "{n} drives")));
                } else {
                    if t.error.is_some() {
                        ui.label(small(tr("Not available").into()));
                    } else if t.loading && t.entries.is_empty() {
                        ui.label(small(tr("Opening").into()));
                    } else if t.filtered() {
                        ui.label(egui::RichText::new(trf!("{shown} of {total} shown", shown = fmt_count(t.view.len()), total = fmt_count(t.shown_of))).size(12.0).color(ACCENT()));
                    } else {
                        ui.label(small(trn!(t.view.len(), "{n} item", "{n} items")));
                    }
                    if t.sel_info.0 > 0 {
                        // always at the same place, unless what's before it needs that
                        let gap = if own() { (ui.max_rect().left() + 80.0 - ui.cursor().left()).max(14.0) } else { 14.0 };
                        ui.add_space(gap);
                        let selected = trn!(t.sel_info.0, "{n} item selected", "{n} items selected");
                        let line = if t.sel_info.1 > 0 { format!("{selected}{}{}", by_look("  ", ", "), fmt_size(t.sel_info.1)) } else { selected };
                        ui.label(small(line));
                    }
                    if t.waits() {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT()));
                    } else if t.loading {
                        ui.ctx().request_repaint_after(Duration::from_millis(500));
                    }
                    if t.in_cloud {
                        ui.add_space(14.0);
                        ui.label(egui::RichText::new(format!("{}  {}", ic(I_CLOUD), tr("Cloud folder"))).font(icon_font(12.0)).color(CLOUD_BLUE()));
                    }
                }
                if t.net_shallow && t.dir().is_some() && !t.query.trim().is_empty() {
                    ui.add_space(14.0);
                    ui.label(small(tr("Subfolders on network drives aren't searched").into()));
                    if ui.link(egui::RichText::new(tr("Search them this time")).size(12.0).color(ACCENT())).on_hover_text(tr("Lists every folder below this one on the server, slowly, one at a time")).clicked() {
                        self.net_deep_asked = true;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let drive = t.dir().and_then(|d| self.drive_for(d));
                    if let Some(d) = drive.filter(|d| d.ready) {
                        ui.label(small(trf!("{drive}, {free} free of {total}", drive = d.title(), free = fmt_size(d.free), total = fmt_size(d.total))));
                    }
                    ui.add_space(14.0);
                    self.zoom_slider(ui, t);
                });
            });
        });
    }

    /// Explorer's This PC: a section only where there is something to show in it.
    pub(super) fn this_pc(&mut self, ui: &mut Ui) {
        // the empty space, as in Explorer: right-click to connect a network drive, which has no section of its own
        // until there is one
        let bg = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("thispc_bg"), Sense::click());
        glass::context_menu(&bg, |ui| {
            if menu_item(ui, I_NETDRIVE, tr("Add a network place…"), "") {
                self.acts.push(Act::AddPlace);
            }
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(14.0);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(22, 0)).show(ui, |ui| {
                let places: Vec<_> = self.places.iter().filter(|p| p.name != "Home").cloned().collect(); // i18n-ignore: a place name the code compares
                let drives = self.drives.clone();
                let local: Vec<&Drive> = drives.iter().filter(|d| d.kind != DriveKind::Network).collect();
                let devices = fsx::devices();
                let net: Vec<&Drive> = drives.iter().filter(|d| d.kind == DriveKind::Network).collect();
                let mut first = true;
                let mut heading = |ui: &mut Ui, title: &str| {
                    if !std::mem::take(&mut first) {
                        ui.add_space(18.0);
                    }
                    ui.heading(title);
                    ui.add_space(6.0);
                };
                if !places.is_empty() {
                    heading(ui, tr("Folders"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(by_look(10.0, 3.0));
                        for p in &places {
                            self.place_tile(ui, &p.name, &p.path);
                        }
                    });
                }
                if !local.is_empty() || !devices.is_empty() {
                    heading(ui, tr("Drives and devices"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(by_look(10.0, 3.0));
                        for d in &local {
                            self.drive_card(ui, d);
                        }
                        for d in &devices {
                            self.device_card(ui, d);
                        }
                    });
                }
                let servers = self.settings.servers.clone();
                if !net.is_empty() || !servers.is_empty() {
                    heading(ui, tr("Network locations"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(by_look(10.0, 3.0));
                        for d in net {
                            self.drive_card(ui, d);
                        }
                        for p in &servers {
                            self.server_card(ui, p);
                        }
                    });
                }
                if !self.clouds.is_empty() {
                    heading(ui, tr("Cloud drives"));
                    let clouds = self.clouds.clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(by_look(10.0, 3.0));
                        for c in &clouds {
                            self.place_tile(ui, &c.name, &c.path);
                        }
                    });
                }
            });
        });
    }

    fn place_tile(&mut self, ui: &mut Ui, name: &str, path: &Path) {
        let (rect, resp) = ui.allocate_exact_size(vec2(by_look(200.0, 246.0), 56.0), Sense::click());
        let path = path.to_path_buf();
        let drop = self.drop_zone(ui, &resp, &path);
        let drop_here = drop.is_some();
        ui.painter().rect_filled(rect, CornerRadius::same(R_CARD()), if resp.hovered() || drop_here { ROW_HOVER() } else { TILE() });
        if let Some(ok) = drop {
            list::drop_mark(ui.painter(), rect, R_CARD(), ok);
        }
        self.draw_icon(ui, Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(32.0, 32.0)), &path, "", true, fsx::A_READONLY);
        let g = truncated(ui, &tr_dyn(name), FontId::proportional(14.0), TEXT(), rect.width() - 64.0);
        ui.painter().galley(pos2(rect.left() + 54.0, rect.center().y - g.size().y / 2.0), g, TEXT());
        focus_ring(ui, rect, R_CARD(), &resp);
        if resp.clicked() {
            self.acts.push(Act::Navigate(Loc::Dir(path.clone())));
        }
        if resp.middle_clicked() {
            self.acts.push(Act::NavigateNewTab(Loc::Dir(path)));
        }
    }

    /// A phone, camera or other device without a drive letter, with Windows's icon for it.
    fn device_card(&mut self, ui: &mut Ui, d: &fsx::Device) {
        let (rect, resp) = ui.allocate_exact_size(vec2(by_look(290.0, 246.0), 72.0), Sense::click());
        let drop = self.drop_zone(ui, &resp, &d.root);
        ui.painter().rect_filled(rect, CornerRadius::same(R_CARD()), if resp.hovered() || drop.is_some() { ROW_HOVER() } else { TILE() });
        if let Some(ok) = drop {
            list::drop_mark(ui.painter(), rect, R_CARD(), ok);
        }
        self.draw_icon(ui, Rect::from_center_size(rect.left_center() + vec2(30.0, 0.0), vec2(36.0, 36.0)), &d.root, "", true, 0);
        let x = rect.left() + 60.0;
        let g = truncated(ui, &d.name, FontId::proportional(14.0), TEXT(), rect.width() - 72.0);
        ui.painter().galley(pos2(x, rect.top() + 14.0), g, TEXT());
        ui.painter().text(pos2(x, rect.top() + 40.0), Align2::LEFT_TOP, tr("Portable device"), FontId::proportional(12.0), DIM());
        focus_ring(ui, rect, R_CARD(), &resp);
        if resp.clicked() {
            self.acts.push(Act::Navigate(Loc::Dir(d.root.clone())));
        }
        if resp.middle_clicked() {
            self.acts.push(Act::NavigateNewTab(Loc::Dir(d.root.clone())));
        }
        let root = d.root.clone();
        glass::context_menu(&resp, |ui| {
            if self.open_apart_item(ui) {
                self.acts.push(Act::NavigateNewTab(Loc::Dir(root.clone())));
            }
            if menu_item(ui, I_INFO, tr("Properties"), "") {
                self.acts.push(Act::NativeProperties(root.clone()));
            }
        });
    }

    fn drive_card(&mut self, ui: &mut Ui, d: &Drive) {
        let (rect, resp) = ui.allocate_exact_size(vec2(by_look(290.0, 246.0), 72.0), Sense::click());
        // an offline drive takes nothing, and says why
        let drop = self.drop_zone(ui, &resp, &d.root);
        let drop_here = drop.is_some();
        ui.painter().rect_filled(rect, CornerRadius::same(R_CARD()), if resp.hovered() || drop_here { ROW_HOVER() } else { TILE() });
        if let Some(ok) = drop {
            list::drop_mark(ui.painter(), rect, R_CARD(), ok);
        }
        self.draw_icon(ui, Rect::from_center_size(rect.left_center() + vec2(30.0, 0.0), vec2(36.0, 36.0)), &d.root, "", true, 0);
        let x = rect.left() + 60.0;
        let eject_w = if crate::eject::ejectable(d) { 26.0 } else { 0.0 };
        let g = truncated(ui, &d.title(), FontId::proportional(14.0), TEXT(), rect.width() - 72.0 - eject_w);
        ui.painter().galley(pos2(x, rect.top() + 10.0), g, TEXT());
        let bar = Rect::from_min_size(pos2(x, rect.top() + 34.0), vec2(rect.width() - 76.0, 6.0));
        if self.drive_offline(d) {
            ui.painter().circle_filled(pos2(x + 4.0, rect.top() + 43.0), 3.5, WARN());
            let sub = match &d.remote {
                Some(r) => trf!("Not available ({remote})", remote = r),
                None => tr("Not available").to_string(),
            };
            let g = truncated(ui, &sub, FontId::proportional(12.0), DIM(), rect.width() - 84.0);
            ui.painter().galley(pos2(x + 14.0, rect.top() + 36.0), g, DIM());
        } else if !d.checked && d.kind != DriveKind::Network {
            shimmer(ui, bar);
            ui.painter().text(pos2(x, rect.top() + 48.0), Align2::LEFT_TOP, tr("Looking at the drive…"), FontId::proportional(12.0), FAINT());
        } else if d.ready && d.total > 0 {
            let u = 1.0 - d.free as f32 / d.total as f32;
            ui.painter().rect_filled(bar, CornerRadius::same(3), TRACK());
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * u, 6.0)), CornerRadius::same(3), if u > by_look(0.9, 0.95) { WARN() } else { USED() });
            let sub = trf!("{free} free of {total}, {fs}", free = fmt_size(d.free), total = fmt_size(d.total), fs = d.fs);
            let g = truncated(ui, &sub, FontId::proportional(12.0), DIM(), if own() { rect.width() - 72.0 } else { f32::INFINITY });
            ui.painter().galley(pos2(x, rect.top() + 48.0), g, DIM());
        } else {
            let sub = if d.locked { tr("Locked by BitLocker. Open it to unlock").to_string() } else { d.remote.clone().unwrap_or_else(|| tr("Not ready").into()) };
            ui.painter().text(pos2(x, rect.top() + 36.0), Align2::LEFT_TOP, sub, FontId::proportional(12.0), DIM());
        }
        if eject_w > 0.0 {
            self.eject_button(ui, Rect::from_center_size(rect.right_top() + vec2(-22.0, 19.0), vec2(24.0, 24.0)), d.letter);
        }
        focus_ring(ui, rect, R_CARD(), &resp);
        if resp.clicked() {
            self.acts.push(Act::Navigate(Loc::Dir(d.root.clone())));
        }
        let ejectable = crate::eject::ejectable(d);
        let (letter, net, root) = (d.letter, d.kind == DriveKind::Network, d.root.clone());
        glass::context_menu(&resp, |ui| {
            if self.open_apart_item(ui) {
                self.acts.push(Act::NavigateNewTab(Loc::Dir(root.clone())));
            }
            if net && menu_item(ui, I_CLOSE, tr("Disconnect"), "") {
                self.acts.push(Act::Disconnect(letter));
            }
            if ejectable && menu_item(ui, I_EJECT, tr("Eject"), "") {
                self.acts.push(Act::Eject(letter));
            }
            if menu_item(ui, I_INFO, tr("Properties"), "") {
                self.acts.push(Act::Properties(root.clone()));
            }
        });
    }
}

/// A place's title as shown: "This PC" and "Settings" in the language shown, a folder by its own name.
pub(super) fn loc_title(loc: &Loc) -> String {
    match loc {
        Loc::Dir(_) => loc.title(),
        other => tr_dyn(&other.title()),
    }
}

/// A heading inside the filter panel.
fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(title).size(12.0).color(DIM()));
}

/// An on/off choice in the filter panel.
fn chip(ui: &mut Ui, label: &str, on: bool) -> bool {
    if own() {
        // chosen as everything else is: neutral, and strong enough to be told from the rest
        let words = egui::RichText::new(label).size(12.5).color(if on { on_accent(pal().dark) } else { TEXT() });
        return ui.add(egui::Button::new(words).fill(if on { ACCENT() } else { CONTROL() }).corner_radius(13).min_size(vec2(0.0, 26.0))).clicked();
    }
    let fill = if on { ACCENT().gamma_multiply(0.28) } else { CONTROL() };
    let stroke = if on { Stroke::new(1.0_f32, ACCENT()) } else { Stroke::new(1.0_f32, LINE()) };
    ui.add(egui::Button::new(egui::RichText::new(label).size(12.5).color(TEXT())).fill(fill).stroke(stroke).corner_radius(13).min_size(vec2(0.0, 26.0))).clicked()
}

/// A button with some presence: the main thing to do here, or one of the others.
pub(super) fn action_button(ui: &mut Ui, label: &str, primary: bool) -> Response {
    if primary {
        ui.add(primary_button(label, true))
    } else {
        ui.add(secondary_button(label))
    }
}

/// A button with a fill of its own, which hides how egui marks the one with the keyboard, pointed at or pressed: that's a
/// line around it here, and in Daleris's own look a little more or less light.
pub(super) struct Filled(pub egui::Button<'static>, pub Color32);

impl egui::Widget for Filled {
    fn ui(self, ui: &mut Ui) -> Response {
        if !own() {
            let r = ui.add(self.0.fill(self.1));
            focus_ring(ui, r.rect.expand(4.0), 9, &r);
            return r;
        }
        let under = ui.painter().add(egui::Shape::Noop);
        let r = ui.add(self.0.fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
        let lit = shapes::fade(ui.ctx(), r.id.with("lit"), r.enabled() && r.hovered());
        let down = motion::part(ui.ctx(), r.id.with("down"), r.is_pointer_button_down_on(), motion::QUICK);
        let round = CornerRadius::same(R_FIELD());
        ui.painter().set(under, egui::Shape::Vec(vec![egui::Shape::rect_filled(r.rect, round, self.1), egui::Shape::rect_filled(r.rect, round, TEXT().gamma_multiply(0.08 * lit + 0.08 * down))]));
        focus_ring(ui, r.rect.expand(4.0), 20, &r);
        r
    }
}

pub(super) fn primary_button(label: &str, enabled: bool) -> Filled {
    let fill = if enabled { ACCENT() } else if own() { CONTROL() } else { ACCENT().gamma_multiply(0.45) };
    Filled(egui::Button::new(egui::RichText::new(label.to_string()).size(13.5).color(if !own() { Color32::WHITE } else if enabled { on_accent(pal().dark) } else { OFF() })).stroke(Stroke::NONE).corner_radius(R_FIELD()).min_size(vec2(96.0, 32.0)), fill)
}

pub(super) fn secondary_button(label: &str) -> Filled {
    Filled(egui::Button::new(egui::RichText::new(label.to_string()).size(13.5).color(TEXT())).stroke(edge()).corner_radius(R_FIELD()).min_size(vec2(96.0, 32.0)), CONTROL())
}

/// One of the buttons of a dialog that has no fill in Explorer's look.
pub(super) fn plain_button(ui: &mut Ui, label: &str) -> Response {
    if own() { ui.add(secondary_button(label)) } else { ui.button(label) }
}

/// A centred column for a page that says something instead of a list.
pub(super) fn page_column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let room = ui.available_rect_before_wrap();
    let width = room.width().min(520.0) - 32.0;
    ui.add_space((room.height() * 0.2).clamp(24.0, 160.0));
    ui.vertical_centered(|ui| {
        ui.set_max_width(width.max(160.0));
        add(ui);
    });
}

/// A small square on/off button with a custom-drawn icon.
fn square_toggle(ui: &mut Ui, r: Rect, id: &str, among: Option<(&Toggles, usize)>, on: bool, enabled: bool, tip: &str, draw: impl FnOnce(&egui::Painter, Rect, Color32)) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    if let Some((all, n)) = among {
        all.add(n, r, on, false, false);
    }
    let fill = if on {
        if among.is_some() { Color32::TRANSPARENT } else { ACCENT().gamma_multiply(if resp.hovered() { 0.42 } else { 0.28 }) }
    } else if resp.hovered() && enabled {
        HOVER()
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), fill);
    let col = if on { ACCENT() } else { DIM() };
    live::on(&resp, || draw(ui.painter(), r, col));
    focus_ring(ui, r, R_BUTTON(), &resp);
    resp.on_hover_text(tip).clicked() && enabled
}

/// The box behind the address bar and the search box.
pub(super) fn text_field(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, CornerRadius::same(R_FIELD()), FIELD());
    glass::rim(ui.painter(), rect, R_FIELD());
    if FIELD_LINE() != Color32::TRANSPARENT {
        ui.painter().rect_stroke(rect, CornerRadius::same(R_FIELD()), Stroke::new(1.0_f32, FIELD_LINE()), StrokeKind::Inside);
    }
}

/// The same with something hanging on it, which in Daleris's own look is one shape with it. False when it's a field as ever.
pub(super) fn text_field_with(ui: &Ui, rect: Rect, list: bool) -> bool {
    let one = list && own();
    if one {
        ui.painter().add(shapes::Join::of(ui.ctx(), rect, false).neck(ui.ctx().pixels_per_point(), R_FIELD(), R_FIELD()));
    } else {
        text_field(ui, rect);
    }
    one
}

/// A bar with light moving along it: something is on its way.
pub(super) fn shimmer(ui: &Ui, bar: Rect) {
    let p = ui.painter();
    p.rect_filled(bar, CornerRadius::same(2), TRACK());
    let t = (ui.input(|i| i.time) * 0.8).fract() as f32;
    let w = bar.width() * 0.35;
    let x = bar.left() - w + (bar.width() + w) * t;
    let lit = Rect::from_min_max(pos2(x.max(bar.left()), bar.top()), pos2((x + w).min(bar.right()), bar.bottom()));
    if lit.width() > 0.0 {
        p.rect_filled(lit, CornerRadius::same(2), FAINT());
    }
    ui.ctx().request_repaint_after(Duration::from_millis(30));
}

impl App {
    /// `w`, or less after one was closed until the pointer leaves the strip.
    fn held_tab_width(&self, ui: &Ui, w: f32) -> f32 {
        let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| ui.max_rect().contains(p));
        match ui.data(|d| d.get_temp::<f32>(tab_held_id())) {
            Some(held) if over => w.min(held),
            Some(_) => {
                ui.data_mut(|d| d.remove_temp::<f32>(tab_held_id()));
                w
            }
            None => w,
        }
    }

    /// How far a tab has come to the front, from 0 to 1. It comes and goes where it is.
    fn tab_up(&self, ui: &Ui, id: u64, front: bool) -> f32 {
        motion::part(ui.ctx(), egui::Id::unique(("tab-up", id)), front, motion::QUICK)
    }

    /// Where the tabs are drawn: on their way to `slots`, with a new one growing, and
    /// one that's dragged at the pointer while the others make room. Places count from the strip's start, which scrolls.
    fn tabs_on_their_way(&mut self, ui: &Ui, front: u64, slots: &[Rect], room: f32) -> Vec<Rect> {
        let ctx = ui.ctx();
        let start = ui.max_rect().left();
        let id = |i: usize| if i == self.active { front } else { self.tabs[i].id };
        let key = |i: usize, what: &str| egui::Id::unique(("tab-way", id(i), what));
        // the window's size changed, or they were just shown: everything is where it belongs
        let known = egui::Id::unique("tab-way-room");
        let fresh = ctx.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<i32>(known), room as i32)) != room as i32;
        let mut to: Vec<Rect> = slots.to_vec();
        let mut held = None;
        if let (Some(from), Some(p)) = (self.tab_drag.filter(|i| *i < slots.len()), ui.input(|i| i.pointer.latest_pos())) {
            if let Some(at) = tab_lands(slots, from, p, ui.clip_rect()) {
                let w = slots[from].width();
                for (i, r) in to.iter_mut().enumerate() {
                    let by = if i > from && i <= at { -w } else if i < from && i >= at { w } else { 0.0 };
                    *r = r.translate(vec2(by, 0.0));
                }
                let ends = slots.iter().fold(Rect::NOTHING, |a, r| a.union(*r));
                let left = (p.x - ui.data(|d| d.get_temp::<f32>(tab_grip_id())).unwrap_or(w / 2.0)).clamp(ends.left(), (ends.right() - w).max(ends.left()));
                held = Some(from);
                to[from] = Rect::from_min_size(pos2(left, slots[from].top()), slots[from].size());
            }
        }
        let run = |key: egui::Id, from: f32, to: f32, at_once: bool| {
            if at_once {
                motion::put(ctx, key, to);
                return to;
            }
            motion::spring_from(ctx, key, from, to, motion::MOVE, 0.1)
        };
        let new = |i: usize| !fresh && slots.len() > 1 && !motion::known(ctx, key(i, "x"));
        let drawn: Vec<Rect> = (0..to.len()).map(|i| {
            let (r, now) = (to[i], fresh || held == Some(i));
            let from_w = if new(i) { 0.0 } else { r.width() };
            let w = run(key(i, "w"), from_w, r.width(), now);
            let x = run(key(i, "x"), r.left() - start, r.left() - start, now);
            Rect::from_min_size(pos2(start + x, r.top()), vec2(w, r.height()))
        }).collect();
        if let Some(r) = drawn.get(self.active).filter(|r| r.width() > 0.0) {
            self.front_tab = Some((*r, self.tab_up(ui, front, true)));
        }
        drawn
    }

    /// A tab being dragged: along the strip it moves to where it's let go; let go off the strip, it leaves this window,
    /// for another Daleris window under the pointer or for a new one. `seen`: where tabs show, when they're scrolled.
    fn tab_dragging(&mut self, ui: &mut Ui, slots: &[Rect], seen: Rect) {
        let Some(from) = self.tab_drag else { return };
        let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let to = pointer.and_then(|p| tab_lands(slots, from, p, seen));
        if down {
            match (to, pointer) {
                // in Daleris's look they make room
                (Some(_), _) if own() => {}
                (Some(to), _) => {
                    let r = slots[to];
                    let x = if to > from { r.right() } else { r.left() };
                    ui.painter().vline(x.clamp(seen.left(), seen.right()), r.y_range(), Stroke::new(2.0_f32, ACCENT()));
                }
                (None, Some(p)) => {
                    // off the strip: say what letting go does
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tabtip")));
                    let text = tr("Let go to open in its own window, or over another Daleris window to move it there");
                    tip_box(&painter, text.into(), FontId::proportional(13.0), TEXT(), p + vec2(14.0, 14.0), SEL_STRONG());
                }
                _ => {}
            }
            ui.ctx().request_repaint();
            return;
        }
        self.tab_drag = None;
        match to {
            Some(to) if to != from => self.acts.push(Act::MoveTab(from, to)),
            Some(_) => {}
            None => self.acts.push(Act::TabOut(from)),
        }
    }
}

/// The place a tab dragged from place `from` would take: before the first one whose middle is right of the pointer. None
/// off the strip.
fn tab_lands(slots: &[Rect], from: usize, p: egui::Pos2, seen: Rect) -> Option<usize> {
    let strip = slots.iter().fold(Rect::NOTHING, |a, r| a.union(*r)).intersect(seen).expand2(vec2(40.0, 12.0));
    strip.contains(p).then(|| {
        let x = p.x.clamp(seen.left(), seen.right());
        let at = slots.iter().position(|r| x < r.center().x).unwrap_or(slots.len());
        if at > from { at - 1 } else { at }
    })
}

/// How wide a tab gets at least: its icon with the room around it.
const TAB_LEAST: f32 = 36.0;

/// How wide each of `shown` tabs is with `room` for all of them and the gaps between.
fn tab_width(room: f32, shown: usize) -> f32 {
    (room / shown as f32 - by_look(2.0, 0.0)).clamp(TAB_LEAST, by_look(230.0, 208.0))
}

/// A tab's height, from its top to the bottom of the strip
fn tab_h() -> f32 {
    by_look(32.0, 36.0)
}

/// How far a tab's hover is from its top and from the strip's end. In Explorer's look it's 3 clear of the lines there.
fn tab_inset() -> f32 {
    4.0
}

fn r_tab_hover() -> u8 {
    by_look(6, 10)
}

/// Where on a tab the pointer took hold of it.
fn tab_grip_id() -> egui::Id {
    egui::Id::unique("tab-grip")
}

/// How wide the tabs are kept, while the pointer that closed one is still over them.
fn tab_held_id() -> egui::Id {
    egui::Id::unique("tab-width-held")
}

/// Where an inactive tab lights up under the pointer: as far below the line along the tab in front's top as above
/// the line under the strip (each a point thick, see `tab_outline`), so it touches neither. In Daleris's own look, where
/// the tabs have nothing between them, it's as far from the one in front as well.
fn tab_hover_box(tab: Rect) -> Rect {
    tab.shrink2(vec2(by_look(0.0, tab_inset()), tab_inset()))
}

/// Where a panel that was just drawn meets what's still free of the window.
pub(super) enum Edge {
    Above,
    Left,
    Right,
}

/// Explorer's lines between the parts of its window, as faint as there: under the bars, and hardly there beside the list.
/// On whole pixels, as between them they'd be twice as thick.
pub(super) fn edge_line(root: &Ui, at: Edge) {
    if !pal().explorer {
        return;
    }
    let (free, ppp) = (root.available_rect_before_wrap(), root.ctx().pixels_per_point());
    let (one, whole) = (ppp.floor().max(1.0) / ppp, |v: f32| (v * ppp).round() / ppp);
    let (r, strong) = match at {
        Edge::Above => (Rect::from_x_y_ranges(free.x_range(), whole(free.top()) - one..=whole(free.top())), 0.065),
        Edge::Left => (Rect::from_x_y_ranges(whole(free.left()) - one..=whole(free.left()), free.y_range()), 0.035),
        Edge::Right => (Rect::from_x_y_ranges(whole(free.right())..=whole(free.right()) + one, free.y_range()), 0.035),
    };
    root.painter().rect_filled(r, CornerRadius::ZERO, TEXT().gamma_multiply(strong));
}

/// The line along the bottom of the tab strip, going up and around the tab in front, as Explorer draws it.
fn tab_outline(ui: &Ui, tab: Rect, across: egui::Rangef) {
    let y = tab.bottom() - 0.5;
    let (l, r, t, k) = (tab.left() + 0.5, tab.right() - 0.5, tab.top() + 0.5, 8.0);
    let mut pts = vec![pos2(across.min, y), pos2(l, y), pos2(l, t + k)];
    // the rounded top corners, a few steps each
    for i in 1..=6 {
        let a = std::f32::consts::FRAC_PI_2 * i as f32 / 6.0;
        pts.push(pos2(l + k - k * a.cos(), t + k - k * a.sin()));
    }
    for i in 0..=6 {
        let a = std::f32::consts::FRAC_PI_2 * i as f32 / 6.0;
        pts.push(pos2(r - k + k * a.sin(), t + k - k * a.cos()));
    }
    pts.extend([pos2(r, y), pos2(across.max, y)]);
    // the strip's own clip would cut the line along its bottom edge in half
    ui.ctx().layer_painter(ui.layer_id()).add(egui::Shape::line(pts, Stroke::new(1.0_f32, LINE())));
}

/// Cut, Copy, Paste and Select all on right-clicking a text field, which egui's own fields don't have. The copies go
/// to the Windows clipboard, so they can be pasted anywhere. Drawn here rather than as egui's context menu, which takes
/// the focus away from the field the moment it opens. True while it's open: the field then counts as still in use.
pub(super) fn text_menu(ui: &Ui, r: &egui::Response, buf: &mut String) -> bool {
    let ctx = ui.ctx().clone();
    let at_id = r.id.with("text-menu");
    let mut at: Option<egui::Pos2> = ctx.data(|d| d.get_temp(at_id)).flatten();
    let (pointer, secondary, any_press) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.secondary_pressed(), i.pointer.any_pressed()));
    // the box around a field is taller than its line of text, and a right-click anywhere in it counts
    let opening = secondary && pointer.is_some_and(|p| r.rect.expand2(vec2(10.0, 8.0)).contains(p));
    // the press itself drops the selection, so the menu works on the one from before it
    let sel_id = r.id.with("text-menu-sel");
    let mut st = egui::TextEdit::load_state(&ctx, r.id).unwrap_or_default();
    if opening {
        at = pointer;
        r.request_focus();
    } else if at.is_none() {
        if let Some(range) = st.cursor.char_range() {
            ctx.data_mut(|d| d.insert_temp(sel_id, range));
        }
    }
    let Some(pos) = at else { return false };
    // getting the focus back moves the cursor too, so the selection is put back for as long as the menu is open
    if let Some(before) = ctx.data(|d| d.get_temp::<egui::text::CCursorRange>(sel_id)) {
        st.cursor.set_char_range(Some(before));
        st.clone().store(&ctx, r.id);
    }
    let n = buf.chars().count();
    let [a, b] = st.cursor.char_range().map_or([n, n], |c| {
        let [x, y] = c.sorted_cursors();
        [usize::from(x.index).min(n), usize::from(y.index).min(n)]
    });
    let byte = |s: &str, ci: usize| s.char_indices().nth(ci).map_or(s.len(), |(i, _)| i);
    let (ba, bb) = (byte(buf, a), byte(buf, b));
    let mut chosen: Option<(usize, usize)> = None;
    let under = glass::under_area(&ctx, at_id);
    let area = egui::Area::new(at_id).order(egui::Order::Foreground).fixed_pos(pos).show(&ctx, |ui| {
        glass::frame(ui.style()).show(ui, |ui| {
            ui.set_width(170.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if menu_row(ui, I_CUT, tr("Cut"), "", a < b, None).clicked() {
                shell::clipboard_set_text(&buf[ba..bb]);
                buf.replace_range(ba..bb, "");
                chosen = Some((a, a));
            }
            if menu_row(ui, I_COPY, tr("Copy"), "", a < b, None).clicked() {
                shell::clipboard_set_text(&buf[ba..bb]);
                chosen = Some((a, b));
            }
            let paste = shell::clipboard_get_text().map(|t| t.replace(['\r', '\n'], ""));
            if menu_row(ui, I_PASTE, tr("Paste"), "", paste.is_some(), None).clicked() {
                if let Some(t) = paste {
                    buf.replace_range(ba..bb, &t);
                    let end = a + t.chars().count();
                    chosen = Some((end, end));
                }
            }
            if menu_row(ui, I_LIST, tr("Select all"), "", n > 0, None).clicked() {
                chosen = Some((0, n));
            }
        });
    });
    if let Some(u) = under {
        u.lay(area.response.rect, CornerRadius::same(R_MENU()));
    }
    motion::grow(&ctx, area.response.layer_id, area.response.rect);
    let pressed_outside = any_press && !opening && pointer.is_some_and(|p| !area.response.rect.contains(p));
    let open = chosen.is_none() && !pressed_outside && !ctx.input(|i| i.key_pressed(Key::Escape));
    if let Some((from, to)) = chosen {
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(from), egui::text::CCursor::new(to))));
        st.store(&ctx, r.id);
    }
    if open || chosen.is_some() {
        // back to the field, to go on typing
        r.request_focus();
    }
    ctx.data_mut(|d| d.insert_temp(at_id, open.then_some(pos)));
    // a press outside closes it and goes where it was aimed, as with any menu
    open || chosen.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_leave_the_buttons_their_room_until_only_icons_are_left() {
        for (p, wide, gap) in [(Palette::explorer(true, ACCENTS[0].1), 230.0, 2.0), (Palette::new(true, ACCENTS[0].1), 208.0, 0.0)] {
            apply(&egui::Context::default(), p);
            assert_eq!((tab_width(900.0, 1), tab_width(900.0, 12)), (wide, 75.0 - gap));
            // with the gap after each
            assert!((3..=23).all(|n| (tab_width(900.0, n) + gap) * n as f32 <= 900.0));
            assert_eq!(tab_width(900.0, 60), TAB_LEAST, "from here on they scroll");
        }
    }

    #[test]
    fn the_zoom_slider_finds_back_to_where_it_is() {
        for z in (ZOOM.0..=ZOOM.1).step_by(20) {
            assert_eq!(slider_value(slider_place(z, ZOOM), ZOOM), z);
        }
        assert_eq!((slider_value(-1.0, ZOOM), slider_value(0.52, ZOOM), slider_value(9.0, ZOOM)), (ZOOM.0, 100, ZOOM.1));
    }
}
