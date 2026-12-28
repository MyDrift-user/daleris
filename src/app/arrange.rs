//! Drag and drop for the editors in Settings: the sidebar, the ribbon bar and the right-click menu each show what
//! they arrange as it will look, with a tray beside it for what isn't shown. A thing picked up follows the pointer,
//! the others make room where it would land, and it lands there when it's let go. Esc puts it back.

use super::*;

/// What's picked up.
#[derive(Clone)]
pub(super) struct Held {
    pub key: String,
    /// where in it the pointer took hold
    grab: egui::Vec2,
    pub size: egui::Vec2,
    /// lands in a zone, but not at a place in it: the others don't make room
    loose: bool,
}

/// One thing in a zone, along the way the zone runs: room before it that isn't its own, such as a line, and its size.
pub(super) struct Slot<'a> {
    pub key: &'a str,
    pub lead: f32,
    pub size: f32,
    /// a zone of its own lies in it, so it's passed only when the pointer is past all of it
    pub takes_in: bool,
}

/// Let go of: what, in which zone, and before which of the others there.
#[derive(Debug, PartialEq)]
pub(super) struct Dropped {
    pub key: String,
    pub zone: String,
    pub index: usize,
}

/// Which way a zone runs. To the left is packed against its right end.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Run {
    Down,
    Right,
    Left,
}

impl Run {
    fn along(self, v: egui::Vec2) -> f32 {
        if self == Run::Down { v.y } else { v.x }
    }
}

#[derive(Default)]
pub(super) struct Dragging {
    held: Option<Held>,
    /// where it would land now
    over: Option<(String, usize)>,
    /// where each zone was drawn last
    areas: HashMap<String, Rect>,
    /// how tall each zone was before anything was picked up
    rest: HashMap<String, f32>,
    /// a section of the sidebar whose name is being typed: its id and the text
    pub renaming: Option<(String, String)>,
}

/// Before which of the slots something lands whose near edge is at `edge` from the zone's start. Half of a slot has to
/// be passed to get beyond it, which puts the turning points halfway between two resting places. `pointer` is where the
/// pointer is from the zone's start, which counts for a slot that takes things in itself.
fn landing(slots: &[Slot], held: Option<&str>, edge: f32, pointer: f32) -> usize {
    let mut at = 0.0;
    let mut index = 0;
    for s in slots.iter().filter(|s| Some(s.key) != held) {
        if if s.takes_in { pointer >= at + s.lead + s.size } else { edge > at + s.lead + s.size / 2.0 } {
            index += 1;
        }
        at += s.lead + s.size;
    }
    index
}

/// Where each slot starts, its own lead included, with a gap of `gap` before the slot `index`; the held one is where
/// the gap is. And how long it all is.
fn places(slots: &[Slot], held: Option<&str>, gap: Option<(usize, f32)>) -> (Vec<f32>, f32) {
    let mut out = Vec::with_capacity(slots.len());
    let (mut at, mut n) = (0.0, 0);
    let mut gap_at = None;
    for s in slots {
        if Some(s.key) == held {
            out.push(f32::NAN);
            continue;
        }
        if let Some((i, g)) = gap {
            if i == n {
                gap_at = Some(at);
                at += g;
            }
        }
        out.push(at + s.lead);
        at += s.lead + s.size;
        n += 1;
    }
    if let (Some((_, g)), None) = (gap, gap_at) {
        gap_at = Some(at);
        at += g;
    }
    let rest = gap_at.unwrap_or(at);
    out.iter_mut().filter(|p| p.is_nan()).for_each(|p| *p = rest);
    (out, at)
}

impl Dragging {
    pub(super) fn held(&self) -> Option<&Held> {
        self.held.as_ref()
    }

    pub(super) fn holds(&self, key: &str) -> bool {
        self.held.as_ref().is_some_and(|h| h.key == key)
    }

    /// Whether what's held would land in `zone`.
    pub(super) fn over(&self, zone: &str) -> bool {
        self.held.is_some() && self.over.as_ref().is_some_and(|(z, _)| z == zone)
    }

    /// Whether the pointer holds something over where `zone` was drawn last, something that lands at a place in it.
    pub(super) fn inside(&self, ui: &Ui, zone: &str) -> bool {
        self.held.as_ref().is_some_and(|h| !h.loose) && ui.ctx().pointer_latest_pos().is_some_and(|p| self.areas.get(zone).is_some_and(|a| a.contains(p)) && ui.clip_rect().contains(p))
    }

    /// Picks up what `resp` is, drawn in `rect`, when it's being dragged.
    pub(super) fn pick_up(&mut self, resp: &Response, key: &str, rect: Rect, loose: bool) {
        if !resp.drag_started_by(egui::PointerButton::Primary) {
            return;
        }
        let from = resp.ctx.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
        self.held = Some(Held { key: key.to_string(), grab: from - rect.min, size: rect.size(), loose });
        self.over = None;
    }

