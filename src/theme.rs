use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, TextStyle};

use crate::i18n::tx;
use crate::live;

/// The colours of the current theme. Read through the `BG()`, `TEXT()`… functions.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub chrome: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub sel: Color32,
    pub sel_strong: Color32,
    pub accent: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub green: Color32,
    pub cloud: Color32,
    pub warn: Color32,
    /// something that works, but asks first, such as for administrator rights
    pub caution: Color32,
    pub code_bg: Color32,
    /// the ribbon bar under the address bar
    pub ribbon: Color32,
    /// the sidebar and the preview pane
    pub side: Color32,
    pub status: Color32,
    /// the places on This PC
    pub tile: Color32,
    /// rows and places in lists, which Explorer colours differently from its buttons
    pub row_hover: Color32,
    pub row_sel: Color32,
    pub row_cursor: Color32,
    /// the address bar and search box, and their outline
    pub field: Color32,
    pub field_line: Color32,
    /// the tab in front and the address bar row under it
    pub top: Color32,
    /// what the window is before anything is drawn in it: `bg`, less of it when one can see through, or nothing with Mica
    pub behind: Color32,
    /// behind the list and the pages of Settings: `bg`, or see-through with the window
    pub back: Color32,
    /// the cards on the pages of Settings
    pub card: Color32,
    /// buttons, switches and lists to choose from
    pub control: Color32,
    /// what several of them, or things to drag, lie in
    pub well: Color32,
    /// what can't be used
    pub off: Color32,
    /// a command that's pressed, or whose list is open
    pub down: Color32,
    /// rows of the sidebar: pointed at, and the open place
    pub side_hover: Color32,
    pub side_sel: Color32,
    /// what's pointed at in the title bar and the bottom line
    pub ground_hover: Color32,
    /// the one that's chosen, in a well
    pub knob: Color32,
    /// bars: the empty part, and the used part of a drive
    pub track: Color32,
    pub used: Color32,
    /// Explorer's look, where it differs in shape as well as colour
    pub explorer: bool,
}

/// Accent colour choices (name, colour on dark, colour on light). The name is shown with `tr`.
pub const ACCENTS: [(&str, Color32, Color32); 7] = [
    (tx("Blue"), Color32::from_rgb(0x4c, 0xa3, 0xff), Color32::from_rgb(0x00, 0x5f, 0xb8)),
    (tx("Teal"), Color32::from_rgb(0x2e, 0xc4, 0xb6), Color32::from_rgb(0x00, 0x7a, 0x70)),
    (tx("Purple"), Color32::from_rgb(0xa8, 0x8b, 0xff), Color32::from_rgb(0x6b, 0x3f, 0xd4)),
    (tx("Pink"), Color32::from_rgb(0xff, 0x6f, 0xb1), Color32::from_rgb(0xc2, 0x18, 0x6b)),
    (tx("Orange"), Color32::from_rgb(0xff, 0xa2, 0x4c), Color32::from_rgb(0xb3, 0x52, 0x00)),
    (tx("Green"), Color32::from_rgb(0x5f, 0xd0, 0x7a), Color32::from_rgb(0x1e, 0x7e, 0x34)),
    (tx("Red"), Color32::from_rgb(0xff, 0x6b, 0x6b), Color32::from_rgb(0xc4, 0x2b, 0x1c)),
];

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// A colour that lets through what's behind it, and over `under` looks like `wanted`.
fn veil(under: Color32, wanted: Color32) -> Color32 {
    let parts = |c: Color32| [c.r(), c.g(), c.b()].map(f32::from);
    let (u, w) = (parts(under), parts(wanted));
    let needs = |i: usize| if w[i] > u[i] { (w[i] - u[i]) / (255.0 - u[i]) } else { (u[i] - w[i]) / u[i].max(1.0) };
    let need = (0..3).map(needs).fold(0.0, f32::max);
    let a = need + (1.0 - need) * 0.1;
    let [r, g, b] = [0, 1, 2].map(|i| (w[i] - (1.0 - a) * u[i]).round().clamp(0.0, a * 255.0) as u8);
    Color32::from_rgba_premultiplied(r, g, b, (a * 255.0).round() as u8)
}

impl Palette {
    /// Daleris's own colours: the ground, the sheets on it, what floats over them, and what's cut into them.
    pub fn new(dark: bool, accent: Color32) -> Palette {
        let p = Palette::own(dark, accent);
        Palette { top: p.bg, ribbon: p.bg, side: p.panel, status: p.chrome, tile: p.panel, row_cursor: p.row_sel, behind: p.chrome, back: p.bg, card: p.panel, ..p }
    }

    /// Windows Explorer's colours, from the visual style it draws its lists with and the WinUI colours of its bars.
    /// Explorer's sidebar, preview pane and status bar are the same colour as its list, and its places have no boxes.
    pub fn explorer(dark: bool, accent: Color32) -> Palette {
        let own = Palette::own(dark, accent);
        let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let (bg, bar, mica, hover, sel, idle, text, dim, faint, line) = if dark {
            (0x191919, 0x2c2c2c, 0x202020, 0x383838, 0x626262, 0x4d4d4d, 0xffffff, 0xcdcdcd, 0x969696, 0x333333)
        } else {
            (0xffffff, 0xf9f9f9, 0xf3f3f3, 0xf0f0f0, 0xcce8ff, 0xe5f3ff, 0x1a1a1a, 0x5d5d5d, 0x8d8d8d, 0xe5e5e5)
        };
        let under = if dark { rgb(0x1b1b1d) } else { rgb(0xfbfbfc) };
        // Explorer's address and search boxes stand out by their fill alone, with no outline
        let (field, field_line) = if dark { (rgb(0x373737), Color32::TRANSPARENT) } else { (rgb(0xffffff), Color32::TRANSPARENT) };
        Palette {
            bg: rgb(bg),
            panel: rgb(bar),
            chrome: rgb(mica),
            raised: rgb(bar),
            hover: rgb(hover),
            text: rgb(text),
            dim: rgb(dim),
            faint: rgb(faint),
            line: rgb(line),
            ribbon: rgb(bg),
            side: rgb(bg),
            status: rgb(bg),
            tile: Color32::TRANSPARENT,
            row_hover: rgb(idle),
            row_sel: rgb(sel),
            row_cursor: rgb(sel),
            field,
            field_line,
            top: rgb(bar),
            behind: rgb(bg),
            back: rgb(bg),
            card: rgb(bar),
            control: rgb(bar),
            well: rgb(bg),
            green: if dark { rgb(0x3fc16b) } else { rgb(0x1e8e45) },
            cloud: if dark { rgb(0x6cb4ff) } else { rgb(0x1f74d1) },
            warn: if dark { rgb(0xe86a5a) } else { rgb(0xc4413a) },
            caution: if dark { rgb(0xe8a23d) } else { rgb(0xb4620c) },
            code_bg: if dark { rgb(0x161618) } else { rgb(0xeeeff2) },
            sel: mix(under, accent, if dark { 0.28 } else { 0.16 }),
            sel_strong: mix(under, accent, if dark { 0.40 } else { 0.26 }),
            off: rgb(faint),
            down: rgb(hover),
            side_hover: rgb(idle),
            side_sel: rgb(sel),
            ground_hover: rgb(hover),
            knob: rgb(bar),
            track: rgb(line),
            used: accent,
            explorer: true,
            ..own
        }
    }

    /// The same for a window one can see through, `solid` from 0 to 1. The window, the boxes in it and what's selected
    /// let through. Dialogs stay as they are.
    pub fn see_through(self, solid: f32) -> Palette {
        // one colour behind all of it, so no part of the window is darker than another, and on that as much white as
        // makes a box or the tab in front stand out
        let film = |dark: u8, light: u8| Color32::from_white_alpha(if self.dark { dark } else { light });
        let none = Color32::TRANSPARENT;
        Palette {
            behind: if self.explorer { self.bg } else { self.chrome }.gamma_multiply(solid),
            back: none,
            chrome: none,
            ribbon: none,
            side: if self.explorer { none } else { film(0x0a, 0x38) },
            status: none,
            top: if self.explorer { film(0x14, 0x60) } else { film(0x12, 0x70) },
            field: film(0x14, 0x80),
            code_bg: film(0x0e, 0x60),
            card: film(0x0e, 0x60),
            control: film(0x12, 0x70),
            well: if self.dark { Color32::from_black_alpha(0x38) } else { Color32::from_white_alpha(0x40) },
            tile: none,
            // what's selected or pointed at, nearly as thin as it can be to look the same over the usual background
            hover: veil(self.bg, self.hover),
            sel: veil(self.bg, self.sel),
            sel_strong: veil(self.bg, self.sel_strong),
            row_hover: veil(self.bg, self.row_hover),
            row_sel: veil(self.bg, self.row_sel),
            row_cursor: veil(self.bg, self.row_cursor),
            down: veil(self.bg, self.down),
            side_hover: veil(self.bg, self.side_hover),
            side_sel: veil(self.bg, self.side_sel),
            ground_hover: veil(self.chrome, self.ground_hover),
            // a line as light as the background would be the brightest thing over a dark picture
            line: self.text.gamma_multiply(0.13),
            // grey text needs more against what may be behind it
            dim: mix(self.dim, self.text, 0.6 * (1.0 - solid)),
            faint: mix(self.faint, self.text, 0.6 * (1.0 - solid)),
            ..self
        }
    }

