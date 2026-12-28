//! The shapes of Daleris's own look: the tab in front with its bars and its list as one sheet, and the commands that lie
//! in groups on it. Explorer's look has none of them.

use std::cell::Cell;

use super::*;
use crate::motion;

/// The room between the sheets, and between them and the window's edge.
pub(super) const GAP: f32 = 8.0;

/// The corner of a sheet, and the hollow one of the front sheet around one beside it.
const SHEET: f32 = 16.0;
const HOLLOW: f32 = 24.0;
/// The corner of the tab in front, above and at its feet.
const TAB: f32 = 12.0;

/// The ground between the sheets is what the window is cleared with. This keeps a place on it for the front sheet, whose
/// parts are only known at the end of the frame.
pub(super) fn place(root: &Ui) -> egui::layers::ShapeIdx {
    root.painter().add(egui::Shape::Noop)
}

/// The front sheet: the tab, the bars below it and the list, which has less room where other sheets are beside it. Made of
/// parts that meet on whole pixels and lie nowhere over each other, so it's one also where it lets through.
pub(super) fn front(ppp: f32, colour: Color32, tab: Option<Rect>, bars: Rect, list: Rect) -> egui::Shape {
    let whole = |r: Rect| Rect::from_min_max((r.min.to_vec2() * ppp).round().to_pos2() / ppp, (r.max.to_vec2() * ppp).round().to_pos2() / ppp);
    let (bars, list) = (whole(bars), whole(list));
    let mut parts = Vec::new();
    // a corner of the bars gives way to a tab that's nearer to it than it's large, and so do the feet of the tab
    let (mut top, mut feet) = ([SHEET; 2], [0.0; 2]);
    if let Some(tab) = tab.map(whole).filter(|t| t.width() > 2.0) {
        for (n, free) in [tab.left() - bars.left(), bars.right() - tab.right()].into_iter().enumerate() {
            top[n] = free.clamp(0.0, SHEET);
            feet[n] = (free - top[n]).clamp(0.0, TAB);
        }
        let above = TAB.min(tab.width() / 2.0) as u8;
        parts.push(egui::Shape::rect_filled(tab, CornerRadius { nw: above, ne: above, sw: 0, se: 0 }, colour));
        parts.push(hollow(tab.left_bottom(), vec2(-feet[0], -feet[0]), colour, ppp));
        parts.push(hollow(tab.right_bottom(), vec2(feet[1], -feet[1]), colour, ppp));
    }
    // where a sheet beside the list comes or goes, the corners grow with the room it has
    let beside = [list.left() - bars.left(), bars.right() - list.right()].map(|w| (SHEET.min(w / 2.0).max(0.0), HOLLOW.min(w - SHEET.min(w / 2.0)).max(0.0)));
    parts.push(egui::Shape::rect_filled(bars, CornerRadius { nw: top[0] as u8, ne: top[1] as u8, sw: beside[0].0 as u8, se: beside[1].0 as u8 }, colour));
    let list = list.with_min_y(bars.bottom());
    if list.is_positive() {
        parts.push(egui::Shape::rect_filled(list, CornerRadius { nw: 0, ne: 0, sw: SHEET as u8, se: SHEET as u8 }, colour));
        parts.push(hollow(list.left_top(), vec2(-beside[0].1, beside[0].1), colour, ppp));
        parts.push(hollow(list.right_top(), vec2(beside[1].1, beside[1].1), colour, ppp));
    }
    egui::Shape::Vec(parts)
}

