//! Icons for the items and groups of the right-click menu, one's own commands above all: one of Daleris's, or an SVG from a file or the
//! clipboard, and a prompt to have an AI draw one that fits. `svg_icon` looks after what an SVG may be.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;

use super::menu::{entry_icon, MEntry, MKind};
use super::menu_layout::{is_group, Placed};
use super::*;
use crate::policy::Policy;
use crate::svg_icon::{self, Refused};

/// A command that's still being written, in Settings.
pub(super) const NEW_COMMAND: &str = "new:command";
/// How long an icon may take, in seconds, until the automatic one stands in for it.
const SLOW: f64 = 3.0;
/// The lane these are drawn on, so that one that takes for ever holds up only others like it.
const LANE: &str = r"\\own-icons\";

enum State {
    /// since when it's being drawn
    Asked(f64),
    Drawn(Option<OwnIcon>),
}

#[derive(Default)]
pub(super) struct OwnIcons {
    /// by the text of the SVG and the size in pixels
    drawn: HashMap<(u64, u32), State>,
    picker: Option<Picker>,
    serial: u64,
}

/// The popup where an icon is chosen, open for one command or group.
struct Picker {
    key: String,
    /// the look at an SVG that counts, and since when it goes on
    serial: u64,
    since: Option<f64>,
    /// an SVG that can be taken, or why it can't
    found: Option<Result<(String, OwnIcon), Refused>>,
    /// when it was drawn last
    pass: u64,
}

impl OwnIcons {
    /// Is the popup open? Then what's pasted is for it.
    pub(super) fn picking(&self, ctx: &egui::Context) -> bool {
        self.picker.as_ref().is_some_and(|p| p.pass + 2 >= ctx.cumulative_pass_nr())
    }

    pub(super) fn picks_for(&self, key: &str) -> bool {
        self.picker.as_ref().is_some_and(|p| p.key == key)
    }

    /// Opens the popup for a command or group, or closes it.
    pub(super) fn toggle(&mut self, ctx: &egui::Context, key: &str) {
        let open = self.picks_for(key);
        self.serial += 1;
        self.picker = (!open).then(|| Picker { key: key.into(), serial: self.serial, since: None, found: None, pass: ctx.cumulative_pass_nr() });
    }
}

fn id_of(svg: &str, side: u32) -> (u64, u32) {
    let mut h = DefaultHasher::new();
    svg.hash(&mut h);
    (h.finish(), side)
}

/// Daleris's icon for an entry of a program that comes without one, such as 7-Zip's, by the names the entry goes by.
/// `docs/menu-icons.md` says how to add some.
fn bundled(e: &MEntry) -> Option<&'static str> {
    static ALL: std::sync::LazyLock<HashMap<&str, &str>> = std::sync::LazyLock::new(|| programs().flat_map(|(keys, svg)| keys.split('|').map(move |k| (k, svg))).collect());
    ALL.get(e.key.as_str()).or_else(|| ALL.get(e.alt_key.as_deref()?)).copied()
}

/// What's in the file: the names an icon is for, and the icon.
fn programs() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("../../assets/icons/programs.svgs").lines().filter_map(|l| l.split_once('\t'))
}

impl Settings {
    /// The icons that aren't the automatic ones: an administrator's fixed ones, the person's, then the default ones.
    fn icons_now(&self, pol: &Policy) -> HashMap<String, String> {
        let given = |v: Option<&str>| v.map(policy::menu_icons).unwrap_or_default();
        let mut all: HashMap<String, String> = given(pol.recommended_value(policy::MENU_ICONS)).into_iter().collect();
        all.extend(self.menu_icons.clone());
        all.extend(given(pol.fixed_value(policy::MENU_ICONS)));
        all
    }

    fn icon_fixed(key: &str, pol: &Policy) -> bool {
        pol.fixed_value(policy::MENU_ICONS).is_some_and(|v| policy::menu_icons(v).iter().any(|(k, _)| k == key))
    }

