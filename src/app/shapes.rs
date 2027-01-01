//! The shapes of Daleris's own look: the tab in front with its bars and its list as one sheet, and the commands that lie
//! in groups on it. Explorer's look has none of them.

use super::fused::Toggles;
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
pub(super) fn ground(root: &Ui) -> egui::layers::ShapeIdx {
    root.painter().add(egui::Shape::Noop)
}

/// The front sheet: the tab, the bars below it and the list, which has less room where other sheets are beside it. Made of
/// parts that meet on whole pixels and lie nowhere over each other, so it's one also where it lets through. The tab comes
/// up while it's new, how far is said with it. `foot` is a part below the list as wide as the bars, as a dialog has.
pub(super) fn front(ppp: f32, colour: Color32, tab: Option<(Rect, f32)>, bars: Rect, list: Rect, foot: Option<Rect>) -> egui::Shape {
    let whole = |r: Rect| Rect::from_min_max((r.min.to_vec2() * ppp).round().to_pos2() / ppp, (r.max.to_vec2() * ppp).round().to_pos2() / ppp);
    let (bars, list) = (whole(bars), whole(list));
    let mut parts = Vec::new();
    // a corner of the bars gives way to a tab that's nearer to it than it's large, and so do the feet of the tab
    let (mut top, mut feet) = ([SHEET; 2], [0.0; 2]);
    if let Some((tab, up)) = tab.map(|(t, up)| (whole(t), up)).filter(|t| t.0.width() > 2.0) {
        for (n, free) in [tab.left() - bars.left(), bars.right() - tab.right()].into_iter().enumerate() {
            top[n] = free.clamp(0.0, SHEET);
            feet[n] = (free - top[n]).clamp(0.0, TAB) * up;
        }
        let above = TAB.min(tab.width() / 2.0) as u8;
        parts.push(egui::Shape::rect_filled(tab.with_min_y(tab.top() + 4.0 * (1.0 - up)), CornerRadius { nw: above, ne: above, sw: 0, se: 0 }, colour));
        parts.push(hollow(tab.left_bottom(), vec2(-feet[0], -feet[0]), colour, ppp));
        parts.push(hollow(tab.right_bottom(), vec2(feet[1], -feet[1]), colour, ppp));
    }
    // where a sheet beside the list comes or goes, the corners grow with the room it has
    let beside = [list.left() - bars.left(), bars.right() - list.right()].map(|w| (SHEET.min(w / 2.0).max(0.0), HOLLOW.min(w - SHEET.min(w / 2.0)).max(0.0)));
    parts.push(egui::Shape::rect_filled(bars, CornerRadius { nw: top[0] as u8, ne: top[1] as u8, sw: beside[0].0 as u8, se: beside[1].0 as u8 }, colour));
    let list = list.with_min_y(bars.bottom());
    if let Some(foot) = foot.map(whole).filter(|_| list.is_positive()) {
        let list = list.with_max_y(foot.top());
        let round = [list.left() - foot.left(), foot.right() - list.right()].map(|w| SHEET.min(w / 2.0).max(0.0) as u8);
        parts.push(egui::Shape::rect_filled(list, CornerRadius::ZERO, colour));
        parts.push(egui::Shape::rect_filled(foot, CornerRadius { nw: round[0], ne: round[1], sw: SHEET as u8, se: SHEET as u8 }, colour));
        parts.push(hollow(list.left_bottom(), vec2(-beside[0].1, -beside[0].1), colour, ppp));
        parts.push(hollow(list.right_bottom(), vec2(beside[1].1, -beside[1].1), colour, ppp));
    } else if list.is_positive() {
        parts.push(egui::Shape::rect_filled(list, CornerRadius { nw: 0, ne: 0, sw: SHEET as u8, se: SHEET as u8 }, colour));
    }
    if list.is_positive() {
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

/// How far below its button a menu begins.
pub(super) const HANG: f32 = 3.0;

/// How a button and the menu that hangs on it meet.
#[derive(Clone, Copy)]
pub(super) struct Join {
    button: Rect,
    menu: Rect,
}

impl Join {
    /// The hollow curve between the side of the button and the top of the menu.
    const BEND: f32 = 8.0;

    fn id() -> egui::Id {
        egui::Id::unique("menu-on-its-button")
    }

    /// The menu there was in the frame before, or one that begins at the button's left or right end.
    pub fn of(ctx: &egui::Context, button: Rect, at_right: bool) -> Join {
        ctx.data(|d| d.get_temp::<Join>(Join::id())).filter(|j| j.button == button).unwrap_or_else(|| {
            let (l, r) = if at_right { (200.0, 0.0) } else { (0.0, 200.0) };
            Join { button, menu: Rect::from_min_max(pos2(button.left() - l, button.bottom() + HANG), pos2(button.right() + r, button.bottom() + 200.0)) }
        })
    }

    pub fn found(ctx: &egui::Context, button: Rect, menu: Rect) -> Join {
        let j = Join { button, menu };
        ctx.data_mut(|d| d.insert_temp(Join::id(), j));
        j
    }

    /// Where there's no room below, it stands on its button.
    fn above(&self) -> bool {
        self.menu.center().y < self.button.center().y
    }

    /// The part of the window the menu has for itself.
    pub fn beyond(&self, all: Rect) -> Rect {
        if self.above() { all.with_max_y(self.menu.bottom()) } else { all.with_min_y(self.menu.top()) }
    }

    /// What's below is reckoned as it is when the menu hangs. Else it's all turned over.
    fn turned(&self, y: f32) -> f32 {
        if self.above() { 2.0 * self.button.center().y - y } else { y }
    }

    fn hanging(&self) -> Join {
        let (a, b) = (self.turned(self.menu.top()), self.turned(self.menu.bottom()));
        Join { button: self.button, menu: Rect::from_x_y_ranges(self.menu.x_range(), a.min(b)..=a.max(b)) }
    }

    /// How far the menu reaches past the button on its left and on its right.
    fn past(&self) -> [f32; 2] {
        [self.button.left() - self.menu.left(), self.menu.right() - self.button.right()]
    }

    /// The menu's corners: none where it goes on into the button.
    pub fn corners(&self, usual: u8) -> CornerRadius {
        let [w, e] = self.past().map(|p| p.clamp(0.0, f32::from(usual)) as u8);
        if self.above() { CornerRadius { nw: usual, ne: usual, sw: w, se: e } } else { CornerRadius { nw: w, ne: e, sw: usual, se: usual } }
    }

    fn bends(&self) -> [f32; 2] {
        // the menu's round corner needs its room first
        self.past().map(|p| (p - f32::from(R_MENU())).clamp(0.0, Join::BEND))
    }

    /// The place of the menu that never moves.
    pub fn root(&self) -> egui::Pos2 {
        let [l, r] = self.past();
        pos2(if l <= r { self.button.left() } else { self.button.right() }, if self.above() { self.menu.bottom() } else { self.menu.top() })
    }

    /// A quarter of a circle, `from` and `to` in quarters.
    fn quarter(out: &mut Vec<egui::Pos2>, c: egui::Pos2, r: f32, from: f32, to: f32) {
        out.extend((0..=8).map(|i| c + egui::Vec2::angled(std::f32::consts::FRAC_PI_2 * egui::lerp(from..=to, i as f32 / 8.0)) * r));
    }

    fn line(&self, line: Vec<egui::Pos2>) -> egui::Shape {
        egui::Shape::line(line.into_iter().map(|p| pos2(p.x, self.turned(p.y))).collect(), Stroke::new(1.0_f32, LINE()))
    }

    /// The line around the menu, from the one side of the button to the other.
    pub fn outline(&self, corner: u8) -> egui::Shape {
        let h = self.hanging();
        let (m, c, [bl, br]) = (h.menu.shrink(0.5), h.corners(corner), h.bends());
        // the menu lies over the very end of the button's line, so it begins with that
        let (l, r) = (h.button.left() + 0.5, h.button.right() - 0.5);
        let mut line = Vec::new();
        if br > 0.0 {
            Join::quarter(&mut line, pos2(r + br, m.top() - br), br, 1.4, 1.0);
        } else {
            line.push(pos2(r.min(m.right()), m.top() - 1.0));
        }
        for (at, c, turn) in [(m.right_top(), c.ne, 3.0), (m.right_bottom(), c.se, 4.0), (m.left_bottom(), c.sw, 5.0), (m.left_top(), c.nw, 6.0)] {
            let c = f32::from(c);
            let to = m.center() - at;
            Join::quarter(&mut line, at + vec2(to.x.signum(), to.y.signum()) * c, c, turn, turn + 1.0);
        }
        if bl > 0.0 {
            Join::quarter(&mut line, pos2(l - bl, m.top() - bl), bl, 1.0, 0.6);
        } else {
            line.push(pos2(l.max(m.left()), m.top() - 1.0));
        }
        self.line(line)
    }

    /// The button as the part of the menu next to it, with these corners at its other end.
    pub fn neck(&self, ppp: f32, w: u8, e: u8) -> egui::Shape {
        let h = self.hanging();
        let (b, y, fill, [bl, br]) = (h.button, h.menu.top(), glass::fill(), h.bends());
        let mut line = Vec::new();
        let (l, r, t, end) = (b.left() + 0.5, b.right() - 0.5, b.top() + 0.5, y + 0.5);
        Join::quarter(&mut line, pos2(l - bl, end - bl), bl, 1.0, 0.0);
        Join::quarter(&mut line, pos2(l + f32::from(w), t + f32::from(w)), f32::from(w), 2.0, 3.0);
        Join::quarter(&mut line, pos2(r - f32::from(e), t + f32::from(e)), f32::from(e), 3.0, 4.0);
        Join::quarter(&mut line, pos2(r + br, end - br), br, 2.0, 1.0);
        let up = self.above();
        let foot = self.turned(y);
        let (body, round) = if up { (b.with_min_y(foot), CornerRadius { sw: w, se: e, nw: 0, ne: 0 }) } else { (b.with_max_y(foot), CornerRadius { nw: w, ne: e, sw: 0, se: 0 }) };
        let to = if up { 1.0 } else { -1.0 };
        egui::Shape::Vec(vec![
            egui::Shape::rect_filled(body, round, fill),
            hollow(pos2(b.left(), foot), vec2(-bl, bl * to), fill, ppp),
            hollow(pos2(b.right(), foot), vec2(br, br * to), fill, ppp),
            self.line(line),
        ])
    }
}

/// The line one drags to make a sheet beside the front one wider: in the middle between the two, and at the top around the
/// corner with them. `panel` is that of the sheet, at the window's left or right.
pub(super) fn divided<R>(root: &mut Ui, panel: egui::Panel, name: &str, at_left: bool, foot: bool, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    // egui's own line is a straight one
    let style = root.style().clone();
    let w = &mut root.visuals_mut().widgets;
    (w.hovered.fg_stroke, w.active.fg_stroke) = (Stroke::NONE, Stroke::NONE);
    let grip = root.scope_id().with(name).with("__resize"); // i18n-ignore: egui's name for it
    let inner = style.clone();
    let shown = panel.resizable(true).show_separator_line(false).show(root, |ui| {
        ui.set_style(inner);
        add(ui)
    });
    root.set_style(style);
    let held = root.ctx().read_response(grip).map_or((false, false), |r| (r.hovered(), r.dragged()));
    let r = shown.response.rect;
    divider(root, grip, if at_left { r.right() } else { r.left() }, r.y_range(), at_left, foot, held);
    shown
}

/// That line at `x`, while it's pointed at or `held`. `along` begins at the lower edge of the bars, and the sheet beside the
/// front one is at its left or right. With a `foot` the front sheet goes around it below too.
pub(super) fn divider(ui: &Ui, id: egui::Id, x: f32, along: egui::Rangef, at_left: bool, foot: bool, held: (bool, bool)) {
    let lit = motion::part(ui.ctx(), id.with("lit"), held.0 || held.1, motion::QUICK);
    if lit > 0.0 {
        let side = if at_left { -1.0 } else { 1.0 };
        // as far from the round corner of the one as from the hollow one of the other
        let (wide, top) = ((SHEET + HOLLOW) / 2.0, along.min + GAP / 2.0);
        let (from, to) = if at_left { (4.0, 3.0) } else { (2.0, 3.0) };
        let mut line = Vec::new();
        if foot {
            Join::quarter(&mut line, pos2(x + side * wide, along.max - GAP / 2.0 - wide), wide, 1.0, if at_left { 0.0 } else { 2.0 });
        } else {
            line.push(pos2(x, along.max - SHEET));
        }
        Join::quarter(&mut line, pos2(x + side * wide, top + wide), wide, from, to);
        let col = if held.1 { ACCENT() } else { DIM() }.gamma_multiply(lit);
        let ends = [line[0], line[line.len() - 1]];
        ui.painter().add(egui::Shape::line(line, Stroke::new(3.0_f32, col)));
        // round ends, only the half that isn't on the line yet
        let past = |x: f32| if at_left { Rect::everything_left_of(x) } else { Rect::everything_right_of(x) };
        for (at, clip) in [(ends[0], if foot { past(ends[0].x) } else { Rect::everything_below(ends[0].y) }), (ends[1], past(ends[1].x))] {
            ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).circle_filled(at, 1.5, col);
        }
    }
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

/// The fill of a row in a list where only one is chosen: the one clicked becomes it where it is, from the colour it had
/// under the pointer.
pub(super) fn place(ui: &Ui, r: Rect, id: egui::Id, pointed: bool, chosen: bool) {
    let on = motion::part(ui.ctx(), id.with("chosen"), chosen, motion::QUICK);
    let lit = fade(ui.ctx(), id.with("lit"), pointed);
    if on > 0.0 || lit > 0.0 {
        ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), SIDE_HOVER().gamma_multiply(lit).lerp_to_gamma(SIDE_SEL(), on));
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
pub(super) struct Part<'a> {
    pub bar: &'static str,
    pub n: usize,
    pub first: bool,
    pub last: bool,
    /// those of its bar that stay down
    pub toggles: Option<&'a Toggles>,
}

impl Part<'_> {
    /// One that's a group of its own.
    pub fn alone(bar: &'static str) -> Self {
        Part { bar, n: 0, first: true, last: true, toggles: None }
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
        // one that stays down is drawn with the others that do
        let usual = if on && self.toggles.is_none() { SEL() } else { FIELD() };
        let lit = fade(ctx, id.with("lit"), resp.hovered() && resp.sense.senses_click());
        let fill = if pressed { DOWN() } else if on { usual } else { usual.lerp_to_gamma(HOVER(), lit) };
        let seam = 4 + (4.0 * own.max(f32::from(u8::from(on || list)))).round() as u8;
        let end = (r.height() / 2.0) as u8;
        let (w, e) = (if self.first { end } else { seam }, if self.last { end } else { seam });
        let corners = CornerRadius { nw: w, ne: e, sw: w, se: e };
        let shape = if list {
            Join::of(ctx, r, false).neck(ctx.pixels_per_point(), w, e)
        } else {
            egui::epaint::RectShape::filled(at, corners, fill).with_round_to_pixels(own == 0.0 && before == 0.0 && after == 0.0).into()
        };
        match self.toggles {
            Some(t) => {
                t.below(ui.painter(), self.n, shape);
                t.add(self.n, r, on && !list, self.first, self.last);
            }
            None => _ = ui.painter().add(shape),
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r, corners, Stroke::new(2.0_f32, ACCENT()), StrokeKind::Inside);
        }
    }
}