/// What's left of a square between `corner` and the round shape beside it, `to` the opposite corner.
fn hollow(corner: egui::Pos2, to: egui::Vec2, colour: Color32, ppp: f32) -> egui::Shape {
    const STEPS: u32 = 12;
    let r = to.x.abs();
    if r < 1.0 {
        return egui::Shape::Noop;
    }
    let (middle, soft) = (corner + to, 0.5 / ppp);
    let mut m = egui::Mesh::default();
    m.colored_vertex(corner, colour);
    for n in 0..=STEPS {
        let (sin, cos) = (std::f32::consts::FRAC_PI_2 * n as f32 / STEPS as f32).sin_cos();
        let at = |r: f32| middle - vec2(to.x.signum() * cos, to.y.signum() * sin) * r;
        m.colored_vertex(at(r + soft), colour);
        m.colored_vertex(at(r - soft), Color32::TRANSPARENT);
        if n > 0 {
            let i = 2 * n + 1;
            m.add_triangle(0, i - 2, i);
            m.add_triangle(i - 2, i - 1, i);
            m.add_triangle(i - 1, i, i + 1);
        }
    }
    egui::Shape::mesh(m)
}

/// Something that's 1 while `on`, and fades to 0 after.
pub(super) fn fade(ctx: &egui::Context, id: egui::Id, on: bool) -> f32 {
    if on {
        motion::put(ctx, id, 1.0);
        return 1.0;
    }
    motion::spring(ctx, id, 0.0, 0.09, 0.02)
}

/// Neighbouring chosen rows are one box with one bar in the accent colour at its left.
pub(super) fn chosen(p: &egui::Painter, block: Rect) {
    p.rect_filled(block, CornerRadius::same(R_ROW()), ROW_SEL());
    accent_bar(p, block);
}

pub(super) fn accent_bar(p: &egui::Painter, block: Rect) {
    p.rect_filled(Rect::from_min_max(block.min + vec2(3.0, 8.0), pos2(block.left() + 6.0, block.bottom() - 8.0)), CornerRadius::same(2), ACCENT());
}

/// The frame of a sheet beside the front one, with the ground around it.
pub(super) fn side_sheet(inside: egui::Margin) -> egui::Frame {
    egui::Frame::new().fill(SIDE()).corner_radius(SHEET as u8).inner_margin(inside).outer_margin(egui::Margin { left: 8, right: 8, top: 8, bottom: 0 })
}

/// The arrow of a section: down when it's open, and `turned` to the right when it's folded.
pub(super) fn arrow(p: &egui::Painter, c: egui::Pos2, turned: f32, col: Color32) {
    let turn = egui::emath::Rot2::from_angle(-std::f32::consts::FRAC_PI_2 * turned);
    let line = [vec2(-3.5, -1.75), vec2(0.0, 1.75), vec2(3.5, -1.75)].map(|v| c + turn * v);
    p.add(egui::Shape::line(line.to_vec(), Stroke::new(1.2_f32, col)));
}

/// What marks the chosen one in a list where only one is: it runs from the one before to the next. Kept below the rows,
/// and put there once the row's place is known.
pub(super) struct Marker {
    name: &'static str,
    idx: egui::layers::ShapeIdx,
    top: f32,
    row: Cell<Option<Rect>>,
}

impl Marker {
    pub fn new(ui: &Ui, name: &'static str) -> Marker {
        Marker { name, idx: ui.painter().add(egui::Shape::Noop), top: ui.max_rect().top(), row: Cell::new(None) }
    }

    pub fn at(&self, row: Rect) {
        self.row.set(Some(row));
    }

    pub fn end(self, ui: &Ui) {
        let Some(row) = self.row.get() else { return };
        // places count from the list's start, or scrolling would drag it behind
        let run = |what: &str, to: f32| motion::spring(ui.ctx(), egui::Id::unique(("marker", self.name, what)), to, motion::MOVE, 0.1);
        let (y, h) = (run("y", row.top() - self.top), run("h", row.height()));
        let r = Rect::from_min_size(pos2(row.left(), self.top + y), vec2(row.width(), h));
        let bar = Rect::from_min_max(r.min + vec2(3.0, 8.0), pos2(r.left() + 6.0, r.bottom() - 8.0));
        ui.painter().set(self.idx, egui::Shape::Vec(vec![egui::Shape::rect_filled(r, CornerRadius::same(8), SIDE_SEL()), egui::Shape::rect_filled(bar, CornerRadius::same(2), ACCENT())]));
    }
}

