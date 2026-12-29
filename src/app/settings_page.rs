//! The Settings page (opens as its own tab): the list of pages, what they're built from, and the pages themselves. The editors are in `editors` and `menu`.

use super::*;
use crate::motion;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Appearance,
    Icons,
    Files,
    Search,
    History,
    Downloads,
    Git,
    Sidebar,
    Ribbon,
    ContextMenu,
    Shortcuts,
    Explorer,
    About,
}

/// The pages in the order they're listed, in groups with a title each.
const PAGES: [(&str, &[(Page, &str, &str)]); 4] = [
    (tx("Basics"), &[(Page::General, I_SETTINGS, tx("General")), (Page::Appearance, I_PALETTE, tx("Appearance")), (Page::Icons, I_PICTURE, tx("Icons"))]),
    (tx("Files"), &[(Page::Files, I_FOLDER, tx("Files & folders")), (Page::Search, I_SEARCH, tx("Search")), (Page::History, I_HISTORY, tx("History")), (Page::Downloads, I_DOWNLOAD, tx("Downloads")), (Page::Git, I_BRANCH, tx("Git")), (Page::Explorer, I_EXPLORER, tx("Windows Explorer"))]),
    (tx("Layout"), &[(Page::Sidebar, I_NAVPANE, tx("Sidebar")), (Page::Ribbon, I_GRID, tx("Ribbon bar")), (Page::ContextMenu, I_MENU, tx("Right-click menu")), (Page::Shortcuts, I_KEYBOARD, tx("Keyboard shortcuts"))]),
    (daleris_integration::app::NAME, &[(Page::About, I_INFO, tx("About & updates"))]), // i18n-ignore: the app's name
];

/// Every page there is here, with its group: standing in for File Explorer only means something on Windows.
pub(super) fn pages() -> impl Iterator<Item = (usize, Page, &'static str, &'static str)> {
    PAGES.iter().enumerate().flat_map(|(n, (_, g))| g.iter().map(move |(p, glyph, name)| (n, *p, *glyph, *name))).filter(|(_, p, ..)| *p != Page::Explorer || cfg!(windows))
}

/// `icon packs` in the settings folder: each sub-folder is an icon pack of PNGs.
pub fn icon_pack_dir() -> PathBuf {
    config_dir().unwrap_or_default().join("icon packs") // i18n-ignore: folder name in the settings folder
}


pub fn list_icon_packs() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(icon_pack_dir())
        .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

pub fn load_png(path: &Path) -> Option<egui::ColorImage> {
    let f = std::fs::File::open(path).ok()?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(f));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    (rgba.len() == w * h * 4).then(|| egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

/// A card as wide as the page, with what `add` puts in it: rows, or pictures with `inset`.
pub(super) fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD())
        .stroke(if own() { Stroke::NONE } else { Stroke::new(1.0_f32, LINE()) })
        .corner_radius(R_CARD())
        .inner_margin(by_look(egui::Margin::symmetric(16, 5), egui::Margin::symmetric(20, 8)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            something_above(ui, false);
            add(ui)
        })
        .inner
}

/// The room between a section and the next one's title.
const BETWEEN: f32 = 22.0;

/// A section's title, what it's about in its tooltip, and the lock when a policy fixes all of it.
pub(super) fn section_title(ui: &mut Ui, title: &str, tip: &str, fixed: bool) {
    ui.data_mut(|d| d.insert_temp(section_id(), title.to_string()));
    found_here(ui, Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 24.0)), title, tip);
    ui.horizontal(|ui| {
        let r = ui.label(egui::RichText::new(title).size(by_look(15.0, 13.5)).strong());
        if !tip.is_empty() {
            r.on_hover_text(tip);
        }
        if fixed {
            managed_note(ui);
        }
    });
    ui.add_space(6.0);
}

/// A section: its title, and its rows in a card under it.
pub(super) fn section<R>(ui: &mut Ui, title: &str, tip: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    section_title(ui, title, tip, false);
    let r = group(ui, add);
    ui.add_space(BETWEEN);
    r
}

/// Pictures to choose from side by side, `n` of them, each as wide as its share up to `most`; more lines when they'd be
/// narrower than `least`. `draw` gets the size to make each.
fn tiles(ui: &mut Ui, n: usize, least: f32, most: f32, draw: impl FnMut(&mut Ui, usize, f32)) {
    let gap = 12.0;
    let room = ui.available_width();
    let cols = (((room + gap) / (least + gap)).floor() as usize).clamp(1, n);
    let w = ((room - gap * (cols - 1) as f32) / cols as f32).floor().min(most);
    let mut draw = draw;
    for line in (0..n).collect::<Vec<_>>().chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in line {
                draw(ui, *i, w);
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

/// Whether a title or a row is above in the card being drawn, so the next row draws the line between them; and
/// that from now on there is (or, at the top of a card, isn't).
fn something_above(ui: &mut Ui, now: bool) -> bool {
    let id = egui::Id::unique("settings-something-above");
    let before = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(id, now));
    before
}

/// A page's title, what the page is for in its tooltip, and the lock when a policy fixes all of it.
pub(super) fn page_title(ui: &mut Ui, title: &str, sub: &str, locked: bool) {
    ui.horizontal(|ui| {
        let r = ui.label(egui::RichText::new(title).size(by_look(24.0, 22.0)).strong());
        if !sub.is_empty() {
            r.on_hover_text(sub);
        }
        if locked {
            managed_note(ui);
        }
    });
    ui.add_space(12.0);
}

/// A setting the search box can find: its page, its section and name, and all it says, in lower case.
pub(super) struct Hit {
    page: Page,
    section: String,
    name: String,
    text: String,
}

/// What's being gathered for the search box, while the pages are drawn out of sight for it.
#[derive(Clone, Default)]
struct Gather {
    found: Vec<(String, String, String)>,
}

/// The setting to show: its section and name, and since when, so it's scrolled to and lit up for a moment.
#[derive(Clone)]
struct Target {
    section: String,
    name: String,
    since: Option<f64>,
}

fn gather_id() -> egui::Id {
    egui::Id::unique("settings-gather")
}
fn section_id() -> egui::Id {
    egui::Id::unique("settings-section")
}
fn target_id() -> egui::Id {
    egui::Id::unique("settings-target")
}

/// Every setting drawn says its name and explanation here, for the search box, and where it is, for a jump to it.
fn found_here(ui: &Ui, r: Rect, name: &str, tip: &str) {
    let section = ui.data(|d| d.get_temp::<String>(section_id())).unwrap_or_default();
    let gathering = ui.data_mut(|d| {
        let mut g = d.get_temp::<Gather>(gather_id())?;
        g.found.push((section.clone(), name.to_string(), tip.to_string()));
        d.insert_temp(gather_id(), g);
        Some(())
    });
    if gathering.is_some() {
        return;
    }
    let Some(mut t) = ui.data(|d| d.get_temp::<Target>(target_id())).filter(|t| t.name == name && t.section == section) else { return };
    let now = ui.input(|i| i.time);
    let since = *t.since.get_or_insert_with(|| {
        ui.scroll_to_rect(r, Some(egui::Align::Center));
        now
    });
    let left = 1.0 - ((now - since) as f32 / 1.6);
    if left <= 0.0 {
        ui.data_mut(|d| d.remove::<Target>(target_id()));
        return;
    }
    ui.painter().rect_stroke(r.expand2(vec2(8.0, 0.0)), CornerRadius::same(R_PART()), Stroke::new(2.0_f32, ACCENT().gamma_multiply((left * 2.0).min(1.0))), StrokeKind::Inside);
    ui.data_mut(|d| d.insert_temp(target_id(), t));
    ui.ctx().request_repaint();
}

/// How tall a settings row is, and how far in a sub-option's name starts.
const ROW_H: f32 = 40.0;
pub(super) const SUB: f32 = 24.0;

/// One settings row: its name on the left, `indent` further in for a sub-option, and what `control` adds at the
/// right edge, from right to left. The explanation is the tooltip of the name and of the control `control` gives
/// back. A line above it parts it from the row before. `secondary` is a second line under the name, for data such
/// as a path. Gives back the name, which senses clicks so a switch can flip with it, and the control.
pub(super) fn row(ui: &mut Ui, indent: f32, label: &str, secondary: Option<egui::RichText>, tip: &str, control: impl FnOnce(&mut Ui) -> Response) -> (Response, Response) {
    let w = ui.available_width();
    let at = ui.cursor().min;
    // the first row of a card needs no line above it
    found_here(ui, Rect::from_min_size(at, vec2(w, ROW_H)), label, tip);
    if something_above(ui, true) && !own() {
        ui.painter().hline(at.x + indent..=at.x + w, at.y, Stroke::new(1.0_f32, LINE()));
    }
    // one height for every row, a second line or none
    let h = ROW_H;
    let (name, control) = ui
        .allocate_ui_with_layout(vec2(w, h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.set_min_size(vec2(w, h));
            let control = control(ui);
            ui.add_space(12.0);
            let name = ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add_space(indent);
                let label = egui::Label::new(label).wrap().sense(Sense::CLICK);
                // with an empty second line the name is in the middle of the row
                match secondary.filter(|s| !s.text().is_empty()) {
                    None => ui.add(label),
                    Some(s) => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.add_space(3.0);
                            let r = ui.add(label);
                            ui.add(egui::Label::new(s).truncate());
                            r
                        })
                        .inner
                    }
                }
            });
            (name.inner, control)
        })
        .inner;
    if tip.is_empty() {
        (name, control)
    } else {
        (name.on_hover_text(tip).on_disabled_hover_text(tip), control.on_hover_text(tip).on_disabled_hover_text(tip))
    }
}

/// The switch, as in Windows 11: on, off, or with the knob in the middle when only part of what it stands for is on.
/// `name` is what a screen reader calls it. Flipping it is up to the caller.
pub(super) fn switch(ui: &mut Ui, state: Option<bool>, name: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(40.0, by_look(20.0, 22.0)), Sense::click());
    let on = state == Some(true);
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, on, name));
    // by its name too: on another page, another switch has the same place and with it the same id
    let (id, to) = (resp.id.with(name), match state { Some(true) => 1.0, Some(false) => 0.0, None => 0.5 });
    if own() {
        let t = motion::spring(ui.ctx(), id, to, motion::QUICK, 0.004);
        let held = motion::part(ui.ctx(), id.with("held"), enabled && resp.is_pointer_button_down_on(), motion::QUICK);
        let p = ui.painter();
        // of the colour of what it is, not on its way there
        p.rect_filled(r, CornerRadius::same(11), if !enabled { TRACK() } else if on { ACCENT() } else { USED() });
        let knob = Rect::from_center_size(pos2(egui::lerp(r.left() + 11.0..=r.right() - 11.0, t), r.center().y), vec2(16.0, 16.0));
        // while it's held it's wider, towards the middle
        let more = 4.0 * held;
        let knob = Rect::from_min_max(knob.min - vec2(more * t, 0.0), knob.max + vec2(more * (1.0 - t), 0.0));
        p.add(egui::epaint::RectShape::filled(knob, CornerRadius::same(8), if on { on_accent(pal().dark) } else { Color32::WHITE }).with_round_to_pixels(false));
        if resp.has_focus() {
            p.rect_stroke(r.expand(3.0), CornerRadius::same(14), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
        }
        return resp;
    }
    let t = ui.ctx().animate_value_with_time(id, to, ui.style().animation_time);
    let partly = state.is_none();
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(10), if on { ACCENT() } else { CONTROL() });
    p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0_f32, if on || partly { ACCENT() } else { FAINT() }), StrokeKind::Inside);
    let x = egui::lerp(r.left() + 10.0..=r.right() - 10.0, t);
    p.circle_filled(pos2(x, r.center().y), if resp.hovered() && enabled { 7.0 } else { 6.0 }, if on { Color32::WHITE } else if partly { ACCENT() } else { DIM() });
    if resp.has_focus() {
        p.rect_stroke(r.expand(3.0), CornerRadius::same(13), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
    }
    resp
}

/// A switch with its name after it, for the Properties window.
pub(super) fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        let sw = switch(ui, Some(*on), label);
        let l = ui.add(egui::Label::new(label).sense(Sense::CLICK));
        let flip = sw.clicked() || l.clicked();
        if flip {
            *on = !*on;
        }
        flip
    })
    .inner
}

/// A row with a switch for one settings value (`key`, empty when no policy covers it): greyed out with the lock
/// when a policy fixes it, and a warning icon beside the switch when `warn` says it's on but not working.
pub(super) fn switch_row(ui: &mut Ui, indent: f32, on: &mut bool, key: &str, label: &str, tip: &str, warn: Option<&str>) -> bool {
    let fixed = !key.is_empty() && policy::is_fixed(key);
    let (name, sw) = row(ui, indent, label, None, tip, |ui| {
        let sw = ui.add_enabled_ui(!fixed, |ui| switch(ui, Some(*on), label)).inner;
        if fixed {
            managed_note(ui);
        }
        if let Some(w) = warn {
            warn_icon(ui, w);
        }
        sw
    });
    let flip = !fixed && (sw.clicked() || name.clicked());
    if flip {
        *on = !*on;
    }
    flip
}

