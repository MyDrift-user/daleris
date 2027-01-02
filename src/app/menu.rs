//! The right-click menu. Our own type-aware actions and the live Windows context
//! menu (classic shell extensions and app-registered commands) are turned into one
//! list of entries; the person's choices (hidden / in "Show more options" / order) are
//! applied to that list, and the very same list drives the WYSIWYG editor.

use std::collections::BTreeMap;

use super::menu_layout::{divider, fits_in_group, is_group, is_line, Placed, Spot, MORE, NEW_GROUP, NEW_LINE};
use super::*;
use crate::shell::{ShellEntry, ShellMenu};

/// Windows items that duplicate one of ours, and what's only for some: hidden unless the person turns them on.
const DEFAULT_HIDDEN: &[&str] = &[
    "app:gitclone", "app:deleteperm",
    "v:open", "v:opennewwindow", "v:opennewprocess", "v:opennewtab", "v:explore", "v:cut", "v:copy", "v:paste", "v:delete", "v:rename",
    "v:properties", "v:pintohome", "v:unpinfromhome", "v:copyaspath", "v:refresh", "v:find", "l:open", "l:cut", "l:copy", "l:paste",
    "l:delete", "l:rename", "l:properties", "l:copy as path", "l:pin to quick access", "l:unpin from quick access", "l:open in new window", // i18n-ignore: keys of Windows's menu items
    "l:open in new tab", "l:refresh", "l:view", "l:sort by", "l:group by", "l:always keep on this device", "l:free up space", // i18n-ignore: keys of Windows's menu items
    "l:open in terminal", "l:select all", // i18n-ignore: keys of Windows's menu items
    // German Windows
    "l:öffnen", "l:in neuem fenster öffnen", "l:in neuer registerkarte öffnen", "l:ausschneiden", "l:kopieren", "l:einfügen", "l:löschen", // i18n-ignore: keys of Windows's menu items
    "l:umbenennen", "l:eigenschaften", "l:als pfad kopieren", "l:an schnellzugriff anheften", "l:vom schnellzugriff lösen", "l:aktualisieren", // i18n-ignore: keys of Windows's menu items
    "l:ansicht", "l:sortieren nach", "l:gruppieren nach", "l:immer auf diesem gerät beibehalten", "l:speicherplatz freigeben", // i18n-ignore: keys of Windows's menu items
    "l:im terminal öffnen", "l:alles auswählen", // i18n-ignore: keys of Windows's menu items
    // the submenu for archives of Windows 11, and the one entry it was before
    "l:compress to", "l:compress to zip file", "l:komprimieren in", "l:in zip-datei komprimieren", "l:comprimi in", "l:comprimi in file zip", // i18n-ignore: keys of Windows's menu items
    // Windows' "Run as administrator" duplicates ours
    // in the row at the top
    "v:windows.modernshare",
    "v:runas", "l:run as administrator", "l:als administrator ausführen", // i18n-ignore: keys of Windows's menu items
];

/// Rarely used items: tucked into "Show more options".
const DEFAULT_MORE: &[&str] = &[
    "app:more", "l:give access to", "l:include in library", "l:restore previous versions", "l:troubleshoot compatibility", "l:customize this folder", // i18n-ignore: keys of Windows's menu items
    "l:pin to start", "l:paste shortcut", "l:create shortcut", "l:share", "l:cast to device", "l:scan with microsoft defender", // i18n-ignore: keys of Windows's menu items
    // German Windows
    "l:zugriff gewähren auf", "l:in bibliothek aufnehmen", "l:vorgängerversionen wiederherstellen", "l:kompatibilitätsprobleme beheben", // i18n-ignore: keys of Windows's menu items
    "l:an \"start\" anheften", "l:verknüpfung einfügen", "l:verknüpfung erstellen", "l:freigeben", "l:freigabe", "l:an gerät streamen", // i18n-ignore: keys of Windows's menu items
    "l:wiedergabe auf gerät", "l:mit microsoft defender überprüfen", // i18n-ignore: keys of Windows's menu items
];

/// The icons of Windows items that come without one, by their keys, and whether they're something done with the file, which
/// stands with Daleris's own, or one of the items apps add.
const GLYPHS: &[(&[&str], &str, bool)] = &[
    (&["l:open with", "v:openas", "l:öffnen mit", "l:apri con"], I_OPENWITH, true), // i18n-ignore: keys of Windows's menu items
    (&["v:setdesktopwallpaper"], I_BACKGROUND, true),
    (&["v:print"], I_PRINT, true),
    (&["v:edit"], I_EDIT, true),
    (&["v:rotate90"], I_TURN_R, true),
    (&["v:rotate270"], I_TURN_L, true),
    (&["v:pintohomefile", "v:unpinfromhomefile"], I_STAR, true),
    (&["l:send to", "l:senden an", "l:invia a"], I_SEND, true), // i18n-ignore: keys of Windows's menu items
    (&["l:new", "l:neu", "l:nuovo"], I_ADD, true), // i18n-ignore: keys of Windows's menu items
    (&["v:windows.modernshareflyout"], I_SHARE, true),
    (&["v:windows.modernshare", "l:share", "l:freigeben", "l:freigabe", "l:condividi"], I_SHARE, true), // i18n-ignore: keys of Windows's menu items
    (&["l:give access to", "l:zugriff gewähren auf", "l:concedi accesso a"], I_PEOPLE, false), // i18n-ignore: keys of Windows's menu items
    (&["v:previousversions", "l:restore previous versions", "l:vorgängerversionen wiederherstellen"], I_HISTORY, false), // i18n-ignore: keys of Windows's menu items
    (&["l:include in library", "l:in bibliothek aufnehmen", "l:includi nella raccolta"], I_LIBRARY, false), // i18n-ignore: keys of Windows's menu items
    (&["v:pintostartscreen", "v:unpinfromstartscreen", "v:pintohome", "v:taskbarpin", "v:taskbarunpin"], I_PIN, false),
    (&["l:cast to device", "l:an gerät streamen", "l:wiedergabe auf gerät", "l:trasmetti a dispositivo"], I_CAST, false), // i18n-ignore: keys of Windows's menu items
    (&["l:scan with microsoft defender", "l:mit microsoft defender überprüfen", "l:analizza con microsoft defender"], I_SHIELD, false), // i18n-ignore: keys of Windows's menu items
    (&["v:link", "v:pastelink"], I_LINK, false),
    (&["l:troubleshoot compatibility", "l:kompatibilitätsprobleme beheben", "l:risolvi problemi di compatibilità"], I_REPAIR, false), // i18n-ignore: keys of Windows's menu items
    (&["l:customize this folder", "l:ordner anpassen", "l:personalizza cartella"], I_SETTINGS, false), // i18n-ignore: keys of Windows's menu items
    (&["v:undo"], I_UNDO, true),
];

/// Group numbers decide where separators go: how to open it, what can be done with it, what apps add. 90+ is the bottom
/// block.
const G_QUICK: u32 = 0;
pub(super) const G_OPEN: u32 = 10;
const G_EDIT: u32 = 15;
pub(super) const G_ORG: u32 = G_EDIT;
const G_SHELL: u32 = 20;
pub(super) const G_TAIL: u32 = 90;

#[derive(Clone)]
pub(super) struct QuickRow {
    cut: bool,
    paste_into: Option<PathBuf>,
    rename: bool,
    /// Windows's own, by its number
    share: Option<u32>,
    delete: bool,
}

#[derive(Clone)]
pub(super) enum MKind {
    Quick(QuickRow),
    Act(Act),
    Shell(u32),
    Sub(Vec<MEntry>),
    Divider,
}

#[derive(Clone)]
pub(super) struct MEntry {
    pub key: String,
    pub label: String,
    pub glyph: Option<&'static str>,
    pub tex: Option<egui::TextureId>,
    /// an icon somebody brought along, which comes before the others
    pub own: Option<OwnIcon>,
    pub shortcut: String,
    pub enabled: bool,
    pub group: u32,
    pub kind: MKind,
    /// Windows items carry their label key too, so rules match on either
    pub alt_key: Option<String>,
}

impl MEntry {
    pub(super) fn act(key: &str, glyph: &'static str, label: impl Into<String>, shortcut: impl Into<String>, group: u32, act: Act) -> MEntry {
        MEntry { key: key.into(), label: label.into(), glyph: Some(glyph), tex: None, own: None, shortcut: shortcut.into(), enabled: true, group, kind: MKind::Act(act), alt_key: None }
    }
    pub(super) fn sub(key: &str, glyph: &'static str, label: impl Into<String>, group: u32, kids: Vec<MEntry>) -> MEntry {
        MEntry { key: key.into(), label: label.into(), glyph: Some(glyph), tex: None, own: None, shortcut: String::new(), enabled: true, group, kind: MKind::Sub(kids), alt_key: None }
    }
    /// A command of the person's own.
    pub(super) fn command(i: usize, c: &CustomCmd) -> MEntry {
        MEntry::act(&c.key(), I_TERMINAL, c.label.clone(), "", G_ORG, Act::RunCustom(i))
    }
    pub(super) fn has_icon(&self) -> bool {
        self.own.is_some() || self.tex.is_some() || self.glyph.is_some_and(|g| !g.trim().is_empty())
    }
    /// Grayed out while a policy fixes this settings value.
    fn managed(mut self, key: &str) -> MEntry {
        self.enabled = !policy::is_fixed(key);
        self
    }
}

/// Sample targets the editor previews the menu for (index 5 = what was right-clicked last).
pub(super) const SAMPLES: [&str; 6] = [tx("Folder"), tx("Text file"), tx("Picture"), tx("Program"), tx("Folder background"), tx("What you right-clicked last")];

/// The open right-click menu.
pub(super) struct Popup {
    serial: u64,
    ctx: MenuCtx,
    background: bool,
    pos: egui::Pos2,
    /// key of the open submenu at each depth
    open: Vec<String>,
    /// screen areas of the menu and its submenus (last frame), for "clicked elsewhere"
    rects: Vec<Rect>,
    sizes: HashMap<String, egui::Vec2>,
    close: bool,
    opened: f64,
    /// nothing can be clicked before this
    settles: f64,
    /// (depth, key, since) of the row under the pointer, for the open/close delay
    hover: (usize, String, f64),
    /// what the keys go to, as drawn last
    stops: Vec<Stop>,
    /// the menu whose first row gets the keyboard
    enter: Option<usize>,
    /// the keys were used last: a pointer that only rests on a row opens and closes nothing
    by_key: bool,
}

/// A row of the open menu that can be chosen, or one of the commands in the row at its top.
struct Stop {
    depth: usize,
    id: egui::Id,
    key: String,
    quick: bool,
    /// has a menu beside it
    sub: bool,
}

/// What an arrow key does in the open menu.
#[derive(PartialEq, Debug)]
enum Go {
    /// to this row
    To(usize),
    /// into the menu beside it
    In(usize),
    /// out of this one, to the row it belongs to
    Out(usize),
}

/// `open`: the rows whose menus are open. `at`: the row with the keyboard. Up and down take the row of commands at the top
/// as one, left and right go along it.
fn go_by_key(stops: &[Stop], open: &[String], at: Option<usize>, key: Key) -> Option<Go> {
    let Some(at) = at else {
        let mut main = stops.iter().enumerate().filter(|s| s.1.depth == 0).map(|s| s.0);
        return if matches!(key, Key::ArrowUp | Key::End) { main.next_back() } else { main.next() }.map(Go::To);
    };
    let me = &stops[at];
    let across = matches!(key, Key::ArrowLeft | Key::ArrowRight);
    match key {
        Key::ArrowRight if me.sub => return Some(Go::In(at)),
        Key::ArrowLeft if me.depth > 0 => return stops.iter().position(|s| s.depth == me.depth - 1 && open.get(s.depth) == Some(&s.key)).map(Go::Out),
        _ if across && !me.quick => return None,
        _ => {}
    }
    let level = || stops.iter().enumerate().filter(|s| s.1.depth == me.depth);
    let one = if me.quick { Some(at) } else { level().find(|s| s.1.quick).map(|s| s.0) };
    let row: Vec<usize> = level().filter(|(i, s)| if across { s.quick } else { !s.quick || one == Some(*i) }).map(|s| s.0).collect();
    let (now, n) = (row.iter().position(|i| *i == at)?, row.len());
    Some(Go::To(row[match key {
        Key::Home => 0,
        Key::End => n - 1,
        Key::ArrowDown | Key::ArrowRight => (now + 1) % n,
        _ => (now + n - 1) % n,
    }]))
}