    fn own(dark: bool, accent: Color32) -> Palette {
        let c = |light: u32, night: u32| {
            let v = if dark { night } else { light };
            Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
        };
        let none = Color32::TRANSPARENT;
        Palette {
            dark,
            accent,
            bg: c(0xfdfdfe, 0x232326),
            panel: c(0xf4f5f7, 0x1b1b1e),
            chrome: c(0xe6e7eb, 0x121214),
            raised: c(0xffffff, 0x2b2b30),
            hover: c(0xe2e4e9, 0x38393f),
            sel: c(0xdde0e7, 0x3d3f47),
            sel_strong: c(0xd3d6de, 0x484a53),
            text: c(0x1b1c20, 0xe9e9ec),
            dim: c(0x565963, 0xa6a8b1),
            faint: c(0x5c5f69, 0x9c9ea8),
            off: c(0xa4a7b0, 0x5f626b),
            line: c(0xdcdee4, 0x3a3b41),
            green: c(0x1e7e34, 0x3fc16b),
            cloud: c(0x1b68be, 0x6cb4ff),
            warn: c(0xb9352c, 0xf0796a),
            caution: c(0x9a5400, 0xe8a23d),
            code_bg: c(0xfdfdfe, 0x232326),
            row_hover: c(0xeff0f3, 0x2d2d32),
            row_sel: c(0xdde0e7, 0x3d3f47),
            field: c(0xeff0f3, 0x18181a),
            control: c(0xe6e8ec, 0x3a3b41),
            well: c(0xe2e4e9, 0x121214),
            knob: c(0xffffff, 0x3d3f47),
            down: c(0xd3d6de, 0x484a53),
            side_hover: c(0xe9ebef, 0x26262a),
            side_sel: c(0xdcdfe6, 0x33343b),
            ground_hover: c(0xd9dbe1, 0x232327),
            track: c(0xc6c9d1, 0x4b4d55),
            used: c(0x7c808b, 0x7c7f8a),
            field_line: none,
            ribbon: none,
            side: none,
            status: none,
            tile: none,
            row_cursor: none,
            top: none,
            behind: none,
            back: none,
            card: none,
            explorer: false,
        }
    }
}

/// The window was made so that what's behind it can show, Mica or the desktop. Only then can the palette leave
/// anything of it empty.
static SEE_THROUGH: AtomicBool = AtomicBool::new(false);

pub fn set_can_see_through(on: bool) {
    SEE_THROUGH.store(on, Ordering::Relaxed);
}

pub fn can_see_through() -> bool {
    SEE_THROUGH.load(Ordering::Relaxed)
}

thread_local! {
    static PAL: std::cell::Cell<Palette> = std::cell::Cell::new(Palette::new(true, ACCENTS[0].1));
}

/// Whether one can see through the window right now, other than with Mica.
pub fn is_see_through() -> bool {
    (1..=254).contains(&pal().behind.a())
}

pub fn pal() -> Palette {
    PAL.with(|p| p.get())
}