/// What another setting makes of one, and which: the tooltip's lines for it.
pub(super) struct Forced {
    pub on: bool,
    pub why: String,
}

/// The settings that decide about another, each with what it's set to, as its tooltip says it.
pub(super) fn because(by: &[(&str, &str)]) -> String {
    let list = by.iter().map(|(name, value)| format!("- {name}: {value}")).collect::<Vec<_>>().join("\n");
    format!("{}\n{list}", tr("Decided by"))
}

/// A row with the explanation `tip`, as `add` draws it: greyed out while other settings decide about it, `why` before
/// the explanation then, and the tooltip on all of the row.
fn decided<R>(ui: &mut Ui, why: Option<&str>, tip: &str, add: impl FnOnce(&mut Ui, &str) -> R) -> R {
    let Some(why) = why else { return add(ui, tip) };
    let tip = if tip.is_empty() { why.to_string() } else { format!("{why}\n\n{tip}") };
    let r = ui.add_enabled_ui(false, |ui| add(ui, &tip));
    ui.interact(r.response.rect, r.response.id.with("why"), Sense::hover()).on_hover_text(tip);
    r.inner
}

impl Forced {
    /// Off because of the settings in `by` when `if_so`.
    pub(super) fn off(if_so: bool, by: &[(&str, &str)]) -> Option<Forced> {
        if_so.then(|| Forced { on: false, why: because(by) })
    }

    pub(super) fn on(if_so: bool, by: &[(&str, &str)]) -> Option<Forced> {
        if_so.then(|| Forced { on: true, why: because(by) })
    }
}

/// A switch other settings can decide about: while they do, it's greyed out and shows what's really in force, and its
/// tooltip which ones they are. The person's own choice stays as it is and counts again afterwards.
#[allow(clippy::too_many_arguments)]
pub(super) fn switch_row_if(ui: &mut Ui, indent: f32, forced: Option<Forced>, on: &mut bool, key: &str, label: &str, tip: &str, warn: Option<&str>) -> bool {
    let Some(f) = forced else { return switch_row(ui, indent, on, key, label, tip, warn) };
    let mut shown = f.on;
    decided(ui, Some(&f.why), tip, |ui, tip| switch_row(ui, indent, &mut shown, key, label, tip, None));
    false
}

/// A row with a dropdown for one settings value, greyed out with the lock when a policy fixes `key`. The field is as
/// wide as its longest choice, up to about half the row, the rest cut short with the whole choice in its tooltip.
/// Gives back the choice made.
#[allow(clippy::too_many_arguments)]
pub(super) fn dropdown_row(ui: &mut Ui, indent: f32, key: &str, label: &str, tip: &str, current: &str, items: &[(String, bool)], at: Option<usize>) -> Option<usize> {
    let fixed = !key.is_empty() && policy::is_fixed(key);
    let font = FontId::proportional(13.5);
    let longest = items.iter().map(|(l, _)| l.as_str()).chain([current]).map(|l| ui.fonts_mut(|f| f.layout_no_wrap(l.to_string(), font.clone(), TEXT()).size().x)).fold(0.0, f32::max);
    // what the name leaves, on one line, with the room for the lock and the gap
    let name_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(14.0), TEXT()).size().x);
    let room = ui.available_width() - indent - name_w - if fixed { 30.0 } else { 14.0 };
    let width = (longest + by_look(36.0, 44.0)).min(320.0).min(room).max(140.0);
    let mut picked = None;
    row(ui, indent, label, None, tip, |ui| {
        let enabled = ui.is_enabled() && !fixed;
        let (resp, p) = field_dropdown(ui, ("setting-dropdown", label), width, current, items, at, enabled);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label));
        picked = p;
        if fixed {
            managed_note(ui);
        }
        resp
    });
    picked
}

/// A button in the app's own look, an icon before its words when `glyph` is given.
pub(super) fn button(ui: &mut Ui, glyph: Option<&'static str>, label: &str, enabled: bool) -> Response {
    let text = match glyph {
        Some(g) => egui::RichText::new(format!("{}  {label}", ic(g))).font(icon_font(13.5)),
        None => egui::RichText::new(label).size(13.5),
    };
    let b = egui::Button::new(text.color(TEXT())).stroke(edge()).corner_radius(R_FIELD()).min_size(vec2(0.0, by_look(30.0, 32.0)));
    // on one line. Not by a style in a scope of its own, which takes the rest of the row, so the row would never wrap
    ui.add_enabled(enabled, chrome::Filled(b.wrap_mode(egui::TextWrapMode::Extend), CONTROL()))
}

/// Tooltip and note on anything a policy fixes.
pub(super) const MANAGED: &str = tx("Managed by your organization");

/// A small lock, saying in its tooltip that the setting or section beside it is managed.
pub(super) fn managed_note(ui: &mut Ui) {
    let _ = managed_lock(ui);
}

/// The same lock, to go in a row's control slot.
pub(super) fn managed_lock(ui: &mut Ui) -> Response {
    ui.label(egui::RichText::new(ic(I_LOCK)).font(icon_font(11.0)).color(DIM())).on_hover_text(tr(MANAGED))
}

/// A small icon whose tooltip says something worth acting on, such as a switch that's on but not working.
pub(super) fn warn_icon(ui: &mut Ui, tip: &str) {
    ui.label(egui::RichText::new(ic(I_INFO)).font(icon_font(13.0)).color(CAUTION())).on_hover_text(tip);
}

/// A few choices side by side, each as wide as its words, or all of them together `width`. `tips` explains them where
/// that's needed. Gives back the choice made.
pub(super) fn segments(ui: &mut Ui, options: &[&str], tips: &[&str], at: usize, width: Option<f32>) -> (Response, Option<usize>) {
    let font = FontId::proportional(13.0);
    let mut widths: Vec<f32> = options.iter().map(|o| ui.fonts_mut(|f| f.layout_no_wrap(o.to_string(), font.clone(), TEXT()).size().x) + 26.0).collect();
    if let Some(w) = width {
        widths.fill((w - 4.0) / options.len() as f32);
    }
    let enabled = ui.is_enabled();
    let mut picked = None;
    let high = by_look(26.0, 28.0);
    let (r, resp) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 4.0, high + 4.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(by_look(7, 16)), WELL());
    let below = ui.painter().add(egui::Shape::Noop);
    if own() {
        // the tile runs to the one that's chosen
        let from: f32 = widths[..at].iter().sum();
        let id = resp.id.with(options);
        let run = |what: &str, to: f32| motion::spring(ui.ctx(), id.with(what), to, motion::MOVE, 0.1);
        let tile = Rect::from_min_size(pos2(r.left() + 2.0 + run("x", from), r.top() + 2.0), vec2(run("w", widths[at]), high));
        ui.painter().rect_filled(tile, CornerRadius::same(14), KNOB());
    } else {
        ui.painter().rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
    }
    let mut x = r.left() + 2.0;
    for (i, (o, w)) in options.iter().zip(&widths).enumerate() {
        let part = Rect::from_min_size(pos2(x, r.top() + 2.0), vec2(*w, high));
        x += w;
        let one = ui.interact(part, resp.id.with(i), Sense::click());
        one.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, i == at, *o));
        if own() {
            // below the tile, which comes over it
            if one.hovered() {
                ui.painter().set(below, egui::Shape::rect_filled(part, CornerRadius::same(14), HOVER().gamma_multiply(0.7)));
            }
        } else if i == at {
            ui.painter().rect_filled(part, CornerRadius::same(R_BUTTON()), CONTROL());
            ui.painter().rect_stroke(part, CornerRadius::same(R_BUTTON()), edge(), StrokeKind::Inside);
        } else if one.hovered() {
            ui.painter().rect_filled(part, CornerRadius::same(R_BUTTON()), HOVER());
        }
        if one.has_focus() {
            ui.painter().rect_stroke(part.expand(1.0), CornerRadius::same(by_look(6, 15)), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
        }
        ui.painter().text(part.center(), Align2::CENTER_CENTER, o, font.clone(), if i == at { TEXT() } else { DIM() });
        if one.clicked() && i != at {
            picked = Some(i);
        }
        if let Some(tip) = tips.get(i).filter(|t| !t.is_empty()) {
            one.on_hover_text(*tip);
        }
    }
    (resp, picked)
}

/// A row with a few choices side by side, for one settings value: a dropdown where they don't fit. Gives back the choice.
pub(super) fn choice_row(ui: &mut Ui, key: &str, label: &str, tip: &str, options: &[&str], at: usize) -> Option<usize> {
    let font = FontId::proportional(13.0);
    let total: f32 = options.iter().map(|o| ui.fonts_mut(|f| f.layout_no_wrap(o.to_string(), font.clone(), TEXT()).size().x) + 26.0).sum::<f32>() + 4.0;
    let name_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(14.0), TEXT()).size().x);
    if total + name_w + 50.0 > ui.available_width() {
        let items: Vec<(String, bool)> = options.iter().map(|o| (o.to_string(), true)).collect();
        return dropdown_row(ui, 0.0, key, label, tip, options[at], &items, Some(at));
    }
    let fixed = policy::is_fixed(key);
    let mut picked = None;
    row(ui, 0.0, label, None, tip, |ui| {
        let resp;
        (resp, picked) = ui.add_enabled_ui(!fixed, |ui| segments(ui, options, &[], at, None)).inner;
        if fixed {
            managed_note(ui);
        }
        resp
    });
    picked
}

/// Keys that change what has the keyboard, which egui would otherwise take to go on to the next thing.
pub(super) fn keep_arrows(resp: &Response, keys: egui::EventFilter) {
    resp.ctx.memory_mut(|m| m.set_focus_lock_filter(resp.id, keys));
}

