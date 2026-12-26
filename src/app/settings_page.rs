//! The Settings page (opens as its own tab): appearance (theme, accent, icon pack,
//! density, title bar), the sidebar and ribbon bar editors, the right-click menu editor, file options, and About & updates.

use super::sidebar::side_key;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Appearance,
    Sidebar,
    Ribbon,
    ContextMenu,
    Files,
    Explorer,
    About,
}

const PAGES: [(Page, &str, &str); 7] = [
    (Page::Appearance, I_PALETTE, tx("Appearance")),
    (Page::Sidebar, I_NAVPANE, tx("Sidebar")),
    (Page::Ribbon, I_GRID, tx("Ribbon bar")),
    (Page::ContextMenu, I_MORE, tx("Right-click menu")),
    (Page::Files, I_FOLDER, tx("Files & folders")),
    (Page::Explorer, I_EXPLORER, tx("Windows Explorer")),
    (Page::About, I_INFO, tx("About & updates")),
];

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

/// A group of settings: corners and padding as in Windows 11 Settings.
fn card() -> egui::Frame {
    egui::Frame::new().fill(PANEL()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(8).inner_margin(egui::Margin::same(16))
}

/// A card as wide as the page, with what `add` puts in it.
pub(super) fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            something_above(ui, false);
            add(ui)
        })
        .inner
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
fn page_title(ui: &mut Ui, title: &str, sub: &str, locked: bool) {
    ui.horizontal(|ui| {
        let r = ui.label(egui::RichText::new(title).size(24.0).strong());
        if !sub.is_empty() {
            r.on_hover_text(sub);
        }
        if locked {
            managed_note(ui);
        }
    });
    ui.add_space(12.0);
}

/// A section's title, with what it's about in its tooltip.
fn heading(ui: &mut Ui, title: &str, sub: &str) {
    let r = ui.label(egui::RichText::new(title).size(15.0).strong());
    if !sub.is_empty() {
        r.on_hover_text(sub);
    }
    ui.add_space(8.0);
    something_above(ui, true);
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
    if something_above(ui, true) {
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
    let (r, resp) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    let on = state == Some(true);
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, on, name));
    let t = ui.ctx().animate_value_with_time(resp.id, match state { Some(true) => 1.0, Some(false) => 0.0, None => 0.5 }, ui.style().animation_time);
    let partly = state.is_none();
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(10), if on { ACCENT() } else { RAISED() });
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
    let width = (longest + 36.0).min(320.0).min(room).max(140.0);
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
    let b = egui::Button::new(text.color(TEXT())).fill(RAISED()).stroke(Stroke::new(1.0_f32, FAINT())).corner_radius(6).min_size(vec2(0.0, 30.0));
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.add_enabled(enabled, b)
    })
    .inner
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

