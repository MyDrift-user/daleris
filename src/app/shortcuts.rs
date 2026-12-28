//! The keyboard shortcuts: what there is to press keys for, the keys each has, and the page in Settings that changes
//! them. Tooltips and menus ask here too, so that they show the keys that count.
//!
//! The settings file has a line for each command whose keys aren't the usual ones, `shortcut=refresh>F5,Ctrl+R`, and
//! none after the `>` for a command without a key. The KeyboardShortcuts policy has the same lines. A key belongs to
//! one command: an administrator's fixed ones come first, then the person's, then the default ones of a policy, then
//! Daleris's own.

use super::settings_page::{button, managed_lock, row, section, MANAGED};
use super::*;
use crate::policy::Policy;

/// The keys pressed for a command. `ctrl` is Cmd on macOS.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Combo {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: Key,
}

/// Does it type something? Without Ctrl or Alt such a key selects a file by its name.
fn types(k: Key) -> bool {
    is_sign(k) || (Key::Num0..=Key::Z).contains(&k) || matches!(k, Key::Space | Key::IntlBackslash)
}

fn is_sign(k: Key) -> bool {
    (Key::Colon..=Key::Quote).contains(&k)
}

/// These move through the list, or in a text field.
fn moves(k: Key) -> bool {
    matches!(k, Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End | Key::PageUp | Key::PageDown)
}

impl Combo {
    const fn ctrl(key: Key) -> Combo {
        Combo { ctrl: true, shift: false, alt: false, key }
    }

    const fn shift(key: Key) -> Combo {
        Combo { ctrl: false, shift: true, alt: false, key }
    }

    /// What an event says was pressed, and how else that could be meant. egui has events of their own for the keys of
    /// the clipboard.
    pub(super) fn pressed(ev: &egui::Event) -> Option<(Combo, Option<Combo>)> {
        match ev {
            egui::Event::Copy if by_insert() => Some((Combo::ctrl(Key::Insert), None)),
            egui::Event::Copy => Some((Combo::ctrl(Key::C), None)),
            egui::Event::Cut => {
                #[cfg(windows)]
                if shell::take_shift_delete() {
                    return Some((Combo::shift(Key::Delete), None));
                }
                Some((Combo::ctrl(Key::X), None))
            }
            #[cfg(not(windows))]
            egui::Event::Paste(_) => Some((Combo::pasted(), None)),
            egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } => Some(Combo::of(*key, *physical_key, *modifiers)),
            _ => None,
        }
    }

    /// The keys that paste.
    pub(super) fn pasted() -> Combo {
        if by_insert() { Combo::shift(Key::Insert) } else { Combo::ctrl(Key::V) }
    }

    /// With Shift, a digit or a dot comes as the sign above it, which depends on the keyboard: it counts as the digit
    /// or the dot. Failing that, it's that sign, as a plus that takes Shift is a plus all the same.
    fn of(key: Key, physical: Option<Key>, m: egui::Modifiers) -> (Combo, Option<Combo>) {
        // Cmd+Tab is the system's on macOS, where the tabs have Ctrl
        let c = Combo { ctrl: m.command || (key == Key::Tab && m.ctrl), shift: m.shift, alt: m.alt, key };
        if !m.shift || !(is_sign(key) || (Key::Num0..=Key::Num9).contains(&key)) {
            return (c, None);
        }
        let under = match (key, physical) {
            (_, Some(p)) if (Key::Num0..=Key::Num9).contains(&p) => p,
            (Key::Colon, Some(Key::Period)) => Key::Period,
            (Key::Semicolon, Some(Key::Comma)) => Key::Comma,
            _ => key,
        };
        (Combo { key: under, ..c }, is_sign(key).then_some(Combo { shift: false, ..c }))
    }

    /// Can it be a shortcut? Not what types, moves through a list or belongs to the system.
    fn usable(self) -> bool {
        let known = types(self.key) || moves(self.key) || (Key::F1..=Key::F35).contains(&self.key) || matches!(self.key, Key::Tab | Key::Backspace | Key::Enter | Key::Insert | Key::Delete | Key::Menu);
        let systems = self.alt && !self.ctrl && matches!(self.key, Key::F4 | Key::Space | Key::Tab);
        let alone = !self.ctrl && !self.alt;
        let space = self.key == Key::Space && !self.shift;
        known && !systems && !(alone && ((types(self.key) && !space) || moves(self.key) || self.key == Key::Tab))
    }

    /// Does a text field that has the keyboard need it for itself?
    pub(super) fn edits_text(self) -> bool {
        let edits = moves(self.key) || matches!(self.key, Key::Backspace | Key::Delete | Key::Insert);
        if self.alt {
            // Ctrl with Alt is AltGr
            return self.ctrl && types(self.key);
        }
        edits || if self.ctrl { matches!(self.key, Key::A | Key::C | Key::V | Key::X | Key::Y | Key::Z) } else { types(self.key) || matches!(self.key, Key::Enter | Key::Tab) }
    }

    pub(super) fn is_space(self) -> bool {
        self == Combo { ctrl: false, shift: false, alt: false, key: Key::Space }
    }

    /// Is it this key alone?
    fn is_just(self, key: Key) -> bool {
        self == Combo { ctrl: false, shift: false, alt: false, key }
    }

    /// From its form in the settings file, such as Ctrl+Shift+N.
    fn read(text: &str) -> Option<Combo> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let name = parts.pop()?;
        let key = Key::from_name(name).or_else(|| Key::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(name)))?;
        let mut c = Combo { ctrl: false, shift: false, alt: false, key };
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "ctrl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                _ => return None,
            }
        }
        c.usable().then_some(c)
    }

    fn put(self, ctrl: &str, shift: &str, key: &str) -> String {
        [(self.ctrl, ctrl), (self.alt, "Alt"), (self.shift, shift)].into_iter().filter(|m| m.0).map(|m| m.1).chain([key]).collect::<Vec<_>>().join("+") // i18n-ignore: Alt is Alt in every language
    }

    fn written(self) -> String {
        self.put("Ctrl", "Shift", self.key.name()) // i18n-ignore: as in the settings file
    }

    /// As it's shown, in the words of the keyboard in the language of the window.
    fn text(self) -> String {
        let key = match self.key {
            Key::Enter => tr("Enter"),
            Key::Delete => tr("Del"),
            Key::Insert => tr("Insert"),
            Key::Space => tr("Space"),
            Key::Backspace => tr("Backspace"),
            Key::ArrowLeft => tr("Left"),
            Key::ArrowRight => tr("Right"),
            Key::ArrowUp => tr("Up"),
            Key::ArrowDown => tr("Down"),
            Key::PageUp => tr("Page Up"),
            Key::PageDown => tr("Page Down"),
            // the place of that name is another word
            Key::Home if crate::i18n::current() == crate::i18n::Lang::De => "Pos1", // i18n-ignore: what's on German keyboards
            Key::End => tr("End"),
            Key::Menu => tr("Menu key"),
            Key::Minus => "-",
            Key::Quote => "'",
            Key::IntlBackslash => "<",
            k => k.symbol_or_name(),
        };
        self.put(tr("Ctrl"), tr("Shift"), key)
    }
}