/// What's to be done, collected while the editor is drawn.
enum Do {
    Mode(String, MenuMode),
    /// moves by one place, up or down
    Step(String, i32),
    Put(String, Spot, Option<String>),
    /// a new divider or group, where it fits
    Add(&'static str),
    RemoveLine(String),
    TakeApart(String),
    Rename(String, String),
}

/// A row of the editor.
struct Line {
    e: MEntry,
    /// the submenu a hidden item is in
    parent: Option<String>,
    /// from a submenu that isn't the person's own: it stays in there, and can only be shown or hidden
    loose: bool,
}

#[derive(Default)]
pub(super) struct Customizer {
    pub sample: usize,
    /// what was right-clicked last: (items, folder, background), shown as sample 5 in the editor
    pub target: Option<(Vec<PathBuf>, PathBuf, bool)>,
    /// submenus unfolded in the editor
    expanded: HashSet<String>,
    /// the row of the editor to give the focus to
    focus: Option<String>,
    pub built_for: Option<usize>,
    shell: Option<ShellMenu>,
    tex: HashMap<u32, TextureHandle>,
    new_label: String,
    new_command: String,
    new_applies: String,
    new_exts: String,
    /// the icon chosen for the command that's being written
    pub new_icon: Option<String>,
}

/// What was right-clicked.
pub(super) struct MenuCtx {
    row: Option<Row>,
    /// the icon of the app that opens it, once that's there
    opener: Option<egui::TextureId>,
    paths: Vec<PathBuf>,
    /// all of them are folders
    folders: bool,
    dir: Option<PathBuf>,
    cloud: Cloud,
    in_cloud: bool,
    pinned: bool,
    searching: bool,
    net_letter: Option<char>,
    view: View,
    sort: SortKey,
    asc: bool,
    dirs_first: bool,
    own_sort: bool,
    /// asked for with a key
    pub by_key: bool,
}

/// The longest a menu waits for the part Windows adds, in seconds, where nothing is remembered from an earlier one. What
/// comes later is added to the open menu.
const POPUP_WAITS: f64 = 0.35;
/// How long nothing can be clicked after the menu changed under the pointer, in seconds.
const SETTLES: f64 = 0.3;

/// A right-click menu that's still to open.
pub(super) struct PopupWanted {
    /// when it was asked for
    at: f64,
    pos: egui::Pos2,
    ctx: MenuCtx,
    background: bool,
    target: (Vec<PathBuf>, PathBuf),
}

impl App {
    /// Opens the right-click menu at the pointer, or `at` a place: at once with what Windows added the last time to one of this kind, and
    /// what it adds now takes that part's place. Without a last time it waits a moment, so that nothing moves.
    pub(super) fn ask_for_popup(&mut self, m: MenuCtx, background: bool, target: (Vec<PathBuf>, PathBuf), extended: bool, at: Option<egui::Pos2>) {
        self.popup = None;
        self.shell_menu = None;
        self.shell_tex.clear();
        self.popup_serial += 1;
        let serial = self.popup_serial;
        let pos = at.or_else(|| self.ctx.input(|i| i.pointer.interact_pos())).unwrap_or_default();
        let sealed = fsx::is_remote(&target.1) || crate::archive::of(&target.1).is_some();
        let kind = menu_memory::kind_of_menu(&target.0, m.row.as_ref().is_some_and(|r| r.is_dir), extended);
        self.popup_wanted = Some(PopupWanted { at: self.ctx.input(|i| i.time), pos, ctx: m, background, target: target.clone() });
        // Windows knows of nothing in an archive or on a server
        if sealed {
            return self.open_wanted_popup();
        }
        self.menu_kind = kind.clone();
        if let Some(entries) = self.menu_memory.get(&kind).map(<[ShellEntry]>::to_vec) {
            let sm = ShellMenu::remembered(target.0.clone(), entries);
            self.shell_tex = self.shell_textures(&sm);
            self.shell_menu = Some(sm);
            self.open_wanted_popup();
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        ShellMenu::build(target.0, target.1, extended, move |sm| {
            let _ = tx.send(Msg::Then(Box::new(move |app| app.shell_menu_came(sm, serial, &kind))));
            ctx.request_repaint();
        });
    }

    /// Windows has its part of the menu ready.
    fn shell_menu_came(&mut self, sm: Option<ShellMenu>, serial: u64, kind: &str) {
        let waits = self.shell_waits.take_if(|w| w.0 == serial).map(|w| w.1);
        let mut changed = false;
        let mut sm = sm;
        if let Some(sm) = &mut sm {
            changed = self.remember_menu(sm, kind);
            if let Some(key) = waits {
                match menu_memory::find(&sm.entries, &|e| e.key == key).filter(|e| !e.disabled) {
                    Some(e) => self.shell_invoke(sm, e.id),
                    None => self.toast(tr("Windows doesn't offer this here any more"), true),
                }
            }
        }
        // for another menu that was asked for since
        if self.popup_serial != serial {
            return;
        }
        let was = self.shell_menu.take().is_some();
        self.shell_tex.clear();
        if let Some(sm) = sm {
            self.shell_tex = self.shell_textures(&sm);
            self.shell_menu = Some(sm);
        } else {
            changed = was;
        }
        if let Some(pp) = self.popup.as_mut().filter(|_| changed) {
            pp.settles = self.ctx.input(|i| i.time) + SETTLES;
        }
        self.open_wanted_popup();
    }

    /// Asks Windows what its New menu has now, as apps that are installed add to it. For the ribbon bar's button, whose
    /// list is that one.
    pub(super) fn look_for_new_items(&mut self, dir: &Path) {
        if !cfg!(windows) || self.new_asked.is_some_and(|a| a.elapsed() < Duration::from_secs(5)) || fsx::is_shell(dir) {
            return;
        }
        self.new_asked = Some(Instant::now());
        self.folder_menu(dir, |_, _| {});
    }

    /// Has Windows make an item of its New menu, which is then given a name here.
    pub(super) fn new_by_windows(&mut self, t: &mut Tab, dir: PathBuf, key: String) {
        let ending = key.strip_prefix("v:").filter(|k| k.starts_with('.')).unwrap_or_default().to_string();
        t.awaits_new = Some((t.entries.iter().map(|e| e.lower.to_string()).collect(), ending, Instant::now()));
        self.folder_menu(&dir, move |app, sm| match menu_memory::find(&sm.entries, &|e| e.key == key).filter(|e| !e.disabled) {
            Some(e) => app.shell_invoke(sm, e.id),
            None => app.toast(tr("Windows doesn't offer this here any more"), true),
        });
    }

    /// Windows's own menu for a folder, without showing it.
    fn folder_menu(&mut self, dir: &Path, then: impl FnOnce(&mut App, &ShellMenu) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        ShellMenu::build(Vec::new(), dir.to_path_buf(), false, move |sm| {
            let _ = tx.send(Msg::Then(Box::new(move |app| {
                let Some(mut sm) = sm else { return };
                let kind = menu_memory::kind_of_menu(&[], false, false);
                app.remember_menu(&mut sm, &kind);
                then(app, &sm);
            })));
            ctx.request_repaint();
        });
    }

    /// Keeps what Windows says now for the next time, and whether it's another menu than before.
    fn remember_menu(&mut self, sm: &mut ShellMenu, kind: &str) -> bool {
        let old = self.menu_memory.get(kind).unwrap_or_default();
        let changed = !menu_memory::same(old, &sm.entries);
        menu_memory::keep_icons(&mut sm.entries, old);
        self.menu_memory.set(kind, sm.entries.clone());
        if changed {
            self.save_menu_memory();
        }
        changed
    }

    /// The items of the ribbon bar's New menu besides a folder and a text document.
    pub(super) fn new_items(&self) -> Vec<(String, Act)> {
        let known = menu_memory::new_menu(self.menu_memory.get(&menu_memory::kind_of_menu(&[], false, false)).unwrap_or_default());
        if known.is_empty() {
            return crate::newitems::templates().iter().map(|t| (t.label.clone(), Act::NewFrom(t.clone()))).collect();
        }
        known.iter().filter(|e| !e.separator && !matches!(e.key.as_str(), "v:newfolder" | "v:.txt" | "v:.library-ms")).map(|e| (e.label.clone(), Act::NewLikeWindows(e.key.clone()))).collect()
    }

    pub(super) fn shell_invoke(&self, sm: &ShellMenu, id: u32) {
        #[cfg(windows)]
        if let Some(e) = menu_memory::find(&sm.entries, &|e| e.id == id).filter(|e| e.id >= crate::sharing::FIRST || e.key == crate::sharing::SHARE_KEY) {
            if let Err(e) = crate::sharing::start(&sm.items, (id >= crate::sharing::FIRST).then_some(e.label.as_str())) {
                log::warn!("couldn't share: {e}");
                let _ = self.tx.send(Msg::Then(Box::new(|app| app.toast(tr("Windows couldn't share this"), true))));
            }
            return;
        }
        let (tx, ctx, items) = (self.tx.clone(), self.ctx.clone(), sm.items.clone());
        sm.invoke(id, move |chosen| {
            let _ = tx.send(Msg::Then(Box::new(move |app| app.acts.extend(actions::own_act(chosen, &items)))));
            ctx.request_repaint();
        });
    }

    fn menu_file() -> Option<PathBuf> {
        Some(crate::util::log_dir()?.join("menus.txt"))
    }

    fn save_menu_memory(&self) {
        let text = self.menu_memory.text();
        if self.writes_settings() {
            bg::spawn("menus", move || {
                if let Some(Err(e)) = Self::menu_file().map(|f| crate::download::write(&f, &text)) {
                    log::warn!("couldn't remember the menus: {e}");
                }
            });
        }
    }

    pub(super) fn load_menu_memory(&self) {
        if cfg!(windows) {
            self.aside("menus", || Self::menu_file().and_then(|f| std::fs::read_to_string(f).ok()), |app, text| {
                app.menu_memory = menu_memory::MenuMemory::read(&text.unwrap_or_default());
            });
        }
    }

    /// Opens the menu that was asked for.
    fn open_wanted_popup(&mut self) {
        if let Some(w) = self.popup_wanted.take() {
            self.open_popup(w);
        }
    }

    /// Pick up item icons Windows attached after the menu was built (first ~2 s).
    pub(super) fn poll_late_icons(&mut self) {
        let fresh = |sm: &Option<ShellMenu>| sm.as_ref().is_some_and(|s| s.built.elapsed() < Duration::from_secs(2));
        if fresh(&self.shell_menu) {
            let found = self.shell_menu.as_ref().map(|s| s.late_icons()).unwrap_or_default();
            let mut late = false;
            for (id, img) in found {
                if let Some(key) = self.shell_menu.as_ref().and_then(|s| menu_memory::find(&s.entries, &|e| e.id == id)).map(|e| e.key.clone()) {
                    self.menu_memory.set_icon(&self.menu_kind, &key, &img);
                    late = true;
                }
                if !self.shell_tex.contains_key(&id) {
                    let t = self.ctx.load_texture(format!("shm{id}"), egui::ColorImage::from_rgba_premultiplied([img.w, img.h], &img.rgba), egui::TextureOptions::LINEAR);
                    self.shell_tex.insert(id, t);
                }
            }
            if late {
                self.save_menu_memory();
            }
        }
        if fresh(&self.customizer.shell) {
            let found = self.customizer.shell.as_ref().map(|s| s.late_icons()).unwrap_or_default();
            for (id, img) in found {
                if !self.customizer.tex.contains_key(&id) {
                    let t = self.ctx.load_texture(format!("shme{id}"), egui::ColorImage::from_rgba_premultiplied([img.w, img.h], &img.rgba), egui::TextureOptions::LINEAR);
                    self.customizer.tex.insert(id, t);
                }
            }
        }
    }

    fn shell_textures(&mut self, sm: &ShellMenu) -> HashMap<u32, TextureHandle> {
        fn walk(app: &mut App, es: &[ShellEntry], out: &mut HashMap<u32, TextureHandle>) {
            for e in es.iter().filter(|e| !e.separator) {
                app.seen_shell.insert(e.key.clone(), e.label.clone());
                if let Some(img) = &e.icon {
                    let ci = egui::ColorImage::from_rgba_premultiplied([img.w, img.h], &img.rgba);
                    out.insert(e.id, app.ctx.load_texture(format!("shm{}", e.id), ci, egui::TextureOptions::LINEAR));
                }
                walk(app, &e.children, out);
            }
        }
        let mut out = HashMap::new();
        walk(self, &sm.entries, &mut out);
        out
    }

    pub(super) fn menu_ctx(&self, t: &Tab, row: Option<&Row>) -> MenuCtx {
        let paths = if row.is_some() { self.selected_paths(t) } else { Vec::new() };
        let cloud = row.map(|r| self.cloud_of(&r.path, r.attrs, t)).unwrap_or(Cloud::None);
        let target = row.map(|r| r.path.clone()).or_else(|| t.dir().map(|d| d.to_path_buf()));
        MenuCtx {
            in_cloud: target.as_ref().is_some_and(|p| t.in_cloud || self.clouds.iter().any(|c| fsx::is_under(p, &c.path))),
            pinned: target.as_ref().is_some_and(|p| self.settings.is_pinned(p)),
            net_letter: row.and_then(|r| self.drives.iter().find(|d| d.kind == DriveKind::Network && fsx::same_path(&d.root, &r.path)).map(|d| d.letter)),
            row: row.cloned(),
            opener: None,
            folders: row.is_some_and(|r| r.is_dir) && self.selected_kinds(t).iter().all(|s| s.1),
            paths,
            dir: t.dir().map(|d| d.to_path_buf()),
            cloud,
            searching: t.searching(),
            view: self.settings.view,
            sort: t.sort,
            asc: t.asc,
            dirs_first: t.dirs_first,
            own_sort: self.folder_has_own_sort(t),
            by_key: false,
        }
    }

    // ------------------------------------------------------------------ building entries

    fn shell_entries(&self, es: &[ShellEntry], tex: &HashMap<u32, TextureHandle>, top: bool) -> Vec<MEntry> {
        let mut out = Vec::new();
        let mut section = 0;
        for e in es {
            if e.separator {
                section += 1;
                continue;
            }
            let kind = if e.children.is_empty() { MKind::Shell(e.id) } else { MKind::Sub(self.shell_entries(&e.children, tex, false)) };
            let lkey = crate::shell::menu_key("", &e.label);
            let known = GLYPHS.iter().find(|(keys, ..)| keys.iter().any(|k| *k == e.key || *k == lkey));
            let group = match known {
                _ if !top => section,
                Some((_, I_OPENWITH, _)) => G_OPEN,
                _ if e.key == "v:windows.modernshareflyout" => G_OPEN,
                Some((_, _, true)) => G_EDIT,
                _ => G_SHELL,
            };
            out.push(MEntry {
                key: e.key.clone(),
                alt_key: (lkey != e.key).then_some(lkey),
                label: e.label.clone(),
                glyph: known.map(|k| k.1),
                tex: tex.get(&e.id).map(|t| t.id()),
                own: None,
                shortcut: String::new(),
                enabled: !e.disabled,
                group,
                kind,
            });
        }
        out
    }

    fn pin_entry(&self, path: &Path, pinned: bool) -> MEntry {
        if policy::current().sidebar_locked() {
            let mut off = MEntry::act("app:pin", I_PIN, tr("Pin to sidebar"), "", G_ORG, Act::Refresh);
            off.enabled = false;
            return off;
        }
        if pinned {
            return MEntry::act("app:pin", I_PIN, tr("Unpin from sidebar"), "", G_ORG, Act::Unpin(path.to_path_buf()));
        }
        let mut kids: Vec<MEntry> = self
            .settings
            .sections
            .iter()
            .filter(|s| s.accepts_pins())
            .map(|s| MEntry::act(&format!("pin:{}", s.id), I_PIN, tr_dyn(&s.title), "", 0, Act::PinTo(s.id.clone(), path.to_path_buf())))
            .collect();
        kids.push(MEntry::act("pin:new", I_ADD, tr("New section…"), "", 1, Act::NewSectionWith(path.to_path_buf())));
        MEntry::sub("app:pin", I_PIN, tr("Pin to sidebar"), G_ORG, kids)
    }

    fn custom_entries(&self, row: Option<&Row>) -> Vec<MEntry> {
        if policy::current().no_custom_commands {
            return Vec::new();
        }
        self.settings
            .commands()
            .iter()
            .enumerate()
            .filter(|(_, c)| custom_applies(c, row))
            .map(|(i, c)| MEntry::command(i, c))
            .collect()
    }

    /// Windows's own item for sharing, for the row at the top, unless it was taken out of the menu.
    fn share_of(&self, sm: &ShellMenu) -> Option<u32> {
        const KEY: &str = "v:windows.modernshare";
        let e = sm.entries.iter().find(|e| e.key == KEY && !e.disabled)?;
        let out = matches!(self.settings.menu_rules.get(KEY), Some((MenuMode::Hide, _))) || policy::current().menu_place(KEY, true).is_some_and(|p| p == "hide");
        (!out).then_some(e.id)
    }

    /// The icon before "Open": of the app that opens the file, or the program's own.
    fn opener_icon(&mut self, m: &MenuCtx) -> Option<egui::TextureId> {
        let row = m.row.as_ref().filter(|r| !r.is_dir && !r.ext.is_empty() && !prefers_bundled_icons())?;
        let px = (16.0 * self.ctx.pixels_per_point()).round() as u32;
        let (key, req) = if PER_FILE_ICON.contains(&row.ext.as_str()) && !fsx::is_remote(&row.path) && !crate::archive::is_inside(&row.path) {
            let path = row.path.to_string_lossy().into_owned();
            let key = format!("own:{}|{px}", path.to_lowercase());
            (key.clone(), ImgReq::Own { key, path, by_app: false, px })
        } else {
            let key = format!("opener:{}|{px}", row.ext);
            (key.clone(), ImgReq::Opener { key, ext: row.ext.clone(), px })
        };
        self.tex(&key, || req)
    }

    pub(super) fn item_entries(&self, m: &MenuCtx, shell: Option<(&ShellMenu, &HashMap<u32, TextureHandle>)>) -> Vec<MEntry> {
        let Some(row) = &m.row else { return Vec::new() };
        let k = |id: &str| self.keys.text(id);
        let mut v: Vec<MEntry> = Vec::new();
        let n = m.paths.len().max(1);
        let single = n == 1;
        let kind = kind_of(&row.ext, row.is_dir);
        let is_root = row.is_dir && row.path.parent().is_none();
        let sealed = crate::archive::is_inside(&row.path);
        // no other program sees a server
        let far = fsx::is_remote(&row.path);
        let paste_into = (row.is_dir && single && !sealed && shell::clipboard_has_files()).then(|| row.path.clone());
        v.push(MEntry {
            key: "app:quickrow".into(),
            label: tr("Cut, Copy, Paste, Rename, Delete").into(),
            glyph: Some(I_CUT),
            tex: None,
            own: None,
            shortcut: String::new(),
           
            enabled: true,
            group: G_QUICK,
            kind: MKind::Quick(QuickRow { cut: !is_root && !sealed, paste_into, rename: !is_root && !sealed, share: shell.and_then(|(sm, _)| self.share_of(sm)), delete: !is_root && !sealed }),
            alt_key: None,
        });
        let open_label = if kind == Kind::App && row.ext != "lnk" { tr("Run") } else { tr("Open") };
        let open = if row.is_dir { Act::Navigate(Loc::Dir(row.path.clone())) } else { Act::OpenMany(m.paths.clone()) };
        let mut e = MEntry::act("app:open", if row.is_dir { I_FOLDER } else { I_OPENFILE }, open_label, k("open"), G_OPEN, open);
        e.tex = m.opener;
        v.push(e);
        if row.is_dir {
            let tabs = !self.settings.no_tabs;
            if tabs {
                v.push(MEntry::act("app:newtab", I_ADD, tr("Open in new tab"), k("openapart"), G_OPEN, Act::NavigateNewTab(Loc::Dir(row.path.clone()))));
            }
            v.push(MEntry::act("app:newwindow", I_PANE, tr("Open in new window"), if tabs { String::new() } else { k("openapart") }, G_OPEN, Act::NewWindow(row.path.clone())));
            if single && !sealed && !far {
                v.push(MEntry::act("app:terminal", I_TERMINAL, tr("Open in Terminal"), "", G_OPEN, Act::TerminalAt(row.path.clone())));
            }
        }
        if !row.is_dir && single {
            if !sealed && !far && matches!(row.ext.as_str(), "exe" | "msi" | "bat" | "cmd" | "lnk") {
                v.push(MEntry::act("app:runadmin", I_SHIELDUP, tr("Run as administrator"), "", G_OPEN, Act::RunAdmin(row.path.clone())));
            }
            if row.ext == "lnk" && !far {
                v.push(MEntry::act("app:linktarget", I_NEWFOLDER, tr("Open target location"), "", G_OPEN, Act::OpenTarget(row.path.clone())));
            }
            if is_text_ext(&row.ext) && row.size <= 4 * 1024 * 1024 && m.cloud != Cloud::OnlineOnly {
                v.push(MEntry::act("app:copycontents", I_COPY, tr("Copy file contents"), "", G_OPEN, Act::CopyContents(row.path.clone())));
            }
        }
        if cfg!(windows) && !sealed && !far && !is_root {
            let mut e = MEntry::act("app:sandbox", I_SHIELD, tr("Open in sandbox"), "", G_OPEN, Act::Sandbox(m.paths.clone()));
            e.enabled = crate::check::sandbox() == crate::check::Sandbox::Ready;
            v.push(e);
        }
        if m.searching {
            v.push(MEntry::act("app:location", I_NEWFOLDER, tr("Open file location"), "", G_OPEN, Act::OpenLocation(row.path.clone())));
        }
        if let Some(l) = m.net_letter {
            v.push(MEntry::act("app:disconnect", I_CLOSE, tr("Disconnect network drive"), "", G_OPEN, Act::Disconnect(l)));
        }
        match shell {
            Some((sm, tex)) => v.extend(self.shell_entries(&sm.entries, tex, true)),
            None if !row.is_dir && single => v.push(MEntry::act("app:openwith", I_OPENWITH, tr("Open with…"), "", G_OPEN, Act::OpenWith(row.path.clone()))),
            None => {}
        }
        if m.in_cloud {
            if m.cloud != Cloud::AlwaysLocal {
                v.push(MEntry::act("app:cloudkeep", I_CLOUD, tr("Always keep on this device"), "", G_ORG, Act::KeepLocal(true)));
            }
            if m.cloud != Cloud::OnlineOnly {
                v.push(MEntry::act("app:cloudfree", I_CLOUD, tr("Free up space"), "", G_ORG, Act::KeepLocal(false)));
            }
        }
        v.extend(self.archive_entries(&m.paths, row));
        if m.folders {
            v.extend(self.duplicates_entry(m.paths.clone()));
        }
        if row.is_dir && single && !sealed {
            v.push(self.pin_entry(&row.path, m.pinned));
        }
        if let Some(to) = self.across() {
            let name = to.file_name().map_or_else(|| to.display().to_string(), |n| n.to_string_lossy().into_owned());
            v.push(MEntry::act("app:copyacross", I_COPY, trf!("Copy to {folder}", folder = name), "", G_ORG, Act::Across(false)));
            if !sealed && !is_root {
                v.push(MEntry::act("app:moveacross", I_FWD, trf!("Move to {folder}", folder = name), "", G_ORG, Act::Across(true)));
            }
        }
        if !sealed && !is_root && self.picker.is_none() && !fsx::is_shell(&row.path) {
            v.push(MEntry::act("app:shelf", I_SHELF, tr("Put on shelf"), k("shelfput"), G_ORG, Act::Shelf(shelf::Do::Put(m.paths.clone()))));
        }
        v.push(MEntry::act("app:copypath", I_PATH, if single { tr("Copy as path") } else { tr("Copy as paths") }, k("copypath"), G_ORG, Act::CopyPath));
        if single && !sealed && !far {
            v.extend(self.git_entries(&row.path, row.is_dir));
        }
        if !sealed && !far {
            v.extend(self.custom_entries(Some(row)));
        }
        if !is_root && !sealed {
            v.push(MEntry::act("app:deleteperm", I_DELETE, tr("Delete permanently"), k("deleteperm"), G_ORG, Act::Delete(true)));
        }
        if cfg!(windows) && !sealed && !far {
            v.push(MEntry::act("app:more", I_MORE, tr("Classic Windows menu"), k("classicmenu"), G_TAIL, Act::NativeMenu(true)));
        }
        v.push(MEntry::act("app:properties", I_PROPS, tr("Properties"), k("properties"), G_TAIL + 1, Act::Properties(row.path.clone())));
        v.sort_by_key(|e| e.group);
        v
    }

    pub(super) fn background_entries(&self, m: &MenuCtx, shell: Option<(&ShellMenu, &HashMap<u32, TextureHandle>)>) -> Vec<MEntry> {
        let mut v: Vec<MEntry> = Vec::new();
        let check = |on: bool| if on { I_CHECK } else { " " };
        let k = |id: &str| self.keys.text(id);
        let mut view = vec![
            MEntry::act("view:details", check(m.view == View::Details), tr("Details"), k("details"), 0, Act::SetView(View::Details)).managed("view"),
            MEntry::act("view:icons", check(m.view == View::Icons), tr("Large icons"), k("icons"), 0, Act::SetView(View::Icons)).managed("view"),
            MEntry::act("view:preview", check(self.settings.show_preview), tr("Preview pane"), k("preview"), 1, Act::TogglePreview).managed("preview"),
        ];
        // on Linux and macOS a leading dot is what makes a name hidden, so Ctrl+Shift+. belongs to hidden items there
        if cfg!(windows) {
            view.push(MEntry::act("view:hidden", check(self.settings.show_hidden), tr("Hidden items"), "", 1, Act::ToggleHidden).managed("hidden"));
            view.push(MEntry::act("view:dots", check(!self.settings.hide_dotfiles), tr("Dotfiles"), k("dotfiles"), 1, Act::ToggleDotfiles).managed("hide_dots"));
        } else {
            view.push(MEntry::act("view:hidden", check(self.settings.show_hidden), tr("Hidden items"), k("dotfiles"), 1, Act::ToggleHidden).managed("hidden"));
        }
        v.push(MEntry::sub("app:view", I_LIST, tr("View"), G_OPEN, view));
        // the key stays English: the person's menu rules are saved under it
        let mut sort: Vec<MEntry> = SortKey::ALL.into_iter().map(|k| MEntry::act(&format!("sort:{}", k.label()), check(m.sort == k), tr(k.label()), "", 0, Act::Sort(k, None))).collect();
        sort.push(MEntry::act("sort:asc", check(m.asc), tr("Ascending"), "", 1, Act::Sort(m.sort, Some(true))));
        sort.push(MEntry::act("sort:desc", check(!m.asc), tr("Descending"), "", 1, Act::Sort(m.sort, Some(false))));
        sort.push(MEntry::act("sort:dirs", check(m.dirs_first), tr("Folders first"), "", 2, Act::FoldersFirst(!m.dirs_first)));
        if m.own_sort {
            sort.push(MEntry::act("sort:reset", I_REFRESH, tr("Reset this folder to default"), "", 2, Act::ResetSort));
        }
        v.push(MEntry::sub("app:sort", I_SORT, tr("Sort by"), G_OPEN, sort));
        v.push(MEntry::act("app:refresh", I_REFRESH, tr("Refresh"), k("refresh"), G_OPEN, Act::Refresh));
        let mut paste = MEntry::act("app:paste", I_PASTE, tr("Paste"), k("paste"), G_EDIT, Act::Paste);
        let sealed = m.dir.as_deref().is_some_and(|d| crate::archive::of(d).is_some());
        paste.enabled = !sealed && shell::clipboard_has_files();
        v.push(paste);
        if !sealed {
            v.push(MEntry::act("app:new", I_NEWFOLDER, tr("New folder"), k("newfolder"), G_EDIT, Act::NewFolder));
            if shell.is_none() {
                v.push(MEntry::act("app:newtext", I_RENAME, tr("New text document"), "", G_EDIT, Act::NewTextFile));
            }
            if let Some(d) = m.dir.as_ref().filter(|d| !fsx::is_remote(d)) {
                v.push(MEntry::act("app:terminal", I_TERMINAL, tr("Open in Terminal"), "", G_EDIT, Act::TerminalAt(d.clone())));
            }
        }
        v.push(MEntry::act("app:selectall", I_COPY, tr("Select all"), k("selectall"), G_EDIT, Act::SelectAll));
        if let Some((sm, tex)) = shell {
            v.extend(self.shell_entries(&sm.entries, tex, true));
        }
        if let Some(d) = &m.dir {
            if !sealed {
                v.extend(self.duplicates_entry(vec![d.clone()]));
                v.push(self.pin_entry(d, m.pinned));
            }
            let far = fsx::is_remote(d);
            if !sealed && !far {
                v.extend(self.git_entries(d, true));
                v.extend(self.clone_entry(d));
                v.extend(self.custom_entries(None));
            }
            if cfg!(windows) && !sealed && !far {
                v.push(MEntry::act("app:more", I_MORE, tr("Classic Windows menu"), k("classicmenu"), G_TAIL, Act::NativeMenu(false)));
            }
            v.push(MEntry::act("app:properties", I_PROPS, tr("Properties"), "", G_TAIL + 1, Act::Properties(d.clone())));
        }
        v.sort_by_key(|e| e.group);
        v
    }

    // ------------------------------------------------------------------ rules

    fn entry_mode(&self, e: &MEntry) -> MenuMode {
        self.settings.menu_mode(e, &policy::current())
    }
}

impl Popup {
    /// The arrow keys, Tab, Home and End go through the rows drawn last. egui's own way with them would leave the menu for
    /// what's under it.
    fn hear_keys(&mut self, ctx: &egui::Context) {
        let stops = std::mem::take(&mut self.stops);
        let at = ctx.memory(|m| m.focused()).and_then(|f| stops.iter().position(|s| s.id == f));
        const KEYS: [Key; 7] = [Key::ArrowDown, Key::ArrowUp, Key::ArrowLeft, Key::ArrowRight, Key::Home, Key::End, Key::Tab];
        let (key, back, moves, over) = ctx.input(|i| (KEYS.into_iter().find(|k| i.key_pressed(*k)), i.modifiers.shift, i.pointer.delta() != egui::Vec2::ZERO, i.pointer.interact_pos()));
        let Some(key) = key else {
            // the pointer has it again: only what's under it is lit
            if moves && over.is_some_and(|p| self.rects.iter().any(|r| r.contains(p))) {
                self.by_key = false;
                if let Some(at) = at {
                    ctx.memory_mut(|m| m.surrender_focus(stops[at].id));
                }
            }
            return;
        };
        let key = match key {
            Key::Tab if back => Key::ArrowUp,
            Key::Tab => Key::ArrowDown,
            k => k,
        };
        self.by_key = true;
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        let to = match go_by_key(&stops, &self.open, at, key) {
            Some(Go::To(i)) => i,
            Some(Go::Out(i)) => {
                self.open.truncate(stops[i].depth);
                i
            }
            Some(Go::In(i)) => {
                self.open.truncate(stops[i].depth);
                self.open.push(stops[i].key.clone());
                self.enter = Some(stops[i].depth + 1);
                i
            }
            None => return,
        };
        ctx.memory_mut(|m| m.request_focus(stops[to].id));
    }

