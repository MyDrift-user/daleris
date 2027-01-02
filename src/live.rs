//! Icons that move: under the pointer one gets ready for what it does, such as the lid of the bin that opens, and a click
//! lets it happen, after which it's as it was. None gets smaller under the pointer, which looks squashed. One that becomes another, such as the eye that's crossed out, turns into
//! it. Their drawings say how: a number that changes is written there as `{ready|at rest|done}`.

use std::cell::Cell;

use eframe::egui::{self, Context, Id, Response};

use crate::motion::{self, Spring};

/// What's done to the button an icon is on.
#[derive(Clone, Copy)]
struct Touch {
    id: Id,
    over: bool,
    down: bool,
    clicked: bool,
}

thread_local! {
    /// That of the icon drawn next.
    static TOUCH: Cell<Option<Touch>> = const { Cell::new(None) };
}

/// The first icon that `draw` draws is the one on this button, and moves with it.
pub fn on<R>(button: &Response, draw: impl FnOnce() -> R) -> R {
    on_part(button, "icon", draw)
}

/// The same for another one on it, such as an arrow behind the word.
pub fn on_part<R>(button: &Response, part: &str, draw: impl FnOnce() -> R) -> R {
    let over = button.hovered() && button.sense.senses_click();
    TOUCH.set(Some(Touch { id: button.id.with(("live", part)), over, down: over && button.is_pointer_button_down_on(), clicked: button.clicked_by(egui::PointerButton::Primary) }));
    let r = draw();
    TOUCH.set(None);
    r
}

/// Where an icon is between its drawings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub id: Id,
    /// -1 when it's ready, 0 at rest and 1 when it's done; a little less than -1 while it's held down
    pub at: f32,
    /// the one it was before, and how far it's this one
    pub was: Option<(&'static str, f32)>,
}

impl Pose {
    /// The same for what only reaches out: nearly half way under the pointer, and all of it with a click.
    pub fn out(&self) -> f32 {
        if self.at < 0.0 { -0.45 * self.at } else { self.at }
    }
}

#[derive(Clone, Copy)]
struct Kept {
    glyph: &'static str,
    was: &'static str,
    at: Spring,
    turn: Spring,
    /// it was clicked and isn't done yet
    goes: bool,
    /// it was clicked, and gets ready again only for a pointer that comes anew
    spent: bool,
    pass: u64,
}

/// The pose of the icon that's drawn now, if it isn't at rest. One that goes `round` ends where it began.
pub fn pose(ctx: &Context, glyph: &'static str, round: bool) -> Option<Pose> {
    let t = TOUCH.take()?;
    if motion::still() {
        return None;
    }
    let pass = ctx.cumulative_pass_nr();
    let mut k = ctx.data(|d| d.get_temp::<Kept>(t.id)).filter(|k| pass - k.pass <= 1).unwrap_or(Kept { glyph, was: glyph, at: Spring::new(0.0), turn: Spring::new(1.0), goes: false, spent: false, pass });
    k.pass = pass;
    if k.glyph != glyph {
        (k.was, k.glyph, k.turn) = (k.glyph, glyph, Spring::new(0.0));
        k.turn.to = 1.0;
        // turning into the other one is what the click did
        (k.goes, k.spent) = (false, true);
    } else if t.clicked {
        (k.goes, k.spent) = (true, true);
    } else if !t.over {
        k.spent = false;
    }
    k.at.to = if k.goes { 1.0 } else if t.down { -1.25 } else if t.over && !k.spent { -1.0 } else { 0.0 };
    let takes = if k.goes && round { motion::SHEET } else if k.goes || t.down { motion::QUICK } else { motion::MOVE };
    let mut at = k.at.go_on(ctx, takes, 0.004);
    if k.goes && at > if round { 0.999 } else { 0.96 } {
        k.goes = false;
        if round {
            k.at = Spring::new(0.0);
            at = 0.0;
        }
        ctx.request_repaint();
    }
    let turn = k.turn.go_on(ctx, motion::MOVE, 0.004);
    ctx.data_mut(|d| d.insert_temp(t.id, k));
    (at != 0.0 || turn < 1.0).then_some(Pose { id: t.id, at, was: (turn < 1.0).then_some((k.was, turn)) })
}

/// A drawing in a pose.
pub fn drawn(svg: &str, at: f32) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some((before, (numbers, after))) = rest.split_once('{').and_then(|(b, a)| Some((b, a.split_once('}')?))) {
        let mut n = numbers.split('|').map(|n| n.parse::<f32>().unwrap_or(0.0));
        let (ready, still, done) = (n.next().unwrap_or(0.0), n.next().unwrap_or(0.0), n.next().unwrap_or(0.0));
        let v = if at < 0.0 { still + (still - ready) * at } else { still + (done - still) * at };
        out.push_str(before);
        // as short as it's written
        out.push_str(&((v * 1000.0).round() / 1000.0).to_string());
        rest = after;
    }
    out + rest
}