/// A row with a slider from 0 to 100 %, in steps of five. Whether it was moved.
fn percent_row(ui: &mut Ui, indent: f32, value: &mut u16, key: &str, label: &str, tip: &str, warn: Option<&str>) -> bool {
    let fixed = policy::is_fixed(key);
    let before = *value;
    row(ui, indent, label, None, tip, |ui| {
        let free = ui.is_enabled() && !fixed;
        let (r, resp) = ui.allocate_exact_size(vec2(172.0, 30.0), if free { Sense::click_and_drag() } else { Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::slider(free, f64::from(*value), label));
        let line = r.shrink2(vec2(8.0, 0.0));
        if resp.has_focus() {
            ui.painter().rect_stroke(r, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
            keep_arrows(&resp, egui::EventFilter { horizontal_arrows: true, ..Default::default() });
            let by = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
            *value = (i32::from(*value) + 5 * by).clamp(0, 100) as u16;
        }
        if let (true, Some(m)) = (resp.dragged() || resp.clicked(), resp.interact_pointer_pos()) {
            *value = ((m.x - line.left()) / line.width() * 20.0).round().clamp(0.0, 20.0) as u16 * 5;
        }
        let (x, y) = (line.left() + line.width() * f32::from(*value) / 100.0, r.center().y);
        let (p, col) = (ui.painter(), if free { ACCENT() } else { OFF() });
        p.rect_filled(Rect::from_x_y_ranges(line.x_range(), y - 1.5..=y + 1.5), CornerRadius::same(2), by_look(FAINT(), TRACK()));
        p.rect_filled(Rect::from_x_y_ranges(line.left()..=x, y - 1.5..=y + 1.5), CornerRadius::same(2), col);
        p.circle_filled(pos2(x, y), if resp.hovered() || resp.dragged() { 8.0 } else { 7.0 }, col);
        let (r, _) = ui.allocate_exact_size(vec2(48.0, 30.0), Sense::hover());
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, format!("{value} %"), FontId::proportional(13.0), DIM());
        if fixed {
            managed_note(ui);
        }
        if let Some(w) = warn {
            warn_icon(ui, w);
        }
        resp
    });
    *value != before
}

/// A choice shown as a small window: `w` wide, with `name` under it.
fn window_tile(ui: &mut Ui, w: f32, name: &str, selected: bool, draw: impl FnOnce(&egui::Painter, Rect)) -> Response {
    if own() {
        // the picture itself is what's chosen, with a ring around it
        let pic = vec2(w - 8.0, ((w - 8.0) * 0.59).round());
        let (r, resp) = choice_tile(ui, vec2(w, pic.y + 38.0), name, selected);
        draw(ui.painter(), Rect::from_min_size(r.min + vec2(4.0, 4.0), pic));
        return resp;
    }
    let pic = vec2(w - 20.0, ((w - 20.0) * 0.52).round());
    let (r, resp) = choice_tile(ui, vec2(w, pic.y + 42.0), name, selected);
    // greyed out with everything else that can't be used
    draw(ui.painter(), Rect::from_min_size(r.min + vec2(10.0, 10.0), pic));
    resp
}

impl App {
    pub(super) fn set_titlebar(&mut self) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.settings.title_custom));
        // re-apply the size so Windows recomputes the client area around the new frame
        if let Some(r) = self.ctx.input(|i| i.viewport().inner_rect) {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(r.size()));
        }
        self.save_settings();
    }

    /// With "Follow Windows" / the Windows accent, pick up changes made in Windows Settings
    /// while the app is running (checked every two seconds; two registry reads).
    pub(super) fn follow_windows_theme(&mut self, ctx: &egui::Context) {
        // whether things move is in egui's style too
        motion::choose(&self.settings.animations);
        if motion::still() != (ctx.global_style().scroll_animation == egui::style::ScrollAnimation::none()) {
            apply(ctx, pal());
        }
        if self.settings.theme != 0 && self.settings.accent < ACCENTS.len() && !self.settings.follows_windows() {
            return;
        }
        if !COLOURS_CHANGED.swap(false, Ordering::Relaxed) {
            return;
        }
        let p = self.settings.palette();
        let cur = pal();
        if p.accent != cur.accent || p.dark != cur.dark {
            if p.dark != cur.dark {
                self.forget_system_icons();
            }
            apply(ctx, p);
            self.set_backdrop();
        }
    }

    /// The two looks, each applied in one go: they set the settings on these pages and the search box's buttons as if
    /// changed by hand, and nothing remembers which was applied. The one everything matches now is marked.
    fn looks(&mut self, ui: &mut Ui) {
        let what = if cfg!(windows) {
            tr("Sets the colours, lines, Mica, row height, icons and the search box's buttons the way Windows Explorer has them, or the way Daleris looks on its own. Each stays yours to change afterwards.")
        } else {
            tr("Sets the colours, lines, row height and the search box's buttons the way Windows Explorer has them, or the way Daleris looks on its own. Each stays yours to change afterwards.")
        };
        section_title(ui, tr("Look"), what, false);
        let managed = super::LOOKS.iter().any(|(k, ..)| policy::is_fixed(k));
        let tip = if managed { format!("{what}\n\n{}\n{}", tr(MANAGED), tr("What your organization manages stays as it is.")) } else { what.to_string() };
        let p = pal();
        // on Windows it follows Windows, and elsewhere what's chosen
        let (dark, accent) = if cfg!(windows) { (system_dark(), system_accent().unwrap_or(ACCENTS[0].1)) } else { (p.dark, p.accent) };
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        let mut chosen = None;
        tiles(ui, 2, 180.0, 260.0, |ui, i, w| {
            let explorer = i == 0;
            let palette = if explorer { Palette::explorer(dark, accent) } else { Palette::new(p.dark, p.accent) };
            let name = if explorer { tr("Windows Explorer") } else { "Daleris" }; // i18n-ignore: the app's name
            let r = window_tile(ui, w, name, self.settings.has_look(explorer), |p, r| miniatures::window(p, r, miniatures::Mini { palette, tabs: true, dots: false, buttons: buttons.clone() }));
            if r.on_hover_text(&tip).clicked() {
                chosen = Some(explorer);
            }
        });
        ui.add_space(BETWEEN - 12.0);
        if let Some(explorer) = chosen {
            self.settings.apply_look(explorer);
            self.settings.off_if_hidden();
            self.refilter_tabs();
            self.apply_theme();
        }
    }

    /// Which language Daleris shows its text in. Each language is named in itself, so anyone can find their own.
    fn language_row(&mut self, ui: &mut Ui) {
        let system = crate::i18n::CHOICES.iter().find(|(c, _)| *c == crate::i18n::system().code()).map_or("", |(_, n)| *n);
        let name = |code: &str| match crate::i18n::CHOICES.iter().find(|(c, _)| *c == code) {
            Some(("system", _)) | None => format!("{} ({system})", if cfg!(windows) { tr("Same as Windows") } else { tr("Same as the system") }),
            Some((_, n)) => n.to_string(),
        };
        let items: Vec<(String, bool)> = crate::i18n::CHOICES.iter().map(|(code, _)| (name(code), true)).collect();
        let at = crate::i18n::CHOICES.iter().position(|(c, _)| *c == self.settings.language);
        let tip = tr("The language Daleris shows its text in. What Windows shows in it, such as the menus apps add, stays in Windows's language.");
        if let Some(i) = dropdown_row(ui, 0.0, "language", tr("Language"), tip, &name(&self.settings.language), &items, at) {
            self.settings.language = crate::i18n::CHOICES[i].0.into();
            self.save_settings();
        }
    }

    /// Explorer's lines, and what's behind the window.
    fn window_rows(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        let mut changed = switch_row(ui, 0.0, &mut s.explorer_lines, "explorer_lines", tr("Explorer's lines"), tr("Explorer's lines between the panes and around the tab in front"), None);
        // one or the other: the window's own colour, Mica (Windows 11 only), or whatever is behind the window
        let (mica, fixed) = (shell::has_mica(), policy::is_fixed("window_clear"));
        let mut kinds = vec![tr("Solid")];
        kinds.extend(mica.then_some("Mica")); // i18n-ignore: Windows's name for it
        // not where the administrator has it at none
        kinds.extend((!fixed || s.window_clear > 0).then(|| tr("See-through")));
        let at = if s.window_clear > 0 { kinds.len() - 1 } else { usize::from(mica && s.explorer_mica) };
        let key = if fixed && s.window_clear > 0 { "window_clear" } else { "explorer_mica" };
        if let Some(i) = choice_row(ui, key, tr("Window background"), tr("What's behind everything in the window: a colour, or what shows through it"), &kinds, at) {
            s.window_clear = if kinds[i] == tr("See-through") { 50 } else { 0 };
            if s.window_clear == 0 {
                s.explorer_mica = kinds[i] == "Mica"; // i18n-ignore: as above
            }
            changed = true;
        }
        // the window has to be made for it when it opens
        let late = (at > 0 && !crate::theme::can_see_through()).then(|| tr("Takes effect when Daleris starts again."));
        let by = [(tr("Window background"), kinds[at])];
        if mica {
            changed |= switch_row_if(ui, SUB, Forced::off(!s.wants_mica(), &by), &mut s.explorer_mica_bar, "explorer_mica_bar", tr("Through the tab in front too"), tr("A little of it through the tab in front and the address bar"), late);
        }
        let why = (s.window_clear == 0).then(|| because(&by));
        let mut clear = s.window_clear;
        let tip = tr("How much of what's behind the window shows through it");
        if decided(ui, why.as_deref(), tip, |ui, tip| percent_row(ui, SUB, &mut clear, "window_clear", tr("Transparency"), tip, late.filter(|_| s.window_clear > 0))) {
            // none of it would be another background
            s.window_clear = clear.max(5);
            changed = true;
        }
        if shell::can_frost() {
            changed |= switch_row_if(ui, SUB, Forced::off(s.window_clear == 0, &by), &mut s.window_frost, "window_frost", tr("Frosted glass"), tr("Blurs what's behind the window"), None);
        }
        let system = if cfg!(windows) { tr("Same as Windows") } else { tr("Same as the system") };
        let at = motion::CHOICES.iter().position(|c| *c == s.animations).unwrap_or(0);
        if let Some(i) = choice_row(ui, "animations", tr("Animations"), tr("Whether tabs, menus and sheets move to their places or are there at once"), &[system, tr("On"), tr("Off")], at) {
            s.animations = motion::CHOICES[i].into();
            changed = true;
        }
        if changed {
            self.apply_theme();
        }
    }

    /// Windows draws some of its icons for the light or the dark theme: when that changes, they're fetched again.
    pub(super) fn forget_system_icons(&mut self) {
        self.icons.retain(|k, _| !super::is_system_icon_key(k));
        self.icon_retry.clear();
        self.icon_asked.clear();
    }

    /// What Windows puts behind the window, tinted for the theme, when the window was made for it.
    pub(super) fn set_backdrop(&self) {
        #[cfg(windows)]
        if self.hwnd != 0 && crate::theme::can_see_through() {
            let s = &self.settings;
            let behind = if s.wants_mica() {
                shell::Behind::Mica
            } else if s.window_clear > 0 && s.window_frost {
                shell::Behind::Frost
            } else {
                shell::Behind::Nothing
            };
            shell::set_backdrop(self.hwnd, behind, pal().dark);
        }
    }

    pub(super) fn apply_theme(&mut self) {
        let p = self.settings.palette();
        if p.dark != pal().dark {
            self.forget_system_icons();
        }
        apply(&self.ctx, p);
        self.set_backdrop();
        self.save_settings();
    }

    pub(super) fn settings_ui(&mut self, ui: &mut Ui, t: &mut Tab) {
        self.settings_nav(ui, t);
        self.settings_body(ui, t);
    }

    /// The list of pages, in Daleris's own look a sheet where the sidebar is.
    pub(super) fn settings_nav(&mut self, ui: &mut Ui, t: &mut Tab) {
        // as wide as the longest page name in the language shown, and no narrower than it was
        let longest = pages().map(|(_, _, _, l)| ui.fonts_mut(|f| f.layout_no_wrap(tr(l).to_string(), FontId::proportional(14.0), TEXT()).size().x)).fold(0.0, f32::max);
        let full = by_look((longest + 38.0 + 16.0 + 8.0 + 14.0).max(224.0), (longest + 38.0 + 16.0 + 16.0 + 14.0).max(228.0).round());
        // too little room for the pages beside it: the list shows only its icons, each named in its tooltip
        let icons_only = ui.available_width() - full < 520.0;
        egui::Panel::left("settings_nav")
            .resizable(false)
            .exact_size(if icons_only { by_look(60.0, 72.0) } else { full })
            .frame(if own() { shapes::side_sheet(egui::Margin { left: 8, right: 0, top: 8, bottom: 8 }) } else { egui::Frame::new().fill(BACK()).inner_margin(egui::Margin { left: if icons_only { 8 } else { 16 }, right: 8, top: 14, bottom: 12 }) })
            .show_separator_line(false)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("settings-pages").auto_shrink(!own()).show(ui, |ui| {
                    // the bar has a place of its own beside the pages
                    ui.set_max_width(ui.available_width() - by_look(0.0, 8.0));
                    let turned = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_insert_with(egui::Id::unique("settings-nav-at"), || None), Some(self.settings_page))) != Some(self.settings_page);
                    ui.spacing_mut().item_spacing.y = by_look(2.0, 0.0);
                    let mut group = None;
                    for (n, p, g, label) in pages() {
                        if group.replace(n) != Some(n) {
                            // with only the icons there's no room for the title: a line parts the groups
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if icons_only { 13.0 } else if n > 0 { by_look(34.0, 42.0) } else { by_look(22.0, 28.0) }), Sense::hover());
                            if !icons_only {
                                ui.painter().text(r.left_bottom() + vec2(12.0, by_look(-5.0, -9.0)), Align2::LEFT_BOTTOM, tr(PAGES[n].0), FontId::proportional(12.0), DIM());
                            } else if n > 0 {
                                ui.painter().hline(r.shrink2(vec2(8.0, 0.0)).x_range(), r.center().y, Stroke::new(1.0_f32, LINE()));
                            }
                        }
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), by_look(34.0, 32.0)), Sense::click());
                        let active = self.settings_page == p && t.query.trim().is_empty();
                        if active && turned {
                            ui.scroll_to_rect(r, None);
                        }
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, tr(label)));
                        if own() {
                            shapes::place(ui, r, egui::Id::unique(("settings-nav", p as u8)), resp.hovered(), active);
                        } else if active {
                            ui.painter().rect_filled(r, CornerRadius::same(R_PART()), HOVER());
                            ui.painter().rect_filled(Rect::from_min_size(r.left_top() + vec2(0.0, 9.0), vec2(3.0, 16.0)), CornerRadius::same(2), ACCENT());
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, CornerRadius::same(R_PART()), HOVER().gamma_multiply(0.6));
                        }
                        if resp.has_focus() {
                            ui.painter().rect_stroke(r, CornerRadius::same(R_PART()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
                        }
                        let col = if active { TEXT() } else { DIM() };
                        let resp = if icons_only {
                            command(ui.painter(), r.center(), g, 15.0, col, true);
                            resp.on_hover_text(tr(label))
                        } else {
                            command(ui.painter(), r.left_center() + vec2(by_look(20.0, 18.0), 0.0), g, 14.5, col, true);
                            ui.painter().text(r.left_center() + vec2(by_look(40.0, 36.0), 0.0), Align2::LEFT_CENTER, tr(label), FontId::proportional(by_look(14.0, 13.5)), TEXT());
                            resp
                        };
                        if resp.clicked() {
                            self.settings_page = p;
                            t.query.clear();
                        }
                    }
                });
            });
    }

    pub(super) fn settings_body(&mut self, ui: &mut Ui, t: &mut Tab) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(by_look(BACK(), Color32::TRANSPARENT)).inner_margin(egui::Margin { left: 24, right: 12, top: 14, bottom: 0 })).show(ui, |ui| {
            // each page scrolls on its own, and opens where it was left
            let query = t.query.trim().to_lowercase();
            if query.is_empty() {
                self.settings_index.clear();
            } else if self.settings_index.is_empty() {
                self.gather_settings(ui);
            }
            egui::ScrollArea::vertical().id_salt(if query.is_empty() { self.settings_page as u8 } else { u8::MAX }).auto_shrink([false, false]).show(ui, |ui| {
                // cap the width on very wide windows; never wider than what's visible, with room kept for the scroll
                // bar, which floats over the right edge
                // a page that was just opened comes up a little
                let came = motion::spring_from(ui.ctx(), egui::Id::unique(("settings-page", self.settings_page as u8, query.is_empty())), 0.0, 1.0, 0.16, 0.004);
                ui.multiply_opacity(came);
                let start = ui.painter().add(egui::Shape::Noop);
                let w = (ui.available_width() - 14.0).min(860.0);
                ui.set_max_width(w);
                // in a narrow window long labels take a second line rather than push the page past the edge
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                // text fields look like the file dialog's and the dropdowns: raised, with a line around them
                let v = ui.visuals_mut();
                v.extreme_bg_color = CONTROL();
                v.widgets.inactive.bg_stroke = edge();
                if own() {
                    v.extreme_bg_color = WELL();
                }
                v.widgets.hovered.bg_stroke = if own() { Stroke::NONE } else { Stroke::new(1.0_f32, DIM()) };
                if query.is_empty() {
                    self.settings_page_ui(ui, self.settings_page);
                } else {
                    self.settings_found(ui, t, &query);
                }
                ui.add_space(20.0);
                motion::lower(ui.ctx(), ui.layer_id(), start, 6.0 * (1.0 - came), None);
            });
        });
    }

    /// Draws the pages out of sight once, so that the search box knows every setting there is here, in the language
    /// shown. The editors only by their names: what's in them is the person's.
    fn gather_settings(&mut self, ui: &mut Ui) {
        let mut out = Vec::new();
        for (_, page, _, name) in pages() {
            let name = tr(name).to_string();
            out.push(Hit { page, section: String::new(), text: name.to_lowercase(), name });
            if matches!(page, Page::Sidebar | Page::Ribbon | Page::ContextMenu | Page::History) {
                continue;
            }
            ui.data_mut(|d| {
                d.insert_temp(section_id(), String::new());
                d.insert_temp(gather_id(), Gather { found: Vec::new() });
            });
            let mut hidden = ui.new_child(egui::UiBuilder::new().id_salt(("gather", page as u8)).max_rect(Rect::from_min_size(ui.max_rect().min, vec2(700.0, 4000.0))).invisible());
            self.settings_page_ui(&mut hidden, page);
            let found = ui.data_mut(|d| d.remove_temp::<Gather>(gather_id())).map_or(Vec::new(), |g| g.found);
            out.extend(found.into_iter().map(|(section, name, tip)| Hit { page, text: format!("{name} {section} {tip}").to_lowercase(), section, name }));
        }
        for (page, section, name) in [(Page::History, "", tr("Remember addresses and searches")), (Page::Ribbon, "", tr("Commands in colour")), (Page::ContextMenu, "", tr("Your own commands"))] {
            out.push(Hit { page, section: section.into(), text: name.to_lowercase(), name: name.into() });
        }
        self.settings_index = out;
    }

    /// What the search box finds in Settings, those with it in their name first. Each goes to where the setting is.
    fn settings_found(&mut self, ui: &mut Ui, t: &mut Tab, query: &str) {
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<&Hit> = self.settings_index.iter().filter(|h| words.iter().all(|w| h.text.contains(w))).collect();
        hits.sort_by_key(|h| {
            let name = h.name.to_lowercase();
            if name.starts_with(query) { 0 } else if words.iter().all(|w| name.contains(w)) { 1 } else { 2 }
        });
        let mut seen: HashSet<(u8, &str, &str)> = HashSet::new();
        hits.retain(|h| seen.insert((h.page as u8, &h.section, &h.name)));
        page_title(ui, tr("Search results"), "", false);
        if hits.is_empty() {
            ui.label(egui::RichText::new(tr("No setting has that in its name or description.")).color(DIM()));
            return;
        }
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let mut go = None;
        group(ui, |ui| {
            for (n, h) in hits.iter().take(40).enumerate() {
                let (_, _, glyph, page) = pages().find(|(_, p, ..)| *p == h.page).unwrap_or((0, h.page, I_SETTINGS, ""));
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &h.name));
                if n > 0 && !own() {
                    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0_f32, LINE()));
                }
                let lit = r.expand2(vec2(10.0, -2.0));
                if resp.hovered() {
                    ui.painter().rect_filled(lit, CornerRadius::same(R_BUTTON()), HOVER());
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(lit, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
                }
                command(ui.painter(), pos2(r.left() + 10.0, r.center().y), glyph, 15.0, DIM(), true);
                let place = if h.section.is_empty() || h.section == h.name { tr(page).to_string() } else { format!("{} > {}", tr(page), h.section) };
                let own_page = h.name == tr(page);
                let name = truncated(ui, &h.name, FontId::proportional(14.0), TEXT(), r.width() - 60.0);
                let y = if own_page { r.center().y } else { r.top() + 16.0 };
                ui.painter().galley(pos2(r.left() + 34.0, y - name.size().y / 2.0), name, TEXT());
                if !own_page {
                    let under = truncated(ui, &place, FontId::proportional(12.0), DIM(), r.width() - 60.0);
                    ui.painter().galley(pos2(r.left() + 34.0, r.top() + 33.0 - under.size().y / 2.0), under, DIM());
                }
                if resp.clicked() || (enter && n == 0 && !ui.ctx().memory(|m| m.focused().is_some())) {
                    go = Some((h.page, Target { section: h.section.clone(), name: h.name.clone(), since: None }));
                }
            }
        });
        if let Some((page, target)) = go {
            self.settings_page = page;
            t.query.clear();
            ui.data_mut(|d| d.insert_temp(target_id(), target));
        }
    }

    fn settings_page_ui(&mut self, ui: &mut Ui, page: Page) {
        ui.data_mut(|d| d.insert_temp(section_id(), String::new()));
        let title = pages().find(|(_, p, ..)| *p == page).map_or("", |(_, _, _, l)| tr(l));
        // what a policy fixes has its lock beside it, which says so when pointed at
        match page {
            Page::Sidebar => self.page_sidebar(ui, title),
            Page::Ribbon => self.page_ribbon(ui, title),
            Page::Explorer => self.page_explorer(ui, title),
            Page::ContextMenu => {
                page_title(ui, title, tr("Your menu as it will look. Drag items to where you want them, into \"Show more options\" or to \"Not shown\". What Windows and installed apps add (7-Zip, Git, VS Code, Photos…) is here too. Dividers can be moved and removed as well, and \"Add\" has new ones, and groups to put items in. With the keyboard, Ctrl with the up and down arrows moves what has the focus, and Delete hides it."), policy::current().menu_locked());
                self.menu_editor(ui);
            }
            Page::Shortcuts => {
                page_title(ui, title, tr("Click a key to press another for it, or + for one more. While a text field has the keyboard, the keys for writing are its own."), false);
                self.page_shortcuts(ui);
            }
            _ => {
                page_title(ui, title, "", false);
                match page {
                    Page::General => self.page_general(ui),
                    Page::Appearance => self.page_appearance(ui),
                    Page::Icons => self.page_icons(ui),
                    Page::Files => self.page_files(ui),
                    Page::Search => self.page_search(ui),
                    Page::History => self.page_history(ui),
                    Page::Downloads => self.page_downloads(ui),
                    Page::Git => self.page_git(ui),
                    _ => {
                        self.about_card(ui);
                        ui.add_space(BETWEEN);
                        self.updates_card(ui);
                        ui.add_space(BETWEEN);
                        self.storage_card(ui);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ general

    /// The language, tabs or windows, what a start and a new tab open, and what opens in what.
    fn page_general(&mut self, ui: &mut Ui) {
        group(ui, |ui| self.language_row(ui));
        ui.add_space(BETWEEN);

        let mut ch = false;
        section_title(ui, tr("Tabs and windows"), "", policy::is_fixed("no_tabs"));
        let was = self.settings.no_tabs;
        let dots = miniatures::mac_buttons(self.settings.title_custom);
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        ui.add_enabled_ui(!policy::is_fixed("no_tabs"), |ui| {
            tiles(ui, 2, 180.0, 260.0, |ui, i, w| {
                let none = i == 1;
                let (name, tip) = if none { (tr("No tabs"), tr("Every folder opens in a window of its own, and the title bar shows its name where the tabs were.")) } else { (tr("Tabs"), "") };
                let r = window_tile(ui, w, name, was == none, |p, r| {
                    let look = |tabs| miniatures::Mini { palette: pal(), tabs, dots, buttons: buttons.clone() };
                    if none {
                        // two windows, one over the other
                        let part = r.size() * 0.8;
                        miniatures::window(p, Rect::from_min_size(r.max - part, part), look(false));
                        miniatures::window(p, Rect::from_min_size(r.min, part), look(false));
                    } else {
                        miniatures::window(p, r, look(true));
                    }
                });
                let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
                if r.clicked() {
                    self.settings.no_tabs = none;
                }
            });
        });
        if was != self.settings.no_tabs {
            ch = true;
            if self.settings.no_tabs {
                self.acts.push(Act::TabsToWindows);
            }
        }
        let tabs = !self.settings.no_tabs;
        group(ui, |ui| {
            let reopen = if tabs { tr("Reopen my tabs when Daleris starts") } else { tr("Reopen the last folder when Daleris starts") };
            ch |= switch_row(ui, 0.0, &mut self.settings.restore_tabs, "restore_tabs2", reopen, "", None);
            // a chosen folder by its name, its whole path in the tooltip, so a long one still fits; choosing that
            // last item always asks for a folder
            let now = self.settings.new_tab.clone();
            let kinds = ["thispc", "home", "same"];
            let folder = !kinds.contains(&now.as_str());
            let folder_name = if folder { Path::new(&now).file_name().map_or(now.clone(), |n| n.to_string_lossy().into_owned()) } else { tr("A folder…").into() };
            let mut items: Vec<(String, bool)> = [tr("This PC"), tr("Home"), tr("The current tab's folder")].iter().map(|l| (l.to_string(), true)).collect();
            items.push((folder_name, true));
            let at = kinds.iter().position(|k| *k == now).unwrap_or(3);
            let mut tip = match self.keys.text("sametab") {
                k if k.is_empty() => tr("The + button with Shift opens the same folder as the tab in front, whatever is set here.").to_string(),
                k => trf!("The + button with Shift and {keys} open the same folder as the tab in front, whatever is set here.", keys = k),
            };
            if folder {
                tip = format!("{now}\n\n{tip}");
            }
            let why = because(&[(tr("Tabs and windows"), tr("No tabs"))]);
            let shown = if tabs { items[at].0.clone() } else { tr("No tabs").to_string() };
            let picked = decided(ui, (!tabs).then_some(why.as_str()), &tip, |ui, tip| dropdown_row(ui, 0.0, "new_tab", tr("New tabs open"), tip, &shown, &items, tabs.then_some(at)));
            if let Some(i) = picked {
                if let Some(k) = kinds.get(i) {
                    self.settings.new_tab = k.to_string();
                    ch = true;
                } else {
                    self.pick_folder(|app, p| {
                        app.settings.new_tab = p.to_string_lossy().into_owned();
                        app.save_settings();
                    });
                }
            }
            // Windows opens a drive that was just connected as a folder, which comes here with "Open folders in Daleris"
            if cfg!(windows) {
                // without tabs it always does
                let forced = Forced::on(!tabs, &[(tr("Tabs and windows"), tr("No tabs"))]);
                ch |= switch_row_if(ui, 0.0, forced, &mut self.settings.start_new_window, "start_new_window", tr("Open a new window on each start"), tr("Starting Daleris again opens a new window (off: a new tab in the open window)"), None);
                let (drives, drives_tip) = if tabs {
                    (tr("Open new drives in a tab"), tr("Open a tab for a drive when it's connected, such as a USB stick"))
                } else {
                    (tr("Open new drives in a window"), tr("Open a window for a drive when it's connected, such as a USB stick"))
                };
                ch |= switch_row(ui, 0.0, &mut self.settings.open_new_drives, "open_new_drives", drives, drives_tip, None);
            }
        });
        ui.add_space(BETWEEN);

        section(ui, tr("Opening files"), "", |ui| {
            ch |= switch_row(ui, 0.0, &mut self.settings.open_archives, "open_archives", tr("Open archives like folders"), tr("ZIP, 7z, RAR and tar files show what's in them here, without being extracted."), None);
            if shell::HAS_NATIVE_PROPERTIES {
                ch |= switch_row(ui, 0.0, &mut self.settings.native_props, "native_props", tr("Windows Properties dialog"), tr("Use the Windows Properties dialog instead of Daleris's"), None);
            }
        });
        section_title(ui, tr("File transfers"), tr("Copying, moving, deleting and compressing. They go on by themselves, whatever happens to the window they were started from."), policy::is_fixed("transfer_window"));
        let bar = self.settings.transfer_bar && !self.settings.activity;
        ui.add_enabled_ui(!policy::is_fixed("transfer_window"), |ui| {
            tiles(ui, policy::PLACES.len(), (ui.available_width() / 3.6).max(130.0), 300.0, |ui, i, w| {
                let place = policy::PLACES[i];
                let (name, tip) = match place {
                    "float" => (tr("Floating"), tr("Comes up in the middle of the screen, and stays where you put it.")),
                    "top_left" => (tr("Top left"), ""),
                    "top_right" => (tr("Top right"), ""),
                    "bottom_left" => (tr("Bottom left"), ""),
                    "bottom_right" => (tr("Bottom right"), ""),
                    _ => (tr("No window"), tr("One still comes up when something needs an answer, such as a name that's taken.")),
                };
                let r = window_tile(ui, w, name, self.settings.transfer_window == place, |p, r| miniatures::screen(p, r, place, bar));
                let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
                if r.clicked() {
                    self.settings.transfer_window = place.into();
                    ch = true;
                }
            });
        });
        group(ui, |ui| {
            let center = tr("Activity beside the search box");
            ch |= switch_row(ui, 0.0, &mut self.settings.activity, "activity", center, tr("What's running and what happened: files, downloads and Git. Off, progress is in the bottom bar."), None);
            let forced = Forced::off(self.settings.activity, &[(center, tr("On"))]);
            ch |= switch_row_if(ui, 0.0, forced, &mut self.settings.transfer_bar, "transfer_bar", tr("Progress in the bottom bar"), tr("In every Daleris window, whichever one started them. A click shows their window. Downloads are there too, and a click on those shows the list."), None);
        });
        ui.add_space(BETWEEN);
        section(ui, tr("Network"), "", |ui| {
            let share_tip = format!(
                "{}\n\n{}",
                tr("On network shares, let other people's Daleris see what you copy, move, delete and have open"),
                tr("Daleris leaves a small hidden note in the folder, with your name and your Windows account picture, and removes it when it's done. Notes from others show the same way.")
            );
            ch |= switch_row(ui, 0.0, &mut self.settings.share_marks, "share_marks", tr("Show your activity on network shares"), &share_tip, None);
        });
        if ch {
            self.save_settings();
        }
    }

    // ------------------------------------------------------------------ appearance

    fn page_appearance(&mut self, ui: &mut Ui) {
        self.looks(ui);
        // on Windows, Explorer's colours follow it, so there's nothing to choose while they're on
        let explorer = self.settings.follows_windows();
        let why = if explorer { because(&[(tr("Explorer's colours"), tr("On"))]) } else { tr(MANAGED).to_string() };
        section_title(ui, tr("Theme"), "", policy::is_fixed("theme"));
        let accent = self.settings.palette().accent;
        let dots = miniatures::mac_buttons(self.settings.title_custom);
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        ui.add_enabled_ui(!policy::is_fixed("theme") && !explorer, |ui| {
            tiles(ui, 3, 130.0, 300.0, |ui, i, w| {
                let name = [if cfg!(windows) { tr("Follow Windows") } else { tr("Follow system") }, tr("Dark"), tr("Light")][i];
                let chosen = if explorer { 0 } else { self.settings.theme as usize };
                let r = window_tile(ui, w, name, chosen == i, |p, r| {
                    let mini = |dark| miniatures::Mini { palette: Palette::new(dark, accent), tabs: true, dots, buttons: buttons.clone() };
                    if i == 0 {
                        // half of each, as it can be either
                        miniatures::window(p, r, mini(false));
                        let half = Rect::from_min_max(pos2(r.center().x, r.top()), r.max);
                        miniatures::window(&p.with_clip_rect(half.intersect(p.clip_rect())), r, mini(true));
                    } else {
                        miniatures::window(p, r, mini(i == 1));
                    }
                });
                if r.clicked() {
                    self.settings.theme = i as u8;
                    self.apply_theme();
                }
            });
        })
        .response
        .on_disabled_hover_text(&why);
        group(ui, |ui| {
            let tip = if cfg!(windows) { tr("Explorer's colours, following Windows's light or dark mode and accent") } else { tr("The colours Windows Explorer has, light or dark as the theme is") };
            if switch_row(ui, 0.0, &mut self.settings.explorer_colours, "explorer_colours", tr("Explorer's colours"), tip, None) {
                self.apply_theme();
            }
            self.accent_row(ui, explorer);
            self.window_rows(ui);
        });
        ui.add_space(BETWEEN);

        section_title(ui, tr("Title bar"), tr("The bar with the tabs at the top of the window."), false);
        self.title_preview(ui);
        ui.add_space(12.0);
        group(ui, |ui| {
            let own_tip = if cfg!(windows) { tr("Use the Daleris title bar (off = standard Windows title bar)") } else { tr("Use the Daleris title bar (off = the system's own title bar)") };
            if switch_row(ui, 0.0, &mut self.settings.title_custom, "title_custom", tr("Daleris title bar"), own_tip, None) {
                self.set_titlebar();
                self.save_settings();
            }
            // the system's own title bar has none of these
            let native = !self.settings.title_custom;
            let own_bar = (tr("Daleris title bar"), if native { tr("Off") } else { tr("On") });
            let s = &mut self.settings;
            let mut ch = switch_row_if(ui, 0.0, Forced::off(native, &[own_bar]), &mut s.title_logo, "title_logo", tr("Show the logo"), "", None);
            ch |= switch_row_if(ui, 0.0, Forced::off(native, &[own_bar]), &mut s.title_name, "title_name2", tr("Show the app name"), "", None);
            let forced = if native { Forced::off(true, &[own_bar]) } else { Forced::off(!s.title_logo && !s.title_name, &[(tr("Show the logo"), tr("Off")), (tr("Show the app name"), tr("Off"))]) };
            ch |= switch_row_if(ui, SUB, forced, &mut s.title_brand_settings, "title_brand_settings", tr("Click them to open Settings"), tr("Click them to open Settings, in place of the settings button"), None);
            // Windows and macOS have the same everywhere
            if cfg!(target_os = "linux") {
                let options = [tr("As the desktop has them"), tr("All"), tr("Only Close"), tr("None")];
                let at = policy::BUTTONS.iter().position(|b| *b == s.window_buttons).unwrap_or(0);
                let tip = tr("Minimize, maximize and close. By itself Daleris has the ones, and on the side, that the desktop gives its other windows. A tiling desktop often needs only Close.");
                let why = because(&[own_bar]);
                if let Some(i) = decided(ui, native.then_some(why.as_str()), tip, |ui, tip| choice_row(ui, "window_buttons", tr("Window buttons"), tip, &options, at)) {
                    s.window_buttons = policy::BUTTONS[i].into();
                    ch = true;
                }
            }
            let keys = self.keys.text("downloads");
            let also = if keys.is_empty() { keys } else { trf!("Also opens with {keys}", keys = keys) };
            ch |= switch_row(ui, 0.0, &mut s.title_downloads, "title_downloads", tr("Show the downloads button"), &also, None);
            if ch {
                self.save_settings();
            }
        });
        ui.add_space(BETWEEN);

        // only OpenGL can do it, see `glass`
        if glass::possible() {
            section_title(ui, tr("Menus"), "", false);
            self.menu_preview(ui);
            ui.add_space(12.0);
            group(ui, |ui| {
                let s = &mut self.settings;
                let solid = Forced::off(s.window_clear == 0, &[(tr("Window background"), if s.wants_mica() { "Mica" } else { tr("Solid") })]); // i18n-ignore: Windows's name for it
                let mut ch = switch_row_if(ui, 0.0, solid, &mut s.menu_match, "menu_match", tr("Same as the window"), tr("Over a see-through window, menus are as transparent as it is, on frosted glass"), None);
                let by_window = s.menus_match().then(|| because(&[(tr("Same as the window"), tr("On"))]));
                ch |= decided(ui, by_window.as_deref(), tr("How much of what's behind a menu shows through it"), |ui, tip| percent_row(ui, 0.0, &mut s.menu_clear, "menu_clear", tr("Transparency"), tip, None));
                let clear = (tr("Transparency"), "0 %");
                let why = by_window.or_else(|| (s.menu_clear == 0).then(|| because(&[clear])));
                ch |= decided(ui, why.as_deref(), tr("How milky the menu is: from clear to frosted glass"), |ui, tip| percent_row(ui, 0.0, &mut s.menu_blur, "menu_blur", tr("Blur"), tip, None));
                if ch {
                    self.save_settings();
                }
            });
            ui.add_space(BETWEEN);
        }

        section_title(ui, tr("App icon"), tr("Daleris's icon in the title bar, on the taskbar and on your own shortcuts to it."), policy::is_fixed("app_icon"));
        ui.add_enabled_ui(!policy::is_fixed("app_icon"), |ui| {
            tiles(ui, LOGOS.len(), 120.0, 150.0, |ui, i, w| {
                let (id, name) = LOGOS[i];
                let (r, resp) = choice_tile(ui, vec2(w, 112.0), tr(name), logo() == i);
                paint_one_logo(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 46.0), vec2(56.0, 56.0)), i);
                if resp.clicked() && logo() != i {
                    self.settings.app_icon = id.to_string();
                    self.save_settings();
                }
            });
        });
    }

    /// The accent colours, the system's own first.
    fn accent_row(&mut self, ui: &mut Ui, explorer: bool) {
        let fixed = policy::is_fixed("accent2");
        // the system's own first: it's the default
        let mut opts: Vec<(usize, String, Color32)> = vec![(ACCENTS.len(), if cfg!(windows) { tr("Windows accent colour (follows your Windows settings)") } else { tr("System accent colour") }.into(), system_accent().unwrap_or(if pal().dark { ACCENTS[0].1 } else { ACCENTS[0].2 }))];
        opts.extend(ACCENTS.iter().enumerate().map(|(i, a)| (i, tr(a.0).to_string(), if pal().dark { a.1 } else { a.2 })));
        // all of them on one line, smaller in a narrow window
        let slot = ((ui.available_width() - 150.0) / opts.len() as f32).clamp(20.0, 34.0);
        let k = slot / 34.0;
        let mut picked = None;
        let why = because(&[(tr("Explorer's colours"), tr("On"))]);
        decided(ui, explorer.then_some(why.as_str()), "", |ui, tip| row(ui, 0.0, tr("Accent colour"), None, tip, |ui| {
            let resp = ui
                .add_enabled_ui(!fixed, |ui| {
                    let (area, resp) = ui.allocate_exact_size(vec2(slot * opts.len() as f32, slot), Sense::hover());
                    for (n, (i, name, c)) in opts.iter().enumerate() {
                        let r = Rect::from_min_size(area.min + vec2(slot * n as f32, 0.0), vec2(slot, slot));
                        let one = ui.interact(r, resp.id.with(n), Sense::click());
                        let chosen = if explorer { n == 0 } else { self.settings.accent == *i };
                        one.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), chosen, name));
                        ui.painter().circle_filled(r.center(), 11.0 * k, *c);
                        if n == 0 {
                            // the system's own is marked: Windows's squares, or a monitor's halves elsewhere
                            if cfg!(windows) {
                                for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                                    let q = Rect::from_center_size(r.center() + vec2(dx * 2.4, dy * 2.4) * k, vec2(3.8, 3.8) * k);
                                    ui.painter().rect_filled(q, CornerRadius::ZERO, Color32::from_white_alpha(230));
                                }
                            } else {
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, "A", FontId::proportional(12.0 * k), Color32::from_white_alpha(230)); // i18n-ignore: A for automatic
                            }
                        }
                        if chosen {
                            ui.painter().circle_stroke(r.center(), 14.0 * k, Stroke::new(2.0_f32, TEXT()));
                        } else if one.hovered() || one.has_focus() {
                            ui.painter().circle_stroke(r.center(), 14.0 * k, Stroke::new(1.0_f32, DIM()));
                        }
                        if one.on_hover_text(name).clicked() {
                            picked = Some(*i);
                        }
                    }
                    resp
                })
                .inner;
            if fixed {
                managed_note(ui);
            }
            resp
        }));
        if let Some(i) = picked {
            self.settings.accent = i;
            self.apply_theme();
        }
    }

    // ------------------------------------------------------------------ icons

    fn page_icons(&mut self, ui: &mut Ui) {
        section_title(ui, tr("Icon pack"), tr("How files and folders are drawn everywhere in the app."), policy::is_fixed("iconpack"));
        let mut packs: Vec<(String, String)> = vec![("flat".into(), tr("Objects").into()), (file_icons::SHEETS_PACK.into(), tr("Sheets").into()), ("phosphor".into(), "Phosphor".into())]; // i18n-ignore: names of icon packs
        if !prefers_bundled_icons() {
            packs.insert(0, ("system".into(), "Windows".into())); // i18n-ignore: the system's name
        }
        packs.extend(list_icon_packs().into_iter().map(|p| (p.clone(), p)));
        ui.add_enabled_ui(!policy::is_fixed("iconpack"), |ui| {
            // two or three side by side; four go two by two
            let least = if packs.len() % 2 == 0 && ui.available_width() < 1000.0 { 230.0_f32.max(ui.available_width() / 3.0) } else { 180.0 };
            tiles(ui, packs.len(), least, 440.0, |ui, i, w| {
                let (id, name) = &packs[i];
                let selected = self.settings.pack() == id;
                let (r, resp) = choice_tile(ui, vec2(w, 132.0), name, selected);
                self.pack_preview(ui, Rect::from_min_max(r.min + vec2(12.0, 14.0), r.max - vec2(12.0, 36.0)), id);
                if resp.clicked() && !selected {
                    self.settings.icon_pack = id.clone();
                    self.save_settings();
                }
            });
        });
        group(ui, |ui| {
            // Windows's own icons have none for some of these
            let own = self.settings.pack() != "system";
            let pack_name = packs.iter().find(|(id, _)| id == self.settings.pack()).map_or(String::new(), |(_, n)| n.clone());
            let by_pack = [(tr("Icon pack"), pack_name.as_str())];
            let tip = tr("Folders with a well-known name, such as AppData, Games, Templates, .git or node_modules, have an icon of their own. Documents, Downloads and the other personal folders always do.");
            if own {
                if switch_row(ui, 0.0, &mut self.settings.named_folders, "folder_icons", tr("Icons for well-known folders"), tip, None) {
                    self.save_settings();
                }
            } else {
                // Windows has the same folder for all of them; one of Daleris's packs can step in
                let items: Vec<(String, bool)> = [tr("Windows's plain folder"), tr("Icon from Objects"), tr("Icon from Sheets"), tr("Icon from Phosphor")].iter().map(|l| (l.to_string(), true)).collect();
                let at = policy::GAPS.iter().position(|g| *g == self.settings.folder_pack).unwrap_or(0);
                if let Some(i) = dropdown_row(ui, 0.0, "folder_pack", tr("Icons for well-known folders"), tip, &items[at].0.clone(), &items, Some(at)) {
                    self.settings.folder_pack = policy::GAPS[i].into();
                    self.save_settings();
                }
            }
            if !prefers_bundled_icons() {
                let items: Vec<(String, bool)> = items_of_gaps().iter().map(|l| (l.to_string(), true)).collect();
                let at = policy::GAPS.iter().position(|g| *g == self.settings.icon_gaps).unwrap_or(0);
                let tip = tr("With the Windows icons: what files show whose type Windows doesn't know, as no program on this PC has an icon for it.");
                // with a pack of its own they have that one's icon
                let shown = if own { pack_name.clone() } else { items[at].0.clone() };
                let picked = decided(ui, own.then(|| because(&by_pack)).as_deref(), tip, |ui, tip| dropdown_row(ui, 0.0, "icon_gaps", tr("Files Windows has no icon for"), tip, &shown, &items, (!own).then_some(at)));
                if let Some(i) = picked {
                    self.settings.icon_gaps = policy::GAPS[i].into();
                    self.save_settings();
                }
            }
            if !prefers_bundled_icons() {
                let forced = Forced::on(!own, &by_pack);
                let tip = tr("Desktop, Documents and the other personal folders, This PC, drives and cloud drives have Windows's icons, and the icon pack draws all other files and folders.");
                if switch_row_if(ui, 0.0, forced, &mut self.settings.system_places, "system_places", tr("Windows icons for personal folders and drives"), tip, None) {
                    self.save_settings();
                }
                let items: Vec<(String, bool)> = [tr("Icon from the pack"), tr("Their own icon"), tr("Their own or their app's icon")].iter().map(|l| (l.to_string(), true)).collect();
                let at = policy::FILE_ICONS.iter().position(|g| *g == self.settings.file_icons).unwrap_or(0);
                let tip = tr("Programs, shortcuts and icon files bring an icon of their own. An installed app can also have one for its types of file, such as Word for documents. Apps that come with Windows don't count.");
                let at = if own { at } else { 2 };
                let picked = decided(ui, (!own).then(|| because(&by_pack)).as_deref(), tip, |ui, tip| dropdown_row(ui, 0.0, "file_icons", tr("Files with an icon of their own"), tip, &items[at].0.clone(), &items, Some(at)));
                if let Some(i) = picked {
                    self.settings.file_icons = policy::FILE_ICONS[i].into();
                    self.save_settings();
                }
            }
            // neither Windows's icons nor Phosphor's have them, but what fills Windows's gaps can
            let drawn = self.settings.gap_pack().unwrap_or(self.settings.pack());
            let own = !matches!(drawn, "system" | "phosphor");
            let gap_name = items_of_gaps()[policy::GAPS.iter().position(|g| *g == self.settings.icon_gaps).unwrap_or(0)];
            let by_both = [(tr("Icon pack"), pack_name.as_str()), (tr("Files Windows has no icon for"), gap_name)];
            let by_pack = if self.settings.pack() == "system" { &by_both[..] } else { &by_both[..1] };
            let items: Vec<(String, bool)> = [tr("Only with large icons"), tr("Always"), tr("Not when pointed at or selected"), tr("Never")].iter().map(|l| (l.to_string(), true)).collect();
            let at = policy::BADGES.iter().position(|b| *b == self.settings.badges).unwrap_or(0);
            let tip = tr("A small badge on a file for what it's about, by the words in its name: a log, an invoice, a backup. Not with the Windows icons or Phosphor.");
            let at = if own { at } else { items.len() - 1 };
            let picked = decided(ui, (!own).then(|| because(by_pack)).as_deref(), tip, |ui, tip| dropdown_row(ui, 0.0, "badges", tr("Badges for what a file is about"), tip, &items[at].0.clone(), &items, Some(at)));
            if let Some(i) = picked {
                self.settings.badges = policy::BADGES[i].into();
                self.save_settings();
            }
            let how = tr(
                "Add your own pack: make a folder in the icon packs folder and put PNG files in it named folder.png, file.png, drive.png, \
                 thispc.png, desktop.png, documents.png, downloads.png…, or by file type (pdf.png, jpg.png) or kind (image.png, video.png, audio.png, code.png, archive.png). \
                 Anything missing falls back to the standard icon.",
            );
            let (mut open, mut reload) = (false, false);
            row(ui, 0.0, tr("Your own icon packs"), None, how, |ui| {
                let b = button(ui, Some(I_FOLDER), tr("Open folder"), true);
                reload = small_btn(ui, I_REFRESH, tr("Reload packs"));
                open = b.clicked();
                b
            });
            if open {
                let d = icon_pack_dir();
                let _ = std::fs::create_dir_all(&d);
                self.acts.push(Act::NavigateNewTab(Loc::Dir(d)));
            }
            if reload {
                self.icons.retain(|k, _| !k.starts_with("pack:"));
            }
        });
    }

    /// Sample icons drawn with icon pack `id`, filling `r`: the drive and folders in one line, files in the other.
    fn pack_preview(&mut self, ui: &mut Ui, r: Rect, id: &str) {
        let saved = std::mem::replace(&mut self.settings.icon_pack, id.to_string());
        let place = |app: &App, name: &str| app.places.iter().find(|p| p.name == name).map(|p| p.path.clone());
        let mut folders: Vec<PathBuf> = vec![PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" })];
        folders.extend(["Documents", "Downloads", "Pictures", "Music"].iter().filter_map(|n| place(self, n))); // i18n-ignore: place names the code compares
        // a name without a word in it, which has the plain folder
        folders.push(PathBuf::from("/_sample/_"));
        folders.push(PathBuf::from(if cfg!(windows) { r"C:\_sample\Games" } else { "/_sample/games" }));
        let lines: [Vec<(PathBuf, &str)>; 2] = [folders.into_iter().map(|p| (p, "")).collect(), ["txt", "pdf", "jpg", "mp3", "mp4", "zip", "rs", "exe"].map(|e| (PathBuf::from(if e == "exe" { r"C:\Windows\explorer.exe".into() } else { format!("x.{e}") }), e)).to_vec()];
        // as many as there's room for, the same number in both lines and spread over the width
        let n = ((r.width() / 38.0) as usize).clamp(1, 7);
        let step = r.width() / n as f32;
        for (y, line) in lines.into_iter().enumerate() {
            for (x, (path, ext)) in line.into_iter().take(n).enumerate() {
                let at = r.min + vec2(step * (x as f32 + 0.5), r.height() * (0.25 + 0.5 * y as f32));
                let dir = ext.is_empty();
                let attrs = if dir && path.to_string_lossy().contains("_sample") { 0 } else { fsx::A_READONLY };
                self.draw_icon(ui, Rect::from_center_size(at, vec2(28.0, 28.0)), &path, ext, dir, attrs);
            }
        }
        self.settings.icon_pack = saved;
    }

    // ------------------------------------------------------------------ files

    /// What this is, which version, and where it comes from.
    fn about_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                paint_logo(ui.painter(), r);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(daleris_integration::app::NAME).size(20.0).strong()); // i18n-ignore: the app's name
                    ui.add_space(2.0);
                    ui.label(trf!("Version {version}", version = crate::update::CURRENT));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(tr("A file explorer built for speed. Free software under the GPL-3.0 licence.")).color(DIM()));
                    ui.add_space(8.0);
                    // links, in the accent colour, underlined under the pointer, which turns into a hand; in a
                    // narrow window they go on in the same column
                    ui.horizontal_wrapped(|ui| {
                        whole_words(ui);
                        ui.spacing_mut().item_spacing = vec2(20.0, 6.0);
                        for (label, url) in [
                            (tr("Project"), crate::update::PROJECT.to_string()),
                            (tr("What's new"), format!("{}{}", crate::update::RELEASES, daleris_integration::by_build!("", "/tag/nightly"))),
                            (tr("Report a problem"), format!("{}/issues", crate::update::PROJECT)),
                            (tr("Licence"), format!("{}/blob/main/LICENSE", crate::update::PROJECT)),
                        ] {
                            if ui.add(egui::Link::new(egui::RichText::new(label).color(ACCENT()))).on_hover_text(&url).clicked() {
                                shell::open_url(&url);
                            }
                        }
                    });
                });
            });
            ui.add_space(12.0);
        });
    }

    /// Whether there's a newer version, and whether to install it without asking.
    fn updates_card(&mut self, ui: &mut Ui) {
        use crate::update::{Install, Status};
        let status = self.updater.as_ref().map_or(Status::Idle, |u| u.status());
        let install = self.updater.as_ref().map_or(Install::Unmanaged, |u| u.install.clone());
        // nothing on the page changes when there's no newer version, so the one who asked is told
        self.update_asked = match (self.update_asked, &status) {
            (1 | 2, Status::Checking) => 2,
            (2, Status::UpToDate) => {
                self.toast(tr("Daleris is up to date."), false);
                0
            }
            (2, _) => 0,
            (n, _) => n,
        };
        let mut clicked_check = false;
        let mut clicked_install = false;
        let machine = matches!(install, Install::Machine { .. });
        // the whole PC shares this one: show what it's really set to
        if machine && !policy::is_fixed("auto_update") {
            if let Some(on) = crate::update::machine_switch() {
                self.settings.auto_update = on;
            }
        }
        group(ui, |ui| {
            if policy::current().no_updates {
                let why = format!("{}\n{}", tr(MANAGED), tr("Your organization installs new versions of Daleris, so it doesn't look for updates itself."));
                row(ui, 0.0, tr("Updates"), None, &why, |ui| {
                    let state = ui.label(egui::RichText::new(tr("Turned off by your organization")).color(DIM()));
                    let _ = managed_lock(ui);
                    state
                });
                return;
            }
            let how = match &install {
                Install::PerUser { .. } => tr("Installed for this account. Updates install silently when you close Daleris."),
                Install::Machine { .. } => tr("Installed for this PC. A background task installs updates once Daleris is closed, within about an hour."),
                Install::Portable(_) | Install::AppImage(_) => tr("A single program file. Updates replace it, and take effect the next time you start it."),
                Install::MacApp(_) => tr("Updates replace the app, and take effect the next time you start it."),
                Install::LinuxPackage(_) => tr("Installed by your package manager, so updates ask for your password."),
                Install::Unmanaged => tr("This copy can't update itself. New versions are on the releases page."),
            };
            let text = match &status {
                Status::Idle => tr("Not checked yet.").to_string(),
                Status::Checking => tr("Checking for updates…").to_string(),
                Status::UpToDate => tr("Daleris is up to date.").to_string(),
                Status::Available(v) if machine => trf!("Version {version} is available. It installs when automatic updates are on.", version = v),
                Status::Available(v) => trf!("Version {version} is available.", version = v),
                Status::Downloading(v) => trf!("Downloading version {version}…", version = v),
                Status::InstallsOnClose(v) => trf!("Version {version} installs when you close Daleris.", version = v),
                Status::RestartToFinish(v) => trf!("Version {version} is ready. Restart Daleris to use it.", version = v),
                Status::Failed(e) => e.clone(),
            };
            // only what there's something to do about is said, under the name; the rest is in the tooltips. The row
            // is as tall with that line as without it, so nothing below it moves when it comes or goes.
            let said = match &status {
                Status::Failed(_) => tr("Update failed").to_string(),
                Status::Available(_) | Status::InstallsOnClose(_) | Status::RestartToFinish(_) => text.clone(),
                _ => String::new(),
            };
            let busy = matches!(status, Status::Checking | Status::Downloading(_));
            let tip = format!("{text}\n\n{how}");
            row(ui, 0.0, tr("Updates"), Some(egui::RichText::new(said).color(DIM())), &tip, |ui| {
                let check = button(ui, None, tr("Check for updates"), !busy && self.updater.is_some());
                if matches!(status, Status::Available(_)) && !machine && !matches!(install, Install::Unmanaged) {
                    clicked_install = ui.add(chrome::Filled(primary_button(tr("Install update"), true).0.min_size(vec2(0.0, by_look(30.0, 32.0))), ACCENT())).clicked();
                }
                if busy {
                    ui.add(egui::Spinner::new().size(14.0).color(ACCENT()));
                }
                if let Status::Failed(e) = &status {
                    warn_icon(ui, e);
                }
                clicked_check = check.clicked();
                check
            });
            if switch_row(ui, 0.0, &mut self.settings.auto_update, "auto_update", tr("Install updates automatically"), how, None) {
                if machine {
                    if let Err(e) = crate::update::set_machine_switch(self.settings.auto_update) {
                        self.settings.auto_update = !self.settings.auto_update;
                        if let Some(updater) = &self.updater {
                            updater.fail(e);
                        }
                    }
                }
                self.save_settings();
            }
        });
        if let Some(updater) = &self.updater {
            if clicked_check {
                self.update_asked = 1;
                updater.check_now(self.settings.auto_update);
            }
            if clicked_install {
                updater.install_now();
            }
        }
    }

    /// Where the settings file and the log are, for editing by hand or troubleshooting.
    fn storage_card(&mut self, ui: &mut Ui) {
        let settings = config_dir().map(|d| d.join("settings.txt"));
        let log = crate::logging::path().cloned();
        section(ui, tr("Settings file & log"), tr("Settings are a plain text file. If Daleris crashes, the details are in the log."), |ui| {
            // each a row like any other: the name with its file under it, and the button at the right edge
            for (label, file) in [(tr("Settings"), settings), (tr("Log"), log)] {
                let shown = file.as_ref().map_or(tr("Not available").to_string(), |f| f.display().to_string());
                let dir = file.as_ref().and_then(|f| f.parent());
                let (_, b) = row(ui, 0.0, label, Some(egui::RichText::new(&shown).monospace().size(12.0).color(DIM())), &shown, |ui| button(ui, Some(I_FOLDER), tr("Open folder"), dir.is_some()));
                if let (true, Some(dir)) = (b.clicked(), dir) {
                    let _ = std::fs::create_dir_all(dir);
                    self.acts.push(Act::NavigateNewTab(Loc::Dir(dir.to_path_buf())));
                }
            }
            if self.settings.factory_reset && self.writes_settings() {
                let (_, b) = row(ui, 0.0, tr("Factory settings"), None, tr("Sets everything back to how it is after installing"), |ui| button(ui, None, tr("Reset…"), true));
                if b.clicked() {
                    self.reset_asked = true;
                }
            }
        });
    }

    /// Asks before the settings are reset, and says what goes with them.
    pub(super) fn reset_dialog(&mut self, ctx: &egui::Context) {
        if !self.reset_asked {
            return;
        }
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("factory_reset")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(440.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.label(egui::RichText::new(tr("Reset to factory settings?")).size(16.0).strong());
            ui.add_space(6.0);
            ui.label(tr("Everything you set in Daleris goes, also pinned folders, saved searches, your own commands, groups and icons, and network places with their passwords. Your files, downloads and the history stay."));
            ui.add_space(6.0);
            ui.label(trf!("The settings you have now are kept in {file}, in the same folder, but not the passwords.", file = BEFORE_RESET));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let reset = egui::Button::new(egui::RichText::new(tr("Reset")).color(by_look(Color32::WHITE, on_accent(pal().dark)))).fill(DANGER()).corner_radius(by_look(R_BUTTON(), R_FIELD())).min_size(by_look(egui::Vec2::ZERO, vec2(96.0, 32.0)));
                go = ui.add(reset).clicked();
                let c = chrome::plain_button(ui, tr("Cancel"));
                if ui.ctx().memory(|m| m.focused().is_none()) {
                    c.request_focus();
                }
                cancel = c.clicked();
            });
        });
        if go {
            self.factory_reset();
        }
        if go || cancel || modal.should_close() {
            self.reset_asked = false;
        }
    }

    /// How files are shown: a few of them, as the switches under them have it.
    fn page_files(&mut self, ui: &mut Ui) {
        let mut ch = false;
        self.list_preview(ui);
        ui.add_space(12.0);
        group(ui, |ui| {
            let views = [View::Details, View::Icons];
            let at = views.iter().position(|v| *v == self.settings.view).unwrap_or(0);
            if let Some(i) = choice_row(ui, "view", tr("Default view"), "", &[tr("Details"), tr("Large icons")], at) {
                self.settings.view = views[i];
                ch = true;
            }
            ch |= self.zoom_row(ui);
            let at = self.settings.density().min(2) as usize;
            // large icons have no rows
            let icons = self.settings.view == View::Icons;
            let why = because(&[(tr("Default view"), tr("Large icons"))]);
            if let Some(i) = decided(ui, icons.then_some(why.as_str()), tr("How tall each row in the file list is."), |ui, tip| choice_row(ui, "density", tr("Row height"), tip, &[tr("Compact"), tr("Normal"), tr("Comfortable")], at)) {
                self.settings.density = i as u8;
                ch = true;
            }
            ch |= switch_row(ui, 0.0, &mut self.settings.show_preview, "preview", tr("Preview pane"), "", None);
            ch |= switch_row(ui, 0.0, &mut self.settings.show_ext, "ext", tr("File name extensions"), "", None);
            let switches = match self.keys.text("dotfiles") {
                k if k.is_empty() => String::new(),
                k => trf!("{keys} switches it for now.", keys = k),
            };
            let (hidden_label, hidden_tip) = if cfg!(windows) { (tr("Hidden and system items"), String::new()) } else { (tr("Hidden items"), format!("{}\n{switches}", tr("Names starting with a dot.")).trim_end().to_string()) };
            if switch_row(ui, 0.0, &mut self.settings.show_hidden, "hidden", hidden_label, &hidden_tip, None) {
                self.refilter_tabs();
                ch = true;
            }
            // on Linux and macOS a leading dot is what makes a name hidden, so the switch above covers them
            if cfg!(windows) && switch_row(ui, 0.0, &mut self.settings.hide_dotfiles, "hide_dots", tr("Hide dotfiles and dotfolders"), format!("{} {switches}", tr("Names starting with a dot, such as .git or .env. This works on top of the setting above: an item stays hidden if either one hides it.")).trim_end(), None) {
                self.refilter_tabs();
                ch = true;
            }
            if switch_row(ui, 0.0, &mut self.settings.folder_sizes, "folder_sizes", tr("Folder sizes"), tr("Everything inside each folder, counted in the background."), None) {
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
                ch = true;
            }
            let forced = Forced::off(!self.settings.folder_sizes, &[(tr("Folder sizes"), tr("Off"))]);
            if switch_row_if(ui, SUB, forced, &mut self.settings.folder_sizes_network, "folder_sizes_network", tr("On network drives too"), tr("Counting lists every folder below on the server, which loads it and can look like an attack to its antivirus."), None) {
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
                ch = true;
            }
        });
        ui.add_space(BETWEEN);
        if ch {
            self.save_settings();
        }
        self.sort_card(ui);
    }

    /// How large files are drawn in the view chosen above it: smaller, back to as it comes, larger.
    fn zoom_row(&mut self, ui: &mut Ui) -> bool {
        let fixed = policy::is_fixed(self.settings.zoom_key());
        let now = (self.settings.zoom() * 100.0).round() as u16;
        let mut steps = None;
        row(ui, 0.0, tr("Zoom"), None, tr("How large files are drawn. Each view has its own. Over the files, Ctrl with the mouse wheel does the same."), |ui| {
            let resp = ui
                .add_enabled_ui(!fixed, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // from right to left, as every row's controls are laid out
                    if icon_button(ui, I_ADD, tr("Larger"), !fixed && now < ZOOM.1).clicked() {
                        steps = Some(1);
                    }
                    let (r, resp) = ui.allocate_exact_size(vec2(58.0, 30.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !fixed, format!("{now} %")));
                    if resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
                    }
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("{now} %"), FontId::proportional(13.5), TEXT());
                    if resp.clicked() {
                        steps = Some(0);
                    }
                    let resp = resp.on_hover_text(tr("Back to 100 %"));
                    if icon_button(ui, I_MINUS, tr("Smaller"), !fixed && now > ZOOM.0).clicked() {
                        steps = Some(-1);
                    }
                    resp
                })
                .inner;
            if fixed {
                managed_note(ui);
            }
            resp
        });
        steps.is_some_and(|s| self.settings.zoom_by(s))
    }

    // ------------------------------------------------------------------ search

    fn page_search(&mut self, ui: &mut Ui) {
        let mut ch = false;
        section(ui, tr("Searching"), "", |ui| {
            let mut sub = self.settings.nested_search;
            if switch_row(ui, 0.0, &mut sub, "nested_search", tr("Search subfolders too"), "", None) {
                self.settings.nested_search = sub;
                let scope = if sub { Scope::Subfolders } else { Scope::ThisFolder };
                for t in self.tabs.iter_mut().filter(|t| t.scope != Scope::AllDrives) {
                    t.scope = scope;
                }
                self.refilter_tabs();
                ch = true;
            }
            let forced = Forced::off(!self.settings.nested_search, &[(tr("Search subfolders too"), tr("Off"))]);
            if switch_row_if(ui, SUB, forced, &mut self.settings.nested_search_network, "nested_search_network", tr("On network drives too"), tr("Searching lists every folder below on the server, which loads it and can look like an attack to its antivirus. Off, the status bar offers it for one search at a time."), None) {
                self.refilter_tabs();
                ch = true;
            }
            if switch_row(ui, 0.0, &mut self.settings.search_inside, "search_inside", tr("Search inside files too"), tr("Finds words in the text of files as well as in names: text files, Word, Excel, PowerPoint and OpenDocument files, and PDFs. Files that are only in the cloud aren't opened."), None) {
                self.refilter_tabs();
                ch = true;
            }
            if switch_row(ui, 0.0, &mut self.settings.regex_search, "regex_search", tr("Regular expressions"), tr("Treat searches as regular expressions"), None) {
                self.refilter_tabs();
                ch = true;
            }
        });
        section_title(ui, tr("Buttons in the search box"), "", false);
        self.search_preview(ui);
        group(ui, |ui| {
            // the settings say what's hidden, the switches what's shown
            let mut shown = |ui: &mut Ui, hide: &mut bool, key: &str, label: &str, tip: &str| {
                let mut on = !*hide;
                let hit = switch_row(ui, 0.0, &mut on, key, label, tip, None);
                *hide = !on;
                ch |= hit;
                hit
            };
            shown(ui, &mut self.settings.search_hide_sub, "search_hide_sub", tr("Subfolders"), "");
            let inside = shown(ui, &mut self.settings.search_hide_inside, "search_hide_inside", tr("Inside files"), tr("Without its button, searching inside files is turned off. Writing content:word still works."));
            let regex = shown(ui, &mut self.settings.search_hide_regex,"search_hide_regex", tr("Regular expressions"), tr("Without its button, regular expressions are turned off."));
            shown(ui, &mut self.settings.search_hide_help, "search_hide_help", tr("Help"), tr("It has the search syntax, Search all drives and Rescan the index."));
            if regex || inside {
                let was = (self.settings.regex_search, self.settings.search_inside);
                self.settings.off_if_hidden();
                if was != (self.settings.regex_search, self.settings.search_inside) {
                    self.refilter_tabs();
                }
            }
        });
        ui.add_space(BETWEEN);
        if ch {
            self.save_settings();
        }
        self.search_skip_card(ui);
    }

    /// What search never finds: ready-made groups, hidden and system items, and lists of the person's own.
    fn search_skip_card(&mut self, ui: &mut Ui) {
        section(ui, tr("Leave out of search"), tr("Search never finds what's switched on here, and doesn't look inside those folders, which also makes it faster. A search started in one of them does look there."), |ui| {
            let mut ch = false;
            // off Windows, what's only on a Windows disk comes last
            let order = if cfg!(windows) { [0, 1, 2, 3, 4, 5] } else { [2, 3, 4, 5, 0, 1] };
            for (g, (key, name, _, _)) in order.map(|g| (g, &search::SKIP_GROUPS[g])) {
                let fixed = policy::is_fixed(key);
                let items = search::group_items(g);
                let ticks = &mut self.settings.skip_groups[g];
                let (all, some) = (ticks.iter().all(|t| *t), ticks.iter().any(|t| *t));
                let open_id = ui.make_persistent_id(("skip-group", g));
                let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
                // a group partly on has its knob in the middle; switching it turns all of it on
                let state = if all { Some(true) } else if some { None } else { Some(false) };
                let (flip, unfold) = skip_row(ui, 0.0, state, fixed, tr(*name), &items.join(", "), Some(open));
                if flip {
                    ticks.iter_mut().for_each(|t| *t = !all);
                    ch = true;
                }
                if unfold {
                    open = !open;
                }
                if open {
                    for (i, item) in items.iter().enumerate() {
                        if skip_row(ui, SUB, Some(ticks[i]), fixed, item, "", None).0 {
                            ticks[i] = !ticks[i];
                            ch = true;
                        }
                    }
                }
                ui.data_mut(|d| d.insert_temp(open_id, open));
            }
            for (on, key, label, tip) in [
                (&mut self.settings.skip_hidden, "search_skip_hidden", tr("Hidden files and folders"), tr("Even when hidden items are shown.")),
                (&mut self.settings.skip_system, "search_skip_system", tr("System files"), tr("Such as desktop.ini")),
            ] {
                // only Windows marks files as system files
                if key == "search_skip_system" && !cfg!(windows) {
                    continue;
                }
                if skip_row(ui, 0.0, Some(*on), policy::is_fixed(key), label, tip, None).0 {
                    *on = !*on;
                    ch = true;
                }
            }
            let folder_example = if cfg!(windows) { r"%USERPROFILE%\Archive" } else { "~/Archive" };
            let lists = [
                (policy::SKIP_FOLDERS, tr("Folders"), tr("These folders and everything in them."), folder_example),
                (policy::SKIP_NAMES, tr("Folder names"), tr("Folders with these names, wherever they are."), tr("Backup")),
                (policy::SKIP_TYPES, tr("File types"), tr("Files ending in these."), ".iso"),
                (policy::SKIP_PATTERNS, tr("Patterns"), tr("Regular expressions, matched against the whole path. Case doesn't matter."), r"\.(key|pem)$"),
            ];
            // one column of fields for all four, as wide as the longest name leaves, before the two icon columns
            let longest = lists.iter().map(|(_, t, ..)| ui.fonts_mut(|f| f.layout_no_wrap(t.to_string(), FontId::proportional(14.0), TEXT()).size().x)).fold(0.0, f32::max);
            let field_w = (ui.available_width() - longest - 24.0 - 2.0 * (32.0 + ui.spacing().item_spacing.x)).clamp(80.0, 320.0);
            for (n, (key, title, sub, example)) in lists.into_iter().enumerate() {
                ch |= self.skip_list(ui, n, key, title, sub, example, field_w);
            }
            if ch {
                self.save_settings();
                // the next search builds its index again, without what's left out now
                self.refilter_tabs();
            }
        });
    }

    /// One list: what the administrator adds, with a lock, then the person's own, each removable, and a field to add one.
    #[allow(clippy::too_many_arguments)]
    fn skip_list(&mut self, ui: &mut Ui, n: usize, key: &'static str, title: &str, sub: &str, example: &str, field_w: f32) -> bool {
        let mut fixed = policy::current().fixed_items(key);
        if key == policy::SKIP_TYPES {
            // shown the way the person's own are written
            fixed = fixed.iter().filter_map(|t| search::file_type(t)).collect();
        }
        let invalid = |item: &str| if key == policy::SKIP_PATTERNS { search::pattern(item).err() } else { None };
        let mut changed = false;
        // a row like the others: the list's name, and at the right edge the field to add one, its Add button and,
        // for folders, the button that picks one; no example in the field itself, it's in the tooltip
        let tip = format!("{sub}\n{}", trf!("For example: {example}", example = example));
        let (mut add, mut pick) = (false, false);
        let text = &mut self.skip_new[n];
        row(ui, 0.0, title, None, &tip, |ui| {
            // the other lists keep its room, so their fields and buttons line up with it
            if key == policy::SKIP_FOLDERS {
                pick = icon_button(ui, I_FOLDER, tr("Choose folder…"), true).clicked();
            } else {
                ui.allocate_exact_size(vec2(32.0, 30.0), Sense::hover());
            }
            let can_add = !text.trim().is_empty();
            add = icon_button(ui, I_ADD, tr("Add"), can_add).clicked();
            let field = ui.add(egui::TextEdit::singleline(text).desired_width(field_w).min_size(vec2(0.0, 30.0)).align(egui::Align2::LEFT_CENTER));
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, title));
            add |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            field
        });
        if pick {
            self.pick_folder(move |app, p| {
                let (own, p) = (own_list(&mut app.settings, key), p.display().to_string());
                if !own.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                    own.push(p);
                    app.save_settings();
                    app.refilter_tabs();
                }
            });
        }
        let own = own_list(&mut self.settings, key);
        if !fixed.is_empty() || !own.is_empty() {
            let mut remove = None;
            let why = |item: &str| invalid(item).map(|e| trf!("{item}  isn't used: {error}", item = item, error = e));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for item in &fixed {
                    rule_chip(ui, item, true, why(item));
                }
                for (i, item) in own.iter().enumerate() {
                    if rule_chip(ui, item, false, why(item)).inner {
                        remove = Some(i);
                    }
                }
            });
            ui.add_space(8.0);
            if let Some(i) = remove {
                own.remove(i);
                changed = true;
            }
        }
        let text = self.skip_new[n].trim().to_string();
        // a list other than patterns keeps its items apart with |, so none can hold one
        let item = if key == policy::SKIP_TYPES { search::file_type(&text) } else { Some(text).filter(|t| !t.is_empty() && (key == policy::SKIP_PATTERNS || !t.contains('|'))) };
        if let (true, Some(item)) = (add, item) {
            let own = own_list(&mut self.settings, key);
            if !own.iter().chain(fixed.iter()).any(|x| x.eq_ignore_ascii_case(&item)) {
                own.push(item);
                changed = true;
            }
            self.skip_new[n].clear();
        }
        changed
    }

    /// How folders are sorted until someone chooses otherwise, in plain words.
    fn sort_card(&mut self, ui: &mut Ui) {
        section(ui, tr("Sorting"), tr("A folder keeps the sort you choose for it, wherever it opens. Every other folder starts like this:"), |ui| {
            let mut ch = false;
            let items: Vec<(String, bool)> = SortKey::ALL.iter().map(|k| (tr(k.label()).to_string(), true)).collect();
            let at = SortKey::ALL.iter().position(|k| *k == self.settings.sort_key);
            if let Some(k) = dropdown_row(ui, 0.0, "sort_key", tr("Sort by"), "", tr(self.settings.sort_key.label()), &items, at).and_then(|i| SortKey::ALL.get(i).copied()) {
                self.settings.sort_key = k;
                if !policy::is_fixed("sort_asc") {
                    self.settings.sort_asc = k.starts_ascending();
                }
                ch = true;
            }
            // the two directions in the words that suit the column, such as A to Z or newest first
            let spec = SortSpec { key: self.settings.sort_key, asc: true, dirs_first: true };
            let ways = [tr(spec.direction()), tr(SortSpec { asc: false, ..spec }.direction())];
            let items: Vec<(String, bool)> = ways.iter().map(|w| (w.to_string(), true)).collect();
            let at = if self.settings.sort_asc { 0 } else { 1 };
            if let Some(i) = dropdown_row(ui, 0.0, "sort_asc", tr("Order"), "", ways[at], &items, Some(at)) {
                self.settings.sort_asc = i == 0;
                ch = true;
            }
            ch |= switch_row(ui, 0.0, &mut self.settings.dirs_first, "dirs_first", tr("Keep folders above files"), "", None);
            ch |= switch_row(ui, 0.0, &mut self.settings.downloads_newest, "downloads_newest", tr("Downloads newest first"), tr("Show Downloads newest first, with folders mixed in"), None);
            let n = self.settings.folder_sorts.keys().chain(self.settings.folder_firsts.keys()).collect::<std::collections::BTreeSet<_>>().len();
            if n > 0 {
                let label = trn!(n, "{n} folder is sorted your own way", "{n} folders are sorted your own way");
                let (_, b) = row(ui, 0.0, &label, None, tr("Forget each folder's own sort"), |ui| button(ui, None, tr("Reset"), true));
                if b.clicked() {
                    self.settings.folder_sorts.clear();
                    self.settings.folder_firsts.clear();
                    ch = true;
                }
            }
            if ch {
                self.save_settings();
                // open folders nobody chose anything for follow the new default
                let mut tabs = std::mem::take(&mut self.tabs);
                for t in &mut tabs {
                    if let Some(d) = t.dir().map(Path::to_path_buf) {
                        t.set_spec(self.spec_for(&d));
                        t.dirty = true;
                    }
                }
                self.tabs = tabs;
            }
        });
    }
}