/// A section title for one settings value, with the note when a policy fixes it.
fn managed_heading(ui: &mut Ui, title: &str, sub: &str, key: &str) {
    ui.horizontal(|ui| {
        let r = ui.label(egui::RichText::new(title).size(15.0).strong());
        if !sub.is_empty() {
            r.on_hover_text(sub);
        }
        if policy::is_fixed(key) {
            managed_note(ui);
        }
    });
    ui.add_space(8.0);
    something_above(ui, true);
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
        if self.settings.theme != 0 && self.settings.accent < ACCENTS.len() && !self.settings.explorer_colours() {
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

    /// When Explorer's colours decide the theme and accent, says so; true then.
    fn explorer_decides(&mut self, ui: &mut Ui) -> bool {
        if !self.settings.explorer_colours() {
            return false;
        }
        let _ = ui;
        true
    }

    /// The two looks, each applied in one go: they set the settings on this page and the search box's switches as if
    /// changed by hand, and nothing remembers which was applied. Windows only, where there's an Explorer to look like.
    fn looks_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            let what = tr("Set the colours, lines, Mica, row height and icons below, and the search box's switches under Files & folders, the way Windows Explorer has them or the way Daleris looks on its own. Each stays yours to change afterwards.");
            heading(ui, tr("Look"), what);
            let managed = super::LOOKS.iter().any(|(k, ..)| policy::is_fixed(k));
            let mut chosen = None;
            for (explorer, label) in [(true, tr("Look like Windows Explorer")), (false, tr("Daleris's own look"))] {
                let (_, b) = row(ui, 0.0, label, None, what, |ui| {
                    let b = button(ui, None, tr("Apply"), true);
                    if managed {
                        ui.label(egui::RichText::new(ic(I_LOCK)).font(icon_font(11.0)).color(DIM())).on_hover_text(format!("{}\n{}", tr(MANAGED), tr("What your organization manages stays as it is.")));
                    }
                    b
                });
                if b.clicked() {
                    chosen = Some(explorer);
                }
            }
            if let Some(explorer) = chosen {
                self.settings.apply_look(explorer);
                self.settings.regex_off_if_hidden();
                self.refilter_tabs();
                self.apply_theme();
            }
        });
    }

    /// Which language Daleris shows its text in. Each language is named in itself, so anyone can find their own.
    fn language_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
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
        });
    }

    /// Explorer's lines and Mica. Windows only.
    fn window_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            heading(ui, tr("Window"), tr("How the panes and the tab bar are drawn."));
            let s = &mut self.settings;
            let mut changed = switch_row(ui, 0.0, &mut s.explorer_lines, "explorer_lines", tr("Explorer's lines"), tr("Explorer's lines between the panes and around the tab in front"), None);
            // Mica: Windows 11 only, and the window has to be made for it when it opens
            if shell::has_mica() {
                let late = s.wants_mica() && !crate::theme::mica_window();
                changed |= switch_row(ui, 0.0, &mut s.explorer_mica, "explorer_mica", tr("Mica behind the tab bar"), "", late.then(|| tr("Mica takes effect when Daleris starts again.")));
                let mica = s.explorer_mica;
                ui.add_enabled_ui(mica, |ui| {
                    changed |= switch_row(ui, SUB, &mut s.explorer_mica_bar, "explorer_mica_bar", tr("Through the tab in front too"), tr("A little of it through the tab in front and the address bar"), None);
                });
            }
            if changed {
                self.apply_theme();
            }
        });
    }

    /// Windows draws some of its icons for the light or the dark theme: when that changes, they're fetched again.
    pub(super) fn forget_system_icons(&mut self) {
        self.icons.retain(|k, _| !super::is_system_icon_key(k));
        self.icon_retry.clear();
        self.icon_asked.clear();
    }

    /// Mica behind the window, tinted for the theme, when the window was made for it and it's wanted; none otherwise.
    pub(super) fn set_backdrop(&self) {
        #[cfg(windows)]
        if self.hwnd != 0 && crate::theme::mica_window() {
            let on = self.settings.wants_mica();
            shell::set_backdrop(self.hwnd, on, pal().dark);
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

    pub(super) fn settings_ui(&mut self, ui: &mut Ui) {
        // as wide as the longest page name in the language shown, and no narrower than it was
        let longest = PAGES.iter().map(|(_, _, l)| ui.fonts_mut(|f| f.layout_no_wrap(tr(l).to_string(), FontId::proportional(14.0), TEXT()).size().x)).fold(0.0, f32::max);
        let full = (longest + 38.0 + 16.0 + 8.0 + 14.0).max(210.0);
        // too little room for the pages beside it: the list shows only its icons, each named in its tooltip
        let icons_only = ui.available_width() - full < 560.0;
        egui::Panel::left("settings_nav")
            .resizable(false)
            .exact_size(if icons_only { 60.0 } else { full })
            .frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin { left: if icons_only { 8 } else { 16 }, right: 8, top: 18, bottom: 12 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                if icons_only {
                    // the title's line, kept so the pages start where they always do
                    ui.add_space(26.0);
                } else {
                    ui.label(egui::RichText::new(tr("Settings")).size(20.0).strong());
                }
                ui.add_space(12.0);
                for (p, g, label) in PAGES {
                    // standing in for File Explorer only means something on Windows
                    if p == Page::Explorer && !cfg!(windows) {
                        continue;
                    }
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                    let active = self.settings_page == p;
                    if active {
                        ui.painter().rect_filled(r, CornerRadius::same(6), SEL());
                        ui.painter().rect_filled(Rect::from_min_size(r.left_top() + vec2(0.0, 9.0), vec2(3.0, 16.0)), CornerRadius::same(2), ACCENT());
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::same(6), HOVER());
                    }
                    let resp = if icons_only {
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(g), icon_font(15.0), if active { ACCENT() } else { DIM() });
                        resp.on_hover_text(tr(label))
                    } else {
                        ui.painter().text(r.left_center() + vec2(18.0, 0.0), Align2::CENTER_CENTER, ic(g), icon_font(14.0), if active { ACCENT() } else { DIM() });
                        ui.painter().text(r.left_center() + vec2(38.0, 0.0), Align2::LEFT_CENTER, tr(label), FontId::proportional(14.0), TEXT());
                        resp
                    };
                    if resp.clicked() {
                        self.settings_page = p;
                    }
                }
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin { left: 24, right: 24, top: 18, bottom: 12 })).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // cap the width on very wide windows; never wider than what's visible, with room kept for the scroll
                // bar, which floats over the right edge
                let w = (ui.available_width() - 8.0).min(1040.0);
                ui.set_max_width(w);
                // in a narrow window long labels take a second line rather than push the page past the edge
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                // text fields look like the file dialog's and the dropdowns: raised, with a line around them
                let v = ui.visuals_mut();
                v.extreme_bg_color = RAISED();
                v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, FAINT());
                v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, DIM());
                // what a policy fixes has its lock beside it, which says so when pointed at
                let title = PAGES.iter().find(|(p, ..)| *p == self.settings_page).map_or("", |(_, _, l)| tr(l));
                match self.settings_page {
                    Page::Appearance => {
                        page_title(ui, title, "", false);
                        self.page_appearance(ui);
                    }
                    Page::Sidebar => self.page_sidebar(ui, title),
                    Page::Ribbon => self.page_ribbon(ui, title),
                    Page::ContextMenu => {
                        page_title(ui, title, tr("This is your menu exactly as it will look. Drag items to reorder them, or drag them into \"Show more options\" or \"Not shown\". Items from Windows and installed apps (7-Zip, Git, VS Code, Photos…) are included."), policy::current().menu_locked());
                        self.menu_editor(ui);
                    }
                    Page::Files => {
                        page_title(ui, title, "", false);
                        self.page_files(ui);
                    }
                    Page::Explorer => self.page_explorer(ui, title),
                    Page::About => {
                        page_title(ui, title, "", false);
                        self.about_card(ui);
                        ui.add_space(14.0);
                        self.updates_card(ui);
                        ui.add_space(14.0);
                        self.storage_card(ui);
                    }
                }
                ui.add_space(20.0);
            });
        });
    }

    // ------------------------------------------------------------------ appearance

    fn page_appearance(&mut self, ui: &mut Ui) {
        self.language_card(ui);
        ui.add_space(14.0);
        if cfg!(windows) {
            self.looks_card(ui);
            ui.add_space(14.0);
        }
        group(ui, |ui| {
            managed_heading(ui, tr("Theme"), "", "theme");
            if cfg!(windows) && switch_row(ui, 0.0, &mut self.settings.explorer_colours, "explorer_colours", tr("Explorer's colours"), tr("Explorer's colours, following Windows's light or dark mode and accent"), None) {
                self.apply_theme();
            }
            if cfg!(windows) {
                ui.add_space(8.0);
            }
            let explorer = self.explorer_decides(ui);
            ui.add_enabled_ui(!policy::is_fixed("theme") && !explorer, |ui| ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                // all three on one line, smaller in a narrow window
                let card_w = ((ui.available_width() - 24.0) / 3.0 - 2.0).floor().clamp(80.0, 178.0);
                let accent = self.settings.palette().accent;
                for (i, name) in [(0u8, if cfg!(windows) { tr("Follow Windows") } else { tr("Follow system") }), (1, tr("Dark")), (2, tr("Light"))] {
                    let dark = match i {
                        0 => system_dark(),
                        1 => true,
                        _ => false,
                    };
                    // what's in effect: Explorer's look follows Windows
                    let chosen = if explorer { 0 } else { self.settings.theme };
                    if theme_card(ui, card_w, name, Palette::new(dark, accent), chosen == i) {
                        self.settings.theme = i;
                        self.apply_theme();
                    }
                }
            })).response.on_disabled_hover_text(if explorer { tr("Explorer's colours decide this.") } else { tr(MANAGED) });
            ui.add_space(16.0);
            managed_heading(ui, tr("Accent colour"), "", "accent2");
            let explorer = self.explorer_decides(ui);
            ui.add_enabled_ui(!policy::is_fixed("accent2") && !explorer, |ui| ui.horizontal_wrapped(|ui| {
                let dark = pal().dark;
                // Windows' own accent first: it's the default
                let mut opts: Vec<(usize, String, Color32)> = vec![(ACCENTS.len(), if cfg!(windows) { tr("Windows accent colour (follows your Windows settings)") } else { tr("System accent colour") }.into(), system_accent().unwrap_or(ACCENTS[0].1))];
                opts.extend(ACCENTS.iter().enumerate().map(|(i, a)| (i, tr(a.0).to_string(), if dark { a.1 } else { a.2 })));
                // all of them on one line: closer together, then smaller, in a narrow window
                let count = opts.len() as f32;
                let room = ui.available_width();
                let gap = if count * 34.0 + (count - 1.0) * 10.0 <= room { 10.0 } else { 4.0 };
                let slot = ((room - (count - 1.0) * gap) / count).clamp(24.0, 34.0);
                let k = slot / 34.0;
                ui.spacing_mut().item_spacing = vec2(gap, 10.0);
                for (n, (i, name, c)) in opts.into_iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(slot, slot), Sense::click());
                    let chosen = if explorer { n == 0 } else { self.settings.accent == i };
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), chosen, &name));
                    ui.painter().circle_filled(r.center(), 13.0 * k, c);
                    if n == 0 {
                        // mark the Windows option with the Windows logo squares
                        for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                            let q = Rect::from_center_size(r.center() + vec2(dx * 2.6, dy * 2.6) * k, vec2(4.2, 4.2) * k);
                            ui.painter().rect_filled(q, CornerRadius::ZERO, Color32::from_white_alpha(230));
                        }
                    }
                    if chosen {
                        ui.painter().circle_stroke(r.center(), 16.0 * k, Stroke::new(2.0_f32, TEXT()));
                    } else if resp.hovered() || resp.has_focus() {
                        ui.painter().circle_stroke(r.center(), 16.0 * k, Stroke::new(1.0_f32, FAINT()));
                    }
                    if resp.on_hover_text(name).clicked() {
                        self.settings.accent = i;
                        self.apply_theme();
                    }
                }
            })).response.on_disabled_hover_text(if explorer { tr("Explorer's colours decide this.") } else { tr(MANAGED) });
            ui.add_space(16.0);
            managed_heading(ui, tr("Row height"), tr("How tall each row in the file list is."), "density");
            ui.add_enabled_ui(!policy::is_fixed("density"), |ui| ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                for (i, l) in [tr("Compact"), tr("Normal"), tr("Comfortable")].iter().enumerate() {
                    if self.density_card(ui, i as u8, l) {
                        self.settings.density = i as u8;
                        self.save_settings();
                    }
                }
            }));
        });
        ui.add_space(14.0);
        if cfg!(windows) {
            self.window_card(ui);
            ui.add_space(14.0);
        }
        group(ui, |ui| {
            heading(ui, tr("Title bar"), tr("The bar with the tabs at the top of the window."));
            let own_tip = if cfg!(windows) { tr("Use the Daleris title bar (off = standard Windows title bar)") } else { tr("Use the Daleris title bar (off = the system's own title bar)") };
            if switch_row(ui, 0.0, &mut self.settings.title_custom, "title_custom", tr("Daleris title bar"), own_tip, None) {
                self.set_titlebar();
                self.save_settings();
            }
            ui.add_enabled_ui(self.settings.title_custom, |ui| {
                let mut ch = switch_row(ui, 0.0, &mut self.settings.title_logo, "title_logo", tr("Show the logo"), "", None);
                ch |= switch_row(ui, 0.0, &mut self.settings.title_name, "title_name2", tr("Show the app name"), "", None);
                let shown = self.settings.title_logo || self.settings.title_name;
                ui.add_enabled_ui(shown, |ui| {
                    ch |= switch_row(ui, SUB, &mut self.settings.title_brand_settings, "title_brand_settings", tr("Click them to open Settings"), tr("Click them to open Settings, in place of the settings button"), None);
                });
                if ch {
                    self.save_settings();
                }
            });
            let brand = self.settings.brand_opens_settings();
            let gear_tip = if brand { format!("{}\n{}", tr("Settings also opens with Ctrl+,"), tr("The logo and name are the settings button.")) } else { tr("Settings also opens with Ctrl+,").to_string() };
            ui.add_enabled_ui(!brand, |ui| {
                if switch_row(ui, 0.0, &mut self.settings.title_gear, "title_gear", tr("Show the settings button"), &gear_tip, None) {
                    self.save_settings();
                }
            });
        });
        ui.add_space(14.0);
        group(ui, |ui| {
            managed_heading(ui, tr("App icon"), tr("Daleris's icon in the title bar, on the taskbar and on your own shortcuts to it."), "app_icon");
            ui.add_enabled_ui(!policy::is_fixed("app_icon"), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (i, (id, name)) in LOGOS.iter().enumerate() {
                        if logo_card(ui, i, tr(name), logo() == i) && logo() != i {
                            self.settings.app_icon = id.to_string();
                            self.save_settings();
                        }
                    }
                });
            });
        });
        ui.add_space(14.0);
        group(ui, |ui| {
            managed_heading(ui, tr("Icon pack"), tr("How files and folders are drawn everywhere in the app."), "iconpack");
            let mut packs: Vec<(String, String)> = vec![("flat".into(), tr("Objects").into()), (file_icons::SHEETS_PACK.into(), tr("Sheets").into()), ("phosphor".into(), "Phosphor".into())]; // i18n-ignore: names of icon packs
            if !prefers_bundled_icons() {
                packs.insert(0, ("system".into(), tr("Windows (system icons)").into()));
            }

            packs.extend(list_icon_packs().into_iter().map(|p| (p.clone(), p)));
            let pack_free = !policy::is_fixed("iconpack");
            for (id, name) in packs {
                let selected = self.settings.pack() == id;
                let fill = if selected { SEL() } else { RAISED() };
                let resp = ui
                    .add_enabled_ui(pack_free, |ui| {
                        egui::Frame::new()
                            .fill(fill)
                            .stroke(Stroke::new(1.0_f32, if selected { ACCENT() } else { LINE() }))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let name_w = (ui.available_width() * 0.4).min(190.0);
                                    ui.add_sized(vec2(name_w, 28.0), egui::Label::new(egui::RichText::new(&name).strong()).selectable(false).truncate()).on_hover_text(&name);
                                    self.pack_preview(ui, &id);
                                });
                            })
                            .response
                            .interact(Sense::click())
                    })
                    .inner;
                if resp.clicked() && !selected && pack_free {
                    self.settings.icon_pack = id.clone();
                    self.save_settings();
                }
                ui.add_space(6.0);
            }
            // Windows's icons are Windows's: it has none for these
            let own = self.settings.pack() != "system";
            let mut off = false;
            let shown = if own { &mut self.settings.named_folders } else { &mut off };
            let tip = tr("Folders with a well-known name, such as AppData, Games, Templates, .git or node_modules, have an icon of their own. Documents, Downloads and the other personal folders always do. Not with the Windows icons.");
            if ui.add_enabled_ui(own, |ui| switch_row(ui, 0.0, shown, "folder_icons", tr("Icons for well-known folders"), tip, None)).inner {
                self.save_settings();
            }
            if !prefers_bundled_icons() {
                let items: Vec<(String, bool)> = [tr("Windows's blank page"), tr("Icon from Objects"), tr("Icon from Sheets"), tr("Icon from Phosphor")].iter().map(|l| (l.to_string(), true)).collect();
                let at = policy::GAPS.iter().position(|g| *g == self.settings.icon_gaps).unwrap_or(0);
                let tip = tr("With the Windows icons: what files show whose type Windows doesn't know, as no program on this PC has an icon for it.");
                let picked = ui.add_enabled_ui(!own, |ui| dropdown_row(ui, 0.0, "icon_gaps", tr("Files Windows has no icon for"), tip, &items[at].0.clone(), &items, Some(at))).inner;
                if let Some(i) = picked {
                    self.settings.icon_gaps = policy::GAPS[i].into();
                    self.save_settings();
                }
            }
            // neither Windows's icons nor Phosphor's have them
            let own = !["system", "phosphor"].contains(&self.settings.gap_pack().unwrap_or(self.settings.pack()));
            let items: Vec<(String, bool)> = [tr("Always"), tr("Not when pointed at or selected"), tr("Never")].iter().map(|l| (l.to_string(), true)).collect();
            let at = policy::BADGES.iter().position(|b| *b == self.settings.badges).unwrap_or(0);
            let tip = tr("A small badge on a file for what it's about, by the words in its name: a log, an invoice, a backup. Not with the Windows icons or Phosphor.");
            let picked = ui.add_enabled_ui(own, |ui| dropdown_row(ui, 0.0, "badges", tr("Badges for what a file is about"), tip, &items[at].0.clone(), &items, Some(at))).inner;
            if let Some(i) = picked {
                self.settings.badges = policy::BADGES[i].into();
                self.save_settings();
            }
            ui.add_space(4.0);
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

    /// A miniature file list drawn at one row height, so the choice is visible.
    fn density_card(&mut self, ui: &mut Ui, density: u8, label: &str) -> bool {
        let row_h = [24.0, 28.0, 34.0][density as usize];
        let rows = 4;
        let (r, resp) = ui.allocate_exact_size(vec2(230.0, rows as f32 * row_h + 34.0), Sense::click());
        let selected = self.settings.density() == density;
        let list = Rect::from_min_size(r.min, vec2(r.width(), rows as f32 * row_h + 8.0));
        ui.painter().rect_filled(list, CornerRadius::same(8), BG());
        let samples = [(tr("Documents"), "", true), (tr("Holiday.jpg"), "jpg", false), (tr("Report.pdf"), "pdf", false), (tr("notes.txt"), "txt", false)];
        let docs = self.places.iter().find(|p| p.name == "Documents").map(|p| p.path.clone()).unwrap_or_default(); // i18n-ignore: a place name the code compares
        for (k, (name, ext, dir)) in samples.iter().enumerate() {
            let rr = Rect::from_min_size(list.min + vec2(4.0, 4.0 + k as f32 * row_h), vec2(list.width() - 8.0, row_h));
            if k == 1 {
                ui.painter().rect_filled(rr.shrink2(vec2(0.0, 1.0)), CornerRadius::same(4), SEL());
            }
            let ic_r = Rect::from_center_size(pos2(rr.left() + 14.0, rr.center().y), vec2(16.0, 16.0));
            let p = if *dir { docs.clone() } else { PathBuf::from(format!("x.{ext}")) };
            self.draw_icon(ui, ic_r, &p, ext, *dir, if *dir { fsx::A_READONLY } else { 0 });
            ui.painter().text(pos2(rr.left() + 30.0, rr.center().y), Align2::LEFT_CENTER, *name, FontId::proportional(12.5), TEXT());
            ui.painter().text(pos2(rr.right() - 6.0, rr.center().y), Align2::RIGHT_CENTER, "2026-11-02", FontId::proportional(11.0), FAINT());
        }
        let stroke = if selected { Stroke::new(2.0_f32, ACCENT()) } else if resp.hovered() { Stroke::new(1.0_f32, DIM()) } else { Stroke::new(1.0_f32, LINE()) };
        ui.painter().rect_stroke(list, CornerRadius::same(8), stroke, StrokeKind::Outside);
        ui.painter().text(pos2(r.left() + 2.0, r.bottom() - 12.0), Align2::LEFT_CENTER, label, FontId::proportional(13.5), if selected { TEXT() } else { DIM() });
        resp.clicked()
    }

    /// A row of sample icons drawn with icon pack `id`.
    fn pack_preview(&mut self, ui: &mut Ui, id: &str) {
        let saved = std::mem::replace(&mut self.settings.icon_pack, id.to_string());
        let docs = self.places.iter().find(|p| p.name == "Documents").map(|p| p.path.clone()); // i18n-ignore: a place name the code compares
        let desk = self.places.iter().find(|p| p.name == "Desktop").map(|p| p.path.clone()); // i18n-ignore: a place name the code compares
        let mut samples: Vec<(PathBuf, String, bool)> = Vec::new();
        samples.push((PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }), String::new(), true));
        if let Some(d) = desk {
            samples.push((d, String::new(), true));
        }
        if let Some(d) = docs {
            samples.push((d, String::new(), true));
        }
        // a name without a word in it, which has the plain folder
        samples.push((PathBuf::from("/_sample/_"), String::new(), true));
        samples.push((PathBuf::from(if cfg!(windows) { r"C:\_sample\Games" } else { "/_sample/games" }), String::new(), true));
        for e in ["txt", "pdf", "jpg", "mp3", "mp4", "zip", "rs", "exe"] {
            samples.push((PathBuf::from(format!("x.{e}")), e.into(), false));
        }
        for (p, ext, dir) in samples {
            // as many as there's room for
            if ui.available_width() < 26.0 {
                break;
            }
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            let attrs = if dir && p.to_string_lossy().contains("_sample") { 0 } else { fsx::A_READONLY };
            let path = if ext == "exe" { PathBuf::from(r"C:\Windows\explorer.exe") } else { p };
            self.draw_icon(ui, r.shrink(2.0), &path, &ext, dir, attrs);
        }
        self.settings.icon_pack = saved;
    }

    // ------------------------------------------------------------------ sidebar editor

    fn page_sidebar(&mut self, ui: &mut Ui, title: &str) {
        let locked = policy::current().sidebar_locked();
        page_title(
            ui,
            title,
            tr("Show, hide and reorder sections and the places in them. In the sidebar itself you can also drag places to reorder them, \
                drag folders from the file list onto a section title to pin them, and right-click anything for more."),
            locked,
        );
        ui.add_enabled_ui(!locked, |ui| self.sidebar_editor(ui));
    }

    fn sidebar_editor(&mut self, ui: &mut Ui) {
        let model = self.sidebar_model();
        let n = model.len();
        for (si, sec) in model.iter().enumerate() {
            group(ui, |ui| {
                let shown_name = if sec.custom { sec.title.clone() } else { tr_dyn(&sec.title) };
                let mut add_folder = false;
                let act = list_row(ui, sec.visible, &shown_name, sec.custom.then(|| (I_DELETE, tr("Delete section"))), (si > 0).then(|| tr("Move section up")), (si + 1 < n).then(|| tr("Move section down")), |ui| {
                    if sec.accepts_pins {
                        add_folder = small_btn(ui, I_ADD, tr("Add folder…"));
                    }
                }, |ui| {
                    if sec.custom {
                        let mut title = sec.title.clone();
                        let field = ui.add(egui::TextEdit::singleline(&mut title).desired_width(ui.available_width().min(220.0)).font(FontId::proportional(14.0)));
                        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Section name")));
                        if field.changed() {
                            if let Some(s) = self.settings.section_mut(&sec.id) {
                                s.title = title;
                            }
                            self.save_settings();
                        }
                    } else {
                        ui.add(egui::Label::new(egui::RichText::new(&shown_name).size(14.0).strong().color(if sec.visible { TEXT() } else { FAINT() })).truncate());
                    }
                });
                if act.switch {
                    if let Some(s) = self.settings.section_mut(&sec.id) {
                        s.visible = !sec.visible;
                    }
                    self.save_settings();
                }
                if act.remove {
                    self.settings.sections.retain(|s| s.id != sec.id);
                    self.save_settings();
                }
                if act.up {
                    self.move_section(&sec.id, -1);
                }
                if act.down {
                    self.move_section(&sec.id, 1);
                }
                if add_folder {
                    let id = sec.id.clone();
                    self.pick_folder(move |app, p| app.pin_to(&id, p));
                }
                let m = sec.items.len();
                for (ii, item) in sec.items.iter().enumerate() {
                    // a place or a drive in the language shown, a pinned folder by its own name
                    let label = if item.pinned { item.label.clone() } else { tr_dyn(&item.label) };
                    let act = list_row(ui, item.visible, &label, item.pinned.then(|| (I_CLOSE, tr("Unpin"))), (ii > 0).then(|| tr("Move up")), (ii + 1 < m).then(|| tr("Move down")), |_| {}, |ui| {
                        ui.add_space(SUB);
                        let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                        self.side_icon(ui, r, item);
                        // a pinned folder's name can be long: it's cut short before "pinned"
                        let pinned = item.pinned.then(|| egui::RichText::new(tr("pinned")).small().color(FAINT()));
                        let keep = if item.pinned { button_w(ui, tr("pinned"), FontId::proportional(11.0)) + 8.0 } else { 0.0 };
                        row_label(ui, egui::RichText::new(&label).color(if item.visible && sec.visible { TEXT() } else { FAINT() }), keep);
                        if let Some(p) = pinned {
                            ui.label(p);
                        }
                    });
                    if act.switch {
                        self.toggle_side_item(&sec.id, &item.key);
                    }
                    if act.remove {
                        if let Some(s) = self.settings.section_mut(&sec.id) {
                            s.pins.retain(|p| side_key(p) != item.key);
                        }
                        self.save_settings();
                    }
                    if act.up {
                        self.move_side_item(&sec.id, &item.key, None, -1);
                    }
                    if act.down {
                        self.move_side_item(&sec.id, &item.key, None, 1);
                    }
                }
            });
            ui.add_space(10.0);
        }
        ui.horizontal_wrapped(|ui| {
            whole_words(ui);
            if button(ui, Some(I_ADD), tr("New section"), true).clicked() {
                self.new_section(None);
                self.renaming_section = None; // rename right here instead
            }
            if button(ui, None, tr("Reset sidebar"), true).clicked() {
                let pins: Vec<(String, Vec<PathBuf>)> = self.settings.sections.iter().map(|s| (s.id.clone(), s.pins.clone())).collect();
                self.settings.sections = default_sections();
                for (id, p) in pins {
                    if let Some(s) = self.settings.section_mut(&id) {
                        s.pins = p;
                    }
                }
                self.settings.side_hidden.clear();
                self.settings.side_order.clear();
                self.save_settings();
            }
        });
    }

    // ------------------------------------------------------------------ ribbon bar editor

    fn page_ribbon(&mut self, ui: &mut Ui, title: &str) {
        let locked = policy::current().ribbon_locked();
        page_title(ui, title, tr("Show, hide and reorder what's in the bar above the file list, and choose which side each item sits on."), locked);
        self.ribbon_preview(ui);
        ui.add_space(10.0);
        group(ui, |ui| {
            if switch_row(ui, 0.0, &mut self.settings.ribbon_colours, "ribbon_colours", tr("Commands in colour"), tr("Commands in colour, as in Explorer"), None) {
                self.save_settings();
            }
        });
        ui.add_space(10.0);
        ui.add_enabled_ui(!locked, |ui| {
            self.ribbon_side(ui, true);
            ui.add_space(10.0);
            self.ribbon_side(ui, false);
            ui.add_space(10.0);
            if button(ui, None, tr("Reset ribbon bar"), true).clicked() {
                let d = Settings::baseline();
                self.settings.ribbon_left = d.ribbon_left;
                self.settings.ribbon_right = d.ribbon_right;
                self.settings.ribbon_hidden = d.ribbon_hidden;
                self.save_settings();
            }
        });
    }

    /// The bar as it will look, so a change can be seen without leaving Settings.
    fn ribbon_preview(&self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(8), PANEL());
        painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
        let colour = |id: &str| if self.settings.ribbon_colours { command_colour(id) } else { None }.unwrap_or(TEXT());
        let item_w = |id: &str| -> (f32, Option<Arc<egui::Galley>>) {
            let (glyph, word) = match id {
                "new" => (I_ADD, tr("New")),
                "sort" => (I_SORT, tr("Sort: Name")),
                "view" => (I_LIST, tr("View")),
                _ => return (if id.starts_with("sep") { 22.0 } else { 34.0 }, None),
            };
            let mut job = egui::text::LayoutJob::default();
            job.append(ic(glyph), 0.0, egui::TextFormat::simple(icon_font(13.5), colour(id)));
            job.append(&format!("  {word}"), 0.0, egui::TextFormat::simple(icon_font(13.5), TEXT()));
            let g = painter.layout_job(job);
            (g.size().x + 16.0, Some(g))
        };
        let draw = |x: f32, id: &str, w: f32, galley: Option<Arc<egui::Galley>>| {
            let cy = rect.center().y;
            if let Some(g) = galley {
                painter.galley(pos2(x + 8.0, cy - g.size().y / 2.0), g, TEXT());
            } else if id.starts_with("sep") {
                painter.line_segment([pos2(x + w / 2.0, cy - 11.0), pos2(x + w / 2.0, cy + 11.0)], Stroke::new(1.0_f32, LINE()));
            } else if let Some((_, g, _)) = RIBBON_ITEMS.iter().find(|(k, _, _)| *k == id) {
                painter.text(pos2(x + w / 2.0, cy), Align2::CENTER_CENTER, ic(g), icon_font(15.0), colour(id));
            }
        };
        let mut right = rect.right() - 8.0;
        for id in self.settings.ribbon_shown(&self.settings.ribbon_right).iter().rev() {
            let (w, g) = item_w(id);
            right -= w;
            draw(right, id, w, g);
        }
        // in a narrow window the left side stops before the right one rather than run into it
        let mut x = rect.left() + 8.0;
        for id in self.settings.ribbon_shown(&self.settings.ribbon_left) {
            let (w, g) = item_w(&id);
            if x + w > right - 8.0 {
                break;
            }
            draw(x, &id, w, g);
            x += w;
        }
    }

    /// One side of the bar: the same rows as the sidebar editor, plus a button to change sides.
    fn ribbon_side(&mut self, ui: &mut Ui, left: bool) {
        group(ui, |ui| {
            heading(ui, if left { tr("Left side") } else { tr("Right side") }, "");
            let ids = if left { self.settings.ribbon_left.clone() } else { self.settings.ribbon_right.clone() };
            let m = ids.len();
            for (i, id) in ids.iter().enumerate() {
                let Some((_, glyph, label)) = RIBBON_ITEMS.iter().find(|(k, _, _)| k == id) else { continue };
                if id == "more" && !cfg!(windows) {
                    continue;
                }
                let vis = !self.settings.ribbon_hidden.contains(id);
                let side = if left { (I_FWD, tr("Move to the right side")) } else { (I_BACK, tr("Move to the left side")) };
                let act = list_row(ui, vis, tr(*label), Some(side), (i > 0).then(|| tr("Move up (further left in the bar)")), (i + 1 < m).then(|| tr("Move down (further right in the bar)")), |_| {}, |ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(glyph), icon_font(14.0), if vis { ACCENT() } else { FAINT() });
                    row_label(ui, egui::RichText::new(tr(*label)).color(if vis { TEXT() } else { FAINT() }), 0.0);
                });
                if act.switch {
                    if vis {
                        self.settings.ribbon_hidden.insert(id.clone());
                    } else {
                        self.settings.ribbon_hidden.remove(id);
                    }
                    self.save_settings();
                }
                if act.remove {
                    self.ribbon_switch_side(id, left);
                }
                if act.up {
                    self.ribbon_move(left, i, i - 1);
                }
                if act.down {
                    self.ribbon_move(left, i, i + 1);
                }
            }
        });
    }

    fn ribbon_move(&mut self, left: bool, from: usize, to: usize) {
        let side = if left { &mut self.settings.ribbon_left } else { &mut self.settings.ribbon_right };
        if from < side.len() && to < side.len() {
            side.swap(from, to);
            self.save_settings();
        }
    }

    /// Move an item to the other side, to the end nearest the side it came from.
    fn ribbon_switch_side(&mut self, id: &str, from_left: bool) {
        if from_left {
            self.settings.ribbon_left.retain(|k| k != id);
            self.settings.ribbon_right.insert(0, id.to_string());
        } else {
            self.settings.ribbon_right.retain(|k| k != id);
            self.settings.ribbon_left.push(id.to_string());
        }
        self.save_settings();
    }

    // ------------------------------------------------------------------ files

    /// What this is, which version, and where it comes from.
    fn about_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                paint_logo(ui.painter(), r);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("Daleris").size(20.0).strong()); // i18n-ignore: the app's name
                    ui.label(trf!("Version {version}", version = crate::update::CURRENT));
                    ui.label(egui::RichText::new(tr("A file explorer built for speed. Free software under the GPL-3.0 licence.")).color(DIM()));
                    ui.add_space(8.0);
                    // links, in the accent colour, underlined under the pointer, which turns into a hand; in a
                    // narrow window they go on in the same column
                    ui.horizontal_wrapped(|ui| {
                        whole_words(ui);
                        ui.spacing_mut().item_spacing = vec2(20.0, 6.0);
                        for (label, url) in [
                            (tr("Project"), crate::update::PROJECT.to_string()),
                            (tr("What's new"), crate::update::RELEASES.to_string()),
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
        });
    }

    /// Whether there's a newer version, and whether to install it without asking.
    fn updates_card(&mut self, ui: &mut Ui) {
        use crate::update::{Install, Status};
        let status = self.updater.as_ref().map_or(Status::Idle, |u| u.status());
        let install = self.updater.as_ref().map_or(Install::Unmanaged, |u| u.install.clone());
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
                    clicked_install = ui.add(primary_button(tr("Install update"), true).min_size(vec2(0.0, 30.0))).clicked();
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
        group(ui, |ui| {
            heading(ui, tr("Settings file & log"), tr("Settings are a plain text file. If Daleris crashes, the details are in the log."));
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
        });
    }

    fn page_files(&mut self, ui: &mut Ui) {
        let mut ch = false;
        group(ui, |ui| {
            let (hidden_label, hidden_tip) = if cfg!(windows) { (tr("Show hidden and system items"), String::new()) } else { (tr("Show hidden items"), format!("{}\n{}", tr("Names starting with a dot."), tr("Ctrl+Shift+. switches it for now."))) };
            if switch_row(ui, 0.0, &mut self.settings.show_hidden, "hidden", hidden_label, &hidden_tip, None) {
                self.refilter_tabs();
                ch = true;
            }
            // on Linux and macOS a leading dot is what makes a name hidden, so the switch above covers them
            if cfg!(windows) && switch_row(ui, 0.0, &mut self.settings.hide_dotfiles, "hide_dots", tr("Hide dotfiles and dotfolders"), tr("Names starting with a dot, such as .git or .env. This works on top of the setting above: an item stays hidden if either one hides it. Ctrl+Shift+. switches it for now."), None) {
                self.refilter_tabs();
                ch = true;
            }
            ch |= switch_row(ui, 0.0, &mut self.settings.show_ext, "ext", tr("Show file name extensions"), "", None);
            ch |= switch_row(ui, 0.0, &mut self.settings.show_preview, "preview", tr("Show the preview pane"), "", None);
            if switch_row(ui, 0.0, &mut self.settings.folder_sizes, "folder_sizes", tr("Show folder sizes"), tr("Everything inside each folder, counted in the background."), None) {
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
                ch = true;
            }
            if switch_row(ui, SUB, &mut self.settings.folder_sizes_network, "folder_sizes_network", tr("On network drives too"), tr("Counting lists every folder below on the server, which loads it and can look like an attack to its antivirus."), None) {
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
                ch = true;
            }
            ch |= switch_row(ui, 0.0, &mut self.settings.open_archives, "open_archives", tr("Open archives like folders"), tr("ZIP, 7z, RAR and tar files show what's in them here, without being extracted."), None);
            if switch_row(ui, 0.0, &mut self.settings.no_tabs, "no_tabs", tr("No tabs"), tr("Every folder opens in a window of its own, and the title bar shows its name where the tabs were."), None) {
                ch = true;
                if self.settings.no_tabs {
                    self.acts.push(Act::TabsToWindows);
                }
            }
            let tabs = !self.settings.no_tabs;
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
            let mut tip = tr("With Shift, the + button and Ctrl+Shift+T open the same folder as the tab in front, whatever is set here.").to_string();
            if folder {
                tip = format!("{now}\n\n{tip}");
            }
            let picked = ui.add_enabled_ui(tabs, |ui| dropdown_row(ui, 0.0, "new_tab", tr("New tabs open"), &tip, &items[at].0.clone(), &items, Some(at))).inner;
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
            let views = [(View::Details, tr("Details")), (View::Icons, tr("Large icons"))];
            let items: Vec<(String, bool)> = views.iter().map(|(_, l)| (l.to_string(), true)).collect();
            let at = views.iter().position(|(v, _)| *v == self.settings.view);
            if let Some(i) = dropdown_row(ui, 0.0, "view", tr("Default view"), "", at.map_or("", |a| views[a].1), &items, at) {
                self.settings.view = views[i].0;
                ch = true;
            }
            if shell::HAS_NATIVE_PROPERTIES {
                ch |= switch_row(ui, 0.0, &mut self.settings.native_props, "native_props", tr("Windows Properties dialog"), tr("Use the Windows Properties dialog instead of Daleris's"), None);
            }
            // Windows opens a drive that was just connected as a folder, which comes here with "Open folders in Daleris"
            if cfg!(windows) {
                let (drives, drives_tip) = if tabs {
                    (tr("Open new drives in a tab"), tr("Open a tab for a drive when it's connected, such as a USB stick"))
                } else {
                    (tr("Open new drives in a window"), tr("Open a window for a drive when it's connected, such as a USB stick"))
                };
                ch |= switch_row(ui, 0.0, &mut self.settings.open_new_drives, "open_new_drives", drives, drives_tip, None);
                // without tabs it always does
                let mut always = true;
                let start = if tabs { &mut self.settings.start_new_window } else { &mut always };
                ch |= ui.add_enabled_ui(tabs, |ui| switch_row(ui, 0.0, start, "start_new_window", tr("Open a new window on each start"), tr("Starting Daleris again opens a new window (off: a new tab in the open window)"), None)).inner;
            }
            let share_tip = format!(
                "{}\n\n{}",
                tr("On network shares, let other people's Daleris see what you copy, move, delete and have open"),
                tr("Daleris leaves a small hidden note in the folder, with your name and your Windows account picture, and removes it when it's done. Notes from others show the same way.")
            );
            ch |= switch_row(ui, 0.0, &mut self.settings.share_marks, "share_marks", tr("Show your activity on network shares"), &share_tip, None);
        });
        ui.add_space(12.0);
        group(ui, |ui| {
            heading(ui, tr("Search"), "");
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
            if switch_row(ui, SUB, &mut self.settings.nested_search_network, "nested_search_network", tr("On network drives too"), tr("Searching lists every folder below on the server, which loads it and can look like an attack to its antivirus. Off, the status bar offers it for one search at a time."), None) {
                self.refilter_tabs();
                ch = true;
            }
            ch |= switch_row(ui, SUB, &mut self.settings.search_hide_sub, "search_hide_sub", tr("Hide its switch in the search box"), "", None);
            if switch_row(ui, 0.0, &mut self.settings.regex_search, "regex_search", tr("Regular expressions"), tr("Treat searches as regular expressions"), None) {
                self.refilter_tabs();
                ch = true;
            }
            if switch_row(ui, SUB, &mut self.settings.search_hide_regex, "search_hide_regex", tr("Hide its switch in the search box"), tr("Hiding it turns regular expressions off."), None) {
                let was = self.settings.regex_search;
                self.settings.regex_off_if_hidden();
                if was != self.settings.regex_search {
                    self.refilter_tabs();
                }
                ch = true;
            }
            let help_tip = format!("{}\n{}", tr("Hide the help button (?) in the search box"), tr("It has the search syntax, Search all drives and Rescan the index."));
            ch |= switch_row(ui, 0.0, &mut self.settings.search_hide_help, "search_hide_help", tr("Hide the help button"), &help_tip, None);
        });
        if ch {
            self.save_settings();
        }
        ui.add_space(12.0);
        self.search_skip_card(ui);
        ui.add_space(12.0);
        self.sort_card(ui);
    }

    /// What search never finds: ready-made groups, hidden and system items, and lists of the person's own.
    fn search_skip_card(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            heading(ui, tr("Leave out of search"), tr("Search never finds what's switched on here, and doesn't look inside those folders, which also makes it faster. A search started in one of them does look there."));
            let mut ch = false;
            for (g, (key, name, _, _)) in search::SKIP_GROUPS.iter().enumerate() {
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
                    if rule_chip(ui, item, false, why(item)) {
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
        group(ui, |ui| {
            heading(ui, tr("Sorting"), tr("A folder keeps the sort you choose for it, wherever it opens. Every other folder starts like this:"));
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
/// that can't be used has a warning outline, and why in its tooltip.
fn rule_chip(ui: &mut Ui, text: &str, locked: bool, invalid: Option<String>) -> bool {
    let mut removed = false;
    let stroke = Stroke::new(1.0_f32, if invalid.is_some() { WARN() } else { LINE() });
    let chip = egui::Frame::new().fill(RAISED()).stroke(stroke).corner_radius(13).inner_margin(egui::Margin { left: 10, right: 2, top: 0, bottom: 0 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(egui::RichText::new(text).size(12.5).color(if locked { DIM() } else { TEXT() }));
            if locked {
                let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_LOCK), icon_font(11.0), DIM());
                resp.on_hover_text(tr(MANAGED));
            } else {
                removed = small_btn(ui, I_CLOSE, tr("Remove"));
            }
        });
    });
    if let Some(why) = invalid {
        chip.response.on_hover_text(why);
    }
    removed
}

/// Buttons and choices in this row keep their words on one line, moving whole to the next line when out of room.
fn whole_words(ui: &mut Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
}

/// How wide a button or selectable label with this text is drawn, to know before drawing it whether it fits.
fn button_w(ui: &mut Ui, text: &str, font: FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font, TEXT()).size().x) + 2.0 * ui.spacing().button_padding.x
}