/// Sections below each other that fold. What's below one that was just opened or folded runs to its new place, where it
/// can be clicked from the start.
#[derive(Default)]
pub(super) struct Folds {
    /// the one being drawn: its id, whether it's folded, where its rows begin, and since which shape
    now: Option<(egui::Id, bool, f32, egui::layers::ShapeIdx)>,
    /// how far everything from here on is from its place
    off: f32,
}

impl Folds {
    fn shape(ui: &Ui) -> egui::layers::ShapeIdx {
        ui.painter().add(egui::Shape::Noop)
    }

    pub fn next(&mut self, ui: &Ui, id: &str, folded: bool) {
        self.end(ui);
        if own() {
            self.now = Some((egui::Id::unique(("fold", id)), folded, 0.0, Folds::shape(ui)));
        }
    }

    /// Its title was drawn, and its rows come next.
    pub fn head(&mut self, ui: &Ui) {
        if let Some((_, _, rows, start)) = &mut self.now {
            motion::lower(ui.ctx(), ui.layer_id(), *start, self.off, None);
            (*rows, *start) = (ui.cursor().top(), Folds::shape(ui));
        }
    }

    pub fn end(&mut self, ui: &Ui) {
        let Some((id, folded, rows, start)) = self.now.take() else { return };
        let ctx = ui.ctx();
        let high = ui.cursor().top() - rows;
        // how high it was while it was open, for when it's folded
        let kept = id.with("high");
        if !folded {
            ctx.data_mut(|d| d.insert_temp(kept, high));
        }
        let whole = ctx.data(|d| d.get_temp::<f32>(kept)).unwrap_or(high);
        let open = motion::part(ctx, id, !folded, motion::MOVE);
        // its rows come out from under the title
        let by = open * whole - high;
        let end = (open < 1.0).then_some(rows + self.off + open * whole);
        motion::lower(ctx, ui.layer_id(), start, self.off, end);
        self.off += by;
    }
}

/// Which place a command has in its group. The groups' outlines never change: what's pressed takes room from the one
/// beside it.
#[derive(Clone, Copy)]
pub(super) struct Part {
    pub bar: &'static str,
    pub n: usize,
    pub first: bool,
    pub last: bool,
}

impl Part {
    /// One that's a group of its own.
    pub fn alone(bar: &'static str) -> Part {
        Part { bar, n: 0, first: true, last: true }
    }

    fn id(&self, n: usize) -> egui::Id {
        egui::Id::unique(("command-part", self.bar, n))
    }

    /// Its fill. `list`: what it opened hangs on it.
    pub fn paint(&self, ui: &Ui, r: Rect, resp: &Response, on: bool, list: bool) {
        /// How far it reaches into the next one, and how long at least.
        const TAKES: f32 = 3.0;
        const HOLDS: f64 = 0.09;
        let ctx = ui.ctx();
        let (id, now) = (self.id(self.n), ctx.input(|i| i.time));
        let down = resp.is_pointer_button_down_on() && resp.sense.senses_click();
        let since = id.with("since");
        if down || resp.clicked() {
            ctx.data_mut(|d| d.insert_temp(since, now));
        }
        let left = ctx.data(|d| d.get_temp::<f64>(since)).map_or(0.0, |s| s + HOLDS - now);
        if left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(left + 0.005));
        }
        let pressed = down || left > 0.0;
        let own = motion::part(ctx, id, pressed, motion::QUICK);
        let beside = |there: bool, n: usize| if there { motion::seen(ctx, self.id(n)) } else { own };
        let (before, after) = (beside(!self.first, self.n.wrapping_sub(1)), beside(!self.last, self.n + 1));
        let at = Rect::from_min_max(pos2(r.left() + TAKES * (before - own), r.top()), pos2(r.right() + TAKES * (own - after), r.bottom()));
        let usual = if on { SEL() } else { FIELD() };
        let lit = fade(ctx, id.with("lit"), resp.hovered() && resp.sense.senses_click());
        let fill = if pressed || list { DOWN() } else if on { usual } else { usual.lerp_to_gamma(HOVER(), lit) };
        let seam = 4 + (4.0 * own.max(f32::from(u8::from(on || list)))).round() as u8;
        let (end, hangs) = ((r.height() / 2.0) as u8, |c: u8| if list { 0 } else { c });
        let (w, e) = (if self.first { end } else { seam }, if self.last { end } else { seam });
        let corners = CornerRadius { nw: w, ne: e, sw: hangs(w), se: hangs(e) };
        ui.painter().add(egui::epaint::RectShape::filled(at, corners, fill).with_round_to_pixels(own == 0.0 && before == 0.0 && after == 0.0));
        if resp.has_focus() {
            ui.painter().rect_stroke(r, corners, Stroke::new(2.0_f32, ACCENT()), StrokeKind::Inside);
        }
    }
}