    /// A row that was just drawn, for `hear_keys`.
    fn stop(&mut self, resp: &Response, depth: usize, key: &str, quick: bool, sub: bool) {
        if !resp.sense.senses_click() {
            return;
        }
        self.stops.push(Stop { depth, id: resp.id, key: key.to_string(), quick, sub });
        if self.enter == Some(depth) {
            self.enter = None;
            resp.request_focus();
        }
        settings_page::keep_arrows(resp, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false });
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
    }
}

/// Where Daleris itself puts a menu item.
pub(super) fn builtin_mode<'a>(keys: impl Iterator<Item = &'a str>) -> MenuMode {
    for k in keys {
        if DEFAULT_HIDDEN.contains(&k) {
            return MenuMode::Hide;
        }
        if DEFAULT_MORE.contains(&k) {
            return MenuMode::More;
        }
    }
    MenuMode::Show
}

impl App {
    // ------------------------------------------------------------------ the real menu (our own popup)

    /// Open the right-click menu for an item (or the folder background).
    /// Its target (items, folder) is remembered so "Customize this menu…" can edit exactly this menu.
    fn open_popup(&mut self, w: PopupWanted) {
        let PopupWanted { ctx: m, background, target, pos, .. } = w;
        self.customizer.target = Some((target.0, target.1, background));
        self.popup = Some(Popup {
            serial: self.popup_serial,
            stops: Vec::new(),
            enter: m.by_key.then_some(0),
            by_key: m.by_key,
            ctx: m,
            background,
            pos,
            open: Vec::new(),
            rects: Vec::new(),
            sizes: HashMap::new(),
            close: false,
            opened: self.ctx.input(|i| i.time),
            settles: 0.0,
            hover: (usize::MAX, String::new(), 0.0),
        });
    }