/// Was it Insert that copied or pasted? On Windows egui says it like Ctrl+C and Ctrl+V.
fn by_insert() -> bool {
    #[cfg(windows)]
    return shell::insert_was_last();
    #[cfg(not(windows))]
    false
}

/// Something there are keys for.
pub(super) struct Shortcut {
    /// what the settings file and policies know it by
    pub id: &'static str,
    name: &'static str,
    /// the keys it has as it comes, those of File Explorer where that has it too
    keys: &'static str,
    on: u8,
    run: fn(&mut App, &mut Tab),
}

/// It works while a text field has the keyboard too, unless that needs the keys itself.
const TYPING: u8 = 1;
/// It isn't for the file dialog.
const WINDOW: u8 = 2;

const fn cmd(id: &'static str, name: &'static str, keys: &'static str, on: u8, run: fn(&mut App, &mut Tab)) -> Shortcut {
    Shortcut { id, name, keys, on, run }
}

/// Ctrl with a digit
macro_rules! digit {
    ($n:literal) => {
        concat!("Ctrl+", $n) // i18n-ignore: as in the settings file
    };
}

const MAC: bool = cfg!(target_os = "macos");

/// All of them, in the groups they have in Settings.
#[rustfmt::skip]
static GROUPS: [(&str, &[Shortcut]); 4] = [
    (tx("Files"), &[
        cmd("open", tx("Open"), "Enter", 0, App::open_selected), // i18n-ignore: a key's name in the settings file
        cmd("openapart", tx("Open in new tab"), "Ctrl+Enter", 0, App::open_selected_apart),
        cmd("quicklook", tx("Show the selected item large"), "Space", 0, |a, t| a.toggle_quick_look(t)), // i18n-ignore: a key's name in the settings file
        cmd("properties", tx("Properties"), "Alt+Enter", 0, |a, t| {
            if let Some(p) = a.selected_paths(t).into_iter().next().or_else(|| t.dir().map(Path::to_path_buf)) {
                a.acts.push(Act::Properties(p));
            }
        }),
        // File Explorer opens the classic menu with Shift+F10, which only Windows has
        cmd("menu", tx("Right-click menu"), if cfg!(windows) { "Menu" } else { "Menu,Shift+F10" }, 0, App::menu_by_key), // i18n-ignore: a key's name in the settings file
        #[cfg(windows)]
        cmd("classicmenu", tx("Classic Windows menu"), "Shift+F10", 0, |a, t| {
            a.classic_at = a.cursor_place();
            a.acts.push(Act::NativeMenu(!t.sel.is_empty()));
        }),
        cmd("copy", tx("Copy"), "Ctrl+C,Ctrl+Insert", 0, |a, _| a.acts.push(Act::Copy)),
        cmd("cut", tx("Cut"), "Ctrl+X", 0, |a, _| a.acts.push(Act::Cut)),
        cmd("paste", tx("Paste"), "Ctrl+V,Shift+Insert", 0, |a, _| a.paste_by_key()),
        cmd("copypath", tx("Copy as path"), "Ctrl+Shift+C", 0, |a, t| {
            if !t.sel.is_empty() {
                a.acts.push(Act::CopyPath);
            }
        }),
        cmd("rename", tx("Rename"), "F2", 0, |a, _| a.acts.push(Act::StartRename)),
        // the key a Mac calls Delete is Backspace: with Cmd to the Trash as in Finder, with Shift for good
        cmd("delete", tx("Delete"), if MAC { "Delete,Ctrl+D,Ctrl+Backspace" } else { "Delete,Ctrl+D" }, 0, |a, _| a.acts.push(Act::Delete(false))),
        cmd("deleteperm", tx("Delete permanently"), if MAC { "Shift+Delete,Shift+Backspace,Ctrl+Shift+Backspace" } else { "Shift+Delete" }, 0, |a, _| a.acts.push(Act::Delete(true))),
        cmd("undo", tx("Undo"), "Ctrl+Z", 0, |a, _| a.acts.push(Act::Undo)),
        cmd("newfolder", tx("New folder"), "Ctrl+Shift+N", TYPING, |a, _| a.acts.push(Act::NewFolder)),
        cmd("selectall", tx("Select all"), "Ctrl+A", 0, |a, _| a.acts.push(Act::SelectAll)),
        cmd("shelfput", tx("Put on shelf"), "Shift+F7", TYPING | WINDOW, |a, t| a.acts.push(Act::Shelf(shelf::Do::Put(a.selected_paths(t))))),
    ]),
    (tx("Getting around"), &[
        cmd("back", tx("Back"), "Alt+Left", TYPING, |a, _| a.acts.push(Act::Back)),
        cmd("forward", tx("Forward"), "Alt+Right", TYPING, |a, _| a.acts.push(Act::Forward)),
        cmd("up", tx("Up one folder"), "Alt+Up,Backspace", TYPING, |a, _| a.acts.push(Act::Up)),
        cmd("refresh", tx("Refresh"), "F5,Ctrl+R", TYPING, |a, _| a.acts.push(Act::Refresh)),
        cmd("address", tx("Address bar"), "Alt+D,Ctrl+L,F4", TYPING, |a, t| a.start_address_edit(t)),
        cmd("search", tx("Search"), "Ctrl+F,F3,Ctrl+E", TYPING, |a, _| a.focus_search = true),
        cmd("savesearch", tx("Save this search"), "Ctrl+S", TYPING, |a, t| a.ask_search_name(t)),
        cmd("pane", tx("Two panes, or to the other one"), "F6", TYPING | WINDOW, |a, _| {
            // from the shelf it goes back to the files
            if !std::mem::take(&mut a.shelf.keys) {
                a.acts.push(Act::NextPane);
            }
        }),
        cmd("shelf", tx("Shelf"), "F7", TYPING | WINDOW, |a, _| a.acts.push(Act::Shelf(shelf::Do::Go))),
        cmd("downloads", tx("Downloads"), "Ctrl+J", TYPING | WINDOW, |a, _| a.acts.push(Act::Downloads)),
        cmd("activity", tx("Activity"), "Ctrl+Shift+J", TYPING | WINDOW, |a, _| a.toggle_activity()),
        cmd("settings", tx("Settings"), "Ctrl+Comma", 0, |a, _| a.acts.push(Act::OpenSettings(None))),
    ]),
    (tx("View"), &[
        cmd("icons", tx("Large icons"), "Ctrl+Shift+2", 0, |a, t| a.view_by_key(t, View::Icons)),
        cmd("details", tx("Details"), "Ctrl+Shift+6", 0, |a, t| a.view_by_key(t, View::Details)),
        cmd("preview", tx("Preview pane"), "Alt+P", TYPING, |a, _| a.acts.push(Act::TogglePreview)),
        // on Linux and macOS a leading dot is what hides a name, so this shows hidden items, as in Finder
        cmd("dotfiles", if cfg!(windows) { tx("Dotfiles") } else { tx("Hidden items") }, "Ctrl+Shift+Period", 0, |a, _| a.acts.push(if cfg!(windows) { Act::ToggleDotfiles } else { Act::ToggleHidden })),
        cmd("fitcolumns", tx("Size all columns to fit"), "", 0, |a, t| a.fit_columns = Some(t.id)),
        cmd("larger", tx("Make everything larger"), "Ctrl+Plus,Ctrl+Equals", TYPING, |a, _| egui::gui_zoom::zoom_in(&a.ctx)),
        cmd("smaller", tx("Make everything smaller"), "Ctrl+Minus", TYPING, |a, _| egui::gui_zoom::zoom_out(&a.ctx)),
        cmd("usualsize", tx("Everything in its usual size"), digit!(0), TYPING, |a, _| a.ctx.set_zoom_factor(1.0)),
    ]),
    (tx("Tabs and windows"), &[
        // as in browsers: with Shift, T brings back the last tab closed and K makes another of this one
        cmd("newtab", tx("New tab"), "Ctrl+T", TYPING, |a, _| a.acts.push(Act::NewTab { same: false })),
        cmd("sametab", tx("New tab with the same folder"), "Ctrl+Shift+K", TYPING, |a, _| a.acts.push(Act::NewTab { same: true })),
        cmd("reopentab", tx("Reopen the last closed tab"), "Ctrl+Shift+T", TYPING, |a, _| a.acts.push(Act::ReopenTab)),
        cmd("closetab", tx("Close the tab"), "Ctrl+W,Ctrl+F4", TYPING, |a, _| a.acts.push(Act::CloseTab(a.active))),
        cmd("nexttab", tx("Next tab"), "Ctrl+Tab", TYPING, |a, _| a.acts.push(Act::SwitchTab((a.active + 1) % a.tabs.len()))),
        cmd("previoustab", tx("Previous tab"), "Ctrl+Shift+Tab", TYPING, |a, _| a.acts.push(Act::SwitchTab((a.active + a.tabs.len() - 1) % a.tabs.len()))),
        cmd("tab1", tx("Tab 1"), digit!(1), TYPING, |a, _| a.tab_by_key(0)),
        cmd("tab2", tx("Tab 2"), digit!(2), TYPING, |a, _| a.tab_by_key(1)),
        cmd("tab3", tx("Tab 3"), digit!(3), TYPING, |a, _| a.tab_by_key(2)),
        cmd("tab4", tx("Tab 4"), digit!(4), TYPING, |a, _| a.tab_by_key(3)),
        cmd("tab5", tx("Tab 5"), digit!(5), TYPING, |a, _| a.tab_by_key(4)),
        cmd("tab6", tx("Tab 6"), digit!(6), TYPING, |a, _| a.tab_by_key(5)),
        cmd("tab7", tx("Tab 7"), digit!(7), TYPING, |a, _| a.tab_by_key(6)),
        cmd("tab8", tx("Tab 8"), digit!(8), TYPING, |a, _| a.tab_by_key(7)),
        cmd("lasttab", tx("Last tab"), digit!(9), TYPING, |a, _| a.tab_by_key(usize::MAX)),
        // as in Explorer: the folder in front, in a window of its own
        cmd("newwindow", tx("New window"), "Ctrl+N", TYPING, |a, t| a.acts.extend(t.dir().map(|d| Act::NewWindow(d.to_path_buf())))),
        cmd("maximize", tx("Maximize or restore the window"), "F11", TYPING | WINDOW, |a, _| {
            let is = a.ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            a.ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is));
        }),
    ]),
];