    /// Gives a command or group an icon, or with None the automatic one again.
    pub(super) fn set_menu_icon(&mut self, key: &str, icon: Option<String>, pol: &Policy) {
        self.menu_icons.remove(key);
        // the automatic one is only written down where there'd be another without it
        if icon.is_some() || self.icons_now(pol).contains_key(key) {
            self.menu_icons.insert(key.into(), icon.unwrap_or_default());
        }
    }
}

/// The prompt that asks an AI for an icon like Daleris's.
fn prompt(name: &str) -> String {
    let examples = ["terminal", "shelf"].iter().filter_map(|n| command_svg(n)).collect::<Vec<_>>().join("\n");
    trf!(
        "Draw an icon for the right-click menu of a file manager. It stands for: {name}\n\nAnswer with the SVG alone, in one code block.\n\n- Begin with <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\">. It's seen at 16 by 16 pixels, so draw one simple thing, with about 1 free on every side.\n- Draw with lines: stroke-width 1, stroke-linecap and stroke-linejoin round, fill none.\n- Put straight lines on half positions, such as 2.5 or 13.5, so that they're sharp.\n- Use three colours only. They're replaced by those of the program: #000 for the lines, #00f for the one part that stands out, and #0f0 only for what lies on a part filled with full #00f.\n- The #00f part can also have a fill of #00f, with a fill-opacity of 0.4 or less.\n- Use only path, circle, rect and line. No text, gradients, filters, masks, pictures, styles or scripts, and nothing from other files.\n\nTwo icons of the same set, to match:\n{examples}",
        name = name,
        examples = examples
    )
}