/// What files show that Windows has no icon for, in the order of `policy::GAPS`.
fn items_of_gaps() -> [&'static str; 4] {
    [tr("Windows's blank page"), tr("Icon from Objects"), tr("Icon from Sheets"), tr("Icon from Phosphor")]
}

/// The person's own list in "Never found in search" for a settings file key.
fn own_list<'a>(s: &'a mut Settings, key: &str) -> &'a mut Vec<String> {
    match key {
        policy::SKIP_FOLDERS => &mut s.skip_folders,
        policy::SKIP_NAMES => &mut s.skip_names,
        policy::SKIP_TYPES => &mut s.skip_types,
        _ => &mut s.skip_patterns,
    }
}

/// One item of a "Never found in search" list: removable, or with a lock when the administrator added it. An item
/// that can't be used has a warning outline, and why in its tooltip. Gives back whether it's to be removed.
pub(super) fn rule_chip(ui: &mut Ui, text: &str, locked: bool, invalid: Option<String>) -> egui::InnerResponse<bool> {
    let mut removed = false;
    // no wider than the row, with what's around the words, and whole on the next one when it doesn't fit beside the others
    const AROUND: f32 = 42.0;
    let words = truncated(ui, text, FontId::proportional(12.5), if locked { DIM() } else { TEXT() }, ui.max_rect().width() - AROUND);
    if ui.available_size_before_wrap().x < words.size().x + AROUND {
        ui.end_row();
    }
    let stroke = Stroke::new(1.0_f32, if invalid.is_some() { WARN() } else { LINE() });
    let chip = egui::Frame::new().fill(CONTROL()).stroke(stroke).corner_radius(13).inner_margin(egui::Margin { left: 10, right: 2, top: 0, bottom: 0 }).show(ui, |ui| {
        // as high as the button, for the words to be on its middle
        ui.spacing_mut().interact_size.y = 26.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add(egui::Label::new(words).show_tooltip_when_elided(invalid.is_none()));
            if locked {
                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_LOCK), icon_font(11.0), DIM());
                resp.on_hover_text(tr(MANAGED));
            } else {
                removed = small_btn(ui, I_CLOSE, tr("Remove"));
            }
        });
    });
    let response = match invalid {
        Some(why) => chip.response.on_hover_text(why),
        None => chip.response,
    };
    egui::InnerResponse::new(removed, response)
}