fn all() -> impl Iterator<Item = &'static Shortcut> {
    GROUPS.iter().flat_map(|(_, g)| g.iter())
}

fn named(id: &str) -> Option<&'static Shortcut> {
    all().find(|s| s.id == id)
}

/// The keys of the commands that are named, by their ids.
type Given = BTreeMap<&'static str, Vec<Combo>>;

/// A line of the settings file or a policy, `refresh>F5,Ctrl+R`. None when it makes no sense; a key that makes none is
/// left out.
pub(super) fn read_line(line: &str) -> Option<(&'static str, Vec<Combo>)> {
    let (id, keys) = line.split_once('>')?;
    let id = named(&id.trim().to_ascii_lowercase())?.id;
    let read: Vec<Combo> = keys.split(',').filter_map(Combo::read).collect();
    (!read.is_empty() || keys.trim().is_empty()).then_some((id, read))
}

fn given(policy: Option<&str>) -> Given {
    policy.map(|v| policy::items(policy::SHORTCUTS, v).iter().filter_map(|l| read_line(l)).collect()).unwrap_or_default()
}

/// The keys that count now, in the order of `all`, each at one command only.
#[derive(Default, PartialEq, Clone)]
pub(super) struct Keys(Vec<Vec<Combo>>);

impl Keys {
    fn of(&self, id: &str) -> &[Combo] {
        all().position(|s| s.id == id).and_then(|n| self.0.get(n)).map_or(&[], |k| k)
    }