/// An SVG file's text, as far as an icon's can go.
fn read(p: &Path) -> Result<String, Refused> {
    let mut bytes = Vec::new();
    crate::util::open_plain(p).and_then(|f| f.take(svg_icon::LARGEST_FILE as u64 + 1).read_to_end(&mut bytes)).map_err(|e| Refused::Unread(e.to_string()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

impl App {
    /// An SVG's picture, which is drawn beside the window the first time. None while that goes on, and an error if it
    /// can't be drawn.
    fn own_icon(&mut self, svg: &str) -> Option<Result<OwnIcon, ()>> {
        let (side, now) = (icon_side(&self.ctx), self.ctx.input(|i| i.time));
        let id = id_of(svg, side);
        match self.own_icons.drawn.get(&id) {
            Some(State::Drawn(d)) => return Some(d.clone().ok_or(())),
            Some(State::Asked(since)) if now - since > SLOW => return Some(Err(())),
            Some(State::Asked(since)) => {
                self.ctx.request_repaint_after(Duration::from_secs_f64((SLOW - (now - since)).max(0.0) + 0.05));
                return None;
            }
            None => {}
        }
        // those tried out and not taken
        if self.own_icons.drawn.len() > 200 {
            self.own_icons.drawn.clear();
        }
        self.own_icons.drawn.insert(id, State::Asked(now));
        let text = svg.to_string();
        self.away(Path::new(LANE), "icon", move || svg_icon::make(&text, side), move |app, made| {
            if let Err(why) = &made {
                log::warn!("an icon of the right-click menu can't be drawn: {}", why.word());
            }
            let icon = made.ok().map(|(_, p)| app.load_icon(p));
            app.own_icons.drawn.insert(id, State::Drawn(icon));
        });
        None
    }

    fn load_icon(&self, p: svg_icon::Picture<egui::ColorImage>) -> OwnIcon {
        p.map(|i| self.ctx.load_texture("own-icon", i, egui::TextureOptions::LINEAR))
    }

    /// Gives the items and groups of a menu the icons chosen for them.
    pub(super) fn dress_menu(&mut self, list: &mut [Placed], pol: &Policy) {
        let icons = self.settings.icons_now(pol);
        list.iter_mut().for_each(|(e, _)| self.dress(e, &icons));
    }

    fn dress(&mut self, e: &mut MEntry, icons: &HashMap<String, String>) {
        if let MKind::Sub(kids) = &mut e.kind {
            kids.iter_mut().for_each(|k| self.dress(k, icons));
            if is_group(&e.key) {
                // the automatic one is that of the first item with one
                if let Some(k) = kids.iter().find(|k| k.has_icon()) {
                    (e.glyph, e.tex, e.own) = (k.glyph, k.tex, k.own.clone());
                }
            }
        }
        // Windows's items also go by their name, as they do for where they are in the menu
        let chosen = icons.get(&e.key).or_else(|| icons.get(e.alt_key.as_ref()?)).filter(|i| !i.is_empty()).map(String::as_str);
        // the program's own goes before Daleris's for it
        let Some(icon) = chosen.or_else(|| bundled(e).filter(|_| !e.has_icon())) else { return };
        if icon.starts_with('<') {
            match self.own_icon(icon) {
                Some(Ok(own)) => e.own = Some(own),
                Some(Err(())) => {}
                // its place stays free for the moment it takes
                None => (e.glyph, e.tex, e.own) = (None, None, None),
            }
        } else if let Some((glyph, ..)) = COMMANDS.iter().find(|(_, name, _)| *name == icon) {
            (e.glyph, e.tex, e.own) = (Some(*glyph), None, None);
        }
    }

    /// A command as the menu shows it, for its row in Settings.
    pub(super) fn command_entry(&mut self, i: usize, cmd: &CustomCmd, pol: &Policy) -> MEntry {
        self.dressed(MEntry::command(i, cmd), pol)
    }

    /// One's own commands for the ribbon bar, with their icons.
    pub(super) fn dress_bar(&mut self) {
        let pol = policy::current();
        let all = if pol.no_custom_commands { Vec::new() } else { self.settings.commands() };
        self.bar_commands = all.iter().enumerate().filter(|(_, c)| c.on_bar()).map(|(i, c)| self.command_entry(i, c, &pol)).collect();
    }

    /// The command that's being written, with the icon chosen for it so far.
    pub(super) fn new_command_entry(&mut self, name: &str, pol: &Policy) -> MEntry {
        let mut e = MEntry::command(0, &CustomCmd { label: name.into(), command: String::new(), applies: String::new() });
        e.key = NEW_COMMAND.into();
        self.dressed(e, pol)
    }

    fn icons_shown(&self, pol: &Policy) -> HashMap<String, String> {
        let mut all = self.settings.icons_now(pol);
        all.extend(self.customizer.new_icon.clone().map(|i| (NEW_COMMAND.to_string(), i)));
        all
    }

    fn dressed(&mut self, mut e: MEntry, pol: &Policy) -> MEntry {
        let icons = self.icons_shown(pol);
        self.dress(&mut e, &icons);
        e
    }

    /// The button that shows a command's icon and opens the popup for another. Gives back where it is.
    pub(super) fn icon_choice(&mut self, ui: &mut Ui, e: &MEntry, pol: &Policy) -> Rect {
        let fixed = Settings::icon_fixed(&e.key, pol);
        let (r, resp) = ui.allocate_exact_size(vec2(32.0, 30.0), if fixed { Sense::hover() } else { Sense::click() });
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !fixed, tr("Change icon")));
        if (resp.hovered() && !fixed) || self.own_icons.picks_for(&e.key) {
            ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(2.0_f32, TEXT()), StrokeKind::Inside);
        }
        entry_icon(ui.painter(), r.center(), e, 14.0, DIM(), true);
        if resp.on_hover_text(if fixed { tr(settings_page::MANAGED) } else { tr("Change icon") }).clicked() {
            self.own_icons.toggle(ui.ctx(), &e.key);
        }
        r
    }

    /// The popup for the icon of `e`, right at `at`, when it's open for that one.
    pub(super) fn icon_picker(&mut self, ui: &Ui, e: &MEntry, at: Rect, pol: &Policy) {
        /// how many icons are beside each other, and how large the place of one is
        const ACROSS: usize = 12;
        const CELL: f32 = 28.0;
        if !self.own_icons.picks_for(&e.key) || Settings::icon_fixed(&e.key, pol) {
            return;
        }
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let Some(p) = &mut self.own_icons.picker else { return };
        p.pass = ctx.cumulative_pass_nr();
        if p.since.is_some_and(|s| now - s > SLOW) {
            // what comes of it later doesn't count any more
            (p.since, p.found) = (None, Some(Err(Refused::Slow)));
            p.serial = 0;
        }
        let pasted = ctx.input_mut(|i| {
            let at = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_)))?;
            if let egui::Event::Paste(t) = i.events.remove(at) { Some(t) } else { None }
        });
        if let Some(t) = pasted {
            self.look_at_svg(t);
        }
        let found = self.own_icons.picker.as_ref().and_then(|p| p.found.clone());
        let current = self.icons_shown(pol).remove(&e.key).unwrap_or_default();
        // the icon to take, if any, with None for the automatic one
        let mut take: Option<Option<String>> = None;
        let mut open = true;
        let width = ACROSS as f32 * CELL;
        let frame = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(8));
        let popup = egui::Popup::new(egui::Id::unique("own-icon"), ctx.clone(), at, ui.layer_id()).align(egui::RectAlign::BOTTOM_END).align_alternatives(&[egui::RectAlign::TOP_END, egui::RectAlign::BOTTOM_START, egui::RectAlign::TOP_START]);
        glass::show_in(popup.gap(0.0).width(width + 18.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).open_bool(&mut open), &ctx, frame, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(0.0, 6.0);
            // how it will look, or why it can't
            ui.allocate_ui_with_layout(vec2(width, 36.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_min_size(vec2(width, 36.0));
                let ready = matches!(found, Some(Ok(_)));
                if ui.add_enabled(ready, primary_button(tr("Use"), ready)).clicked() {
                    take = found.as_ref().and_then(|f| f.as_ref().ok()).map(|(svg, _)| Some(svg.clone()));
                }
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
                let r = r.with_max_x(r.right() - 8.0);
                if let Some(Err(why)) = &found {
                    let text = ui.painter().layout(why.text(), FontId::proportional(12.5), WARN(), r.width());
                    ui.painter().galley(pos2(r.left() + 4.0, r.center().y - text.size().y / 2.0), text, WARN());
                    return;
                }
                let mut shown = e.clone();
                if let Some(Ok((_, own))) = &found {
                    shown.own = Some(own.clone());
                }
                entry_icon(ui.painter(), pos2(r.left() + 14.0, r.center().y), &shown, 14.0, DIM(), true);
                let name = truncated(ui, &e.label, FontId::proportional(13.5), TEXT(), r.width() - 36.0);
                ui.painter().galley(pos2(r.left() + 32.0, r.center().y - name.size().y / 2.0), name, TEXT());
            });
            let rows = COMMANDS.len().div_ceil(ACROSS);
            let (grid, _) = ui.allocate_exact_size(vec2(width, rows as f32 * CELL), Sense::hover());
            for (n, (glyph, id, name)) in COMMANDS.iter().enumerate() {
                let r = Rect::from_min_size(grid.min + vec2((n % ACROSS) as f32, (n / ACROSS) as f32) * CELL, vec2(CELL, CELL));
                let resp = ui.interact(r, ui.scope_id().with(("icon", id)), Sense::click());
                let on = current == *id;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tr(name)));
                if on || resp.hovered() {
                    ui.painter().rect_filled(r.shrink(1.0), CornerRadius::same(R_ROW()), if on { SEL() } else { HOVER() });
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(r.shrink(1.0), CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
                }
                command(ui.painter(), r.center(), glyph, 14.0, DIM(), true);
                if resp.on_hover_text(tr(name)).clicked() {
                    take = Some(Some(id.to_string()));
                }
            }
            ui.add(egui::Separator::default().spacing(4.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            if menu_line(ui, I_OPENFILE, tr("SVG file…"), "", tr("Takes an SVG as an icon")) {
                self.aside("pick-icon", || shell::pick_file_of("svg").map(|p| read(&p)), |app, text| match text {
                    Some(Ok(text)) => app.look_at_svg(text),
                    Some(Err(why)) => {
                        if let Some(p) = &mut app.own_icons.picker {
                            p.found = Some(Err(why));
                        }
                    }
                    None => {}
                });
            }
            if menu_line(ui, I_PASTE, tr("Paste SVG"), tr("Ctrl+V"), tr("Takes the text of an SVG from the clipboard, such as the answer of an AI")) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            if menu_line(ui, I_COPY, tr("Copy prompt"), "", tr("Copies a text that asks an AI for an icon like these")) {
                shell::clipboard_set_text(&prompt(&e.label));
                self.toast(tr("Prompt copied"), false);
            }
            if menu_line(ui, I_UNDO, tr("Automatic icon"), "", if is_group(&e.key) { tr("The icon of the first item in the group") } else if e.key.starts_with("custom:") || e.key.starts_with(ON_BAR) || e.key == NEW_COMMAND { tr("The icon every command has at first") } else { tr("The icon it comes with") }) {
                take = Some(None);
            }
        });
        if let Some(icon) = take {
            if e.key == NEW_COMMAND {
                self.customizer.new_icon = icon;
            } else {
                self.settings.set_menu_icon(&e.key, icon, pol);
                self.save_settings();
            }
            open = false;
        }
        if !open {
            self.own_icons.picker = None;
        }
    }

    /// Looks beside the window whether a text is an SVG that can be an icon, for the popup.
    fn look_at_svg(&mut self, text: String) {
        let (side, now) = (icon_side(&self.ctx), self.ctx.input(|i| i.time));
        self.own_icons.serial += 1;
        let serial = self.own_icons.serial;
        let Some(p) = &mut self.own_icons.picker else { return };
        (p.serial, p.since, p.found) = (serial, Some(now), None);
        self.ctx.request_repaint_after(Duration::from_secs_f64(SLOW + 0.05));
        self.away(Path::new(LANE), "icon", move || svg_icon::make(&text, side), move |app, made| {
            let made = made.map(|(svg, p)| (svg, app.load_icon(p)));
            if let Ok((svg, icon)) = &made {
                // it's there at once when it's taken
                app.own_icons.drawn.insert(id_of(svg, side), State::Drawn(Some(icon.clone())));
            }
            if let Some(p) = app.own_icons.picker.as_mut().filter(|p| p.serial == serial) {
                (p.since, p.found) = (None, Some(made));
            }
        });
    }
}