macro_rules! colour_fns {
    ($($name:ident => $field:ident),* $(,)?) => {
        $( #[allow(non_snake_case)] #[inline] pub fn $name() -> Color32 { PAL.with(|p| p.get().$field) } )*
    };
}
colour_fns!(BG => bg, PANEL => panel, TOP => top, CHROME => chrome, RAISED => raised, HOVER => hover, SEL => sel, SEL_STRONG => sel_strong,
    ACCENT => accent, TEXT => text, DIM => dim, FAINT => faint, LINE => line, GREEN => green, CLOUD_BLUE => cloud, WARN => warn, CAUTION => caution,
    RIBBON => ribbon,     SIDE => side, STATUS => status, TILE => tile, ROW_HOVER => row_hover, ROW_SEL => row_sel, ROW_CURSOR => row_cursor, FIELD => field, FIELD_LINE => field_line, BACK => back, CARD => card, CONTROL => control, WELL => well, OFF => off, DOWN => down, SIDE_HOVER => side_hover, SIDE_SEL => side_sel, GROUND_HOVER => ground_hover, KNOB => knob, TRACK => track, USED => used);

/// Whether the window has Daleris's own shapes rather than Explorer's.
pub fn own() -> bool {
    !pal().explorer
}

/// The line around fields and buttons, which in Daleris's own look stand out by their fill alone.
pub fn edge() -> egui::Stroke {
    by_look(egui::Stroke::new(1.0_f32, FAINT()), egui::Stroke::NONE)
}

/// The button that deletes something.
#[allow(non_snake_case)]
pub fn DANGER() -> Color32 {
    by_look(Color32::from_rgb(0xc4, 0x2b, 0x1c), WARN())
}

/// A measure that differs between the looks.
pub fn by_look<T>(explorer: T, own: T) -> T {
    if pal().explorer { explorer } else { own }
}

macro_rules! radius_fns {
    ($($(#[$about:meta])* $name:ident => $explorer:expr, $own:expr);* $(;)?) => {
        $( $(#[$about])* #[allow(non_snake_case)] #[inline] pub fn $name() -> u8 { by_look($explorer, $own) } )*
    };
}
// The corners, for Explorer's look and Daleris's. What lies in something has its corner less the gap between them.
radius_fns!(
    /// rows of lists and menus, small crosses, a name being typed
    R_ROW => 4, 8;
    /// icon buttons and square switches
    R_BUTTON => 5, 8;
    /// rows and parts that are larger
    R_PART => 6, 8;
    /// fields to write in and buttons with words: half of their height
    R_FIELD => 6, 16;
    /// tiles
    R_TILE => 6, 16;
    /// cards, places and drives
    R_CARD => 8, 16;
    /// menus and small messages
    R_MENU => 8, 12;
    /// dialogs, quick look, the filter panel
    R_SHEET => 10, 16;
);

/// A picture as large as an icon in a menu, on whole pixels so that it stays sharp.
pub fn small_picture(p: &egui::Painter, c: egui::Pos2, tex: egui::TextureId) {
    let ppp = p.ctx().pixels_per_point();
    let side = (16.0 * ppp).round() / ppp;
    let at = egui::pos2(((c.x - side / 2.0) * ppp).round() / ppp, ((c.y - side / 2.0) * ppp).round() / ppp);
    p.image(tex, egui::Rect::from_min_size(at, egui::Vec2::splat(side)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// Whether commands are drawn in two colours, which is a setting.
static TWO_COLOURS: AtomicBool = AtomicBool::new(true);

pub fn set_two_colours(on: bool) {
    TWO_COLOURS.store(on, Ordering::Relaxed);
}

/// The icons there are in two colours, each with its name in `assets/icons/commands.svgs`, which the settings file and
/// policies know it by too, and what it's called where somebody picks one.
pub const COMMANDS: [(&str, &str, &str); 70] = [
    (I_STAR, "star", tx("Star")),
    (I_PIN, "pin", tx("Pin")),
    (I_LINK, "link", tx("Link")),
    (I_LIBRARY, "library", tx("Library")),
    (I_SHELF, "shelf", tx("Shelf")),
    (I_STASH, "stash", tx("Box")),
    (I_FOLDER, "folder", tx("Folder")),
    (I_NEWFOLDER, "newfolder", tx("New folder")),
    (I_EXPLORER, "explorer", tx("File Explorer")),
    (I_NEWFILE, "newfile", tx("New file")),
    (I_OPENFILE, "openfile", tx("Open")),
    (I_OPENWITH, "openwith", tx("Open with")),
    (I_ZIP, "zip", tx("Archive")),
    (I_CUT, "cut", tx("Cut")),
    (I_COPY, "copy", tx("Copy")),
    (I_PATH, "copypath", tx("Path")),
    (I_PASTE, "paste", tx("Paste")),
    (I_RENAME, "rename", tx("Rename")),
    (I_DELETE, "delete", tx("Delete")),
    (I_ADD, "add", tx("Add")),
    (I_EDIT, "edit", tx("Edit")),
    (I_SAVE, "save", tx("Save")),
    (I_PRINT, "print", tx("Print")),
    (I_PICTURE, "picture", tx("Picture")),
    (I_BACKGROUND, "background", tx("Desktop")),
    (I_PALETTE, "palette", tx("Palette")),
    (I_TURN_R, "rotateright", tx("Rotate right")),
    (I_TURN_L, "rotateleft", tx("Rotate left")),
    (I_UNDO, "undo", tx("Undo")),
    (I_REFRESH, "refresh", tx("Refresh")),
    (I_HISTORY, "history", tx("Clock")),
    (I_SEND, "send", tx("Send")),
    (I_SHARE, "share", tx("Share")),
    (I_PEOPLE, "people", tx("People")),
    (I_CAST, "cast", tx("Screen")),
    (I_DOWNLOAD, "download", tx("Download")),
    (I_WEB, "web", tx("Globe")),
    (I_TERMINAL, "terminal", tx("Terminal")),
    (I_BRANCH, "branch", tx("Branch")),
    (I_SETTINGS, "settings", tx("Settings")),
    (I_PROPS, "properties", tx("Tool")),
    (I_SHIELD, "shield", tx("Shield")),
    (I_SHIELDUP, "elevated", tx("Shield with an arrow")),
    (I_EYE, "eye", tx("Eye")),
    (I_SEARCH, "search", tx("Magnifier")),
    (I_INFO, "info", tx("Information")),
    (I_SAME, "same", tx("Equals sign")),
    (I_SORT, "sort", tx("Sort")),
    (I_FILTER, "filter", tx("Filter")),
    (I_LIST, "list", tx("List")),
    (I_GRID, "grid", tx("Tiles")),
    (I_KEYBOARD, "keyboard", tx("Keyboard")),
    (I_MENU, "menu", tx("Menu")),
    (I_NAVPANE, "sidebar", tx("Sidebar")),
    (I_PANE, "pane", tx("Window")),
    (I_PANES, "panes", tx("Two panes")),
    (I_BACK, "back", tx("Arrow to the left")),
    (I_FWD, "forward", tx("Arrow to the right")),
    (I_UP, "up", tx("Arrow up")),
    (I_DOWN, "down", tx("Arrow down")),
    (I_HIDE, "hide", tx("Crossed out eye")),
    (I_CLOUD, "cloud", tx("Cloud")),
    (I_EJECT, "eject", tx("Eject")),
    (I_NETDRIVE, "netdrive", tx("Network drive")),
    (I_STOP, "stop", tx("Stop")),
    (I_CLOSE, "close", tx("Cross")),
    (I_CHECK, "check", tx("Tick")),
    (I_MORE, "more", tx("Three dots")),
    (I_DOTFILE, "dotfile", tx("Dotfile")),
    (I_ENDING, "ending", tx("File ending")),
];

/// Those that are drawn too, but are for no command somebody gives an icon.
const SOUNDS: [(&str, &str); 4] = [(I_PLAY, "play"), (I_PAUSE, "pause"), (I_VOLUME, "volume"), (I_MUTE, "mute")];

/// Those that end where they began when they've done what they do.
const ROUND: [&str; 3] = [I_REFRESH, I_SETTINGS, I_HISTORY];

/// The drawing of a command's icon in two colours, as File Explorer has them: lines as dark as the text (black in the
/// file), and one part in the accent colour (blue), with what's on that in green.
fn command_icon(glyph: &str) -> Option<&'static Drawing> {
    let glyph = if glyph == I_REPAIR { I_PROPS } else { glyph };
    let name = COMMANDS.iter().map(|(g, n, _)| (g, n)).chain(SOUNDS.iter().map(|(g, n)| (g, n))).find(|(g, _)| **g == glyph)?.1;
    drawing(name)
}

/// As it's in the file, with how it moves (see `live`), and at rest.
struct Drawing {
    moving: &'static str,
    rest: String,
}

fn drawing(name: &str) -> Option<&'static Drawing> {
    static ALL: std::sync::LazyLock<std::collections::HashMap<&str, Drawing>> = std::sync::LazyLock::new(|| {
        include_str!("../assets/icons/commands.svgs").lines().filter_map(|l| l.split_once('\t')).map(|(n, s)| (n, Drawing { moving: s, rest: live::drawn(s, 0.0) })).collect()
    });
    ALL.get(name)
}

/// The same by its name.
pub fn command_svg(name: &str) -> Option<&'static str> {
    drawing(name).map(|d| d.rest.as_str())
}

/// Whether `command` draws it, rather than write it in a font for icons.
pub fn is_drawn(glyph: &str) -> bool {
    command_icon(glyph).is_some()
}

/// A command's icon with its middle at `c`: in two colours when it can be used (`on`), or else in `plain`. One
/// that isn't drawn is as the font has it, at `size` points.
pub fn command(p: &egui::Painter, c: egui::Pos2, glyph: &'static str, size: f32, plain: Color32, on: bool) {
    let two = TWO_COLOURS.load(Ordering::Relaxed);
    let Some(icon) = command_icon(glyph) else {
        letter(p, c, glyph, size, plain);
        return;
    };
    let ctx = p.ctx();
    let side = icon_side(ctx);
    if let Some(pose) = live::pose(ctx, glyph, ROUND.contains(&glyph)) {
        // with room around it, as it may reach out of its square
        let more = side / 4;
        let svg = live::drawn(icon.moving, pose.at);
        let svg = pose.was.and_then(|(was, part)| live::between(&live::drawn(command_icon(was)?.moving, pose.at), &svg, part)).unwrap_or(svg);
        let edge = more as f32 * 16.0 / side as f32;
        let svg = svg.replacen("viewBox=\"0 0 16 16\"", &format!("viewBox=\"-{edge} -{edge} {w} {w}\"", w = 16.0 + 2.0 * edge), 1); // i18n-ignore: a drawing
        let (id, whole) = (pose.id.with("drawn"), side + 2 * more);
        let parts = command_parts(ctx, &svg, whole, ctx.data(|d| d.get_temp::<Parts>(id)).unwrap_or_default());
        ctx.data_mut(|d| d.insert_temp(id, parts.clone()));
        paint_parts(p, c, &parts, whole, plain, on && two);
        return;
    }
    let id = egui::Id::unique(("command", glyph, side));
    let parts = ctx.data(|d| d.get_temp::<Parts>(id)).unwrap_or_else(|| {
        let parts = command_parts(ctx, &icon.rest, side, Parts::default());
        ctx.data_mut(|d| d.insert_temp(id, parts.clone()));
        parts
    });
    paint_parts(p, c, &parts, side, plain, on && two);
}

/// What's drawn in one colour each: lines, the part in colour, and what's on that.
type Parts = [Option<egui::TextureHandle>; 3];

/// The parts of a drawing, in the textures of those before where there are some.
fn command_parts(ctx: &egui::Context, svg: &str, side: u32, mut before: Parts) -> Parts {
    let marks = ["#000", "#00f", "#0f0"];
    std::array::from_fn(|n| {
        // the others left out, and this one white, to be given its colour when it's drawn
        let one = marks.iter().enumerate().fold(svg.to_string(), |s, (i, o)| s.replace(&format!("\"{o}\""), if i == n { "\"#fff\"" } else { "\"none\"" }));
        let image = svg.contains(&format!("\"{}\"", marks[n])).then(|| render_svg(&one, side)).flatten()?;
        Some(match before[n].take() {
            Some(mut t) => {
                t.set(image, egui::TextureOptions::LINEAR);
                t
            }
            None => ctx.load_texture("command", image, egui::TextureOptions::LINEAR),
        })
    })
}

/// An icon that's a letter of a font. An arrow turns into another one and goes a little the way it shows, and the arms of
/// a plus or a cross reach out. The others stay as they are: a letter made smaller or larger loses lines.
pub fn letter(p: &egui::Painter, c: egui::Pos2, glyph: &'static str, size: f32, col: Color32) {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let pose = live::pose(p.ctx(), glyph, false);
    if [I_ADD, I_CLOSE].contains(&glyph) {
        let out = pose.map_or(0.0, |p| p.out());
        let arm = size * (if glyph == I_ADD { 0.36 } else { 0.27 } + 0.07 * out);
        let stroke = egui::Stroke::new((size * 0.095).max(1.0), col);
        let ways = if glyph == I_ADD { [egui::vec2(arm, 0.0), egui::vec2(0.0, arm)] } else { [egui::vec2(arm, arm), egui::vec2(arm, -arm)] };
        for w in ways {
            p.line_segment([c - w, c + w], stroke);
        }
        return;
    }
    let way = |g: &str| match g {
        I_CHEV_R => Some(0.0),
        I_CHEV_D => Some(FRAC_PI_2),
        I_CHEV_U => Some(-FRAC_PI_2),
        _ => None,
    };
    let (Some(pose), Some(to)) = (pose, way(glyph)) else {
        p.text(c, egui::Align2::CENTER_CENTER, ic(glyph), icon_font(size), col);
        return;
    };
    let g = p.layout_no_wrap(ic(glyph).to_string(), icon_font(size), col);
    let turned = pose.was.and_then(|(was, part)| Some(((way(was)? - to + PI).rem_euclid(TAU) - PI) * (1.0 - part))).unwrap_or(0.0);
    let mut text = egui::epaint::TextShape::new(c - g.size() / 2.0, g, col).with_angle_and_anchor(turned, egui::Align2::CENTER_CENTER);
    text.pos += egui::Vec2::angled(to) * pose.out() * size * 0.14;
    p.add(text);
}

/// An icon in one colour, for what isn't a command.
pub fn sign(p: &egui::Painter, c: egui::Pos2, glyph: &'static str, size: f32, col: Color32) {
    // a plus, a cross and a tick alone are only that: those of commands are in a circle
    if ![I_ADD, I_CLOSE, I_CHECK].contains(&glyph) {
        command(p, c, glyph, size, col, false);
    } else {
        letter(p, c, glyph, size, col);
    }
}

/// How many pixels wide an icon in a menu is.
pub fn icon_side(ctx: &egui::Context) -> u32 {
    (16.0 * ctx.pixels_per_point()).round().clamp(8.0, 256.0) as u32
}

/// An icon somebody brought along, drawn as `command` draws Daleris's: in the theme's colours, or in its own.
pub type OwnIcon = crate::svg_icon::Picture<egui::TextureHandle>;

pub fn own_icon(p: &egui::Painter, c: egui::Pos2, icon: &OwnIcon, plain: Color32, on: bool) {
    match icon {
        OwnIcon::Parts(parts) => paint_parts(p, c, parts, icon_side(p.ctx()), plain, on && TWO_COLOURS.load(Ordering::Relaxed)),
        OwnIcon::Whole(t) => {
            let mut p = p.clone();
            p.multiply_opacity(if on { 1.0 } else { 0.4 });
            small_picture(&p, c, t.id());
        }
    }
}

/// What's written on the accent colour.
pub fn on_accent(dark: bool) -> Color32 {
    if !dark { Color32::WHITE } else if own() { Color32::from_rgb(0x10, 0x13, 0x1a) } else { Color32::BLACK }
}

/// A text field with the focus has an outline in the accent colour, where egui takes the one of selected text.
pub struct FieldStyle;

impl egui::theme::StyleProvider<egui::widget_style::TextEditStyle> for FieldStyle {
    fn style(&mut self, a: &egui::widget_style::StyleArgs<'_>) -> egui::widget_style::TextEditStyle {
        let mut s: egui::widget_style::TextEditStyle = egui::theme::DefaultStyle.style(a);
        if a.state == egui::widget_style::WidgetState::Active && s.atom_layout.frame.stroke == a.style.visuals.selection.stroke {
            s.atom_layout.frame.stroke.color = ACCENT();
        }
        if own() {
            // as round and as high as the buttons and lists beside it, and marked by its colour alone until it has the focus
            let f = &mut s.atom_layout.frame;
            f.corner_radius = R_FIELD().into();
            f.stroke = if a.state == egui::widget_style::WidgetState::Active && f.fill != Color32::TRANSPARENT { egui::Stroke::new(2.0_f32, ACCENT()) } else { egui::Stroke::new(2.0_f32, Color32::TRANSPARENT) };
            f.inner_margin = egui::Margin::symmetric(12, 4);
            // where that's said, it's as high as its place allows
            s.atom_layout.min_size.y = if a.style.spacing.interact_size.y == 26.0 { 32.0 } else { a.style.spacing.interact_size.y };
        }
        s
    }
}

/// A button of egui's that's chosen, in the colour of a selected row.
pub fn chosen_look(ui: &mut egui::Ui) {
    let s = &mut ui.visuals_mut().selection;
    (s.bg_fill, s.stroke.color) = (SEL_STRONG(), ACCENT());
}

/// The parts of an icon over each other, `side` pixels wide, each in its colour, or all in `plain` when it isn't `on`.
fn paint_parts(p: &egui::Painter, c: egui::Pos2, parts: &Parts, side: u32, plain: Color32, on: bool) {
    let ppp = p.ctx().pixels_per_point();
    let colours = if on { [TEXT().gamma_multiply(0.86), ACCENT(), on_accent(pal().dark)] } else { [plain, plain, BG()] };
    let half = side as f32 / ppp / 2.0;
    // on whole pixels, so that its lines are sharp
    let at = egui::pos2(((c.x - half) * ppp).round() / ppp, ((c.y - half) * ppp).round() / ppp);
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    for (part, colour) in parts.iter().zip(colours) {
        if let Some(t) = part {
            p.image(t.id(), egui::Rect::from_min_size(at, egui::Vec2::splat(half * 2.0)), uv, colour);
        }
    }
}

/// Is Windows itself in dark mode (apps setting)?
#[cfg(windows)]
pub fn system_dark() -> bool {
    // tests look at both themes without changing the PC's
    if let Ok(t) = std::env::var("DALERIS_TEST_THEME") {
        return t != "light";
    }
    use windows::core::w;
    use windows::Win32::System::Registry::*;
    let mut v: u32 = 1;
    let mut len = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    rc.is_err() || v == 0
}

/// Windows' own accent colour, if set.
#[cfg(windows)]
pub fn system_accent() -> Option<Color32> {
    use windows::core::w;
    use windows::Win32::System::Registry::*;
    let mut v: u32 = 0;
    let mut len = 4u32;
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len))
    };
    // stored as 0xAABBGGRR
    rc.is_ok().then(|| Color32::from_rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8))
}

/// An answer: when it was asked for, when the desktop's settings had last been written then, and what it was.
#[cfg(not(windows))]
pub type Asked = std::sync::Mutex<Option<(std::time::Instant, Option<std::time::SystemTime>, Option<String>)>>;

/// When the desktop last wrote its settings, where it's known which file they're in: dconf's, or macOS's own.
#[cfg(not(windows))]
fn settings_written() -> Option<std::time::SystemTime> {
    let ours = crate::util::config_dir()?;
    let file = if cfg!(target_os = "macos") { ours.ancestors().nth(2)?.join("Preferences/.GlobalPreferences.plist") } else { ours.with_file_name("dconf").join("user") }; // i18n-ignore: paths
    std::fs::metadata(file).ok()?.modified().ok()
}

/// Whether an answer from `age` ago still does. Asking starts a program, so after ten seconds that's only done when the
/// settings were written since, or nobody can tell, and otherwise every ten minutes: some come from elsewhere.
#[cfg(not(windows))]
fn still_true(age: std::time::Duration, written: Option<std::time::SystemTime>, now: impl FnOnce() -> Option<std::time::SystemTime>) -> bool {
    age.as_secs() < 10 || (age.as_secs() < 600 && written.is_some() && written == now())
}

/// Run a small system query and keep its answer for a while (it is polled every couple of seconds).
#[cfg(not(windows))]
pub fn cached_query(slot: &'static Asked, cmd: &str, args: &[&str]) -> Option<String> {
    let mut g = slot.lock().unwrap();
    if let Some((at, written, v)) = g.as_ref() {
        if still_true(at.elapsed(), *written, settings_written) {
            return v.clone();
        }
    }
    let written = settings_written();
    let v = std::process::Command::new(cmd)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    *g = Some((std::time::Instant::now(), written, v.clone()));
    v
}

/// A button of the window's own title bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// The buttons at the left and at the right end of the title bar.
pub type WindowButtons = (Vec<WindowButton>, Vec<WindowButton>);

/// Which buttons Daleris's title bar has, for one of `policy::BUTTONS`. By itself, on Linux, the ones the desktop gives
/// every window: a tiling one often wants only Close, and some have them on the left.
pub fn window_buttons(wanted: &str) -> WindowButtons {
    use WindowButton::*;
    match wanted {
        _ if !cfg!(target_os = "linux") => (vec![], vec![Minimize, Maximize, Close]),
        "all" => (vec![], vec![Minimize, Maximize, Close]),
        "close" => (vec![], vec![Close]),
        "none" => (vec![], vec![]),
        _ => desktop_buttons(),
    }
}

/// What a desktop says about its windows' buttons, such as `appmenu:minimize,maximize,close`: left and right of the
/// colon. GNOME, Omarchy and others keep it there, and KDE writes its own down there for GTK programs.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn button_layout(text: &str) -> Option<WindowButtons> {
    let (left, right) = text.trim().trim_matches('\'').split_once(':')?;
    let side = |s: &str| {
        let known = |w: &str| match w.trim() {
            "minimize" => Some(WindowButton::Minimize),
            "maximize" => Some(WindowButton::Maximize),
            "close" => Some(WindowButton::Close),
            _ => None,
        };
        s.split(',').filter_map(known).collect::<Vec<_>>()
    };
    Some((side(left), side(right)))
}