    /// Draw the open right-click menu and its submenus. Submenus open to the right of
    /// their item, or to the left when there is no room, and move up near the screen bottom.
    pub(super) fn popup_ui(&mut self, ctx: &egui::Context) {
        let (pressed, ptr, now, esc) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos(), i.time, i.key_pressed(Key::Escape)));
        if let Some(waits) = self.popup_wanted.as_ref().map(|w| now - w.at) {
            if esc || (pressed && waits > 0.08) {
                self.popup_wanted = None;
                self.popup_serial += 1;
            } else if waits > POPUP_WAITS {
                log::info!("the menu opens before Windows has its part, which there's none remembered of");
                self.open_wanted_popup();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(POPUP_WAITS - waits + 0.01));
            }
        }
        let Some(mut pp) = self.popup.take() else { return };
        if esc {
            return;
        }
        if pressed && now - pp.opened > 0.08 {
            if let Some(p) = ptr {
                if !pp.rects.iter().any(|r| r.expand(2.0).contains(p)) {
                    self.popup_shut = now;
                    return; // clicked somewhere else: close
                }
            }
        }
        pp.hear_keys(ctx);
        pp.ctx.opener = self.opener_icon(&pp.ctx);
        let sm = self.shell_menu.take();
        let tex = std::mem::take(&mut self.shell_tex);
        let entries = if pp.background { self.background_entries(&pp.ctx, sm.as_ref().map(|s| (s, &tex))) } else { self.item_entries(&pp.ctx, sm.as_ref().map(|s| (s, &tex))) };
        self.shell_menu = sm;
        self.shell_tex = tex;
        let pol = policy::current();
        let mut list = self.settings.arrange_menu(entries, &pol);
        self.dress_menu(&mut list, &pol);
        let main = self.settings.finished_menu(list, &pol);
        pp.rects.clear();
        let anchor = Rect::from_min_size(pp.pos, egui::Vec2::ZERO);
        self.popup_level(ctx, &mut pp, &main, 0, anchor);
        if pp.close {
            // a submenu is drawn, and noted, before the menu it belongs to
            self.classic_at = pp.rects.last().map(|r| r.min);
        } else {
            self.popup = Some(pp);
        }
    }

    fn popup_level(&mut self, ctx: &egui::Context, pp: &mut Popup, entries: &[MEntry], depth: usize, anchor: Rect) {
        let key = format!("{depth}:{}", if depth == 0 { "" } else { pp.open.get(depth - 1).map(|s| s.as_str()).unwrap_or("") });
        let screen = ctx.content_rect().shrink(4.0);
        // as wide as its widest row, with its shortcut or the arrow of a submenu in the language shown
        let row = |e: &MEntry| match e.kind {
            MKind::Quick(ref q) => {
                let cells = quick_cells(q, &self.keys);
                cells.len() as f32 * (cells.iter().map(|c| text_width(ctx, c.2, QUICK_TEXT)).fold(34.0, f32::max) + 14.0)
            }
            MKind::Sub(_) => 44.0 + text_width(ctx, &e.label, 13.5) + 28.0,
            MKind::Divider => 0.0,
            _ => 44.0 + text_width(ctx, &e.label, 13.5) + shortcut_room(ctx, &e.shortcut).max(10.0) + 4.0,
        };
        let width = entries.iter().map(row).fold(150.0, f32::max).min(520.0);
        // a submenu is beside the row it belongs to, never over it: on the right if it fits there, or else on the side with
        // more room, and no wider than that. An app's names can be long, with a file's in them
        // in Daleris's own look the first entry is level with the row
        let (beside, above) = by_look((9.0, 7.0), (7.0, 5.0));
        let frame = glass::frame(&ctx.global_style()).total_margin().sum().x;
        let (right, left) = (screen.right() - anchor.right() - beside, anchor.left() - beside - screen.left());
        let on_right = right >= width + frame || right >= left;
        let width = if depth == 0 { width.min(screen.width() - frame) } else { width.min(if on_right { right } else { left } - frame) }.max(120.0);
        let size = vec2(width + frame, pp.sizes.get(&key).map_or(200.0, |s| s.y));
        let pos = if depth == 0 {
            let mut p = anchor.min;
            if p.x + size.x > screen.right() {
                p.x = (p.x - size.x).max(screen.left());
            }
            if p.y + size.y > screen.bottom() {
                p.y = (screen.bottom() - size.y).max(screen.top());
            }
            p
        } else {
            let x = if on_right { anchor.right() + beside } else { anchor.left() - beside - size.x };
            let mut y = anchor.top() - above;
            if y + size.y > screen.bottom() {
                y = (screen.bottom() - size.y).max(screen.top());
            }
            pos2(x, y)
        };
        let id = egui::Id::unique(("ctxpop", pp.serial, key.clone()));
        let under = glass::under_area(ctx, id);
        let shown = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).constrain(false).show(ctx, |ui| {
            glass::frame(ui.style()).show(ui, |ui| {
                ui.set_width(width);
                // one that's higher than the window scrolls
                let most = screen.height() - frame;
                egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).show(ui, |ui| {
                    ui.set_width(width);
                    for e in entries {
                        self.popup_entry(ctx, ui, pp, e, depth);
                    }
                });
            });
        });
        let r = shown.response.rect;
        if let Some(u) = under {
            u.lay(r, CornerRadius::same(R_MENU()));
        }
        crate::motion::grow(ctx, shown.response.layer_id, r);
        pp.sizes.insert(key, r.size());
        pp.rects.push(r);
    }

    /// Hovering a row for a moment opens its submenu (or closes another one), like Windows.
    fn dwell(&self, ctx: &egui::Context, pp: &mut Popup, depth: usize, key: &str) -> bool {
        let now = ctx.input(|i| i.time);
        if pp.hover.0 != depth || pp.hover.1 != key {
            pp.hover = (depth, key.to_string(), now);
        }
        let ready = now - pp.hover.2 > 0.2;
        if !ready {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        ready
    }

    fn popup_entry(&mut self, ctx: &egui::Context, ui: &mut Ui, pp: &mut Popup, e: &MEntry, depth: usize) {
        match &e.kind {
            MKind::Quick(q) => {
                let cells = quick_cells(q, &self.keys);
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), QUICK_H), Sense::hover());
                let w = row.width() / cells.len() as f32;
                for (n, (id, glyph, name, tip, act)) in cells.into_iter().enumerate() {
                    let r = Rect::from_min_size(row.min + vec2(w * n as f32, 0.0), vec2(w, row.height()));
                    let resp = ui.interact(r, ui.scope_id().with(("quick", id)), if act.is_some() { Sense::click() } else { Sense::hover() });
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, act.is_some(), name));
                    pp.stop(&resp, depth, id, true, false);
                    if act.is_some() && (resp.hovered() || resp.has_focus()) {
                        ui.painter().rect_filled(r.shrink2(vec2(1.0, 0.0)), CornerRadius::same(R_BUTTON()), glass::hover());
                    }
                    if n > 0 && !own() {
                        ui.painter().vline(r.left().round(), r.shrink2(vec2(0.0, 8.0)).y_range(), Stroke::new(1.0_f32, LINE()));
                    }
                    let text = if act.is_some() { TEXT() } else { OFF() };
                    live::on(&resp, || command(ui.painter(), r.center() - vec2(0.0, 9.0), glyph, 15.0, text, act.is_some()));
                    ui.painter().text(r.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, name, FontId::proportional(QUICK_TEXT), text);
                    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
                    if resp.clicked() && ctx.input(|i| i.time) >= pp.settles {
                        self.acts.extend(act);
                        pp.close = true;
                    }
                }
            }
            MKind::Divider => {
                ui.separator();
            }
            MKind::Sub(_) => {
                let is_open = pp.open.get(depth) == Some(&e.key);
                let resp = pop_row(ui, e, true, is_open);
                pp.stop(&resp, depth, &e.key, false, true);
                if !is_open && (resp.clicked() || (resp.hovered() && !pp.by_key && self.dwell(ctx, pp, depth, &e.key))) {
                    pp.open.truncate(depth);
                    pp.open.push(e.key.clone());
                }
                if resp.clicked() && pp.by_key {
                    pp.enter = Some(depth + 1);
                }
                if pp.open.get(depth) == Some(&e.key) {
                    let kids = self.settings.menu_kids(e, &policy::current());
                    self.popup_level(ctx, pp, &kids, depth + 1, resp.rect);
                }
            }
            MKind::Act(_) | MKind::Shell(_) => {
                let resp = pop_row(ui, e, false, false);
                pp.stop(&resp, depth, &e.key, false, false);
                if resp.hovered() && !pp.by_key && pp.open.len() > depth && self.dwell(ctx, pp, depth, &e.key) {
                    pp.open.truncate(depth);
                }
                if resp.clicked() && e.enabled && ctx.input(|i| i.time) >= pp.settles {
                    self.acts.push(match &e.kind {
                        MKind::Act(a) => a.clone(),
                        MKind::Shell(id) => Act::ShellInvoke(*id),
                        _ => unreachable!(),
                    });
                    pp.close = true;
                }
            }
        }
    }

    // ------------------------------------------------------------------ WYSIWYG editor

    /// What stands for each kind of thing: something that's there, or else a made-up one of that kind, which has the
    /// same menu but for what Windows adds.
    fn sample_path(&self, i: usize) -> PathBuf {
        let docs = self.places.iter().find(|p| p.name == "Documents").or(self.places.first()).map_or_else(|| PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }), |p| p.path.clone()); // i18n-ignore: place names stay English inside the program
        let win = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()));
        let first = |c: Vec<PathBuf>, name: &str| c.into_iter().filter(|_| cfg!(windows)).find(|p| p.exists()).unwrap_or_else(|| docs.join(name));
        match i {
            0 | 4 => docs,
            1 => first(vec![win.join("win.ini"), win.join("system.ini")], "a.txt"),
            2 => first(vec![win.join(r"Web\Wallpaper\Windows\img0.jpg"), win.join(r"Web\Screen\img100.jpg"), win.join(r"Web\Wallpaper\Windows\img19.jpg")], "a.jpg"),
            _ => first(vec![win.join(r"System32\notepad.exe"), win.join("notepad.exe")], if cfg!(windows) { "a.exe" } else { "a.sh" }),
        }
    }

    /// (items, folder, background) the editor previews for sample `i`.
    fn sample_target(&self, i: usize) -> Option<(Vec<PathBuf>, PathBuf, bool)> {
        if i == 5 {
            return self.customizer.target.clone();
        }
        let p = self.sample_path(i);
        Some(if i == 4 { (Vec::new(), p, true) } else { (vec![p.clone()], p.parent().map(|x| x.to_path_buf()).unwrap_or_default(), false) })
    }

    fn sample_ctx(&self, items: &[PathBuf], dir: &Path, background: bool) -> MenuCtx {
        let row = items.first().filter(|_| !background).and_then(|p| { let q = p.clone(); bg::within(p, Duration::from_millis(300), move || fsx::stat(&q)).flatten().map(|e| (p, e)) }).map(|(p, e)| Row {
            key: e.name.to_string(),
            ext: ext_of(&e.name, e.is_dir),
            is_dir: e.is_dir,
            size: e.size,
            mtime: e.mtime,
            ctime: e.ctime,
            attrs: e.attrs,
            name: e.name.to_string(),
            path: p.clone(),
            folder: None,
        });
        MenuCtx {
            opener: None,
            paths: if background { Vec::new() } else { items.to_vec() },
            folders: row.as_ref().is_some_and(|r| r.is_dir),
            dir: Some(dir.to_path_buf()),
            cloud: Cloud::None,
            in_cloud: false,
            pinned: false,
            searching: false,
            net_letter: None,
            view: self.settings.view,
            sort: SortKey::Name,
            asc: true,
            dirs_first: true,
            own_sort: false,
            by_key: false,
            row,
        }
    }

    fn menu_zones(&mut self, ui: &mut Ui) {
        self.sample_tiles(ui);
        ui.add_space(14.0);
        let sample = self.customizer.sample;
        let Some((items, dir, background)) = self.sample_target(sample) else { return };
        if self.customizer.built_for != Some(sample) {
            self.customizer.built_for = Some(sample);
            self.customizer.shell = None;
            self.customizer.tex.clear();
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            ShellMenu::build(items.clone(), dir.clone(), false, move |sm| {
                let _ = tx.send(Msg::Then(Box::new(move |app| {
                    if app.customizer.built_for == Some(sample) {
                        app.customizer.tex = sm.as_ref().map(|s| app.shell_textures(s)).unwrap_or_default();
                        app.customizer.shell = sm;
                    }
                })));
                ctx.request_repaint();
            });
        }
        let mut m = self.sample_ctx(&items, &dir, background);
        m.opener = self.opener_icon(&m);
        let sm = self.customizer.shell.take();
        let tex = std::mem::take(&mut self.customizer.tex);
        let entries = if background { self.background_entries(&m, sm.as_ref().map(|s| (s, &tex))) } else { self.item_entries(&m, sm.as_ref().map(|s| (s, &tex))) };
        self.customizer.shell = sm;
        self.customizer.tex = tex;
        let pol = policy::current();
        let mut list = self.settings.arrange_menu(entries, &pol);
        self.dress_menu(&mut list, &pol);

        // a menu the policy fixes has the lock beside the page's title
        let free = !pol.menu_locked();
        let mut drag = std::mem::take(&mut self.arrange);
        let mut todo: Vec<Do> = Vec::new();
        ui.add_enabled_ui(free, |ui| {
            editors::two_columns(ui, |ui, first| {
                if first {
                    editors::column_title(ui, tr("Shown"));
                    self.editor_zone(ui, &mut drag, &list, MenuMode::Show, &mut todo);
                    return;
                }
                editors::column_title(ui, tr("Add"));
                new_tiles(ui, &mut drag, &mut todo);
                ui.add_space(14.0);
                editors::column_title(ui, tr("In \"Show more options\""));
                self.editor_zone(ui, &mut drag, &list, MenuMode::More, &mut todo);
                ui.add_space(14.0);
                editors::column_title(ui, tr("Not shown"));
                self.editor_zone(ui, &mut drag, &list, MenuMode::Hide, &mut todo);
                ui.add_space(12.0);
                if settings_page::button(ui, None, tr("Reset this menu"), true).clicked() {
                    self.settings.reset_menu(&list);
                    self.save_settings();
                }
            });
        });
        let held = drag.held().and_then(|h| match h.key.as_str() {
            NEW_LINE => Some(divider(NEW_LINE)),
            NEW_GROUP => Some(MEntry::sub(NEW_GROUP, I_ADD, tr("New group"), 0, Vec::new())),
            key => find_entry(&list, key),
        });
        let dropped = drag.finish(ui, |ui, r| {
            if let Some(e) = &held {
                entry_look(ui, r, e, None, 0.0, 1.0);
            }
        });
        self.arrange = drag;
        if let Some(d) = dropped {
            let to = match d.zone.strip_prefix(IN_GROUP) {
                Some(group) => Spot::Group(group.into()),
                None => Spot::Zone([MenuMode::Show, MenuMode::More].into_iter().find(|m| d.zone == zone_name(*m)).unwrap_or(MenuMode::Hide)),
            };
            let before = self.settings.in_spot(&list, &to, &pol).into_iter().filter(|e| e.key != d.key).nth(d.index).map(|e| e.key);
            todo.push(Do::Put(d.key, to, before));
        }
        for d in todo {
            self.menu_do(&list, d, &pol);
        }
    }

    fn menu_do(&mut self, list: &[Placed], what: Do, pol: &policy::Policy) {
        let s = &mut self.settings;
        let (key, to, before) = match what {
            Do::Mode(key, mode) => {
                if let Some(e) = find_entry(list, &key) {
                    s.set_menu_mode(&e, mode, pol);
                }
                return self.save_settings();
            }
            Do::RemoveLine(key) => {
                s.remove_menu_line(list, &key, pol);
                return self.save_settings();
            }
            Do::TakeApart(key) => {
                s.take_group_apart(list, &key, pol);
                return self.save_settings();
            }
            Do::Rename(key, name) => {
                s.rename_menu_group(list, &key, &name, pol);
                self.customizer.focus = Some(key);
                return self.save_settings();
            }
            Do::Put(key, to, before) => (key, to, before),
            Do::Step(key, by) => {
                let mode = |k: &str| list.iter().find(|(e, _)| e.key == k || matches!(&e.kind, MKind::Sub(kids) if is_group(&e.key) && kids.iter().any(|c| c.key == k))).map(|(_, m)| *m);
                let Some((gaps, Some(at))) = mode(&key).map(|m| s.menu_gaps(list, &key, m, pol)) else { return };
                let Some((to, before)) = at.checked_add_signed(by as isize).and_then(|n| gaps.into_iter().nth(n)) else { return };
                (key, to, before)
            }
            Do::Add(key) => {
                // a divider in the last place where it's seen, a group at the end of the items, above "Show more options"
                let gaps = s.menu_gaps(list, key, MenuMode::Show, pol).0;
                let mut gaps: Vec<_> = gaps.into_iter().filter(|(to, _)| *to == Spot::Zone(MenuMode::Show)).collect();
                if let Some(at) = gaps.iter().position(|(_, b)| key == NEW_GROUP && b.as_deref() == Some(MORE)) {
                    gaps.truncate(at + 1);
                    if at > 0 && gaps[at - 1].1.as_deref().is_some_and(is_line) {
                        gaps.pop();
                    }
                }
                let Some((to, before)) = gaps.pop() else { return };
                (key.to_string(), to, before)
            }
        };
        let Some(put) = s.put_in_menu(list, &key, &to, before.as_deref(), pol) else { return self.save_settings() };
        if key == NEW_GROUP {
            // named right where it is
            self.arrange.renaming = Some((put, tr("New group").to_string()));
        } else if to != Spot::Zone(MenuMode::Hide) {
            self.customizer.focus = Some(put);
        }
        self.save_settings();
    }

    /// What the menu below is for, as pictures to choose from; what was right-clicked last, when something was.
    fn sample_tiles(&mut self, ui: &mut Ui) {
        let shown: Vec<usize> = (0..SAMPLES.len()).filter(|i| *i != 5 || self.customizer.target.is_some()).collect();
        let gap = 8.0;
        let w = ((ui.available_width() - gap * (shown.len() - 1) as f32) / shown.len() as f32).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in shown {
                let tip = match (&self.customizer.target, i) {
                    (Some((_, dir, true)), 5) => trf!("Showing the menu for the background of {folder}", folder = dir.display()),
                    (Some((items, _, false)), 5) => {
                        let list = items.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
                        trf!("Showing the menu for {items}", items = list)
                    }
                    _ => String::new(),
                };
                let name = tr(SAMPLES[i]);
                let (r, resp) = settings_page::choice_tile(ui, vec2(w, 72.0), name, self.customizer.sample == i);
                let pic = Rect::from_center_size(pos2(r.center().x, r.top() + by_look(27.0, 21.0)), vec2(28.0, 28.0));
                match i {
                    4 => {
                        // the empty part of a window
                        ui.painter().rect_stroke(pic, CornerRadius::same(R_ROW()), Stroke::new(1.5_f32, DIM()), StrokeKind::Inside);
                        ui.painter().hline(pic.x_range(), pic.top() + 7.0, Stroke::new(1.5_f32, DIM()));
                    }
                    5 => {
                        ui.painter().text(pic.center(), Align2::CENTER_CENTER, ic(I_MORE), icon_font(20.0), DIM());
                    }
                    _ => {
                        // the text file that's there on Windows is an .ini, which has an icon of its own
                        let p = if i == 1 { PathBuf::from("x.txt") } else { self.sample_path(i) };
                        self.draw_icon(ui, pic, &p, &ext_of(&p.to_string_lossy(), i == 0), i == 0, if i == 0 { fsx::A_READONLY } else { 0 });
                    }
                }
                let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
                if resp.clicked() {
                    self.customizer.sample = i;
                }
            }
        });
    }

    /// The page: the menu and its zones, your own commands, and the Windows items seen so far, each a card.
    pub(super) fn menu_editor(&mut self, ui: &mut Ui) {
        self.menu_zones(ui);
        ui.add_space(14.0);
        self.colours_card(ui);
        ui.add_space(22.0);
        let pol = policy::current();
        let menu_enabled = !pol.menu_locked();
        let what = tr("Run any program on the right-clicked items. Use {path}, {paths}, {name} and {dir} in the command.");
        let fixed = pol.no_custom_commands || pol.has_fixed(policy::COMMANDS);
        settings_page::section_title(ui, tr("Your own commands"), what, fixed);
        if !fixed {
            settings_page::group(ui, |ui| ui.add_enabled_ui(menu_enabled, |ui| self.custom_commands_editor(ui, false)));
        } else if !pol.no_custom_commands {
            settings_page::group(ui, |ui| {
                for cmd in self.settings.commands().into_iter().filter(|c| !c.on_bar()) {
                    settings_page::row(ui, 0.0, &cmd.label, Some(egui::RichText::new(&cmd.command).monospace().size(12.0).color(DIM())), "", |ui| settings_page::managed_lock(ui));
                }
            });
        }
        if self.has_other_shell_items() {
            ui.add_space(14.0);
            settings_page::group(ui, |ui| {
                ui.add_enabled_ui(menu_enabled, |ui| self.other_shell_items(ui));
            });
        }
    }

    /// One zone of the editor: the menu, the "Show more options" submenu, or what's not shown.
    fn editor_zone(&mut self, ui: &mut Ui, drag: &mut arrange::Dragging, list: &[Placed], zone: MenuMode, todo: &mut Vec<Do>) {
        let name = zone_name(zone);
        editors::zone_frame(ui, drag, name, zone == MenuMode::Show, |ui, drag| {
            let mut rows: Vec<Line> = list.iter().filter(|(_, m)| *m == zone).map(|(e, _)| Line { e: e.clone(), parent: None, loose: false }).collect();
            // hidden things from inside submenus are here too, so they can be brought back
            if zone == MenuMode::Hide {
                rows.extend(self.hidden_children(list));
            }
            let len = drag.length(name, arrange::Run::Down, &self.slots(drag, &rows, zone));
            if len == 0.0 && zone != MenuMode::Show {
                drag.steady(name, 64.0);
                editors::empty_tray(ui, if zone == MenuMode::Hide { tr("Drag here to hide") } else { tr("Drag items here") });
                drag.lay_out(ui, name, ui.cursor().min, arrange::Run::Down, &[], true);
                return;
            }
            let tall = drag.steady(name, len.max(64.0));
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
            // over a group it goes in there
            let takes = zone == MenuMode::Hide || !rows.iter().any(|l| is_group(&l.e.key) && drag.held().is_some_and(|h| fits_in_group(&h.key)) && drag.inside(ui, &in_group(&l.e.key)));
            self.editor_rows(ui, drag, name, &rows, area, zone, takes, todo);
        });
    }

    /// The rows as the drag and drop knows them, each as high as it is with what's below it: a group with its items, a
    /// submenu with what's unfolded.
    fn slots<'a>(&self, drag: &arrange::Dragging, rows: &'a [Line], zone: MenuMode) -> Vec<arrange::Slot<'a>> {
        let high = |e: &MEntry| match e.kind {
            MKind::Divider => LINE_ROW,
            // the row at the top is as high as in the menu, with the names of its commands
            MKind::Quick(_) if zone == MenuMode::Show => QUICK_H,
            MKind::Sub(_) if is_group(&e.key) => {
                if zone == MenuMode::Hide {
                    return EDIT_ROW;
                }
                let kids = self.group_rows(e);
                EDIT_ROW + drag.length(&in_group(&e.key), arrange::Run::Down, &self.slots(drag, &kids, zone)).max(EDIT_ROW)
            }
            _ => {
                let mut n = 1;
                self.unfolded(e, 1, &mut |_, _| n += 1);
                EDIT_ROW * n as f32
            }
        };
        rows.iter().map(|l| arrange::Slot { key: &l.e.key, lead: 0.0, size: high(&l.e), takes_in: is_group(&l.e.key) && zone != MenuMode::Hide }).collect()
    }

    fn group_rows(&self, e: &MEntry) -> Vec<Line> {
        self.settings.menu_kids(e, &policy::current()).into_iter().map(|e| Line { e, parent: None, loose: false }).collect()
    }

    /// Draws the rows of a zone or a group from the top of `area` down.
    #[allow(clippy::too_many_arguments)]
    fn editor_rows(&mut self, ui: &mut Ui, drag: &mut arrange::Dragging, name: &str, rows: &[Line], area: Rect, zone: MenuMode, takes: bool, todo: &mut Vec<Do>) {
        let slots = self.slots(drag, rows, zone);
        let tops = drag.lay_out(ui, name, area.min, arrange::Run::Down, &slots, takes);
        for ((line, slot), top) in rows.iter().zip(&slots).zip(tops) {
            // what's held is at the pointer
            if drag.holds(&line.e.key) {
                continue;
            }
            let block = Rect::from_min_size(area.min + vec2(0.0, top), vec2(area.width(), slot.size));
            if matches!(line.e.kind, MKind::Divider) {
                self.divider_row(ui, drag, &line.e.key, block, todo);
                continue;
            }
            let high = if matches!(line.e.kind, MKind::Quick(_)) { slot.size } else { EDIT_ROW };
            let head = block.with_max_y(block.top() + high);
            if !slot.takes_in {
                self.editor_row(ui, drag, line, head, zone, todo);
                let mut below = Vec::new();
                self.unfolded(&line.e, 1, &mut |e, level| below.push((Line { e, parent: None, loose: true }, 22.0 * level as f32)));
                for (i, (kid, indent)) in below.iter().enumerate() {
                    // one from a submenu leaves its place there open
                    if !drag.holds(&kid.e.key) {
                        let r = head.translate(vec2(0.0, EDIT_ROW * (i + 1) as f32));
                        self.editor_row(ui, drag, kid, r.with_min_x(r.left() + indent), zone, todo);
                    }
                }
                continue;
            }
            // a group: its items below it, moved in, and always open, so that something can be put there
            let group = in_group(&line.e.key);
            if drag.over(&group) {
                ui.painter().rect_stroke(block, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
            }
            if !editors::name_field(ui, drag, &line.e.key, head, |key, name| todo.push(Do::Rename(key, name))) {
                self.editor_row(ui, drag, line, head, zone, todo);
            }
            let kids = self.group_rows(&line.e);
            let body = Rect::from_min_max(pos2(block.left() + 22.0, head.bottom()), block.max);
            if drag.length(&group, arrange::Run::Down, &self.slots(drag, &kids, zone)) == 0.0 {
                ui.painter().text(pos2(body.left() + 36.0, body.center().y), Align2::LEFT_CENTER, tr("Drag items here"), FontId::proportional(13.0), FAINT());
            }
            let takes = drag.held().is_some_and(|h| fits_in_group(&h.key));
            self.editor_rows(ui, drag, &group, &kids, body, zone, takes, todo);
            // its upper edge is still the place before it
            drag.drawn(&group, block.with_min_y(block.top() + 8.0));
        }
    }

    /// A divider: a line that's picked up like an item.
    fn divider_row(&mut self, ui: &mut Ui, drag: &mut arrange::Dragging, key: &str, rect: Rect, todo: &mut Vec<Do>) {
        let row = ui.interact(rect, ui.scope_id().with(("entry", key)), Sense::click_and_drag());
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), tr("Divider")));
        self.focus_row(&row, key);
        arrange::grabbable(ui, &row, rect, R_BUTTON());
        let lit = row.contains_pointer();
        ui.painter().hline(rect.left()..=rect.right() - if lit { 30.0 } else { 0.0 }, rect.center().y, Stroke::new(1.0_f32, if lit || row.has_focus() { DIM() } else { LINE() }));
        drag.pick_up(&row, key, rect, false);
        let (by, gone) = arrange::Dragging::keys(&row, false);
        if arrange::end_button(ui, rect, 0, I_CLOSE, tr("Remove"), lit) || gone {
            todo.push(Do::RemoveLine(key.to_string()));
        } else if by != 0 {
            todo.push(Do::Step(key.to_string(), by));
        }
    }

    /// Gives a row the focus when it was just moved or made, so the keyboard goes on from there.
    fn focus_row(&mut self, row: &Response, key: &str) {
        if self.customizer.focus.take_if(|k| k == key).is_some() {
            row.request_focus();
            row.scroll_to_me(None);
        }
    }

    /// What's inside `e` and its submenus, when they're unfolded in the editor.
    fn unfolded(&self, e: &MEntry, level: u32, add: &mut impl FnMut(MEntry, u32)) {
        let MKind::Sub(kids) = &e.kind else { return };
        if !self.customizer.expanded.contains(&e.key) {
            return;
        }
        for k in kids.iter().filter(|k| self.entry_mode(k) != MenuMode::Hide) {
            add(k.clone(), level);
            self.unfolded(k, level + 1, add);
        }
    }

    /// One row: drawn like the menu item, picked up anywhere on it, with the button that hides or shows it at its end.
    fn editor_row(&mut self, ui: &mut Ui, drag: &mut arrange::Dragging, line: &Line, rect: Rect, zone: MenuMode, todo: &mut Vec<Do>) {
        let e = &line.e;
        let row = ui.interact(rect, ui.scope_id().with(("entry", &e.key)), Sense::click_and_drag());
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, ui.is_enabled(), &e.label));
        self.focus_row(&row, &e.key);
        let group = is_group(&e.key) && zone != MenuMode::Hide;
        // "Show more options" has a list of its own beside this one, and a group is always open
        let folds = matches!(e.kind, MKind::Sub(_)) && !is_group(&e.key) && e.key != MORE;
        if folds && row.clicked() && !self.customizer.expanded.remove(&e.key) {
            self.customizer.expanded.insert(e.key.clone());
        }
        arrange::grabbable(ui, &row, rect, R_BUTTON());
        let label = line.parent.as_ref().map(|p| trf!("{item}   (in {submenu})", item = e.label, submenu = p));
        let open = group || self.customizer.expanded.contains(&e.key);
        let empty = group && self.group_rows(e).is_empty();
        // the ticks in "View" and "Sort by", and the row of commands at the top, stay as they are
        let dresses = group || (zone != MenuMode::Hide && e.key != MORE && !["sort:", "view:"].iter().any(|k| e.key.starts_with(k)) && !matches!(e.kind, MKind::Quick(_)));
        entry_look(ui, rect, e, label.as_deref(), if group { 108.0 } else if dresses { 56.0 } else { 30.0 }, if zone == MenuMode::Hide { 0.75 } else if empty { 0.5 } else { 1.0 });
        if matches!(e.kind, MKind::Sub(_)) {
            live::on(&row, || letter(ui.painter(), rect.right_center() - vec2(42.0, 0.0), if open { I_CHEV_D } else { I_CHEV_R }, 10.0, DIM()));
        }
        drag.pick_up(&row, &e.key, rect, line.loose);
        let (by, gone) = arrange::Dragging::keys(&row, false);
        if by != 0 && !line.loose {
            todo.push(Do::Step(e.key.clone(), by));
        }
        if e.key == MORE {
            return;
        }
        let lit = row.contains_pointer();
        let (glyph, tip, to) = if zone == MenuMode::Hide { (I_ADD, tr("Show"), MenuMode::Show) } else { (I_HIDE, tr("Hide"), MenuMode::Hide) };
        let hit = arrange::end_button(ui, rect, 0, glyph, tip, zone == MenuMode::Hide || lit);
        if hit || (gone && zone != MenuMode::Hide) {
            todo.push(Do::Mode(e.key.clone(), to));
        }
        if dresses {
            // left of the arrow, where there's one, and of the button for a group's name
            let nth = if group { 3 } else { 1 + usize::from(matches!(e.kind, MKind::Sub(_))) };
            if arrange::end_button(ui, rect, nth, I_PALETTE, tr("Change icon"), lit || self.own_icons.picks_for(&e.key)) {
                self.own_icons.toggle(ui.ctx(), &e.key);
            }
            self.icon_picker(ui, e, arrange::end_rect(rect, nth), &policy::current());
        }
        if group {
            // left of the arrow
            let f2 = row.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F2));
            if arrange::end_button(ui, rect, 2, I_RENAME, tr("Rename"), lit) || row.double_clicked() || f2 {
                drag.renaming = Some((e.key.clone(), e.label.clone()));
            }
            if arrange::end_button(ui, rect, 4, I_CLOSE, tr("Take apart: what's in it goes back into the menu"), lit) {
                todo.push(Do::TakeApart(e.key.clone()));
            }
            if empty {
                row.on_hover_text(tr("It's in the menu once something in it belongs there"));
            }
        }
    }

    /// Hidden items that live inside submenus, with the submenu's name.
    fn hidden_children(&self, list: &[Placed]) -> Vec<Line> {
        fn walk(app: &App, e: &MEntry, out: &mut Vec<Line>) {
            if let MKind::Sub(kids) = &e.kind {
                for k in kids {
                    if app.entry_mode(k) == MenuMode::Hide {
                        out.push(Line { e: k.clone(), parent: Some(e.label.clone()), loose: !is_group(&e.key) });
                    } else {
                        walk(app, k, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (e, _) in list {
            walk(self, e, &mut out);
        }
        out
    }

    /// One's own commands in the right-click menu, or those on the ribbon bar (`bar`), and a form for another.
    pub(super) fn custom_commands_editor(&mut self, ui: &mut Ui, bar: bool) {
        let what = if bar { tr(BAR_COMMANDS) } else { tr("Run any program on the right-clicked items. Use {path}, {paths}, {name} and {dir} in the command.") };
        let mut remove = None;
        let pol = policy::current();
        for (i, cmd) in self.settings.custom.clone().iter().enumerate().filter(|(_, c)| c.on_bar() == bar) {
            // the command under its name, and what it shows for, as data
            let under = if bar { cmd.command.clone() } else { format!("{}   {}", cmd.command, trf!("for {what}", what = applies_text(&cmd.applies))) };
            let e = self.command_entry(i, cmd, &pol);
            let mut at = Rect::NOTHING;
            let (_, b) = settings_page::row(ui, 0.0, &cmd.label, Some(egui::RichText::new(under).monospace().size(12.0).color(DIM())), "", |ui| {
                let b = icon_button(ui, I_DELETE, tr("Remove"), true);
                at = self.icon_choice(ui, &e, &pol);
                b
            });
            self.icon_picker(ui, &e, at, &pol);
            if b.clicked() {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            let key = self.settings.custom.remove(i).key();
            if !self.settings.custom.iter().any(|c| c.key() == key) {
                self.settings.menu_icons.remove(&key);
            }
            self.settings.fix_ribbon();
            self.save_settings();
        }
        let new = self.new_command_entry(&self.customizer.new_label.clone(), &pol);
        let c = &mut self.customizer;
        if c.new_applies.is_empty() {
            c.new_applies = "all".into();
        }
        // a field as wide as about half the row, at its right edge like every other control; examples are in the
        // tooltips, not in the fields
        let field = |ui: &mut Ui, text: &mut String, name: &str| {
            let w = (ui.available_width() * 0.55).clamp(120.0, 320.0);
            let f = ui.add(egui::TextEdit::singleline(text).desired_width(w).min_size(vec2(0.0, 30.0)).align(egui::Align2::LEFT_CENTER));
            f.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
            f
        };
        let example = |e: &str| trf!("For example: {example}", example = e);
        settings_page::row(ui, 0.0, tr("Name"), None, &example(tr("Open in VS Code")), |ui| field(ui, &mut c.new_label, tr("Name")));
        settings_page::row(ui, 0.0, tr("Command"), None, &format!("{what}\n{}", example(if bar { "code {dir}" } else { "code {paths}" })), |ui| field(ui, &mut c.new_command, tr("Command")));
        let mut at = Rect::NOTHING;
        settings_page::row(ui, 0.0, tr("Icon"), None, "", |ui| {
            at = self.icon_choice(ui, &new, &pol);
            ui.interact(at, ui.scope_id().with("new-icon"), Sense::hover())
        });
        self.icon_picker(ui, &new, at, &pol);
        let c = &mut self.customizer;
        let kinds = [("all", tr("Everything")), ("files", tr("Files")), ("folders", tr("Folders")), ("background", tr("Folder background")), ("ext", tr("File types"))];
        let items: Vec<(String, bool)> = kinds.iter().map(|(_, l)| (l.to_string(), true)).collect();
        let at = kinds.iter().position(|(v, _)| *v == c.new_applies).unwrap_or(0);
        if let Some(i) = (!bar).then(|| settings_page::dropdown_row(ui, 0.0, "", tr("Show for"), "", kinds[at].1, &items, Some(at))).flatten() {
            c.new_applies = kinds[i].0.to_string();
        }
        if c.new_applies == "ext" && !bar {
            settings_page::row(ui, settings_page::SUB, tr("File types"), None, &example("jpg, png, gif"), |ui| field(ui, &mut c.new_exts, tr("File types")));
        }
        let ready = !c.new_label.trim().is_empty() && !c.new_command.trim().is_empty();
        let add = ui.allocate_ui_with_layout(vec2(ui.available_width(), 42.0), egui::Layout::right_to_left(egui::Align::Center), |ui| settings_page::button(ui, Some(I_ADD), tr("Add command"), ready).clicked()).inner;
        if add {
            let c = &mut self.customizer;
            let applies = if bar {
                "ribbon".into()
            } else if c.new_applies == "ext" {
                format!("ext:{}", c.new_exts.split([',', ' ', ';']).map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect::<Vec<_>>().join(","))
            } else {
                c.new_applies.clone()
            };
            let cmd = CustomCmd { label: c.new_label.trim().into(), command: c.new_command.trim().into(), applies };
            c.new_label.clear();
            c.new_command.clear();
            if let Some(icon) = c.new_icon.take() {
                self.settings.set_menu_icon(&cmd.key(), Some(icon), &pol);
            }
            // the bar has one of each name
            if bar {
                self.settings.custom.retain(|c| c.key() != cmd.key());
            }
            self.settings.custom.push(cmd);
            self.settings.fix_ribbon();
            self.save_settings();
        }
    }

    /// Windows items seen on other file types this session, and those with a rule of their own.
    fn all_shell_items(&self) -> BTreeMap<String, String> {
        let mut all: BTreeMap<String, String> = self.seen_shell.clone();
        for (k, (_, l)) in &self.settings.menu_rules {
            if k.starts_with("v:") || k.starts_with("l:") {
                all.entry(k.clone()).or_insert(l.clone());
            }
        }
        all
    }

    fn has_other_shell_items(&self) -> bool {
        !self.all_shell_items().is_empty()
    }

    /// Those items, folded away until asked for, each with where it goes.
    fn other_shell_items(&mut self, ui: &mut Ui) {
        let open_id = ui.make_persistent_id("shell-items-open");
        let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
        let title = tr("All Windows & app items seen so far");
        let (name, b) = settings_page::row(ui, 0.0, title, None, "", |ui| icon_button(ui, if open { I_CHEV_U } else { I_CHEV_D }, if open { tr("Hide what's in it") } else { tr("Show what's in it") }, true));
        if b.clicked() || name.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(open_id, open));
        }
        if !open {
            return;
        }
        let modes = [(MenuMode::Show, tr("In menu")), (MenuMode::More, tr("In \"Show more options\"")), (MenuMode::Hide, tr("Not shown"))];
        let items: Vec<(String, bool)> = modes.iter().map(|(_, w)| (w.to_string(), true)).collect();
        for (key, label) in self.all_shell_items() {
            let probe = MEntry { key: key.clone(), alt_key: None, label: label.clone(), glyph: None, tex: None, own: None, shortcut: String::new(), enabled: true, group: 0, kind: MKind::Shell(0) };
            let at = modes.iter().position(|(m, _)| *m == self.entry_mode(&probe)).unwrap_or(0);
            // two items can have the same name: each keeps its own dropdown
            let picked = ui.push_id(&key, |ui| settings_page::dropdown_row(ui, settings_page::SUB, "", &label, "", modes[at].1, &items, Some(at))).inner;
            if let Some(i) = picked {
                self.settings.set_menu_mode(&probe, modes[i].0, &policy::current());
                self.save_settings();
            }
        }
    }
}

/// How tall a row of the editor is.
const EDIT_ROW: f32 = 30.0;
/// And a divider, with room to take hold of it.
const LINE_ROW: f32 = 16.0;

/// The zone of the editor inside a group begins with this, and then has the group's key.
const IN_GROUP: &str = "in:";

fn in_group(key: &str) -> String {
    format!("{IN_GROUP}{key}")
}

/// A divider and a group to drag into the menu, or to add with a click.
fn new_tiles(ui: &mut Ui, drag: &mut arrange::Dragging, todo: &mut Vec<Do>) {
    let column = ui.available_rect_before_wrap();
    let tiles = [
        (NEW_LINE, I_MINUS, tr("Divider"), tr("Drag it between two items, or click to add one"), LINE_ROW),
        (NEW_GROUP, I_ADD, tr("New group"), tr("Drag it into the menu, or click to add one. It opens beside the menu with the items you drag into it"), EDIT_ROW),
    ];
    // side by side over the whole column, each with the same room around its name
    let names = tiles.map(|t| text_width(ui.ctx(), t.2, 13.5));
    let room = (column.width() - 8.0 - names[0] - names[1]) / 2.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for ((key, glyph, name, tip, high), w) in tiles.into_iter().zip(names) {
            let (r, resp) = ui.allocate_exact_size(vec2((w + room).floor(), EDIT_ROW), Sense::click_and_drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
            ui.painter().rect_filled(r, CornerRadius::same(arrange::r_tile()), CONTROL());
            ui.painter().rect_stroke(r, CornerRadius::same(arrange::r_tile()), by_look(Stroke::new(1.0_f32, LINE()), Stroke::NONE), StrokeKind::Inside);
            arrange::grabbable(ui, &resp, r, arrange::r_tile());
            live::on(&resp, || letter(ui.painter(), pos2(r.left() + 18.0, r.center().y), glyph, 13.0, DIM()));
            let gal = truncated(ui, name, FontId::proportional(13.5), TEXT(), r.width() - 42.0);
            ui.painter().galley(pos2(r.left() + 36.0, r.center().y - gal.size().y / 2.0), gal, TEXT());
            // what follows the pointer is as it will be in the menu
            let y = ui.input(|i| i.pointer.press_origin()).map_or(r.center().y, |p| p.y);
            drag.pick_up(&resp, key, Rect::from_center_size(pos2(column.center().x, y), vec2(column.width(), high)), false);
            if resp.clicked() {
                todo.push(Do::Add(key));
            }
            if drag.held().is_none() {
                resp.on_hover_text(tip);
            }
        }
    });
}

/// What the editor's drag and drop calls each zone.
fn zone_name(mode: MenuMode) -> &'static str {
    match mode {
        MenuMode::Show => "menu",
        MenuMode::More => "more",
        MenuMode::Hide => "tray",
    }
}

/// The entry with this key, at the top or in a submenu.
pub(super) fn find_entry(list: &[Placed], key: &str) -> Option<MEntry> {
    list.iter().find(|(e, _)| e.key == key).map(|(e, _)| e.clone()).or_else(|| find_child(list.iter().map(|(e, _)| e), key))
}

/// The icon of an entry with its middle at `c`, as `command` draws one.
pub(super) fn entry_icon(p: &egui::Painter, c: egui::Pos2, e: &MEntry, size: f32, plain: Color32, on: bool) {
    if let Some(own) = &e.own {
        own_icon(p, c, own, plain, on);
    } else if let Some(t) = e.tex {
        small_picture(p, c, t);
    } else if let Some(g) = e.glyph {
        command(p, c, g, size, plain, on);
    }
}

/// An entry as the menu draws it, `keep` free at its right end, `fade` for one that isn't shown.
fn entry_look(ui: &mut Ui, rect: Rect, e: &MEntry, label: Option<&str>, keep: f32, fade: f32) {
    let mut faded = ui.painter().clone();
    faded.multiply_opacity(fade);
    let mid = rect.center().y;
    if matches!(e.kind, MKind::Divider) {
        ui.painter().hline(rect.shrink(8.0).x_range(), mid, Stroke::new(1.0_f32, DIM()));
        return;
    }
    if let (MKind::Quick(q), None) = (&e.kind, label) {
        let cells = quick_cells(q, &shortcuts::Keys::default());
        let named = rect.height() > EDIT_ROW;
        let w = if named { ((rect.width() - keep) / cells.len() as f32).min(74.0) } else { 34.0 };
        for (n, (_, g, name, ..)) in cells.into_iter().enumerate() {
            let c = pos2(rect.left() + if named { w / 2.0 } else { 18.0 } + w * n as f32, mid);
            command(&faded, c - vec2(0.0, if named { 9.0 } else { 0.0 }), g, 15.0, TEXT(), true);
            if named {
                ui.painter().text(c + vec2(0.0, 12.0), Align2::CENTER_CENTER, name, FontId::proportional(QUICK_TEXT), TEXT().gamma_multiply(fade));
            }
        }
        return;
    }
    entry_icon(&faded, pos2(rect.left() + 18.0, mid), e, 13.0, DIM(), true);
    let col = TEXT().gamma_multiply(fade);
    let sub = matches!(e.kind, MKind::Sub(_));
    let gal = truncated(ui, label.unwrap_or(&e.label), FontId::proportional(13.5), col, rect.width() - 42.0 - keep - if sub { 22.0 } else { shortcut_room(ui.ctx(), &e.shortcut) });
    let pos = pos2(rect.left() + 36.0, mid - gal.size().y / 2.0);
    ui.painter().galley(pos, gal, col);
    if !e.shortcut.is_empty() && !sub {
        ui.painter().text(rect.right_center() - vec2(10.0 + keep, 0.0), Align2::RIGHT_CENTER, &e.shortcut, FontId::proportional(12.0), FAINT().gamma_multiply(fade));
    }
}

/// Find an item anywhere inside the submenus of `entries`.
fn find_child<'a>(entries: impl Iterator<Item = &'a MEntry>, key: &str) -> Option<MEntry> {
    for e in entries {
        if let MKind::Sub(kids) = &e.kind {
            if let Some(k) = kids.iter().find(|k| k.key == key) {
                return Some(k.clone());
            }
            if let Some(k) = find_child(kids.iter(), key) {
                return Some(k);
            }
        }
    }
    None
}