    fn owner(&self, c: Combo) -> Option<&'static Shortcut> {
        self.0.iter().position(|k| k.contains(&c)).and_then(|n| all().nth(n))
    }

    /// The command for what was pressed.
    pub(super) fn find(&self, (c, or): (Combo, Option<Combo>)) -> Option<&'static Shortcut> {
        self.owner(c).or_else(|| self.owner(or?))
    }

    /// The first key of a command as it's shown, or nothing when it has none.
    pub(super) fn text(&self, id: &str) -> String {
        self.of(id).first().map(|c| c.text()).unwrap_or_default()
    }

    /// A command's name with its key, for a tooltip.
    pub(super) fn tip(&self, name: &str, id: &str) -> String {
        match self.of(id).first() {
            Some(c) => format!("{name} ({})", c.text()),
            None => name.to_string(),
        }
    }
}

impl Settings {
    /// The keys of every command, or without the person's own the usual ones.
    pub(super) fn keys_now(&self, pol: &Policy, own: bool) -> Keys {
        let (fixed, none, default) = (given(pol.fixed_value(policy::SHORTCUTS)), Given::new(), given(pol.recommended_value(policy::SHORTCUTS)));
        let levels = [&fixed, if own { &self.shortcuts } else { &none }, &default];
        let mut keys = vec![Vec::new(); all().count()];
        let mut taken = HashSet::new();
        for level in 0..=levels.len() {
            for (s, out) in all().zip(&mut keys) {
                let at = levels.iter().position(|l| l.contains_key(s.id)).unwrap_or(levels.len());
                if at == level {
                    let its = levels.get(level).map_or_else(|| s.keys.split(',').filter_map(Combo::read).collect(), |l| l[s.id].clone());
                    *out = its.into_iter().filter(|c| taken.insert(*c)).collect();
                }
            }
        }
        Keys(keys)
    }

    fn keys_fixed(id: &str, pol: &Policy) -> bool {
        given(pol.fixed_value(policy::SHORTCUTS)).contains_key(id)
    }

    /// Gives a command these keys, taking them from the others.
    fn set_keys(&mut self, id: &'static str, keys: Vec<Combo>, pol: &Policy) {
        self.free_keys(&keys);
        self.shortcuts.insert(id, keys);
        self.tidy_keys(pol);
    }

    /// Gives a command its usual keys, taking them back from the others.
    fn reset_keys(&mut self, id: &str, pol: &Policy) {
        self.shortcuts.remove(id);
        self.free_keys(self.keys_now(pol, false).of(id));
        self.tidy_keys(pol);
    }

    fn free_keys(&mut self, keys: &[Combo]) {
        self.shortcuts.values_mut().for_each(|have| have.retain(|c| !keys.contains(c)));
    }

    /// Forgets what makes no difference, so that only what the person changed is written.
    fn tidy_keys(&mut self, pol: &Policy) {
        let now = self.keys_now(pol, true);
        for id in self.shortcuts.keys().copied().collect::<Vec<_>>() {
            let Some(keys) = self.shortcuts.remove(id) else { continue };
            if self.keys_now(pol, true) != now {
                self.shortcuts.insert(id, keys);
            }
        }
    }

    pub(super) fn shortcut_lines(&self) -> String {
        self.shortcuts.iter().map(|(id, keys)| format!("shortcut={id}>{}\n", keys.iter().map(|c| c.written()).collect::<Vec<_>>().join(","))).collect()
    }
}

/// The most keys a command can have.
const MOST: usize = 4;

/// The keys of a command that are being pressed anew in Settings.
pub(super) struct Recording {
    id: &'static str,
    /// which of its keys, or None for one more
    slot: Option<usize>,
    /// keys another command has, which can be taken from it
    taken: Option<(Combo, &'static Shortcut)>,
    /// what was clicked, and whether with the mouse
    at: egui::Id,
    mouse: bool,
    /// when it was drawn last
    pass: u64,
}

impl App {
    /// Does what the keys are for, where that's possible now.
    pub(super) fn run_shortcut(&mut self, s: &Shortcut, keys: Combo, t: &mut Tab, typing: bool) {
        if (typing && (s.on & TYPING == 0 || keys.edits_text())) || (self.picker.is_some() && s.on & WINDOW != 0) {
            return;
        }
        // in the middle of a name being typed a space is part of it
        if keys.is_space() && !t.typeahead.0.is_empty() && t.typeahead.1.elapsed() <= Duration::from_millis(900) {
            return;
        }
        (s.run)(self, t);
    }