/// The desktop's buttons, looked up again beside the window every ten seconds, as asking takes a program of its own.
#[cfg(target_os = "linux")]
fn desktop_buttons() -> WindowButtons {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static KNOWN: Mutex<Option<(Instant, WindowButtons)>> = Mutex::new(None);
    let ask = || {
        static SLOT: Asked = Mutex::new(None);
        let said = cached_query(&SLOT, "gsettings", &["get", "org.gnome.desktop.wm.preferences", "button-layout"]); // i18n-ignore: the desktop's own names
        said.and_then(|s| button_layout(&s)).unwrap_or_else(|| {
            // nothing to go by: a tiling desktop manages its windows itself, others get all three
            let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
            let tiles = ["hyprland", "sway", "i3", "niri", "river", "bspwm", "dwm", "qtile", "awesome", "xmonad"].iter().any(|t| desktop.contains(t));
            window_buttons(if tiles { "close" } else { "all" })
        })
    };
    let lock = || KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut known = lock();
    match known.as_mut() {
        None => {
            let now = ask();
            *known = Some((Instant::now(), now.clone()));
            now
        }
        Some((at, buttons)) => {
            let buttons = buttons.clone();
            if at.elapsed() > Duration::from_secs(10) {
                *at = Instant::now();
                std::thread::spawn(move || {
                    let now = ask();
                    *lock() = Some((Instant::now(), now));
                });
            }
            buttons
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn desktop_buttons() -> WindowButtons {
    window_buttons("all")
}

/// Is the system in dark mode? macOS: AppleInterfaceStyle; Linux: GNOME/GTK colour scheme.
#[cfg(not(windows))]
pub fn system_dark() -> bool {
    static SLOT: Asked = std::sync::Mutex::new(None);
    if cfg!(target_os = "macos") {
        return cached_query(&SLOT, "defaults", &["read", "-g", "AppleInterfaceStyle"]).is_some_and(|v| v.contains("Dark")); // i18n-ignore: the system's own setting value
    }
    match cached_query(&SLOT, "gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]) {
        Some(v) if v.contains("dark") => true,
        Some(v) if v.contains("light") => false,
        _ => std::env::var("GTK_THEME").map(|t| t.to_lowercase().contains("dark")).unwrap_or(true),
    }
}

/// The system accent colour (macOS accent setting, GNOME 47+ accent-color).
#[cfg(not(windows))]
pub fn system_accent() -> Option<Color32> {
    static SLOT: Asked = std::sync::Mutex::new(None);
    if cfg!(target_os = "macos") {
        // -1 graphite, 0 red, 1 orange, 2 yellow, 3 green, 4 blue (default, key absent), 5 purple, 6 pink
        let v = cached_query(&SLOT, "defaults", &["read", "-g", "AppleAccentColor"]);
        let n: i32 = v.as_deref().and_then(|s| s.parse().ok()).unwrap_or(4);
        return Some(match n {
            -1 => Color32::from_rgb(0x8c, 0x8c, 0x8c),
            0 => Color32::from_rgb(0xff, 0x52, 0x57),
            1 => Color32::from_rgb(0xf7, 0x82, 0x1b),
            2 => Color32::from_rgb(0xff, 0xc6, 0x00),
            3 => Color32::from_rgb(0x62, 0xba, 0x46),
            5 => Color32::from_rgb(0xa5, 0x50, 0xa7),
            6 => Color32::from_rgb(0xf7, 0x4f, 0x9e),
            _ => Color32::from_rgb(0x00, 0x7a, 0xff),
        });
    }
    let v = cached_query(&SLOT, "gsettings", &["get", "org.gnome.desktop.interface", "accent-color"])?;
    Some(match v.trim_matches('\'') {
        "teal" => Color32::from_rgb(0x21, 0x90, 0xa4),
        "green" => Color32::from_rgb(0x3a, 0x94, 0x4a),
        "yellow" => Color32::from_rgb(0xc8, 0x88, 0x00),
        "orange" => Color32::from_rgb(0xed, 0x5b, 0x00),
        "red" => Color32::from_rgb(0xe6, 0x2d, 0x42),
        "pink" => Color32::from_rgb(0xd5, 0x61, 0x99),
        "purple" => Color32::from_rgb(0x91, 0x41, 0xac),
        "slate" => Color32::from_rgb(0x6f, 0x83, 0x96),
        "blue" => Color32::from_rgb(0x35, 0x84, 0xe4),
        _ => return None,
    })
}

/// Apply a palette to the app and egui's widgets.
pub fn apply(ctx: &egui::Context, p: Palette) {
    PAL.with(|c| c.set(p));
    // Left to follow the system, egui would swap in its own stock style whenever the system's mode differs from `p`.
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut style = (*ctx.global_style()).clone();
    let v = &mut style.visuals;
    *v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.extreme_bg_color = if !p.explorer { p.field } else if p.dark { Color32::from_rgb(0x14, 0x14, 0x16) } else { Color32::WHITE };
    // text fields
    if is_see_through() {
        v.extreme_bg_color = p.well;
    }
    v.faint_bg_color = if p.dark { Color32::from_rgb(0x20, 0x20, 0x23) } else { Color32::from_rgb(0xf0, 0xf0, 0xf3) };
    v.override_text_color = Some(p.text);
    // selected text is on the accent colour, in the colour of what's behind the text
    v.selection.bg_fill = p.accent;
    v.selection.stroke = egui::Stroke::new(1.0_f32, on_accent(p.dark));
    v.hyperlink_color = p.accent;
    v.window_stroke = egui::Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = egui::CornerRadius::same(8);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    v.window_shadow = if !p.explorer { egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: if p.dark { Color32::from_black_alpha(140) } else { Color32::from_rgba_unmultiplied(0x18, 0x1a, 0x22, 51) } } } else { egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 40 }) } };
    v.popup_shadow = v.window_shadow;
    for (w, fill) in [
        (&mut v.widgets.noninteractive, p.panel),
        (&mut v.widgets.inactive, p.control),
        (&mut v.widgets.hovered, p.hover),
        (&mut v.widgets.active, p.sel),
        (&mut v.widgets.open, p.hover),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.corner_radius = egui::CornerRadius::same(R_BUTTON());
        w.bg_stroke = egui::Stroke::NONE;
        w.fg_stroke.color = p.text;
    }
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.line);
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    // Explorer's look keeps the sizes it was measured with, which in light are egui's own
    if p.dark || !p.explorer {
        sizes(&mut style, p.explorer);
    } else {
        let own = egui::Style::default();
        (style.text_styles, style.spacing) = (own.text_styles, own.spacing);
    }
    let still = crate::motion::still();
    style.animation_time = match (p.explorer, still) {
        (true, false) => 0.2,
        (true, true) => 0.0,
        (false, _) => 0.09,
    };
    style.scroll_animation = if still { egui::style::ScrollAnimation::none() } else { Default::default() };
    ctx.set_global_style(style);
}