/// A menu row (our own or Windows'), with its icon or glyph.
/// `chevron` marks a submenu; `open` keeps it highlighted while its submenu shows.
/// How wide `text` is at `size` points.
fn text_width(ctx: &egui::Context, text: &str, size: f32) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
}

/// Room kept at a row's right for its shortcut, as wide as the shortcut is written: "Strg+Eingabetaste" is wider than
/// "Ctrl+Enter".
fn shortcut_room(ctx: &egui::Context, shortcut: &str) -> f32 {
    if shortcut.is_empty() { 0.0 } else { text_width(ctx, shortcut, 12.0) + 22.0 }
}

const QUICK_H: f32 = 50.0;
const QUICK_TEXT: f32 = 11.5;

/// The commands of the row at the top: id, icon, name, tooltip, and what it does, if it can now.
fn quick_cells(q: &QuickRow, keys: &shortcuts::Keys) -> Vec<(&'static str, &'static str, &'static str, String, Option<Act>)> {
    let mut v = vec![("cut", I_CUT, tr("Cut"), keys.tip(tr("Cut"), "cut"), q.cut.then_some(Act::Cut)), ("copy", I_COPY, tr("Copy"), keys.tip(tr("Copy"), "copy"), Some(Act::Copy))];
    if let Some(dest) = &q.paste_into {
        v.push(("paste", I_PASTE, tr("Paste"), tr("Paste into this folder").into(), Some(Act::PasteInto(dest.clone()))));
    }
    v.push(("rename", I_RENAME, tr("Rename"), keys.tip(tr("Rename"), "rename"), q.rename.then_some(Act::StartRename)));
    if let Some(id) = q.share {
        v.push(("share", I_SHARE, tr("Share"), String::new(), Some(Act::ShellInvoke(id))));
    }
    v.push(("delete", I_DELETE, tr("Delete"), keys.tip(tr("Delete"), "delete"), q.delete.then_some(Act::Delete(false))));
    v
}