/// A list row's name, leaving `keep` free after it: cut short with "…" when it doesn't fit, the whole name in its
/// tooltip.
fn row_label(ui: &mut Ui, text: egui::RichText, keep: f32) {
    let w = (ui.available_width() - keep).max(40.0);
    ui.scope(|ui| {
        ui.set_max_width(w);
        ui.add(egui::Label::new(text).truncate());
    });
}

/// A small icon button, named for a screen reader by its tooltip.
pub(super) fn small_btn(ui: &mut Ui, glyph: &'static str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), HOVER());
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0_f32, TEXT()), StrokeKind::Inside);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(glyph), icon_font(12.0), DIM());
    resp.on_hover_text(tip).clicked()
}

/// What was clicked in a list row.
#[derive(Default)]
struct ListAct {
    switch: bool,
    remove: bool,
    up: bool,
    down: bool,
}

/// A row of the sidebar or ribbon bar editor: what `name` draws on the left, and at the right edge the switch that
/// shows or hides it, then the remove button, down and up, and what `extra` adds before them. A button that doesn't
/// apply to this row keeps its room, so each column lines up from row to row and nothing moves.
#[allow(clippy::too_many_arguments)]
fn list_row(ui: &mut Ui, shown: bool, label: &str, remove: Option<(&'static str, &str)>, up: Option<&str>, down: Option<&str>, extra: impl FnOnce(&mut Ui), name: impl FnOnce(&mut Ui)) -> ListAct {
    let mut act = ListAct::default();
    let w = ui.available_width();
    ui.allocate_ui_with_layout(vec2(w, 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_size(vec2(w, 34.0));
        act.switch = switch(ui, Some(shown), label).clicked();
        let slot = |ui: &mut Ui, b: Option<(&'static str, &str)>| match b {
            Some((g, tip)) => small_btn(ui, g, tip),
            None => {
                ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                false
            }
        };
        act.remove = slot(ui, remove);
        act.down = slot(ui, down.map(|t| (I_CHEV_D, t)));
        act.up = slot(ui, up.map(|t| (I_CHEV_U, t)));
        extra(ui);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), name);
    });
    act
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