/// How large text is, and the room around things.
fn sizes(style: &mut egui::Style, explorer: bool) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(if explorer { 11.5 } else { 12.0 })),
        (TextStyle::Body, FontId::proportional(13.5)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Heading, FontId::proportional(if explorer { 18.0 } else { 16.0 })),
        (TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(if explorer { 8.0 } else { 12.0 }, 4.0);
    style.spacing.menu_margin = egui::Margin::same(if explorer { 6 } else { 8 });
    style.spacing.interact_size.y = 26.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;
    if !explorer {
        // there, but not the darkest line of the window
        style.spacing.scroll.dormant_handle_opacity = 0.35;
        style.spacing.scroll.active_handle_opacity = 0.35;
        style.spacing.scroll.interact_handle_opacity = 0.6;
    }
}

static BUNDLED_ICONS: AtomicBool = AtomicBool::new(false);

/// Everywhere but Windows, and on a Windows without its icon font, the app draws with the icons it
/// brings along. Test hook: DALERIS_TEST_BUNDLED_ICONS=1 shows them on Windows.
pub fn prefers_bundled_icons() -> bool {
    !cfg!(windows) || std::env::var_os("DALERIS_TEST_BUNDLED_ICONS").is_some()
}

pub fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, icon_family())
}

/// The solid icons that files and folders are drawn with.
pub fn file_icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("file-icons".into()))
}