fn pop_row(ui: &mut Ui, e: &MEntry, chevron: bool, open: bool) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, by_look(28.0, 32.0)), if e.enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, e.enabled, &e.label));
    let resp = if !e.enabled && e.key == "app:sandbox" { resp.on_hover_text(check_page::why_not()) } else { resp };
    if e.enabled && (resp.hovered() || resp.has_focus() || open) {
        ui.painter().rect_filled(rect, CornerRadius::same(R_ROW()), glass::hover());
    }
    if chevron {
        live::on_part(&resp, "arrow", || letter(ui.painter(), rect.right_center() - vec2(12.0, 0.0), I_CHEV_R, 10.0, DIM()));
    }
    let c = rect.left_center() + vec2(14.0, 0.0);
    live::on(&resp, || entry_icon(ui.painter(), c, e, 14.0, if e.enabled { DIM() } else { OFF() }, e.enabled));
    let col = if e.enabled { TEXT() } else { OFF() };
    // with its end when there's no room for all of it, as what an app adds often ends in what it does or the file's ending
    let room = w - 44.0 - if chevron { 16.0 } else { shortcut_room(ui.ctx(), &e.shortcut) };
    let g = shelf::both_ends(ui, &e.label, FontId::proportional(13.5), col, room, 16);
    let cut = text_width(ui.ctx(), &e.label, 13.5) > room + 0.5;
    let pos = rect.left_center() + vec2(32.0, -g.size().y / 2.0);
    ui.painter().galley(pos, g, col);
    if !e.shortcut.is_empty() && !chevron {
        ui.painter().text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, &e.shortcut, FontId::proportional(12.0), FAINT());
    }
    if cut { resp.on_hover_text(&e.label) } else { resp }
}