    fn open_selected(&mut self, t: &mut Tab) {
        self.open_by_key(t, false);
    }

    fn open_selected_apart(&mut self, t: &mut Tab) {
        self.open_by_key(t, true);
    }

    fn open_by_key(&mut self, t: &Tab, apart: bool) {
        self.quick_look = None;
        for (p, is_dir) in self.selected_kinds(t) {
            if is_dir {
                self.acts.push(if apart { Act::NavigateNewTab(Loc::Dir(p)) } else { Act::Navigate(Loc::Dir(p)) });
                break;
            }
            self.acts.push(Act::Open(p));
        }
    }

    fn view_by_key(&mut self, t: &Tab, view: View) {
        if !t.loc.is_page() {
            self.acts.push(Act::SetView(view));
        }
    }

    fn tab_by_key(&mut self, n: usize) {
        self.acts.push(Act::SwitchTab(n.min(self.tabs.len() - 1)));
    }

    fn paste_by_key(&mut self) {
        #[cfg(windows)]
        self.acts.push(Act::Paste);
        // only a paste event brings what other programs copied
        #[cfg(not(windows))]
        {
            self.paste_asked = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
    }

    /// Below the name of the item the arrow keys are on, unless it's scrolled out of sight.
    fn cursor_place(&self) -> Option<egui::Pos2> {
        let now = self.ctx.cumulative_pass_nr();
        self.cursor_at.filter(|c| now.saturating_sub(c.0) < 3).map(|c| c.1)
    }

    /// The right-click menu of what's selected, or of the folder.
    fn menu_by_key(&mut self, t: &mut Tab) {
        let Some(dir) = t.dir().map(Path::to_path_buf) else { return };
        let n = self.row_count(t);
        let at_cursor = t.cursor.filter(|c| *c < n).and_then(|c| self.rows(t, c..c + 1).pop()).filter(|r| t.sel.contains(&r.key));
        let row = at_cursor.or_else(|| if t.sel.is_empty() { None } else { self.rows(t, 0..n).into_iter().find(|r| t.sel.contains(&r.key)) });
        let (paths, place) = if row.is_some() { (self.selected_paths(t), self.cursor_place()) } else { (Vec::new(), None) };
        let base = paths.first().and_then(|p| p.parent()).map_or(dir, Path::to_path_buf);
        let mut m = self.menu_ctx(t, row.as_ref());
        m.by_key = true;
        self.ask_for_popup(m, row.is_none(), (paths, base), false, place);
    }

    fn change_keys(&mut self, change: impl FnOnce(&mut Settings, &Policy)) {
        let pol = policy::current();
        change(&mut self.settings, &pol);
        self.keys = self.settings.keys_now(&pol, true);
        self.save_settings();
    }

    /// While new keys are asked for in Settings, everything pressed is for that. Whether it was.
    pub(super) fn record_keys(&mut self, ctx: &egui::Context) -> bool {
        // the page isn't shown any more
        let Some(mut r) = self.recording.take().filter(|r| r.pass + 2 >= ctx.cumulative_pass_nr()) else { return false };
        let keyboard = |e: &egui::Event| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_));
        let events = ctx.input_mut(|i| {
            let (keys, rest) = std::mem::take(&mut i.events).into_iter().partition::<Vec<_>, _>(keyboard);
            i.events = rest;
            keys
        });
        let mut pressed: Vec<Combo> = events.iter().filter(|e| !matches!(e, egui::Event::Key { repeat: true, .. })).filter_map(Combo::pressed).map(|c| c.0).collect();
        #[cfg(windows)]
        if shell::take_paste() {
            pressed.push(Combo::pasted());
        }
        for c in pressed.drain(..) {
            if c.is_just(Key::Escape) {
                return self.end_recording(r);
            }
            if let (Some((keys, from)), true) = (r.taken, c.is_just(Key::Enter)) {
                if Settings::keys_fixed(from.id, &policy::current()) {
                    continue;
                }
                self.give_keys(&r, keys);
                return self.end_recording(r);
            }
            if let Some(n) = r.slot.filter(|_| c.is_just(Key::Backspace) || c.is_just(Key::Delete)) {
                let mut keys = self.keys.of(r.id).to_vec();
                if n < keys.len() {
                    keys.remove(n);
                }
                self.change_keys(|s, pol| s.set_keys(r.id, keys, pol));
                return self.end_recording(r);
            }
            if !c.usable() {
                continue;
            }
            match self.keys.owner(c) {
                Some(s) if s.id == r.id => return self.end_recording(r),
                Some(s) => r.taken = Some((c, s)),
                None => {
                    self.give_keys(&r, c);
                    return self.end_recording(r);
                }
            }
        }
        self.recording = Some(r);
        true
    }

    fn give_keys(&mut self, r: &Recording, c: Combo) {
        let mut keys = self.keys.of(r.id).to_vec();
        match r.slot.and_then(|n| keys.get_mut(n)) {
            Some(k) => *k = c,
            None => keys.push(c),
        }
        self.change_keys(|s, pol| s.set_keys(r.id, keys, pol));
    }

    fn end_recording(&mut self, r: Recording) -> bool {
        // someone with the keyboard goes on from there
        if r.mouse {
            self.ctx.memory_mut(|m| m.surrender_focus(r.at));
        }
        self.recording = None;
        true
    }

    pub(super) fn page_shortcuts(&mut self, ui: &mut Ui) {
        let pol = policy::current();
        let usual = self.settings.keys_now(&pol, false);
        for (title, commands) in &GROUPS {
            section(ui, tr(title), "", |ui| commands.iter().for_each(|s| self.shortcut_row(ui, s, &usual, &pol)));
        }
        if button(ui, None, tr("Reset shortcuts"), !self.settings.shortcuts.is_empty()).clicked() {
            self.change_keys(|s, _| s.shortcuts.clear());
        }
    }