/// The glyph to draw: a Segoe Fluent / MDL2 one on Windows, its counterpart from the bundled set elsewhere.
pub fn ic(glyph: &'static str) -> &'static str {
    use egui_phosphor::regular as ph;
    let glyph = match glyph {
        I_TURN_R => I_REDO,
        I_TURN_L => I_UNDO,
        I_PROPS => I_REPAIR,
        I_PATH => I_COPY,
        I_DOTFILE | I_ENDING | I_NEWFILE => I_FILE,
        g => g,
    };
    if !BUNDLED_ICONS.load(Ordering::Relaxed) {
        return glyph;
    }
    match glyph {
        I_LOCK => ph::LOCK_SIMPLE,
        I_BACK => ph::ARROW_LEFT,
        I_FWD => ph::ARROW_RIGHT,
        I_UP => ph::ARROW_UP,
        I_REFRESH => ph::ARROW_CLOCKWISE,
        I_SEARCH => ph::MAGNIFYING_GLASS,
        I_MINUS => ph::MINUS,
        I_ADD => ph::PLUS,
        I_CLOSE => ph::X,
        I_EJECT => ph::EJECT,
        I_PAUSE => ph::PAUSE,
        I_PLAY => ph::PLAY,
        I_VOLUME => ph::SPEAKER_HIGH,
        I_MUTE => ph::SPEAKER_X,
        I_COPY => ph::COPY,
        I_CUT => ph::SCISSORS,
        I_PASTE => ph::CLIPBOARD,
        I_RENAME => ph::PENCIL_SIMPLE,
        I_EDIT => ph::PENCIL_SIMPLE_LINE,
        I_DELETE => ph::TRASH,
        I_NEWFOLDER => ph::FOLDER_PLUS,
        I_SORT => ph::ARROWS_DOWN_UP,
        I_LIST => ph::LIST_BULLETS,
        I_GRID => ph::SQUARES_FOUR,
        I_EYE => ph::EYE,
        I_PANE => ph::SIDEBAR_SIMPLE,
        I_PANES => ph::COLUMNS,
        I_SHELF => ph::STACK,
        I_CLOUD => ph::CLOUD,
        I_DRIVE => ph::HARD_DRIVE,
        I_NETDRIVE => ph::HARD_DRIVES,
        I_HOME => ph::HOUSE,
        I_PIN => ph::PUSH_PIN,
        I_MORE => ph::DOTS_THREE,
        I_CHEV_R => ph::CARET_RIGHT,
        I_CHEV_D => ph::CARET_DOWN,
        I_TERMINAL => ph::TERMINAL_WINDOW,
        I_INFO => ph::INFO,
        I_FILTER => ph::FUNNEL,
        I_SETTINGS => ph::GEAR_SIX,
        I_CHECK => ph::CHECK,
        I_GRIP => ph::DOTS_SIX_VERTICAL,
        I_SAME => ph::EQUALS,
        I_CHEV_U => ph::CARET_UP,
        I_HIDE => ph::EYE_SLASH,
        I_MIN => ph::MINUS,
        I_MAX => ph::SQUARE,
        I_RESTORE => ph::COPY_SIMPLE,
        I_UNDO => ph::ARROW_COUNTER_CLOCKWISE,
        I_HISTORY => ph::CLOCK_COUNTER_CLOCKWISE,
        I_SAVE => ph::FLOPPY_DISK,
        I_KEYBOARD => ph::KEYBOARD,
        I_DOWNLOAD => ph::DOWNLOAD_SIMPLE,
        I_STOP => ph::STOP,
        I_CLEAR => ph::BROOM,
        I_WCLOSE => ph::X,
        I_PALETTE => ph::PALETTE,
        I_PICTURE => ph::IMAGE,
        I_NAVPANE => ph::SIDEBAR,
        I_MENU => ph::LIST,
        I_EXPLORER => ph::APP_WINDOW,
        I_FOLDER => ph::FOLDER,
        I_SHARE => ph::SHARE_FAT,
        I_PRINT => ph::PRINTER,
        I_STAR => ph::STAR,
        I_REDO => ph::ARROW_ARC_RIGHT,
        I_SEND => ph::PAPER_PLANE_RIGHT,
        I_CAST => ph::SCREENCAST,
        I_SHIELD => ph::SHIELD,
        I_PEOPLE => ph::USERS,
        I_LIBRARY => ph::BOOKS,
        I_LINK => ph::LINK,
        I_REPAIR => ph::WRENCH,
        I_OPENWITH => ph::APP_WINDOW,
        I_OPENFILE => ph::ARROW_SQUARE_OUT,
        I_BACKGROUND => ph::DESKTOP,
        I_ZIP => ph::FILE_ZIP,
        I_SHIELDUP => ph::SHIELD_CHECK,
        I_WEB => ph::GLOBE_SIMPLE,
        I_DOWN => ph::ARROW_DOWN,
        I_STASH => ph::ARCHIVE,
        I_FILE => ph::FILE,
        other => other,
    }
}

pub const I_LOCK: &str = "\u{E72E}";
pub const I_BACK: &str = "\u{E72B}";
pub const I_FWD: &str = "\u{E72A}";
pub const I_UP: &str = "\u{E74A}";
pub const I_REFRESH: &str = "\u{E72C}";
pub const I_SEARCH: &str = "\u{E721}";
pub const I_MINUS: &str = "\u{E738}";
pub const I_ADD: &str = "\u{E710}";
pub const I_CLOSE: &str = "\u{E711}";
pub const I_EJECT: &str = "\u{F847}";
pub const I_PAUSE: &str = "\u{E769}";
pub const I_PLAY: &str = "\u{E768}";
pub const I_VOLUME: &str = "\u{E767}";
pub const I_MUTE: &str = "\u{E74F}";
pub const I_COPY: &str = "\u{E8C8}";
pub const I_CUT: &str = "\u{E8C6}";
pub const I_PASTE: &str = "\u{E77F}";
pub const I_RENAME: &str = "\u{E8AC}";
/// a pencil: something is being written
pub const I_EDIT: &str = "\u{E70F}";
pub const I_DELETE: &str = "\u{E74D}";
pub const I_NEWFOLDER: &str = "\u{E8F4}";
pub const I_SORT: &str = "\u{E8CB}";
pub const I_LIST: &str = "\u{E8FD}";
pub const I_GRID: &str = "\u{F0E2}";
pub const I_EYE: &str = "\u{E7B3}";
pub const I_PANE: &str = "\u{E8A0}";
pub const I_PANES: &str = "\u{E89A}";
pub const I_SHELF: &str = "\u{E81E}";
pub const I_CLOUD: &str = "\u{E753}";
pub const I_DRIVE: &str = "\u{EDA2}";
pub const I_NETDRIVE: &str = "\u{E8CE}";
pub const I_HOME: &str = "\u{E80F}";
pub const I_PIN: &str = "\u{E718}";
pub const I_MORE: &str = "\u{E712}";
pub const I_CHEV_R: &str = "\u{E76C}";
pub const I_CHEV_D: &str = "\u{E70D}";
pub const I_TERMINAL: &str = "\u{E756}";
pub const I_INFO: &str = "\u{E946}";
pub const I_FILTER: &str = "\u{E71C}";
pub const I_SETTINGS: &str = "\u{E713}";
pub const I_CHECK: &str = "\u{E73E}";
pub const I_GRIP: &str = "\u{E76F}";
pub const I_CHEV_U: &str = "\u{E70E}";
pub const I_HIDE: &str = "\u{ED1A}";
pub const I_MIN: &str = "\u{E921}";
pub const I_MAX: &str = "\u{E922}";
pub const I_HISTORY: &str = "\u{E81C}";
pub const I_SAVE: &str = "\u{E74E}";
pub const I_KEYBOARD: &str = "\u{E765}";
pub const I_DOWNLOAD: &str = "\u{E896}";
pub const I_STOP: &str = "\u{E71A}";
/// a broom: what's over with goes from a list
pub const I_CLEAR: &str = "\u{EA99}";
/// the same thing several times over
pub const I_SAME: &str = "\u{E94E}";
/// back to how it was
pub const I_UNDO: &str = "\u{E7A7}";
pub const I_RESTORE: &str = "\u{E923}";
pub const I_WCLOSE: &str = "\u{E8BB}";
pub const I_PALETTE: &str = "\u{E790}";
pub const I_PICTURE: &str = "\u{E8B9}";
pub const I_NAVPANE: &str = "\u{E700}";
pub const I_MENU: &str = "\u{EA37}";
/// File Explorer's own window, for the page that stands in for it
pub const I_EXPLORER: &str = "\u{EC50}";
pub const I_FOLDER: &str = "\u{E8B7}";
// for what Windows and its apps add to the right-click menu without an icon
pub const I_SHARE: &str = "\u{E72D}";
pub const I_PRINT: &str = "\u{E749}";
pub const I_STAR: &str = "\u{E734}";
pub const I_REDO: &str = "\u{E7A6}";
// drawn in two colours of their own, see `command_icon`, and as another's sign where everything is in one
pub const I_TURN_R: &str = "turn-right";
pub const I_TURN_L: &str = "turn-left";
pub const I_PROPS: &str = "properties";
pub const I_PATH: &str = "path";
pub const I_DOTFILE: &str = "dotfile";
pub const I_NEWFILE: &str = "newfile";
pub const I_ENDING: &str = "ending";
pub const I_FILE: &str = "\u{E8A5}";
pub const I_SEND: &str = "\u{E724}";
pub const I_CAST: &str = "\u{EC15}";
pub const I_SHIELD: &str = "\u{EA18}";
pub const I_PEOPLE: &str = "\u{E716}";
pub const I_LIBRARY: &str = "\u{E8F1}";
pub const I_LINK: &str = "\u{E71B}";
pub const I_REPAIR: &str = "\u{E90F}";
pub const I_OPENFILE: &str = "\u{E8E5}";
pub const I_OPENWITH: &str = "\u{E7AC}";
pub const I_BACKGROUND: &str = "\u{E771}";
pub const I_ZIP: &str = "\u{F012}";
pub const I_SHIELDUP: &str = "\u{E7EF}";
pub const I_WEB: &str = "\u{E774}";
pub const I_DOWN: &str = "\u{E74B}";
/// Git's branches. Windows's fonts have none, so it's the bundled set's everywhere
pub const I_BRANCH: &str = egui_phosphor::regular::GIT_BRANCH;
/// changes put aside
pub const I_STASH: &str = "\u{E7B8}";

/// How far down a font's letters go, as a part of their size, so that capitals are in the middle of their line, and with
/// `icon`, one that's as high as it's wide, so that icons are. A line leaves room for accents above and tails below,
/// each font its own, so text beside an icon was up to a pixel or two off, and by another amount in every font.
fn middle_offset(font: &[u8], index: u32, icon: Option<&str>) -> Option<f32> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::MetadataProvider;
    let f = skrifa::FontRef::from_index(font, index).ok()?;
    let (size, at) = (Size::unscaled(), LocationRef::default());
    let m = f.metrics(size, at);
    // above the baseline: the middle of what's drawn, and of the line
    let drawn = match icon {
        Some(i) => {
            let b = f.glyph_metrics(size, at).bounds(f.charmap().map(i.chars().next()?)?)?;
            (b.y_min + b.y_max) / 2.0
        }
        None => m.cap_height.filter(|c| *c > 0.0).unwrap_or(m.units_per_em as f32 * 0.7) / 2.0,
    };
    let line = (m.ascent + m.descent - m.leading) / 2.0;
    Some((drawn - line) / m.units_per_em as f32)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // the system's own UI fonts: Segoe (Windows), SF/Helvetica (macOS), Noto/Cantarell/Ubuntu/DejaVu (Linux)
    let fdir = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts"); // i18n-ignore: Windows's fonts folder
    let load = |names: &[&str]| -> Option<Vec<u8>> {
        names.iter().find_map(|n| {
            let p = std::path::Path::new(n);
            std::fs::read(if p.is_absolute() { p.to_path_buf() } else { fdir.join(n) }).ok()
        })
    };
    let ui_fonts: &[&str] = if cfg!(windows) {
        &["segoeui.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc", "/Library/Fonts/Arial Unicode.ttf"] // i18n-ignore: font file paths
    } else {
        &[
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        ]
    };
    let mono_fonts: &[&str] = if cfg!(windows) {
        &["consola.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"]
    } else {
        &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/usr/share/fonts/TTF/DejaVuSansMono.ttf", "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf"]
    };
    let symbol_fonts: &[&str] = if cfg!(windows) {
        &["seguisym.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/Apple Symbols.ttf"] // i18n-ignore: font file paths
    } else {
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"]
    };

    if let Some(b) = load(ui_fonts) {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if let Some(b) = load(mono_fonts) {
        fonts.font_data.insert("consolas".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "consolas".into());
    }
    if let Some(b) = load(symbol_fonts) {
        fonts.font_data.insert("segsym".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.entry(FontFamily::Proportional).or_default().push("segsym".into());
    }
    let segoe = if prefers_bundled_icons() { None } else { load(&["SegoeIcons.ttf", "segmdl2.ttf"]) };
    let bundled = segoe.is_none();
    BUNDLED_ICONS.store(bundled, Ordering::Relaxed);
    let icons = segoe.map(FontData::from_owned).unwrap_or_else(|| FontData::from_static(egui_phosphor::Variant::Regular.font_bytes()));
    fonts.font_data.insert("icons".into(), Arc::new(icons));
    fonts.font_data.insert("file-icons".into(), Arc::new(FontData::from_static(egui_phosphor::Variant::Fill.font_bytes())));
    let mut fam = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    // The bundled fonts have blank lowercase letters that would hide the text next to an icon, so they
    // go after the text fonts, but before the emoji fonts that use the same private character codes.
    let at = if bundled { fam.iter().position(|f| f == "NotoEmoji-Regular").unwrap_or(fam.len()) } else { 0 };
    fam.insert(at, "icons".to_string());
    let mut with_own = fam.clone();
    if !bundled {
        // for the few that Windows's font hasn't got
        with_own.insert(with_own.iter().position(|f| f == "NotoEmoji-Regular").unwrap_or(with_own.len()), "file-icons".to_string());
    }
    fonts.families.insert(icon_family(), with_own);
    fam[at] = "file-icons".to_string();
    fonts.families.insert(FontFamily::Name("file-icons".into()), fam);
    for (name, data) in &mut fonts.font_data {
        let icon = matches!(name.as_str(), "icons" | "file-icons").then_some(ic(I_SETTINGS));
        if let Some(by) = middle_offset((*data.font).as_ref(), data.index, icon) {
            let data = Arc::make_mut(data);
            data.tweak.y_offset_factor = by;
        }
    }
    ctx.set_fonts(fonts);
    ctx.add_widget_theme(FieldStyle);
    // two clicks make a double-click as Windows has it set, which also decides when a click on a selected name renames it
    #[cfg(windows)]
    ctx.options_mut(|o| o.input_options.max_double_click_delay = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as f64 / 1000.0);

    apply(ctx, pal());
}

// ---------------------------------------------------------------- logo

/// The logos someone can choose from, as the settings file calls them, with their names. `assets/logos/build.sh` makes the
/// files the installers and Windows use from the same drawings.
pub const LOGOS: [(&str, &str); 2] = [("tempo", tx("Tempo")), ("tabs", tx("Two tabs"))];

/// The place in `LOGOS` of the one in use.
static LOGO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_logo(id: &str) {
    LOGO.store(LOGOS.iter().position(|(l, _)| *l == id).unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
}

pub fn logo() -> usize {
    LOGO.load(std::sync::atomic::Ordering::Relaxed)
}

fn logo_svg(which: usize, side: u32) -> &'static str {
    use daleris_integration::by_build;
    // the simpler drawings for small sizes, as in the icon packs
    match (which, side <= 24) {
        (0, false) => by_build!(include_str!("../assets/logos/tempo.svg"), include_str!("../assets/nightly/tempo.svg")),
        (0, true) => by_build!(include_str!("../assets/logos/tempo-small.svg"), include_str!("../assets/nightly/tempo-small.svg")),
        (_, false) => by_build!(include_str!("../assets/logos/tabs.svg"), include_str!("../assets/nightly/tabs.svg")),
        (_, true) => by_build!(include_str!("../assets/logos/tabs-small.svg"), include_str!("../assets/nightly/tabs-small.svg")),
    }
}

/// How every SVG is read: pictures in it stay out, as the library would read any file they name.
pub fn svg_options() -> resvg::usvg::Options<'static> {
    let image_href_resolver = resvg::usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) };
    resvg::usvg::Options { image_href_resolver, ..Default::default() }
}