    fn held_min(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        let h = self.held.as_ref()?;
        Some(ctx.pointer_latest_pos()? - h.grab)
    }

    /// The gap what's held makes among the slots of `zone`.
    fn gap(&self, zone: &str, run: Run) -> Option<(usize, f32)> {
        let h = self.held.as_ref().filter(|h| !h.loose)?;
        self.over.as_ref().filter(|(z, _)| z == zone).map(|(_, i)| (*i, run.along(h.size)))
    }

    /// How long a zone is, with the room it makes.
    pub(super) fn length(&self, zone: &str, run: Run, slots: &[Slot]) -> f32 {
        places(slots, self.held.as_ref().map(|h| h.key.as_str()), self.gap(zone, run)).1
    }

    /// Lays out a zone from `origin`, its start, or its end when it runs to the left: where each slot is from there,
    /// without its lead, sliding to it. `takes` says whether what's held may land here.
    pub(super) fn lay_out(&mut self, ui: &Ui, zone: &str, origin: egui::Pos2, run: Run, slots: &[Slot], takes: bool) -> Vec<f32> {
        let ctx = ui.ctx();
        let held = self.held.as_ref().map(|h| h.key.clone());
        if let (Some(min), Some(h), Some(p)) = (self.held_min(ctx), self.held.clone(), ctx.pointer_latest_pos()) {
            let here = self.areas.get(zone).is_some_and(|a| a.contains(p)) && ui.clip_rect().contains(p);
            if takes && here {
                // packed against its end, it starts further back by what's held
                let start = if run == Run::Left { origin - vec2(places(slots, Some(&h.key), None).1 + h.size.x, 0.0) } else { origin };
                self.over = Some((zone.to_string(), landing(slots, Some(&h.key), run.along(min - start), run.along(p - start))));
            } else if self.over.as_ref().is_some_and(|(z, _)| z == zone) {
                self.over = None;
            }
        }
        let (mut to, len) = places(slots, held.as_deref(), self.gap(zone, run));
        // the others slide out of the way; what's held is already where it will land, so it doesn't slide after that
        let time = if held.is_some() { ui.style().animation_time } else { 0.0 };
        for (s, p) in slots.iter().zip(&mut to) {
            if run == Run::Left {
                *p -= len;
            }
            let quick = held.as_deref() == Some(s.key);
            *p = ctx.animate_value_with_time(egui::Id::unique(("arrange", zone, s.key)), *p, if quick { 0.0 } else { time });
        }
        to
    }

    /// The height to draw a zone at: no less than before something was picked up, so nothing below it moves meanwhile.
    pub(super) fn steady(&mut self, zone: &str, height: f32) -> f32 {
        if self.held.is_none() {
            self.rest.insert(zone.to_string(), height);
            return height;
        }
        height.max(self.rest.get(zone).copied().unwrap_or(0.0))
    }

    /// Where a zone was drawn: over it, what's held lands in it.
    pub(super) fn drawn(&mut self, zone: &str, rect: Rect) {
        self.areas.insert(zone.to_string(), rect);
    }

    /// After every zone: draws what's held at the pointer with `draw`, scrolls the page near its edges, and says where
    /// it landed when it's let go.
    pub(super) fn finish(&mut self, ui: &mut Ui, draw: impl FnOnce(&mut Ui, Rect)) -> Option<Dropped> {
        let ctx = ui.ctx().clone();
        let min = self.held_min(&ctx)?;
        let held = self.held.clone()?;
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.held = None;
            self.over = None;
            ctx.request_repaint();
            return None;
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.held = None;
            ctx.request_repaint();
            return self.over.take().map(|(zone, index)| Dropped { key: held.key, zone, index });
        }
        let rect = Rect::from_min_size(min, held.size);
        let mut top = ui.new_child(egui::UiBuilder::new().layer_id(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("arrange-held"))).max_rect(rect));
        top.set_clip_rect(ctx.content_rect());
        let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(if pal().dark { 110 } else { 50 }) };
        top.painter().add(shadow.as_shape(rect, CornerRadius::same(R_PART())));
        top.painter().rect_filled(rect, CornerRadius::same(R_PART()), RAISED());
        top.painter().rect_stroke(rect, CornerRadius::same(R_PART()), Stroke::new(1.0_f32, FAINT()), StrokeKind::Inside);
        draw(&mut top, rect);
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        // faster the closer to the edge, and on past it
        let view = ui.clip_rect();
        let y = min.y + held.grab.y;
        let push = ((view.top() + 40.0 - y).max(0.0) - (y - view.bottom() + 40.0).max(0.0)).clamp(-60.0, 60.0);
        if push != 0.0 {
            ui.scroll_with_delta(vec2(0.0, push * 14.0 * ctx.input(|i| i.stable_dt).min(0.05)));
            ctx.request_repaint();
        }
        None
    }

    /// The keyboard's way: Ctrl with an arrow moves the focused thing by one, Delete takes it out. Gives back how far
    /// it moves, and whether it goes.
    pub(super) fn keys(resp: &Response, across: bool) -> (i32, bool) {
        if !resp.has_focus() {
            return (0, false);
        }
        let (back, on) = if across { (Key::ArrowLeft, Key::ArrowRight) } else { (Key::ArrowUp, Key::ArrowDown) };
        resp.ctx.input_mut(|i| {
            let by = i.consume_key(egui::Modifiers::COMMAND, on) as i32 - i.consume_key(egui::Modifiers::COMMAND, back) as i32;
            (by, i.consume_key(egui::Modifiers::NONE, Key::Delete))
        })
    }
}