/// A line of the popup that does something, as a menu has it, but leaves the popup open.
fn menu_line(ui: &mut Ui, glyph: &'static str, label: &str, shortcut: &str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), HOVER());
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
    }
    live::on(&resp, || command(ui.painter(), r.left_center() + vec2(14.0, 0.0), glyph, 14.0, DIM(), true));
    ui.painter().text(r.left_center() + vec2(32.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
    ui.painter().text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, shortcut, FontId::proportional(12.0), FAINT());
    resp.on_hover_text(tip).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="#00f" d="M2 2h12v12H2z"/></svg>"##;

    #[test]
    fn icons_survive_the_settings_file_and_older_ones_have_none() {
        let mut s = Settings::defaults();
        assert!(!s.body().contains("micon"));
        for (key, icon) in [("custom:a|b\tc = d", DOT), ("group:1", "star"), ("group:2", "")] {
            s.menu_icons.insert(key.into(), icon.into());
        }
        let body = s.body();
        assert_eq!(body.lines().filter(|l| l.starts_with("micon=")).count(), 3, "a line each");
        let again = Settings::load_from(Some(format!("version=3\n{body}micon=nonsense\n")));
        assert_eq!(again.menu_icons, s.menu_icons);
        // one that somebody wrote over several lines stays on its own
        s.menu_icons.insert("group:1".into(), DOT.replace("><", ">\r\n\t<"));
        assert!(svg_icon::clean(&Settings::load_from(Some(s.body())).menu_icons["group:1"]).is_ok_and(|c| c == DOT));
        // the lines for commands and groups are as they were
        let old = "cmd=all\tEdit\tcode {path}\nmgroup=group:1\tapp:zip\tPack\n";
        let s = Settings::load_from(Some(format!("version=3\n{old}")));
        assert!(s.menu_icons.is_empty() && old.lines().all(|l| s.body().contains(l)));
    }

    #[test]
    fn a_reset_menu_loses_the_icons_of_its_items_and_no_others() {
        let mut s = Settings::defaults();
        let zip = MEntry::sub("l:7-zip", I_ADD, "7-Zip", 0, vec![MEntry::act("l:open archive", I_ADD, "Open archive", "", 0, Act::Refresh)]);
        for key in ["l:7-zip", "l:open archive", "l:elsewhere", "custom:edit"] {
            s.menu_icons.insert(key.into(), "star".into());
        }
        s.reset_menu(&[(zip, MenuMode::Show)]);
        assert_eq!(s.menu_icons.keys().collect::<Vec<_>>(), ["custom:edit", "l:elsewhere"]);
    }

    #[test]
    fn a_fixed_icon_wins_and_a_default_one_waits_for_the_persons() {
        let mut s = Settings::defaults();
        let pol = Policy {
            fixed: vec![(policy::MENU_ICONS, format!("group:tools>{DOT}"))],
            recommended: vec![(policy::MENU_ICONS, "group:tools>pin\ncustom:edit>edit".into())],
            ..Default::default()
        };
        let icon = |s: &Settings, key: &str| s.icons_now(&pol).remove(key).unwrap_or_default();
        s.set_menu_icon("group:tools", Some("star".into()), &pol);
        assert_eq!((icon(&s, "group:tools").as_str(), icon(&s, "custom:edit").as_str()), (DOT, "edit"));
        assert!(Settings::icon_fixed("group:tools", &pol) && !Settings::icon_fixed("custom:edit", &pol));
        s.set_menu_icon("custom:edit", Some("star".into()), &pol);
        assert_eq!(icon(&s, "custom:edit"), "star");
        s.set_menu_icon("custom:edit", None, &pol);
        assert_eq!(icon(&s, "custom:edit"), "", "the automatic one, against the default");
        s.set_menu_icon("group:1", Some("star".into()), &pol);
        s.set_menu_icon("group:1", None, &pol);
        assert!(!s.menu_icons.contains_key("group:1"));
    }

    #[test]
    fn every_icon_to_choose_is_there_and_can_be_drawn() {
        for (_, name, _) in COMMANDS {
            let svg = command_svg(name).unwrap_or_else(|| panic!("no {name}"));
            let made = svg_icon::make(svg, 16);
            assert!(matches!(made, Ok((_, svg_icon::Picture::Parts(_)))), "{name}: an SVG like it is taken, in the theme's colours");
        }
    }

    #[test]
    fn what_comes_without_an_icon_gets_daleris_s() {
        let mut names = HashSet::new();
        for (keys, svg) in programs() {
            assert!(matches!(svg_icon::make(svg, 16), Ok((_, svg_icon::Picture::Parts(_)))), "{keys}: in the theme's colours");
            for k in keys.split('|') {
                assert!(k.starts_with("l:") || k.starts_with("v:"), "{k}: a name or a verb");
                assert!(k == k.to_lowercase() && names.insert(k), "{k}: in small letters, and once");
            }
        }
        let mut e = MEntry::act("v:sevenzipextracthere", "", "Hier entpacken", "", 0, Act::Refresh);
        assert!(!e.has_icon() && bundled(&e).is_some(), "whatever language 7-Zip speaks");
        (e.key, e.alt_key) = ("s:1".into(), Some("l:7-zip".into()));
        assert!(bundled(&e).is_some(), "by its other name");
        e.alt_key = None;
        assert!(bundled(&e).is_none());
    }

    #[test]
    fn the_prompt_is_short_and_has_what_it_needs() {
        let p = prompt("Resize pictures");
        assert!(p.len() < 3000, "{}", p.len());
        for word in ["Resize pictures", "0 0 16 16", "#000", "#00f", "#0f0", "0.4"] {
            assert!(p.contains(word), "{word}");
        }
        assert_eq!(p.matches("<svg xmlns").count(), 3, "how it begins, and two examples");
    }

    #[test]
    fn a_file_is_read_as_far_as_an_icon_goes() {
        let f = std::env::temp_dir().join(format!("daleris-icon-{}.svg", std::process::id()));
        std::fs::write(&f, DOT).unwrap();
        assert_eq!(read(&f).as_deref(), Ok(DOT));
        std::fs::write(&f, vec![b' '; svg_icon::LARGEST_FILE + 10]).unwrap();
        assert!(matches!(svg_icon::clean(&read(&f).unwrap()), Err(Refused::TooLarge(_))));
        std::fs::remove_file(&f).unwrap();
        assert!(matches!(read(&f), Err(Refused::Unread(_))));
    }
}