/// An SVG drawn at `side` pixels square, as premultiplied RGBA.
pub fn render_svg(svg: &str, side: u32) -> Option<egui::ColorImage> {
    render_tree(&resvg::usvg::Tree::from_str(svg, &svg_options()).ok()?, side)
}

pub fn render_tree(tree: &resvg::usvg::Tree, side: u32) -> Option<egui::ColorImage> {
    use resvg::tiny_skia;
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let size = tree.size();
    let scale = side as f32 / size.width().max(size.height());
    let offset = |length: f32| (side as f32 - length * scale) / 2.0;
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, offset(size.width()), offset(size.height()));
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([side as usize, side as usize], pixmap.data()))
}

/// The logo in use, at exactly the pixels it's shown at.
pub fn paint_logo(p: &egui::Painter, r: egui::Rect) {
    paint_one_logo(p, r, logo());
}

/// The logo at a place in `LOGOS`.
pub fn paint_one_logo(p: &egui::Painter, r: egui::Rect, which: usize) {
    let ctx = p.ctx();
    let ppp = ctx.pixels_per_point();
    let side = (r.width() * ppp).round().clamp(8.0, 512.0) as u32;
    let id = egui::Id::unique(("logo", which, side));
    let tex = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).or_else(|| {
        let tex = ctx.load_texture("logo", render_svg(logo_svg(which, side), side)?, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        Some(tex)
    });
    let Some(tex) = tex else { return };
    let at = egui::pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp);
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    p.image(tex.id(), egui::Rect::from_min_size(at, egui::Vec2::splat(side as f32 / ppp)), uv, Color32::WHITE);
}