    /// A command with its keys, the button for one more and the one for the usual ones.
    fn shortcut_row(&mut self, ui: &mut Ui, s: &'static Shortcut, usual: &Keys, pol: &Policy) {
        const BUTTON: egui::Vec2 = vec2(32.0, 30.0);
        let fixed = Settings::keys_fixed(s.id, pol);
        let keys = self.keys.of(s.id).to_vec();
        let changed = keys != usual.of(s.id);
        // `Some(None)` is the button for one more
        let asked = self.recording.as_ref().filter(|r| r.id == s.id).map(|r| r.slot);
        let clash = self.recording.as_ref().is_some_and(|r| r.taken.is_some());
        let (mut begin, mut at, mut remove) = (None, None, None);
        let (_, undo) = row(ui, 0.0, tr(s.name), None, "", |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // what the name and the buttons leave: with too little for all of the keys, each has the same share
            let room = ui.available_width() - 2.0 * (BUTTON.x + 4.0) - 16.0 - text_w(ui, tr(s.name), 14.0).min(200.0);
            let want: f32 = keys.iter().map(|c| text_w(ui, &c.text(), 12.5) + 22.0 + if fixed { 0.0 } else { CROSS }).sum();
            let most = if want <= room { f32::INFINITY } else { room / keys.len() as f32 - 4.0 };
            if fixed {
                let (_, none) = ui.allocate_exact_size(BUTTON, Sense::hover());
                ui.allocate_ui_with_layout(BUTTON, egui::Layout::centered_and_justified(egui::Direction::LeftToRight), managed_lock);
                keys.iter().rev().for_each(|c| {
                    key_chip(ui, *c, most, false, false, false).0.on_hover_text(tr(MANAGED));
                });
                return none;
            }
            let undo = icon_button(ui, I_UNDO, tr("Back to the usual keys"), changed);
            let add = icon_button(ui, I_ADD, tr("Add keys: press them after the click. Esc leaves everything as it was."), keys.len() < MOST);
            if asked == Some(None) {
                ui.painter().rect_stroke(add.rect, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, if clash { WARN() } else { ACCENT() }), StrokeKind::Inside);
            }
            let mut slot = |resp: Response, n: Option<usize>| {
                if asked == Some(n) {
                    at = Some(resp.rect);
                    // Tab, Esc and the arrows are for this then
                    resp.request_focus();
                    resp.ctx.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
                }
                if resp.clicked() {
                    begin = Some((n, resp.id, resp.clicked_by(egui::PointerButton::Primary), resp.rect));
                }
            };
            slot(add, None);
            let chips: Vec<(Response, bool)> = keys.iter().enumerate().rev().map(|(n, c)| key_chip(ui, *c, most, true, asked == Some(Some(n)), clash)).collect();
            for (n, (chip, gone)) in chips.into_iter().rev().enumerate() {
                if gone {
                    remove = Some(n);
                }
                slot(chip.on_hover_text(tr("Click it and press other keys. Esc leaves it as it was, Backspace or Delete takes it away.")), Some(n));
            }
            undo
        });
        if undo.clicked() {
            self.change_keys(|set, pol| set.reset_keys(s.id, pol));
        }
        if let Some(n) = remove {
            self.recording = None;
            let left = keys.iter().enumerate().filter(|(i, _)| *i != n).map(|(_, c)| *c).collect();
            self.change_keys(|set, pol| set.set_keys(s.id, left, pol));
            return;
        }
        let pass = ui.ctx().cumulative_pass_nr();
        if let Some((slot, id, mouse, _)) = begin {
            // a second click on it is enough of it
            self.recording = (asked != Some(slot)).then_some(Recording { id: s.id, slot, taken: None, at: id, mouse, pass });
            return;
        }
        let Some(at) = at else { return };
        let Some(mut r) = self.recording.take() else { return };
        r.pass = pass;
        let inside = r.taken.map(|(c, from)| self.taken_ui(ui, at, &r, c, from, pol));
        let elsewhere = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()).is_some_and(|p| !at.contains(p) && inside.is_none_or(|(_, i)| !i.contains(p)));
        if elsewhere || inside.is_some_and(|i| i.0) {
            self.end_recording(r);
        } else {
            self.recording = Some(r);
        }
    }

    /// Below the key: which command has it, and the button to take it from there. Whether that's settled, and where
    /// it is.
    fn taken_ui(&mut self, ui: &Ui, at: Rect, r: &Recording, c: Combo, from: &'static Shortcut, pol: &Policy) -> (bool, Rect) {
        let fixed = Settings::keys_fixed(from.id, pol);
        let frame = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(10));
        let popup = egui::Popup::new(egui::Id::unique("keys-taken"), ui.ctx().clone(), at, ui.layer_id()).align(egui::RectAlign::BOTTOM_END).align_alternatives(&[egui::RectAlign::TOP_END]);
        let mut settled = false;
        let shown = glass::show_in(popup.gap(0.0).width(290.0).close_behavior(egui::PopupCloseBehavior::IgnoreClicks), ui.ctx(), frame, |ui| {
            ui.set_width(270.0);
            ui.label(trf!("{keys} belongs to \"{command}\"", keys = c.text(), command = tr(from.name)));
            if fixed {
                ui.label(egui::RichText::new(tr(MANAGED)).color(DIM()));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!fixed, primary_button(tr("Use it here"), !fixed)).clicked() {
                    self.give_keys(r, c);
                    settled = true;
                }
                settled |= button(ui, None, tr("Cancel"), true).clicked();
            });
        });
        (settled, shown.map_or(Rect::NOTHING, |s| s.response.rect))
    }
}

/// The room for the cross on keys that can be changed.
const CROSS: f32 = 18.0;