/// The corner of something with a fill of its own that can be picked up.
pub(super) fn r_tile() -> u8 {
    by_look(R_BUTTON(), R_FIELD())
}

/// Lights up something that can be picked up when it's pointed at or focused, which a click does, so the keys work on it.
pub(super) fn grabbable(ui: &Ui, resp: &Response, rect: Rect, corner: u8) {
    if resp.clicked() {
        resp.request_focus();
    }
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(corner), by_look(HOVER(), DOWN()));
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(corner), Stroke::new(1.0_f32, DIM()), StrokeKind::Inside);
    }
}

/// Where the `nth` small button from the right end of a row is.
pub(super) fn end_rect(row: Rect, nth: usize) -> Rect {
    Rect::from_center_size(pos2(row.right() - 15.0 - 26.0 * nth as f32, row.center().y), vec2(24.0, row.height().min(24.0)))
}

/// The small button at the right end of a row, over the row itself: takes it out, or puts it back. Seen when the row
/// is pointed at (`lit`) or the button has the focus.
pub(super) fn end_button(ui: &mut Ui, row: Rect, nth: usize, glyph: &'static str, tip: &str, lit: bool) -> bool {
    let r = end_rect(row, nth);
    let resp = ui.interact(r, ui.scope_id().with(("end", nth, row.min.x as i32, row.min.y as i32, tip)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), LINE());
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(2.0_f32, TEXT()), StrokeKind::Inside);
    }
    if lit || resp.has_focus() {
        ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(glyph), icon_font(12.0), if resp.hovered() { TEXT() } else { DIM() });
    }
    resp.on_hover_text(tip).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> Vec<Slot<'static>> {
        ["a", "b", "c"].into_iter().map(|key| Slot { key, lead: if key == "b" { 10.0 } else { 0.0 }, size: 30.0, takes_in: false }).collect()
    }

    #[test]
    fn a_row_picked_up_and_put_down_stays_where_it_is() {
        let s = slots();
        // each at rest: its own start once the ones before it are laid out without it
        for (key, start, index) in [("a", 0.0, 0), ("b", 30.0, 1), ("c", 70.0, 2)] {
            assert_eq!(landing(&s, Some(key), start, start), index, "{key}");
        }
    }

    #[test]
    fn a_slot_that_takes_things_in_is_passed_at_its_end() {
        let mut s = slots();
        s[1].size = 90.0;
        s[1].takes_in = true;
        // from 40 to 130
        assert_eq!(landing(&s, Some("x"), 100.0, 129.0), 1);
        assert_eq!(landing(&s, Some("x"), 101.0, 130.0), 2);
        // what's right after it, taken hold of anywhere, stays there
        for grab in [0.0, 29.0] {
            assert_eq!(landing(&s, Some("c"), 130.0, 130.0 + grab), 2);
        }
    }

    #[test]
    fn half_of_a_neighbour_has_to_be_passed() {
        let s = slots();
        assert_eq!(landing(&s, Some("a"), 24.0, 30.0), 0);
        assert_eq!(landing(&s, Some("a"), 26.0, 30.0), 1);
        assert_eq!(landing(&s, Some("a"), 500.0, 500.0), 2);
        assert_eq!(landing(&s, Some("c"), -50.0, -30.0), 0);
        // something from another zone
        assert_eq!(landing(&s, Some("x"), 500.0, 500.0), 3);
    }

    #[test]
    fn the_others_make_room_where_it_lands() {
        let s = slots();
        let (at, len) = places(&s, Some("a"), Some((1, 30.0)));
        assert_eq!((at, len), (vec![40.0, 10.0, 70.0], 100.0));
        let (at, len) = places(&s, Some("a"), Some((2, 30.0)));
        assert_eq!((at, len), (vec![70.0, 10.0, 40.0], 100.0));
        // away from the zone, the rest closes up
        assert_eq!(places(&s, Some("c"), None).1, 70.0);
        assert_eq!(places(&s, None, None).0, vec![0.0, 40.0, 70.0]);
    }
}