/// A drawing that's `part` on its way from one to another, if they're made of the same things and differ only in numbers.
pub fn between(from: &str, to: &str, part: f32) -> Option<String> {
    let (a, b) = (pieces(from), pieces(to));
    if a.len() != b.len() {
        return None;
    }
    let mut out = String::with_capacity(to.len());
    for (a, b) in a.into_iter().zip(b) {
        match (a.parse::<f32>(), b.parse::<f32>()) {
            _ if a == b => out.push_str(b),
            (Ok(x), Ok(y)) => out.push_str(&format!("{:.3}", x + (y - x) * part)),
            _ => return None,
        }
    }
    Some(out)
}

/// The numbers of a drawing, and what's between them.
fn pieces(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut all = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        // the digits of a colour are no number
        if b[i] == b'#' {
            i += 1;
            while i < b.len() && b[i].is_ascii_alphanumeric() {
                i += 1;
            }
        } else if b[i].is_ascii_digit() || (matches!(b[i], b'-' | b'.') && b.get(i + 1).is_some_and(|c| c.is_ascii_digit() || *c == b'.')) {
            all.push(&s[start..i]);
            start = i;
            i += 1;
            let mut dot = b[start] == b'.';
            while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b'.' && !dot)) {
                dot |= b[i] == b'.';
                i += 1;
            }
            all.push(&s[start..i]);
            start = i;
        } else {
            i += 1;
        }
    }
    all.push(&s[start..]);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2, Event, PointerButton, Rect, Sense};

    #[test]
    fn a_drawing_takes_every_pose() {
        let svg = "<a d=\"M{4|3|1.5} 8\" r=\"{1|1|2}\"/>";
        assert_eq!(drawn(svg, 0.0), "<a d=\"M3 8\" r=\"1\"/>");
        assert_eq!(drawn(svg, -1.0), "<a d=\"M4 8\" r=\"1\"/>");
        assert_eq!(drawn(svg, 1.0), "<a d=\"M1.5 8\" r=\"2\"/>");
        assert_eq!(drawn(svg, 0.5), "<a d=\"M2.25 8\" r=\"1.5\"/>");
    }

    #[test]
    fn only_drawings_of_the_same_parts_turn_into_each_other() {
        assert_eq!(between("M3-.5a1 #00f", "M5-1.5a1 #00f", 0.5).as_deref(), Some("M4.000-1.000a1 #00f"));
        assert_eq!(between("M3 5", "M3 5L4 4", 0.5), None);
        assert_eq!(between("M3 #000", "M3 #00f", 0.5), None);
    }

    /// The poses of an icon on a button, frame by frame, with the pointer on it from the 5th on, a click at the 40th and
    /// another icon from `other` on.
    fn film(round: bool, other: usize) -> (Vec<Option<Pose>>, Vec<bool>) {
        let ctx = Context::default();
        crate::theme::apply(&ctx, crate::theme::Palette::new(true, crate::theme::ACCENTS[0].1));
        let (mut seen, mut asks) = (Vec::new(), Vec::new());
        for n in 0..200 {
            let at = pos2(10.0, 10.0);
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            let events = match n {
                5 => vec![Event::PointerMoved(at)],
                40 => vec![button(true)],
                44 => vec![button(false)],
                _ => vec![],
            };
            let input = egui::RawInput { time: Some(n as f64 / 60.0), screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let r = ui.interact(Rect::from_min_size(pos2(0.0, 0.0), vec2(30.0, 30.0)), Id::unique("button"), Sense::click());
                seen.push(on(&r, || pose(ui.ctx(), if n < other { "a" } else { "b" }, round)));
            });
            out.textures_delta.clear();
            asks.push(out.viewport_output.values().any(|v| v.repaint_delay < std::time::Duration::from_secs(1)));
        }
        (seen, asks)
    }

    #[test]
    fn it_gets_ready_does_it_once_and_rests() {
        for round in [false, true] {
            let (seen, asks) = film(round, 1000);
            let at: Vec<f32> = seen.iter().map(|p| p.map_or(0.0, |p| p.at)).collect();
            assert_eq!(at[4], 0.0);
            assert_eq!(at[39], -1.0, "ready under the pointer: {at:?}");
            assert!(at[43] < -1.0, "held down: {at:?}");
            let top = at.iter().copied().fold(0.0, f32::max);
            assert!(top > 0.9 && top <= 1.0, "{at:?}");
            // it never goes back before it's done, and is still afterwards, with the pointer on it all the while
            let done = at.iter().position(|a| *a == top).unwrap();
            assert!(at[45..=done].windows(2).all(|w| w[1] >= w[0]), "{at:?}");
            assert!(at[done + 1..].windows(2).all(|w| w[1] <= w[0] && w[1] >= 0.0), "{at:?}");
            assert!(at[110..].iter().all(|a| *a == 0.0), "{at:?}");
            assert!(!asks[120..].contains(&true), "an icon at rest asks for frames");
        }
    }

    #[test]
    fn one_that_changes_turns_into_the_other() {
        let (seen, _) = film(false, 46);
        let turn: Vec<f32> = seen.iter().map(|p| p.and_then(|p| p.was).map_or(1.0, |w| w.1)).collect();
        assert!(turn[..46].iter().all(|t| *t == 1.0));
        assert!(turn[46] < 0.5 && turn[46..].windows(2).all(|w| w[1] >= w[0]), "{turn:?}");
        assert_eq!(seen[46].unwrap().was.unwrap().0, "a");
        assert!(seen[120..].iter().all(Option::is_none));
    }
}