/// A command with only its icon.
pub(super) fn part_button(ui: &mut Ui, part: Part<'_>, w: f32, tip: &str, enabled: bool, on: bool, draw: impl FnOnce(&egui::Painter, egui::Pos2, Color32)) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    part.paint(ui, r, &resp, on, false);
    live::on(&resp, || draw(ui.painter(), r.center(), if enabled { TEXT() } else { OFF() }));
    resp.on_hover_text(tip)
}

/// A command with a word, and the arrow of the list it opens.
pub(super) fn word_button(ui: &mut Ui, part: Part<'_>, glyph: &'static str, word: &str, widest: f32, arrow: Option<&'static str>, on: bool, list: bool) -> Response {
    let enabled = ui.is_enabled();
    let word_w = text_w(ui, word, 13.5).max(widest);
    let w = (34.0 + word_w + if arrow.is_some() { 26.0 } else { 12.0 }).round();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, word));
    part.paint(ui, r, &resp, on, list || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)));
    let col = if enabled { TEXT() } else { OFF() };
    live::on(&resp, || command(ui.painter(), pos2(r.left() + 19.0, r.center().y), glyph, 15.0, col, enabled));
    ui.painter().text(pos2(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, word, FontId::proportional(13.5), col);
    if let Some(a) = arrow {
        live::on_part(&resp, "arrow", || letter(ui.painter(), pos2(r.right() - 15.0, r.center().y), a, 9.0, if enabled { DIM() } else { OFF() }));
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
                    for foot in [None, Some(Rect::from_min_max(pos2(8.0, 700.0), pos2(1272.0, 792.0)))] {
                    let list = Rect::from_min_max(pos2(left, 132.0), pos2(996.0, 768.0));
                    let egui::Shape::Vec(parts) = front(ppp, Color32::WHITE, Some((tab, 1.0)), bars, list, foot) else { panic!() };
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
}