/// The logo in use for a window's icon.
pub fn logo_icon() -> egui::IconData {
    const SIDE: u32 = 64;
    let rgba = render_svg(logo_svg(logo(), SIDE), SIDE).map(|i| i.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect());
    egui::IconData { rgba: rgba.unwrap_or_else(|| vec![0; (SIDE * SIDE * 4) as usize]), width: SIDE, height: SIDE }
}

#[cfg(test)]
mod logo_tests {
    use super::*;

    #[test]
    fn both_logos_draw_at_every_size() {
        for which in 0..LOGOS.len() {
            for side in [16, 18, 24, 32, 64, 256] {
                let i = render_svg(logo_svg(which, side), side).expect("draws");
                let drawn = i.pixels.iter().filter(|p| p.a() > 0).count() as u32;
                assert!(drawn > side * side / 3, "{which} at {side}: {drawn} pixels");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_background_can_be_seen_through() {
        let (p, thin) = (Palette::explorer(true, ACCENTS[0].1), Palette::explorer(true, ACCENTS[0].1).see_through(0.5));
        assert!([thin.behind, thin.back, thin.chrome, thin.top, thin.ribbon, thin.side, thin.status, thin.field, thin.code_bg, thin.card, thin.control, thin.well, thin.hover, thin.row_hover, thin.row_sel].iter().all(|c| !c.is_opaque()));
        assert_eq!([thin.bg, thin.panel, thin.raised, thin.text], [p.bg, p.panel, p.raised, p.text]);
        for p in [Palette::new(true, ACCENTS[0].1), Palette::new(false, ACCENTS[0].2), p, Palette::explorer(false, ACCENTS[0].2)] {
            for wanted in [p.row_sel, p.row_cursor, p.row_hover] {
                let v = veil(p.bg, wanted);
                for (c, u, w) in [(v.r(), p.bg.r(), wanted.r()), (v.g(), p.bg.g(), wanted.g()), (v.b(), p.bg.b(), wanted.b())] {
                    assert!((f32::from(c) + f32::from(u) * (1.0 - f32::from(v.a()) / 255.0) - f32::from(w)).abs() < 2.0, "{v:?} for {wanted:?}");
                }
                assert!(v.a() < 130, "{v:?} still lets through");
            }
        }
    }

    #[test]
    fn everything_can_be_read_in_daleriss_own_look() {
        let light = |c: Color32| {
            let part = |v: u8| { let v = f32::from(v) / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b()) + 0.05
        };
        let contrast = |a, b| { let (a, b) = (light(a), light(b)); if a > b { a / b } else { b / a } };
        PAL.with(|c| c.set(Palette::new(true, ACCENTS[0].1)));
        for dark in [false, true] {
            for (_, on_dark, on_light) in ACCENTS {
                let accent = if dark { on_dark } else { on_light };
                let p = Palette::new(dark, accent);
                for under in [p.bg, p.panel, p.chrome, p.raised, p.field, p.row_hover, p.side_hover] {
                    for (name, c) in [("text", p.text), ("dim", p.dim), ("faint", p.faint), ("warn", p.warn), ("caution", p.caution)] {
                        assert!(contrast(c, under) >= 4.5, "{name} on {under:?}, dark: {dark}, {}", contrast(c, under));
                    }
                }
                for under in [p.sel, p.side_sel] {
                    assert!(contrast(p.text, under) >= 4.5 && contrast(p.dim, under) >= 4.4, "chosen, dark: {dark}");
                }
                assert!(contrast(on_accent(dark), accent) >= 4.5, "{accent:?}, dark: {dark}: {}", contrast(on_accent(dark), accent));
            }
        }
    }

    #[test]
    fn letters_and_icons_are_in_the_middle_of_their_line() {
        let ctx = egui::Context::default();
        install(&ctx);
        // fine enough that rounding to pixels doesn't hide it
        ctx.set_pixels_per_point(8.0);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let mut off = Vec::new();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            for size in [12.0, 13.5, 14.0, 20.0, 40.0] {
                // on their own, and an icon and a word in one line as buttons have them
                for (font, text) in [(FontId::proportional(size), "H".to_string()), (icon_font(size), ic(I_SETTINGS).to_string()), (icon_font(size), format!("{}  H", ic(I_SETTINGS)))] {
                    let g = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), font, Color32::WHITE));
                    let row = &g.rows[0];
                    for c in row.glyphs.iter().filter(|c| c.uv_rect.size.y > 0.0) {
                        let middle = c.pos.y + c.uv_rect.offset.y + c.uv_rect.size.y / 2.0;
                        let by = middle - row.size.y / 2.0;
                        if by.abs() > 0.02 * size + 0.1 {
                            off.push(format!("{:?} at {size} in {text:?}: {by:.2}", c.chr));
                        }
                    }
                }
            }
        });
        out.textures_delta.clear();
        assert!(off.is_empty(), "off the middle: {off:#?}");
    }

    #[cfg(not(windows))]
    #[test]
    fn the_desktop_is_only_asked_again_once_a_setting_was_written() {
        use std::time::{Duration, SystemTime};
        let (then, later) = (SystemTime::UNIX_EPOCH, SystemTime::now());
        let after = |secs, was, now| still_true(Duration::from_secs(secs), was, || now);
        assert!(after(5, None, None) && after(5, Some(then), Some(later)));
        assert!(after(60, Some(then), Some(then)), "nothing was written");
        assert!(!after(60, Some(then), Some(later)));
        assert!(!after(60, None, None), "without the file it's asked every ten seconds");
        assert!(!after(600, Some(then), Some(then)), "and now and then all the same");
    }

    #[test]
    fn the_desktops_buttons_are_read_with_their_side_and_order() {
        use WindowButton::*;
        assert_eq!(button_layout("'appmenu:close'\n"), Some((vec![], vec![Close])));
        assert_eq!(button_layout("'close,minimize,maximize:menu'"), Some((vec![Close, Minimize, Maximize], vec![])));
        assert_eq!(button_layout("'icon:minimize,maximize,close'"), Some((vec![], vec![Minimize, Maximize, Close])));
        assert_eq!(button_layout("':'"), Some((vec![], vec![])));
        assert_eq!(button_layout("No such schema"), None);
    }
}