/// A command with only its icon.
pub(super) fn part_button(ui: &mut Ui, part: Part, w: f32, tip: &str, enabled: bool, on: bool, draw: impl FnOnce(&egui::Painter, egui::Pos2, Color32)) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    part.paint(ui, r, &resp, on, false);
    draw(ui.painter(), r.center(), if enabled { TEXT() } else { OFF() });
    resp.on_hover_text(tip)
}

/// A command with a word, and the arrow of the list it opens.
pub(super) fn word_button(ui: &mut Ui, part: Part, glyph: &'static str, word: &str, widest: f32, arrow: Option<&'static str>, on: bool, list: bool) -> Response {
    let enabled = ui.is_enabled();
    let word_w = text_w(ui, word, 13.5).max(widest);
    let w = (34.0 + word_w + if arrow.is_some() { 26.0 } else { 12.0 }).round();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, word));
    part.paint(ui, r, &resp, on, list || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)));
    let col = if enabled { TEXT() } else { OFF() };
    command(ui.painter(), pos2(r.left() + 19.0, r.center().y), glyph, 15.0, col, enabled);
    ui.painter().text(pos2(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, word, FontId::proportional(13.5), col);
    if let Some(a) = arrow {
        ui.painter().text(pos2(r.right() - 15.0, r.center().y), Align2::CENTER_CENTER, ic(a), icon_font(9.0), if enabled { DIM() } else { OFF() });
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_sheets_parts_never_lie_over_each_other() {
        for ppp in [1.0, 1.25, 1.5] {
            for x in [8.0, 14.0, 30.0, 56.0, 300.0] {
                let tab = Rect::from_min_max(pos2(x, 8.0), pos2(x + 208.0, 44.0));
                let bars = Rect::from_min_max(pos2(8.0, 44.0), pos2(1272.0, 132.0));
                for left in [8.0, 13.0, 40.0, 228.3] {
                    let list = Rect::from_min_max(pos2(left, 132.0), pos2(996.0, 768.0));
                    let egui::Shape::Vec(parts) = front(ppp, Color32::WHITE, Some(tab), bars, list) else { panic!() };
                    // what's drawn of each, whose soft edges are no part of it
                    let all: Vec<Rect> = parts.iter().filter(|s| !matches!(s, egui::Shape::Noop)).map(|s| match s {
                        egui::Shape::Rect(r) => r.rect,
                        egui::Shape::Mesh(m) => m.vertices.iter().filter(|v| v.color != Color32::TRANSPARENT).fold(Rect::NOTHING, |a, v| a.union(Rect::from_pos(v.pos))).shrink(0.5 / ppp),
                        _ => Rect::NOTHING,
                    }).collect();
                    for (i, a) in all.iter().enumerate() {
                        for b in &all[i + 1..] {
                            let both = a.intersect(*b);
                            assert!(both.width() < 0.02 || both.height() < 0.02, "{a:?} {b:?} at {ppp}");
                        }
                    }
                }
            }
        }
    }
}