/// Buttons and choices in this row keep their words on one line, moving whole to the next line when out of room.
pub(super) fn whole_words(ui: &mut Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
}

/// A small icon button, named for a screen reader by its tooltip.
pub(super) fn small_btn(ui: &mut Ui, glyph: &'static str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(2.0_f32, TEXT()), StrokeKind::Inside);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(glyph), icon_font(12.0), DIM());
    resp.on_hover_text(tip).clicked()
}

/// A row of "Leave out of search": a switch, in the middle when only part of the group is on, and for a group the
/// arrow that unfolds what's in it at the right edge, its room kept on the other rows so the switches line up.
/// Gives back whether the switch or the name was clicked, and whether the arrow was.
fn skip_row(ui: &mut Ui, indent: f32, state: Option<bool>, fixed: bool, label: &str, tip: &str, open: Option<bool>) -> (bool, bool) {
    let mut unfold = false;
    let (name, sw) = row(ui, indent, label, None, tip, |ui| {
        match open {
            Some(o) => unfold = small_btn(ui, if o { I_CHEV_U } else { I_CHEV_D }, if o { tr("Hide what's in it") } else { tr("Choose what's in it one by one") }),
            None => {
                ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            }
        }
        let sw = ui.add_enabled_ui(!fixed, |ui| switch(ui, state, label)).inner;
        if fixed {
            managed_note(ui);
        }
        sw
    });
    (!fixed && (sw.clicked() || name.clicked()), unfold)
}

