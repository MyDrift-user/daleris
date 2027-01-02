//! The pictures in Settings: small windows to choose a look from, and the title bar, the file list and the search box
//! as they come out of the switches below them. Drawn with the app's own colours and icons, so they're never out of date.

use super::*;
use crate::theme::{WindowButton, WindowButtons};

/// What a small window shows.
#[derive(Clone)]
pub(super) struct Mini {
    pub palette: Palette,
    /// tabs in one window, or a second window behind it
    pub tabs: bool,
    /// the system's own buttons on macOS, see `mac_buttons`
    pub dots: bool,
    pub buttons: WindowButtons,
}

/// Whether the window has macOS's three dots: with the system's title bar there. Daleris's own has its buttons on the
/// right everywhere.
pub(super) fn mac_buttons(title_custom: bool) -> bool {
    cfg!(target_os = "macos") && !title_custom
}

/// A window's buttons: three dots on the left, or three marks on the right.
fn window_buttons(p: &egui::Painter, bar: Rect, s: f32, col: Color32, dots: bool, buttons: &WindowButtons) {
    if dots {
        for (n, c) in [0xff5f57_u32, 0xfebc2e, 0x28c840].into_iter().enumerate() {
            p.circle_filled(bar.left_center() + vec2((8.0 + 8.0 * n as f32) * s, 0.0), 2.6 * s, Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
        }
        return;
    }
    let st = Stroke::new((1.1 * s).max(0.8), col);
    let y = bar.center().y;
    let d = 2.2 * s;
    let draw = |b: &WindowButton, x: f32| match b {
        WindowButton::Minimize => {
            p.line_segment([pos2(x - d, y), pos2(x + d, y)], st);
        }
        WindowButton::Maximize => {
            p.rect_stroke(Rect::from_center_size(pos2(x, y), vec2(2.0 * d, 2.0 * d)), CornerRadius::ZERO, st, StrokeKind::Middle);
        }
        WindowButton::Close => {
            p.line_segment([pos2(x - d, y - d), pos2(x + d, y + d)], st);
            p.line_segment([pos2(x - d, y + d), pos2(x + d, y - d)], st);
        }
    };
    let step = 10.0 * s;
    buttons.0.iter().enumerate().for_each(|(n, b)| draw(b, bar.left() + 9.0 * s + step * n as f32));
    buttons.1.iter().rev().enumerate().for_each(|(n, b)| draw(b, bar.right() - 9.0 * s - step * n as f32));
}

/// A window drawn small in `r`: its bar with tabs, the sidebar and a list with one row chosen.
pub(super) fn window(p: &egui::Painter, r: Rect, m: Mini) {
    let c = m.palette;
    if !c.explorer {
        return own_window(p, r, m);
    }
    let s = r.width() / 178.0;
    let round = |v: f32| CornerRadius::same((v * s).round().max(2.0) as u8);
    p.rect_filled(r, round(6.0), c.bg);
    let bar_h = 18.0 * s;
    let bar = Rect::from_min_size(r.min, vec2(r.width(), bar_h));
    let top = round(6.0).nw;
    p.rect_filled(bar, CornerRadius { nw: top, ne: top, sw: 0, se: 0 }, c.chrome);
    let first = r.left() + if m.dots { 34.0 } else if m.buttons.0.is_empty() { 6.0 } else { 6.0 + 10.0 * m.buttons.0.len() as f32 } * s;
    if m.tabs {
        for n in 0..3 {
            let t = Rect::from_min_size(pos2(first + 36.0 * s * n as f32, r.top() + 5.0 * s), vec2(33.0 * s, 13.0 * s));
            if n == 0 {
                p.rect_filled(t, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, if c.top.is_opaque() { c.top } else { c.panel });
            }
            p.rect_filled(Rect::from_center_size(t.center(), vec2(20.0 * s, 3.5 * s)), round(2.0), if n == 0 { c.dim } else { c.faint });
        }
    } else {
        p.rect_filled(Rect::from_min_size(pos2(first, bar.center().y - 2.0 * s), vec2(40.0 * s, 4.0 * s)), round(2.0), c.dim);
    }
    window_buttons(p, bar, s, c.dim, m.dots, &m.buttons);
    let side = Rect::from_min_max(pos2(r.left(), bar.bottom()), pos2(r.left() + 46.0 * s, r.bottom()));
    p.rect_filled(side, CornerRadius { nw: 0, ne: 0, sw: top, se: 0 }, c.side);
    if c.explorer {
        p.vline(side.right(), side.y_range(), Stroke::new(1.0_f32, c.line));
        p.hline(r.x_range(), bar.bottom(), Stroke::new(1.0_f32, c.line));
    }
    // tighter rows for Explorer's look, which has them
    let (step, rows) = if c.explorer { (11.0, 6) } else { (15.0, 5) };
    for i in 0..rows {
        let y = bar.bottom() + (10.0 + i as f32 * step) * s;
        if y + 6.0 * s > r.bottom() {
            break;
        }
        let row = Rect::from_min_max(pos2(side.right() + 6.0 * s, y - 5.0 * s), pos2(r.right() - 6.0 * s, y + 5.0 * s));
        if i == 1 {
            p.rect_filled(row, round(2.0), c.row_sel);
        }
        p.rect_filled(Rect::from_center_size(pos2(row.left() + 6.0 * s, y), vec2(6.0 * s, 6.0 * s)), round(1.0), if i < 2 { c.accent } else { c.faint });
        let w = [44.0, 58.0, 36.0, 50.0, 40.0, 54.0][i] * s;
        p.rect_filled(Rect::from_min_size(pos2(row.left() + 14.0 * s, y - 1.75 * s), vec2(w, 3.5 * s)), round(2.0), c.dim);
        let w = [24.0, 28.0, 20.0, 26.0, 22.0, 26.0][i] * s;
        p.rect_filled(Rect::from_min_size(pos2(side.left() + 8.0 * s, y - 1.75 * s), vec2(w, 3.5 * s)), round(2.0), c.faint);
    }
    p.rect_stroke(r, round(6.0), Stroke::new(1.0_f32, c.line), StrokeKind::Inside);
}

/// The same in Daleris's own shapes: the tab, its bar and its list as one sheet, and the sidebar as one beside it.
fn own_window(p: &egui::Painter, r: Rect, m: Mini) {
    let c = m.palette;
    let s = r.width() / 200.0;
    let px = |v: f32| v * s;
    let round = |v: f32| CornerRadius::same(px(v).round().max(1.0) as u8);
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(r.min + vec2(px(x), px(y)), vec2(px(w), px(h)));
    let solid = |colour: Color32, instead: Color32| if colour.is_opaque() { colour } else { instead };
    // the whole of it, also of a window one can see through
    let (ground, sheet, side) = (solid(c.chrome, c.track), solid(c.top, c.bg), solid(c.side, c.panel));
    let (w, h) = (200.0, r.height() / s);
    p.rect_filled(r, CornerRadius::same(8), ground);
    let strip = at(0.0, 0.0, w, 14.0);
    let first = if m.dots { 34.0 } else { 20.0 + 10.0 * m.buttons.0.len() as f32 };
    let word = |p: &egui::Painter, x: f32, y: f32, w: f32, col: Color32| p.rect_filled(at(x, y - 2.0, w, 4.0), round(2.0), col);
    if m.tabs {
        p.rect_filled(at(first, 5.0, 40.0, 10.0), CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, sheet);
        word(p, first + 9.0, 10.0, 22.0, c.dim);
        word(p, first + 54.0, 10.0, 22.0, c.off);
    } else {
        word(p, first, 9.0, 40.0, c.dim);
    }
    window_buttons(p, strip, s, c.dim, m.dots, &m.buttons);
    // the bars, the list, and what's between them and the sidebar
    p.rect_filled(at(4.0, 15.0, w - 8.0, 15.0), round(5.0), sheet);
    p.rect_filled(at(52.0, 22.0, w - 56.0, h - 26.0), round(5.0), sheet);
    p.rect_filled(at(34.0, 19.0, 108.0, 7.0), round(3.5), solid(c.field, ground));
    p.rect_filled(at(146.0, 19.0, 44.0, 7.0), round(3.5), solid(c.field, ground));
    p.rect_filled(at(4.0, 34.0, 44.0, h - 38.0), round(5.0), side);
    for i in 0..5 {
        let y = 42.0 + 11.0 * i as f32;
        if y + 6.0 > h - 4.0 {
            break;
        }
        if i == 1 {
            p.rect_filled(at(8.0, y - 5.0, 36.0, 10.0), round(3.0), c.side_sel);
        }
        if i == 2 {
            p.rect_filled(at(55.0, y - 5.5, w - 62.0, 11.0), round(3.0), c.row_sel);
        }
        if i < 4 {
            word(p, 14.0, y, [26.0, 22.0, 28.0, 18.0][i], if i == 1 { c.dim } else { c.off });
        }
        p.rect_filled(at(62.0, y - 3.0, 6.0, 6.0), round(1.0), if i < 3 { c.accent } else { c.off });
        word(p, 75.0, y, [44.0, 34.0, 58.0, 36.0, 50.0][i], c.dim);
    }
    if !c.dark {
        p.rect_stroke(r, CornerRadius::same(8), Stroke::new(1.0_f32, c.line), StrokeKind::Inside);
    }
}

/// A screen with Daleris on it, and the window for file transfers at `place`, one of `policy::PLACES`; with `bar`,
/// Daleris's status bar shows them too.
pub(super) fn screen(p: &egui::Painter, r: Rect, place: &str, bar: bool) {
    let s = r.width() / 178.0;
    let c = pal();
    p.rect_filled(r, CornerRadius::same(5), CONTROL());
    p.rect_stroke(r, CornerRadius::same(5), edge(), StrokeKind::Inside);
    let own = Rect::from_center_size(r.center(), r.size() * vec2(0.62, 0.66));
    p.rect_filled(own, CornerRadius::same(3), c.bg);
    p.rect_filled(Rect::from_min_size(own.min, vec2(own.width(), 9.0 * s)), CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, c.panel);
    let status = Rect::from_min_max(pos2(own.left(), own.bottom() - 9.0 * s), own.max);
    p.rect_filled(status, CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, c.panel);
    if bar {
        let line = Rect::from_min_size(pos2(status.left() + 5.0 * s, status.center().y - 1.5 * s), vec2(34.0 * s, 3.0 * s));
        p.rect_filled(line, CornerRadius::same(2), TRACK());
        p.rect_filled(line.with_max_x(line.left() + line.width() * 0.6), CornerRadius::same(2), ACCENT());
    }
    p.rect_stroke(own, CornerRadius::same(3), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
    let (size, gap) = (vec2(52.0, 24.0) * s, 6.0 * s);
    let min = match place {
        "top_left" => r.min + vec2(gap, gap),
        "top_right" => pos2(r.right() - gap - size.x, r.top() + gap),
        "bottom_left" => pos2(r.left() + gap, r.bottom() - gap - size.y),
        "bottom_right" => r.max - vec2(gap, gap) - size,
        "float" => r.center() - size / 2.0,
        _ => return,
    };
    let w = Rect::from_min_size(min, size);
    p.rect_filled(w, CornerRadius::same(3), PANEL());
    p.rect_stroke(w, CornerRadius::same(3), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(w.min + vec2(5.0, 6.0) * s, vec2(26.0, 3.0) * s), CornerRadius::same(1), DIM());
    let line = Rect::from_min_size(w.min + vec2(5.0, 14.0) * s, vec2(42.0, 4.0) * s);
    p.rect_filled(line, CornerRadius::same(1), LINE());
    p.rect_filled(line.with_max_x(line.left() + line.width() * 0.6), CornerRadius::same(1), ACCENT());
}

impl App {
    /// The top of the window as the switches below have it: the system's title bar or Daleris's, with what's in it.
    pub(super) fn title_preview(&self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
        let p = ui.painter_at(r);
        let s = &self.settings;
        // with Mica the bar itself is see-through: here the colour it's laid over
        let clear = crate::theme::is_see_through();
        let (chrome, front_col) = if clear { (WELL(), TOP()) } else { (s.colours().chrome, s.colours().top.to_opaque()) };
        p.rect_filled(r, CornerRadius::same(R_CARD()), chrome);
        let mut strip = Rect::from_min_size(r.min, vec2(r.width(), 40.0));
        let buttons = crate::theme::window_buttons(&s.window_buttons);
        if !s.title_custom {
            // the system's own bar, with the tabs in a row under it
            let bar = Rect::from_min_size(r.min, vec2(r.width(), 28.0));
            window_buttons(&p, bar, 1.7, DIM(), mac_buttons(false), &buttons);
            let at = if cfg!(target_os = "windows") { (bar.left() + 12.0, Align2::LEFT_CENTER) } else { (bar.center().x, Align2::CENTER_CENTER) };
            p.text(pos2(at.0, bar.center().y), at.1, daleris_integration::app::NAME, FontId::proportional(12.0), DIM()); // i18n-ignore: the app's name
            strip = strip.translate(vec2(0.0, 24.0));
        }
        let mut x = strip.left() + 10.0 + if s.title_custom { 17.0 * buttons.0.len() as f32 } else { 0.0 };
        if s.title_custom && s.title_logo {
            paint_logo(&p, Rect::from_center_size(pos2(x + 11.0, strip.center().y), vec2(18.0, 18.0)));
            x += 28.0;
        }
        if s.title_custom && s.title_name {
            let g = p.text(pos2(x + 2.0, strip.center().y), Align2::LEFT_CENTER, daleris_integration::app::NAME, FontId::proportional(13.0), DIM()); // i18n-ignore: the app's name
            x = g.right() + 12.0;
        }
        let name = |p: &egui::Painter, r: Rect, text: &str, front: bool| {
            if front {
                p.rect_filled(r, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, front_col);
            }
            p.text(r.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(12.5), if front { TEXT() } else { DIM() });
        };
        let body = Rect::from_min_max(pos2(r.left(), strip.bottom()), r.max);
        p.rect_filled(body, CornerRadius { nw: 0, ne: 0, sw: R_CARD(), se: R_CARD() }, front_col);
        let first = Rect::from_min_size(pos2(x, strip.top() + 9.0), vec2(118.0, 31.0));
        name(&p, first, tr("Documents"), !s.no_tabs);
        if !s.no_tabs {
            name(&p, first.translate(vec2(120.0, 0.0)), tr("Downloads"), false);
        }
        let mut right = strip.right() - 8.0;
        // at the top of the strip on Windows, as in the real one
        let row = if cfg!(windows) && s.title_custom { Rect::from_min_size(strip.min, vec2(strip.width(), 30.0)) } else { strip };
        if s.title_custom {
            window_buttons(&p, row, 1.7, DIM(), false, &buttons);
            right -= 11.0 + 17.0 * buttons.1.len() as f32;
        }
        for g in s.title_glyphs().rev() {
            sign(&p, pos2(right - 14.0, if s.title_custom { row.center().y } else { first.center().y }), g, 14.0, DIM());
            right -= 26.0;
        }
        ui.painter().rect_stroke(r, CornerRadius::same(R_CARD()), if own() { Stroke::NONE } else { Stroke::new(1.0_f32, LINE()) }, StrokeKind::Inside);
    }

    /// A menu over some files, as it looks now.
    pub(super) fn menu_preview(&self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::same(R_CARD()), WELL());
        let col = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        for (n, c) in [0xf2b01e, 0x2f8f9d, 0xd9534f, 0x3f7fd9, 0x5aa469, 0x8a5fc7].into_iter().enumerate() {
            let y = r.top() + 16.0 + 20.0 * n as f32;
            p.rect_filled(Rect::from_center_size(pos2(r.left() + 26.0, y), vec2(14.0, 11.0)), CornerRadius::same(2), col(c));
            for (x, w) in [(42.0, 90.0 + (n * 37 % 60) as f32), (r.width() * 0.45, 96.0), (r.width() * 0.72, 40.0 + (n * 23 % 40) as f32)] {
                p.rect_filled(Rect::from_min_size(pos2(r.left() + x, y - 3.0), vec2(w, 6.0)), CornerRadius::same(3), if x < 50.0 { TEXT() } else { DIM() });
            }
        }
        p.rect_stroke(r, CornerRadius::same(R_CARD()), if own() { Stroke::NONE } else { Stroke::new(1.0_f32, LINE()) }, StrokeKind::Inside);
        let menu = Rect::from_center_size(r.center() - vec2(r.width() * 0.16, 0.0), vec2(212.0, 104.0));
        let look = glass::frame(&ui.ctx().global_style());
        if let Some(u) = glass::under(p.clone()) {
            u.lay(menu, look.corner_radius);
        }
        p.add(look.paint(menu.shrink2(look.total_margin().sum() / 2.0)));
        for (n, (glyph, name)) in [(I_OPENWITH, tr("Open with")), (I_COPY, tr("Copy")), (I_PROPS, tr("Properties"))].into_iter().enumerate() {
            let at = pos2(menu.left() + 24.0, menu.top() + 24.0 + 28.0 * n as f32);
            command(&p, at, glyph, 14.0, DIM(), true);
            p.text(at + vec2(18.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.5), TEXT());
        }
    }

    /// The search box with the buttons it has now.
    pub(super) fn search_preview(&self, ui: &mut Ui) {
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        let r = Rect::from_center_size(area.center(), vec2(area.width().min(380.0), 34.0));
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(by_look(6, 17)), by_look(CONTROL(), FIELD()));
        p.rect_stroke(r, CornerRadius::same(by_look(6, 17)), edge(), StrokeKind::Inside);
        let y = r.center().y;
        sign(p, pos2(r.left() + 17.0, y), I_SEARCH, 13.0, DIM());
        p.text(pos2(r.left() + 32.0, y), Align2::LEFT_CENTER, trf!("Search {place}", place = tr("Documents")), FontId::proportional(13.5), FAINT());
        let mut x = r.right() - 17.0;
        let mut slot = |show: bool| show.then(|| {
            x -= 27.0;
            x + 27.0
        });
        let lit = |at: egui::Pos2, on: bool| {
            if on {
                p.rect_filled(Rect::from_center_size(at, vec2(24.0, 24.0)), CornerRadius::same(4), SEL());
            }
            if on { ACCENT() } else { DIM() }
        };
        let s = &self.settings;
        if let Some(x) = slot(!s.search_hide_help) {
            p.text(pos2(x, y), Align2::CENTER_CENTER, "?", FontId::proportional(12.5), DIM());
        }
        if let Some(x) = slot(!s.search_hide_regex) {
            let c = lit(pos2(x, y), s.regex_search);
            p.text(pos2(x, y - 1.0), Align2::CENTER_CENTER, ".*", FontId::monospace(15.0), c);
        }
        if let Some(x) = slot(!s.search_hide_inside) {
            let at = pos2(x, y);
            let c = lit(at, s.search_inside);
            inside_sign(p, at, c);
        }
        if let Some(x) = slot(!s.search_hide_sub) {
            let at = pos2(x, y);
            let c = lit(at, s.nested_search);
            subfolders_sign(p, at, c);
        }
    }

    /// A few files as the switches below have them: what's hidden, how names end, sizes, sorting, row height, view and
    /// the preview pane.
    pub(super) fn list_preview(&mut self, ui: &mut Ui) {
        struct Sample {
            name: &'static str,
            dir: bool,
            size: u64,
            /// larger is newer
            age: u32,
            hidden: bool,
        }
        const KB: u64 = 1024;
        let f = |name, dir, size, age, hidden| Sample { name, dir, size, age, hidden };
        let mut files = vec![
            f(tr("Projects"), true, 734 * KB * KB, 3, false),
            f(tr("Holiday.jpg"), false, 3 * KB * KB, 5, false),
            f(tr("Report.pdf"), false, 412 * KB, 2, false),
            f(tr("notes.txt"), false, 2 * KB, 4, false),
            // hidden by its attribute on Windows, by its dot elsewhere
            f(if cfg!(windows) { "desktop.ini" } else { ".config" }, !cfg!(windows), 9 * KB, 1, true),
        ];
        if cfg!(windows) {
            files.push(f(".gitignore", false, KB, 1, false));
        }
        let s = &self.settings;
        files.retain(|x| (s.show_hidden || !x.hidden) && !(cfg!(windows) && s.hide_dotfiles && x.name.starts_with('.')));
        let ext = |x: &Sample| ext_of(x.name, x.dir);
        files.sort_by(|a, b| {
            let by = match s.sort_key {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Modified | SortKey::Created => a.age.cmp(&b.age),
                SortKey::Type | SortKey::Extension => ext(a).cmp(&ext(b)),
                SortKey::Size => a.size.cmp(&b.size),
            };
            let by = if s.sort_asc { by } else { by.reverse() };
            if s.dirs_first { b.dir.cmp(&a.dir).then(by) } else { by }
        });
        let (sizes, show_ext, icons, pane) = (s.folder_sizes, s.show_ext, s.view == View::Icons, s.show_preview);
        let (row_h, z) = (s.row_h(), s.zoom());

        // as tall as it gets, so the page under it stays where it is
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0 + 6.0 * 34.0), Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(R_CARD()), by_look(WELL(), pal().chrome));
        ui.painter().rect_stroke(r, CornerRadius::same(R_CARD()), if own() { Stroke::NONE } else { Stroke::new(1.0_f32, LINE()) }, StrokeKind::Inside);
        // the wheel works here as it does over the real files
        self.zoomed(ui, r);
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(r));
        inside.set_clip_rect(r.shrink(1.0).intersect(ui.clip_rect()));
        let ui = &mut inside;
        let mut list = r.shrink(6.0);
        if pane {
            let side = Rect::from_min_max(pos2(r.right() - (r.width() * 0.28).min(190.0), r.top() + 1.0), r.max - vec2(1.0, 1.0));
            list.max.x = side.left() - 6.0;
            if own() {
                // the sheets of the window, as far from each other as there
                ui.painter().rect_filled(side.shrink2(vec2(0.0, 7.0)).with_max_x(r.right() - 8.0), CornerRadius::same(8), SIDE());
                ui.painter().rect_filled(Rect::from_min_max(r.min + vec2(8.0, 8.0), pos2(side.left() - 8.0, r.bottom() - 8.0)), CornerRadius::same(8), BG());
                list = Rect::from_min_max(r.min + vec2(14.0, 12.0), pos2(side.left() - 14.0, r.bottom() - 10.0));
            } else {
                ui.painter().rect_filled(side, CornerRadius { nw: 0, ne: R_CARD() - 1, sw: 0, se: R_CARD() - 1 }, SIDE());
            }
            let side = side.shrink(14.0);
            self.draw_icon(ui, Rect::from_center_size(pos2(side.center().x, side.top() + 44.0), vec2(64.0, 64.0)), Path::new("x.jpg"), "jpg", false, 0);
            for (n, w) in [0.7, 0.45, 0.55].into_iter().enumerate() {
                ui.painter().rect_filled(Rect::from_min_size(pos2(side.left(), side.top() + 100.0 + 16.0 * n as f32), vec2(side.width() * w, 5.0)), CornerRadius::same(2), LINE());
            }
        } else if own() {
            ui.painter().rect_filled(r.shrink(8.0), CornerRadius::same(8), BG());
            list = r.shrink2(vec2(14.0, 11.0));
        }
        let shown = |x: &Sample| if show_ext || x.dir || x.name.starts_with('.') { x.name.to_string() } else { x.name.rsplit_once('.').map_or(x.name, |(n, _)| n).to_string() };
        let icon = |app: &mut App, ui: &Ui, at: Rect, x: &Sample| {
            let path = PathBuf::from(if x.dir { "/_sample/Projects".to_string() } else { format!("x.{}", ext(x)) }); // i18n-ignore: a name for the icon
            app.draw_icon(ui, at, &path, &ext(x), x.dir, if x.hidden { fsx::A_HIDDEN } else { 0 });
        };
        if icons {
            let (w, h) = list::tile_size(z);
            ui.set_clip_rect(list.expand2(vec2(0.0, 5.0)).intersect(ui.clip_rect()));
            let cols = (list.width() / w).floor().max(1.0) as usize;
            for (n, x) in files.iter().enumerate() {
                let c = Rect::from_min_size(list.min + vec2((n % cols) as f32 * w, (n / cols) as f32 * h), vec2(w, h));
                icon(self, ui, Rect::from_center_size(c.center_top() + vec2(0.0, 10.0 + 38.0 * z), vec2(61.0, 61.0) * z), x);
                let g = truncated(ui, &shown(x), FontId::proportional(12.5), TEXT(), w - 8.0);
                ui.painter().galley(pos2(c.center().x - g.size().x / 2.0, c.top() + 16.0 + 76.0 * z), g, TEXT());
            }
            return;
        }
        let narrow = list.width() < 330.0;
        let (size_x, date_x) = (list.right() - 8.0, list.right() - 84.0);
        let head = list.top() + 11.0;
        for (x, align, text, skip) in [(list.left() + 8.0, Align2::LEFT_CENTER, tr("Name"), false), (date_x, Align2::RIGHT_CENTER, tr("Date modified"), narrow), (size_x, Align2::RIGHT_CENTER, tr("Size"), false)] {
            if !skip {
                ui.painter().text(pos2(x, head), align, text, FontId::proportional(11.5), DIM());
            }
        }
        if !own() {
            ui.painter().hline(list.x_range(), list.top() + 22.0, Stroke::new(1.0_f32, LINE()));
        }
        for (n, x) in files.iter().enumerate() {
            let row = Rect::from_min_size(pos2(list.left(), list.top() + 25.0 + n as f32 * row_h), vec2(list.width(), row_h));
            let y = row.center().y;
            icon(self, ui, Rect::from_center_size(pos2(row.left() + 18.0 * z, y), vec2(18.0, 18.0) * z), x);
            let g = truncated(ui, &shown(x), FontId::proportional(13.0 * z), if x.hidden { DIM() } else { TEXT() }, date_x - row.left() - 150.0 + if narrow { 80.0 } else { 0.0 });
            ui.painter().galley(pos2(row.left() + 36.0 * z, y - g.size().y / 2.0), g, TEXT());
            if !narrow {
                ui.painter().text(pos2(date_x, y), Align2::RIGHT_CENTER, format!("2026-11-0{}", x.age), FontId::proportional(11.5 * z), FAINT());
            }
            if !x.dir || sizes {
                ui.painter().text(pos2(size_x, y), Align2::RIGHT_CENTER, crate::util::fmt_size(x.size), FontId::proportional(11.5 * z), FAINT());
            }
        }
    }
}