pub(super) const BAR_COMMANDS: &str = tx("Buttons that run any program in the folder that's open. {dir} in the command is that folder, {paths} the selected items, or the folder with none.");

fn applies_text(a: &str) -> String {
    match a {
        "all" => tr("everything").into(),
        "files" => tr("files").into(),
        "folders" => tr("folders").into(),
        "background" => tr("folder background").into(),
        other => other.strip_prefix("ext:").map(|e| format!(".{}", e.replace(',', ", ."))).unwrap_or_else(|| other.to_string()),
    }
}

fn custom_applies(c: &CustomCmd, row: Option<&Row>) -> bool {
    match (c.applies.as_str(), row) {
        ("background", None) => true,
        ("all", Some(_)) => true,
        ("files", Some(r)) => !r.is_dir,
        ("folders", Some(r)) => r.is_dir,
        (a, Some(r)) if a.starts_with("ext:") => !r.is_dir && a[4..].split(',').any(|e| e == r.ext),
        _ => false,
    }
}

/// A placeholder in a custom command, and what it stands for.
type Value = (&'static str, Vec<String>);

/// A custom command as the person wrote it, and its placeholders: `{path}` is the first item, `{paths}` all items, `{name}`
/// and `{dir}`. For one on the ribbon bar the item is the open folder, and only `{paths}` is what's selected.
fn custom_command(c: &CustomCmd, paths: &[PathBuf], dir: &Path) -> (String, [Value; 4]) {
    let text = |p: &Path| p.display().to_string();
    let item = if c.on_bar() { Some(dir) } else { paths.first().map(PathBuf::as_path) };
    let all = if paths.is_empty() { vec![text(dir)] } else { paths.iter().map(|p| text(p)).collect() };
    let name = item.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let values = [("{paths}", all), ("{path}", vec![text(item.unwrap_or(dir))]), ("{name}", vec![name]), ("{dir}", vec![text(dir)])];
    let mut command = c.command.trim().to_string();
    if !values.iter().any(|(key, _)| command.contains(key)) {
        command.push_str(if c.on_bar() { " {dir}" } else { " {paths}" });
    }
    (command, values)
}

/// The command line for Windows. In one go, as a file can be called `{dir}`. Paths are quoted, and names that need it, but
/// not once more inside quotes of the person's own, unless those hold a command line, as in `cmd /c "type {path}"`.
#[cfg(any(windows, test))]
fn custom_line(command: &str, values: &[Value]) -> String {
    let (mut line, mut quoted, mut rest) = (String::new(), false, command);
    while let Some(c) = rest.chars().next() {
        if let Some((key, list)) = values.iter().find(|(key, _)| rest.starts_with(key)) {
            let plain = |v: &String| v.chars().all(|c| c.is_alphanumeric() || "._-".contains(c));
            let bare = |v: &String| if *key == "{name}" { quoted || plain(v) } else { quoted && !line.ends_with(char::is_whitespace) };
            let list: Vec<String> = list.iter().map(|v| if bare(v) { v.clone() } else { format!("\"{v}\"") }).collect();
            line += &list.join(" ");
            rest = &rest[key.len()..];
        } else {
            quoted ^= c == '"';
            line.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    line.trim().to_string()
}

/// What `sh` runs on Linux and macOS, and its arguments: the line only says `${1}` where the first name goes, as a name in
/// the line itself could be code, such as `$(...)`. Quotes the person put around a placeholder stay theirs.
// ponytail: knows quotes within quotes for one shell in another (`bash -c "..."`), not for a third one in there
#[cfg(any(not(windows), test))]
fn custom_script(command: &str, values: &[Value]) -> (String, Vec<String>) {
    /// a quote or bracket that's open
    struct Open {
        by: char,
        /// it holds what another shell runs
        script: bool,
        /// the quote that's open in there
        inner: Option<char>,
    }
    let toggle = |o: Option<&mut Open>, quote: char| match o {
        Some(o) if o.inner.is_none() => o.inner = Some(quote),
        Some(o) if o.inner == Some(quote) => o.inner = None,
        _ => {}
    };
    // `bash -lc` and the like before a quote
    let runs_script = |before: &str| {
        let mut words = before.split_whitespace().rev();
        words.next().is_some_and(|w| w.starts_with('-') && w.ends_with('c')) && words.find(|w| !w.starts_with('-')).is_some_and(|w| w.ends_with("sh")) // i18n-ignore: the end of a shell's name
    };
    let (mut line, mut args, mut open) = (String::new(), Vec::new(), Vec::<Open>::new());
    let mut at = 0;
    while let Some(c) = command[at..].chars().next() {
        let (before, rest) = command.split_at(at);
        if let Some((key, list)) = values.iter().find(|(key, _)| rest.starts_with(key)) {
            at += key.len();
            let Some(o) = open.last().filter(|o| matches!(o.by, '\'' | '"')) else {
                args.extend(list.iter().cloned());
                line += &(args.len() - list.len() + 1..=args.len()).map(|n| format!("\"${{{n}}}\"")).collect::<Vec<_>>().join(" ");
                continue;
            };
            // a path that's a word of its own in there is one of a command line, as in `xterm -e "vim {path}"`
            let nested = o.script || (*key != "{name}" && before.ends_with(char::is_whitespace));
            let one = |v: &String| match o.inner {
                _ if !nested => v.clone(),
                None => format!("'{}'", v.replace('\'', r"'\''")),
                Some('"') => v.replace('\\', r"\\").replace('$', r"\$").replace('`', r"\`").replace('"', "\\\""),
                Some(_) => v.replace('\'', r"'\''"),
            };
            args.push(list.iter().map(one).collect::<Vec<_>>().join(" "));
            line += &if o.by == '"' { format!("${{{}}}", args.len()) } else { format!("'\"${{{}}}\"'", args.len()) };
            continue;
        }
        let by = open.last().map(|o| o.by);
        let next = rest[c.len_utf8()..].chars().next().filter(|n| r#"\'"`$()"#.contains(*n));
        let mut len = c.len_utf8();
        match c {
            // what follows opens and closes nothing
            '\\' if by != Some('\'') || (next != Some('\'') && open.last().is_some_and(|o| o.script)) => {
                len += next.map_or(0, char::len_utf8);
                if by == Some('"') && next == Some('"') {
                    toggle(open.last_mut(), '"');
                }
            }
            '\'' | '"' if by == Some(c) => drop(open.pop()),
            '\'' | '"' if matches!(by, Some('\'' | '"')) => toggle(open.last_mut(), c),
            '\'' | '"' => open.push(Open { by: c, script: runs_script(before), inner: None }),
            ')' if by == Some('(') => drop(open.pop()),
            '`' if by == Some('`') => drop(open.pop()),
            '(' | '`' if by != Some('\'') && (c == '`' || by != Some('"') || before.ends_with('$')) => open.push(Open { by: c, script: false, inner: None }),
            _ => {}
        }
        line += &rest[..len];
        at += len;
    }
    (line, args)
}

/// Runs a custom command, see `custom_command`.
pub(super) fn run_custom(c: &CustomCmd, paths: &[PathBuf], dir: &Path) -> Result<(), String> {
    let (command, values) = custom_command(c, paths, dir);
    #[cfg(not(windows))]
    {
        // Linux / macOS: the shell runs it (handles quoting, scripts and PATH lookups)
        let (line, args) = custom_script(&command, &values);
        return std::process::Command::new("sh").arg("-c").arg(line).arg("sh").args(args).current_dir(dir).spawn().map(bg::let_go).map_err(|e| trf!("Couldn't run '{name}': {error}", name = c.label, error = e));
    }
    #[cfg(windows)]
    run_custom_windows(c, &custom_line(&command, &values), dir)
}

#[cfg(windows)]
fn run_custom_windows(c: &CustomCmd, line: &str, dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let (prog, rest) = if let Some(r) = line.strip_prefix('"') {
        match r.find('"') {
            Some(e) => (&r[..e], r[e + 1..].trim_start()),
            None => (r, ""),
        }
    } else {
        line.split_once(' ').unwrap_or((line, ""))
    };
    let mut cmd = std::process::Command::new(prog);
    cmd.raw_arg(rest).current_dir(dir);
    match cmd.spawn() {
        Ok(_) => Ok(()),
        // not an .exe (a .bat, a script, a document): let the shell run it
        Err(_) => std::process::Command::new("cmd.exe")
            .raw_arg(format!("/C \"{line}\""))
            .current_dir(dir)
            .creation_flags(0x0800_0000)
            .spawn()
            .map(|_| ())
            .map_err(|e| trf!("Couldn't run '{name}': {error}", name = c.label, error = e)),
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn a_command_on_the_bar_is_for_the_open_folder() {
        let c = |command: &str, applies: &str| CustomCmd { label: "x".into(), command: command.into(), applies: applies.into() };
        let (dir, item) = (PathBuf::from("/work/site"), [PathBuf::from("/work/site/a.txt")]);
        let line = |c: CustomCmd, items: &[PathBuf]| {
            let (command, values) = custom_command(&c, items, &dir);
            custom_line(&command, &values).replace('"', "'")
        };
        assert_eq!(line(c("code", "ribbon"), &item), "code '/work/site'");
        assert_eq!(line(c("code {path} {name}", "ribbon"), &item), "code '/work/site' site");
        assert_eq!(line(c("code {paths}", "ribbon"), &item), "code '/work/site/a.txt'");
        assert_eq!(line(c("code {paths}", "ribbon"), &[]), "code '/work/site'");
        assert_eq!(line(c("code", "all"), &item), "code '/work/site/a.txt'");
        assert_eq!(line(c("code {path} {name}", "all"), &item), "code '/work/site/a.txt' a.txt");
    }

    #[test]
    fn a_windows_line_quotes_what_needs_it_once() {
        let line = |command: &str, name: &str| custom_line(command, &[("{path}", vec![format!(r"C:\a b\{name}")]), ("{name}", vec![name.into()]), ("{dir}", vec![r"C:\a b".into()])]);
        assert_eq!(line("x {path} {name}", "{dir} & c"), r#"x "C:\a b\{dir} & c" "{dir} & c""#);
        assert_eq!(line(r#"x "{path}" "small-{name}" --to="{dir}\y""#, "a b"), r#"x "C:\a b\a b" "small-a b" --to="C:\a b\y""#);
        assert_eq!(line(r#"cmd /c "type {path}" small-{name}"#, "a.txt"), r#"cmd /c "type "C:\a b\a.txt"" small-a.txt"#);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_file_name_is_never_code() {
        let top = std::env::temp_dir().join(format!("daleris-custom-{}", std::process::id()));
        let dir = top.join("it's $(touch pwned) here");
        std::fs::create_dir_all(&dir).unwrap();
        let bad = "{dir}{name}';touch pwned;'$(touch pwned)`touch pwned`\";touch pwned;\"\\  x";
        let item = dir.join(bad);
        let (path, folder) = (item.display().to_string(), dir.display().to_string());
        let run = |command: &str, items: &[PathBuf]| {
            let c = CustomCmd { label: "x".into(), command: command.into(), applies: "all".into() };
            let (command, values) = custom_command(&c, items, &dir);
            let (line, args) = custom_script(&command, &values);
            let out = std::process::Command::new("sh").arg("-c").arg(line).arg("sh").args(args).current_dir(&dir).output().unwrap();
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "{command} ran what's in a name");
            String::from_utf8(out.stdout).unwrap()
        };
        let one = std::slice::from_ref(&item);
        let two = [item.clone(), dir.join("b c")];
        assert_eq!(run("printf '%s|'", &two), format!("{path}|{folder}/b c|"));
        assert_eq!(run("printf '%s|' {path} {name} {dir}/x small-{name}", one), format!("{path}|{bad}|{folder}/x|small-{bad}|"));
        // quotes of the person's own
        assert_eq!(run(r#"printf '%s|' "{path}" '{path}' "{dir}/x" 'the {name}' "the {name}" \"{name}"#, one), format!("{path}|{path}|{folder}/x|the {bad}|the {bad}|\"{bad}|"));
        assert_eq!(run(r#"printf '%s|' "$(printf %s {path})/x" "`printf %s {name}`""#, one), format!("{path}/x|{bad}|"));
        // another shell runs it
        for command in [r#"sh -c 'printf "%s|" {path} {name} "{name}" "{path}"'"#, r#"sh -c "printf '%s|' {path} {name} \"{name}\" '{path}'; : $HOME""#] {
            assert_eq!(run(command, one), format!("{path}|{bad}|{bad}|{path}|"), "{command}");
        }
        assert_eq!(run(r#"eval "printf '%s|' {path} {paths}""#, &two), format!("{path}|{path}|{folder}/b c|"));
        let _ = std::fs::remove_dir_all(top);
    }

    #[test]
    fn the_arrow_keys_go_through_the_open_menu() {
        let s = |depth: usize, key: &str, quick: bool, sub: bool| Stop { depth, id: egui::Id::unique((depth, key.to_string())), key: key.into(), quick, sub };
        // cut and copy at the top, then two rows, the second with a menu of its own, which is open
        let stops = [s(0, "cut", true, false), s(0, "copy", true, false), s(0, "open", false, false), s(0, "new", false, true), s(1, "text", false, false), s(1, "folder", false, false), s(0, "about", false, false)];
        let go = |at: usize, key| go_by_key(&stops, &["new".into()], Some(at), key);
        assert_eq!((go(0, Key::ArrowRight), go(1, Key::ArrowRight), go(1, Key::ArrowDown)), (Some(Go::To(1)), Some(Go::To(0)), Some(Go::To(2))));
        assert_eq!((go(2, Key::ArrowUp), go(3, Key::ArrowDown), go(6, Key::ArrowDown)), (Some(Go::To(0)), Some(Go::To(6)), Some(Go::To(0))));
        assert_eq!((go(3, Key::ArrowRight), go(2, Key::ArrowRight), go(2, Key::ArrowLeft)), (Some(Go::In(3)), None, None));
        assert_eq!((go(4, Key::ArrowUp), go(5, Key::ArrowLeft), go(2, Key::End)), (Some(Go::To(5)), Some(Go::Out(3)), Some(Go::To(6))));
        assert_eq!((go_by_key(&stops, &[], None, Key::ArrowDown), go_by_key(&stops, &[], None, Key::ArrowUp), go_by_key(&[], &[], None, Key::ArrowDown)), (Some(Go::To(0)), Some(Go::To(6)), None));
    }
}