/// Keys, as a small button: to press others for it with `on`, and marked while it waits for them. It keeps its size then.
/// Also whether the cross on it was clicked, which takes them away.
fn key_chip(ui: &mut Ui, c: Combo, most: f32, on: bool, asked: bool, clash: bool) -> (Response, bool) {
    let cross = if on { CROSS } else { 0.0 };
    let text = c.text();
    let g = truncated(ui, &text, FontId::proportional(12.5), if on { TEXT() } else { DIM() }, most - 18.0 - cross);
    let (r, resp) = ui.allocate_exact_size(vec2((g.size().x + 18.0 + cross).max(30.0), 26.0), if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &text));
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(R_BUTTON()), CONTROL());
    if on && resp.hovered() {
        p.rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
    }
    let line = if !asked { LINE() } else if clash { WARN() } else { ACCENT() };
    p.rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, line), StrokeKind::Inside);
    if asked {
        p.text(r.center(), Align2::CENTER_CENTER, "…", FontId::proportional(12.5), DIM());
        return (resp, false);
    }
    if resp.has_focus() {
        p.rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(2.0_f32, TEXT()), StrokeKind::Inside);
    }
    let cut = g.elided;
    p.galley(r.center() - vec2(cross / 2.0, 0.0) - g.size() / 2.0, g, TEXT());
    let mut gone = false;
    if on {
        let at = Rect::from_min_max(pos2(r.right() - cross - 3.0, r.top()), r.max);
        let x = ui.interact(at, resp.id.with("cross"), Sense::click());
        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Remove")));
        if x.has_focus() {
            ui.painter().rect_stroke(at.shrink(3.0), CornerRadius::same(3), Stroke::new(1.0_f32, TEXT()), StrokeKind::Inside);
        }
        ui.painter().text(at.center() - vec2(1.0, 0.0), Align2::CENTER_CENTER, ic(I_CLOSE), icon_font(8.5), if x.hovered() { TEXT() } else { DIM() });
        gone = x.on_hover_text(tr("Remove")).clicked();
    }
    (if cut { resp.on_hover_text(text) } else { resp }, gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<Combo> {
        text.split(',').filter_map(Combo::read).collect()
    }

    fn now(s: &Settings, pol: &Policy, id: &str) -> String {
        s.keys_now(pol, true).of(id).iter().map(|c| c.written()).collect::<Vec<_>>().join(",")
    }

    fn pressed(key: Key, physical: Option<Key>, m: egui::Modifiers) -> (Combo, Option<Combo>) {
        Combo::pressed(&egui::Event::Key { key, physical_key: physical, pressed: true, repeat: false, modifiers: m }).unwrap()
    }

    #[test]
    fn the_usual_keys_are_read_and_each_belongs_to_one_command() {
        let (mut seen, mut ids) = (HashMap::new(), HashSet::new());
        for s in all() {
            assert!(ids.insert(s.id), "{} twice", s.id);
            for k in s.keys.split(',').filter(|k| !k.is_empty()) {
                let c = Combo::read(k).unwrap_or_else(|| panic!("{k} of {} can't be used", s.id));
                assert_eq!(c.written(), k, "written as it's read");
                if let Some(other) = seen.insert(c, s.id) {
                    panic!("{k} is on {other} and {}", s.id);
                }
            }
        }
        assert_eq!(now(&Settings::defaults(), &Policy::default(), "refresh"), "F5,Ctrl+R");
    }

    #[test]
    fn shortcuts_survive_the_settings_file_and_only_changes_are_written() {
        let pol = Policy::default();
        let mut s = Settings::defaults();
        assert!(!s.body().contains("shortcut="), "nothing is written for the usual ones");
        s.set_keys("refresh", keys("F5,Ctrl+Shift+Comma"), &pol);
        s.set_keys("undo", Vec::new(), &pol);
        let lines: Vec<String> = s.body().lines().filter(|l| l.starts_with("shortcut=")).map(String::from).collect();
        assert_eq!(lines, ["shortcut=refresh>F5,Ctrl+Shift+Comma", "shortcut=undo>"]);
        let again = Settings::load_from(Some(s.text(&[])));
        assert_eq!(again.shortcuts, s.shortcuts);
        assert_eq!((now(&again, &pol, "refresh").as_str(), now(&again, &pol, "undo").as_str()), ("F5,Ctrl+Shift+Comma", ""));
        s.set_keys("refresh", keys("F5,Ctrl+R"), &pol);
        s.reset_keys("undo", &pol);
        assert!(s.shortcuts.is_empty(), "back to the usual ones");
    }

    #[test]
    fn a_command_can_be_left_without_keys_until_its_set_back() {
        let (mut s, pol) = (Settings::defaults(), Policy::default());
        let usual = now(&s, &pol, "refresh");
        s.set_keys("refresh", Vec::new(), &pol);
        assert_eq!(now(&s, &pol, "refresh"), "");
        let mut again = Settings::load_from(Some(s.body()));
        assert_eq!(now(&again, &pol, "refresh"), "", "also after a restart");
        again.reset_keys("refresh", &pol);
        assert_eq!(now(&again, &pol, "refresh"), usual);
    }

    #[test]
    fn what_makes_no_sense_in_the_settings_file_is_ignored() {
        let text = "version=3\nshortcut=refresh>F9,Nonsense,N,Ctrl+Nothing\nshortcut=fly>F8\nshortcut=back>Hyper+B\nshortcut=nonsense\nshortcut=up>Left,Shift+7,Escape,Alt+F4\nshortcut= SEARCH > ctrl+shift+f \n";
        let s = Settings::load_from(Some(text.into()));
        let pol = Policy::default();
        assert_eq!(s.shortcuts.keys().copied().collect::<Vec<_>>(), ["refresh", "search"]);
        assert_eq!((now(&s, &pol, "refresh").as_str(), now(&s, &pol, "back").as_str(), now(&s, &pol, "up").as_str(), now(&s, &pol, "search").as_str()), ("F9", "Alt+Left", "Alt+Up,Backspace", "Ctrl+Shift+F"));
    }

    #[test]
    fn a_key_is_never_on_two_commands() {
        let pol = Policy::default();
        let mut s = Settings::defaults();
        // taken from one that has its usual keys, which are back once it's free again
        s.set_keys("newtab", keys("Ctrl+T,F5"), &pol);
        assert_eq!((now(&s, &pol, "newtab").as_str(), now(&s, &pol, "refresh").as_str()), ("Ctrl+T,F5", "Ctrl+R"));
        assert_eq!(s.shortcuts.len(), 1);
        s.reset_keys("newtab", &pol);
        assert_eq!(now(&s, &pol, "refresh"), "F5,Ctrl+R");
        // from one the person changed as well
        s.set_keys("refresh", keys("F9,F8"), &pol);
        s.set_keys("newtab", keys("F9"), &pol);
        assert_eq!((now(&s, &pol, "newtab").as_str(), now(&s, &pol, "refresh").as_str()), ("F9", "F8"));
        // and the usual keys are taken back
        s.set_keys("newtab", keys("F5"), &pol);
        s.reset_keys("refresh", &pol);
        assert_eq!((now(&s, &pol, "newtab").as_str(), now(&s, &pol, "refresh").as_str()), ("", "F5,Ctrl+R"));
        // two lines written by hand with the same key: the first command has it
        let s = Settings::load_from(Some("version=3\nshortcut=refresh>F9\nshortcut=copy>F9\n".into()));
        assert_eq!((now(&s, &pol, "copy").as_str(), now(&s, &pol, "refresh").as_str()), ("F9", ""));
    }

    #[test]
    fn a_fixed_shortcut_wins_and_a_default_one_waits_for_the_persons() {
        let pol = Policy { fixed: vec![(policy::SHORTCUTS, "refresh>F9\nnonsense\ndelete>".into())], recommended: vec![(policy::SHORTCUTS, "search>Ctrl+G\nrefresh>F8".into())], ..Default::default() };
        let mut s = Settings::defaults();
        assert_eq!((now(&s, &pol, "refresh").as_str(), now(&s, &pol, "delete").as_str(), now(&s, &pol, "search").as_str()), ("F9", "", "Ctrl+G"));
        assert!(Settings::keys_fixed("refresh", &pol) && !Settings::keys_fixed("search", &pol) && !pol.is_fixed(policy::SHORTCUTS), "the others are the person's");
        s.set_keys("refresh", keys("F2"), &pol);
        s.set_keys("search", keys("F9,F12"), &pol);
        assert_eq!((now(&s, &pol, "refresh").as_str(), now(&s, &pol, "search").as_str(), now(&s, &pol, "rename").as_str()), ("F9", "F12", "F2"));
        s.reset_keys("search", &pol);
        assert_eq!(now(&s, &pol, "search"), "Ctrl+G", "the administrator's default");
    }

    #[test]
    fn the_admin_guide_names_every_command() {
        let guide = include_str!("../../PolicyDefinitions/README.txt");
        let words: HashSet<&str> = guide.split_whitespace().collect();
        for s in all().filter(|s| !s.id.starts_with("tab")) {
            assert!(words.contains(s.id), "PolicyDefinitions/README.txt doesn't name {}", s.id);
        }
    }

    #[test]
    fn letters_and_the_keys_of_lists_and_text_stay_theirs() {
        for k in ["N", "7", "Shift+N", "Shift+Space", "Down", "Shift+End", "Tab", "Escape", "Ctrl+Escape", "Alt+F4", "Alt+Space", "Alt+Tab", "CapsLock", "BrowserBack"] {
            assert!(Combo::read(k).is_none(), "{k}");
        }
        for k in ["Ctrl+N", "Alt+7", "Space", "Enter", "Backspace", "F5", "Shift+F10", "Ctrl+Down", "Ctrl+Tab", "Menu"] {
            assert!(Combo::read(k).is_some(), "{k}");
        }
        let edits = |k: &str| Combo::read(k).unwrap().edits_text();
        for k in ["Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A", "Ctrl+Z", "Ctrl+Left", "Ctrl+Home", "Enter", "Space", "Backspace", "Delete", "Shift+Insert", "Ctrl+Alt+E"] {
            assert!(edits(k), "{k}");
        }
        for k in ["Ctrl+T", "Alt+Left", "F5", "Shift+F7", "Ctrl+Tab", "Alt+D", "Ctrl+1"] {
            assert!(!edits(k), "{k}");
        }
    }

    #[test]
    fn signs_above_the_digits_depend_on_the_keyboard() {
        let k = Settings::defaults().keys_now(&Policy::default(), true);
        let id = |c| k.find(c).map(|s| s.id);
        let both = egui::Modifiers { ctrl: true, command: true, shift: true, ..Default::default() };
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        assert_eq!(id(pressed(Key::Slash, Some(Key::Num6), both)), Some("details"));
        assert_eq!(id(pressed(Key::Num2, None, both)), Some("icons"));
        assert_eq!(id(pressed(Key::Colon, Some(Key::Period), both)), Some("dotfiles"), "German");
        assert_eq!(id(pressed(Key::Period, Some(Key::Period), both)), Some("dotfiles"), "English");
        assert_eq!(id(pressed(Key::Plus, Some(Key::Num1), both)), Some("larger"), "Swiss, where a plus takes Shift");
        assert_eq!(id(pressed(Key::Num2, Some(Key::Num2), ctrl)), Some("tab2"));
        assert_eq!(id(pressed(Key::End, Some(Key::Num1), both)), None, "the keypad without its digits");
        assert_eq!(id(pressed(Key::Z, Some(Key::Y), ctrl)), Some("undo"), "by the letter, not the place");
    }
}