/// The search box's sign for the text of files: a page with lines on it.
pub(super) fn inside_sign(p: &egui::Painter, at: egui::Pos2, col: Color32) {
    let s = Stroke::new(1.3_f32, col);
    p.rect_stroke(Rect::from_center_size(at, vec2(11.0, 14.0)), CornerRadius::same(2), s, StrokeKind::Middle);
    // the lines are written
    let go = live::pose(p.ctx(), "inside", false).map_or(0.0, |p| p.out());
    for (y, to, less, more) in [(-3.0, 2.8, 0.8, 0.0), (0.0, 2.8, 2.4, 0.0), (3.0, 0.5, 2.0, 2.3)] {
        let to = to + if go < 0.0 { less * go } else { more * go };
        p.line_segment([at + vec2(-2.8, y), at + vec2(to, y)], Stroke::new(1.1_f32, col));
    }
}

/// The search box's sign for subfolders: a folder with a branch below it.
pub(super) fn subfolders_sign(p: &egui::Painter, at: egui::Pos2, col: Color32) {
    p.text(at + vec2(1.5, -2.5), Align2::CENTER_CENTER, ic(I_FOLDER), icon_font(11.0), col);
    let s = Stroke::new(1.3_f32, col);
    let a = at + vec2(-6.0, -1.0);
    // the branch grows
    let long = 4.0 + 3.0 * live::pose(p.ctx(), "subfolders", false).map_or(0.0, |p| p.out());
    p.line_segment([a, a + vec2(0.0, 7.0)], s);
    p.line_segment([a + vec2(0.0, 7.0), a + vec2(long, 7.0)], s);
}