/// A clickable miniature of the window in a given theme.
/// A clickable miniature of the window in a given theme, `w` wide (178 at most), drawn to scale.
/// One of the logos to choose from, large, on what's behind it.
fn logo_card(ui: &mut Ui, which: usize, name: &str, selected: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(132.0, 122.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, name));
    let card = Rect::from_min_size(r.min, vec2(132.0, 92.0));
    ui.painter().rect_filled(card, CornerRadius::same(8), if resp.hovered() { HOVER() } else { RAISED() });
    ui.painter().rect_stroke(card, CornerRadius::same(8), Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, if selected { ACCENT() } else { LINE() }), StrokeKind::Outside);
    if resp.has_focus() {
        ui.painter().rect_stroke(card.expand(3.0), CornerRadius::same(10), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
    }
    paint_one_logo(ui.painter(), Rect::from_center_size(card.center(), vec2(60.0, 60.0)), which);
    let gal = truncated(ui, name, FontId::proportional(13.5), if selected { TEXT() } else { DIM() }, 130.0);
    ui.painter().galley(pos2(r.left() + 2.0, r.bottom() - 12.0 - gal.size().y / 2.0), gal, TEXT());
    resp.clicked()
}

fn theme_card(ui: &mut Ui, w: f32, name: &str, p: Palette, selected: bool) -> bool {
    let s = w / 178.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 96.0 * s + 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, name));
    let painter = ui.painter();
    let shot = Rect::from_min_size(r.min, vec2(w, 96.0 * s));
    painter.rect_filled(shot, CornerRadius::same(8), p.bg);
    painter.rect_filled(Rect::from_min_size(shot.min, vec2(w, 16.0 * s)), CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, p.chrome);
    painter.rect_filled(Rect::from_min_size(shot.min + vec2(0.0, 16.0 * s), vec2(46.0 * s, 80.0 * s)), CornerRadius { nw: 0, ne: 0, sw: 8, se: 0 }, p.panel);
    for i in 0..4 {
        let y = shot.top() + (26.0 + i as f32 * 16.0) * s;
        let row = Rect::from_min_size(pos2(shot.left() + 54.0 * s, y), vec2(w - 64.0 * s, 10.0 * s));
        painter.rect_filled(row, CornerRadius::same(3), if i == 1 { p.sel_strong } else { p.raised });
        painter.rect_filled(Rect::from_min_size(pos2(shot.left() + 8.0 * s, y), vec2(30.0 * s, 6.0 * s)), CornerRadius::same(3), if i == 0 { p.accent } else { p.line });
    }
    painter.rect_stroke(shot, CornerRadius::same(8), Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, if selected { ACCENT() } else { LINE() }), StrokeKind::Outside);
    if resp.has_focus() {
        painter.rect_stroke(shot.expand(3.0), CornerRadius::same(10), Stroke::new(2.0_f32, TEXT()), StrokeKind::Outside);
    }
    // a long name is cut short, the whole of it in the tooltip
    let col = if selected { TEXT() } else { DIM() };
    let gal = truncated(ui, name, FontId::proportional(13.5), col, w - 2.0);
    let cut = gal.size().x >= w - 3.0;
    painter.galley(pos2(r.left() + 2.0, r.bottom() - 12.0 - gal.size().y / 2.0), gal, col);
    let resp = if cut { resp.on_hover_text(name) } else { resp };
    resp.clicked()
}