/// One of several pictures to choose from: its frame and its name under what the caller draws in it, above the last 28
/// points. The one chosen has the accent colour around it.
pub(super) fn choice_tile(ui: &mut Ui, size: egui::Vec2, name: &str, selected: bool) -> (Rect, Response) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    found_here(ui, r, name, "");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, name));
    let p = ui.painter();
    if own() {
        let pic = r.with_max_y(r.bottom() - 30.0);
        if selected {
            p.rect_stroke(pic, CornerRadius::same(12), Stroke::new(2.0_f32, ACCENT()), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_stroke(pic, CornerRadius::same(12), Stroke::new(2.0_f32, TRACK()), StrokeKind::Inside);
        }
        if resp.has_focus() {
            p.rect_stroke(pic.expand(3.0), CornerRadius::same(15), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
        }
        let gal = truncated(ui, name, FontId::proportional(13.5), if selected { TEXT() } else { DIM() }, size.x - 8.0);
        let cut = gal.elided;
        ui.painter().galley(pos2(r.center().x - gal.size().x / 2.0, r.bottom() - 13.0 - gal.size().y / 2.0), gal, TEXT());
        return (r, if cut { resp.on_hover_text(name) } else { resp });
    }
    p.rect_filled(r, CornerRadius::same(R_CARD()), if resp.hovered() && !selected { HOVER() } else { CARD() });
    p.rect_stroke(r, CornerRadius::same(R_CARD()), if selected { Stroke::new(2.0_f32, ACCENT()) } else { Stroke::new(1.0_f32, LINE()) }, StrokeKind::Inside);
    if resp.has_focus() {
        p.rect_stroke(r.expand(3.0), CornerRadius::same(10), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
    }
    // a long name is cut short, the whole of it in the tooltip
    let col = if selected { TEXT() } else { DIM() };
    let gal = truncated(ui, name, FontId::proportional(12.5), col, size.x - 12.0);
    let cut = gal.elided;
    ui.painter().galley(pos2(r.center().x - gal.size().x / 2.0, r.bottom() - 16.0 - gal.size().y / 2.0), gal, col);
    (r, if cut { resp.on_hover_text(name) } else { resp })
}
