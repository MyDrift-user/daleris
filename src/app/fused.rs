//! What's chosen in Daleris's own look, where such things lie side by side: neighbours are one shape. One that's chosen
//! comes out of the one beside it, one that isn't any more goes back into it, and one between two parts in the middle.

use std::cell::RefCell;

use egui::emath::Rangef;

use super::*;
use crate::motion::{self, Spring};

/// One of the things side by side, along the way they lie.
pub(super) struct Piece {
    pub key: u64,
    pub at: Rangef,
    pub on: bool,
    /// it can be one with the one before it
    pub joins: bool,
}

/// A shape to draw, and how much it's there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shown {
    pub at: Rangef,
    pub there: f32,
}

/// Its two halves, each from where to where, as they may part.
#[derive(Clone)]
struct Slot {
    key: u64,
    from: f32,
    on: bool,
    ends: [Spring; 4],
    there: Spring,
}

#[derive(Clone)]
struct Kept {
    pass: u64,
    slots: Vec<Slot>,
}

/// How near is there, in points.
const NEAR: f32 = 0.1;

fn whole(at: Rangef) -> [f32; 4] {
    [at.min, at.center(), at.center(), at.max]
}

/// The shapes of the chosen ones among `pieces`, which are in their order. What wasn't there in the pass before is at its
/// place at once, so nothing moves only because it was scrolled to or another folder was opened.
pub(super) fn fused(ctx: &egui::Context, id: egui::Id, pieces: &[Piece]) -> Vec<Shown> {
    let pass = ctx.cumulative_pass_nr();
    let before = ctx.data(|d| d.get_temp::<Kept>(id)).filter(|k| pass - k.pass <= 1).map(|k| k.slots).unwrap_or_default();
    let mut slots: Vec<Slot> = pieces
        .iter()
        .map(|p| match before.iter().find(|s| s.key == p.key) {
            Some(s) => {
                let (mut s, by) = (s.clone(), p.at.min - s.from);
                s.ends.iter_mut().for_each(|e| e.shift(by));
                s.from = p.at.min;
                s
            }
            None => Slot { key: p.key, from: p.at.min, on: p.on, ends: whole(p.at).map(Spring::new), there: Spring::new(f32::from(u8::from(p.on))) },
        })
        .collect();

    // whether `n` and the one before it are neighbours
    let joined = |n: usize| n > 0 && n < pieces.len() && pieces[n].joins;
    let was: Vec<bool> = slots.iter().map(|s| s.on).collect();
    let mut n = 0;
    while n < slots.len() {
        if was[n] == pieces[n].on {
            n += 1;
            continue;
        }
        // as many as change together, such as with Shift
        let (first, on) = (n, pieces[n].on);
        while joined(n + 1) && was[n + 1] != pieces[n + 1].on && pieces[n + 1].on == on {
            n += 1;
        }
        // they come out of one that stays chosen, and go into one that was already. When the choice only moves on, each
        // changes where it is
        let beside = |i: usize| was[i] && pieces[i].on;
        let left = (joined(first) && beside(first - 1)).then(|| pieces[first - 1].at.max);
        let right = (joined(n + 1) && beside(n + 1)).then(|| pieces[n + 1].at.min);
        let middle = (first + n) as f32 / 2.0;
        for (i, s) in slots.iter_mut().enumerate().take(n + 1).skip(first) {
            let folded = match (left, right) {
                (Some(l), Some(r)) => {
                    let (a, b) = if (i as f32) < middle { (l, l) } else if (i as f32) > middle { (r, r) } else { (l, r) };
                    Some([a, a, b, b])
                }
                (l, r) => l.or(r).map(|e| [e; 4]),
            };
            s.on = on;
            let gone = s.there.at < 0.02 || (s.ends[1].at - s.ends[0].at < 0.5 && s.ends[3].at - s.ends[2].at < 0.5);
            match (on, folded) {
                (true, Some(f)) if gone => (s.ends, s.there) = (f.map(Spring::new), Spring::new(1.0)),
                (true, None) if gone => (s.ends, s.there) = (whole(pieces[i].at).map(Spring::new), Spring::new(0.0)),
                (true, _) => {}
                (false, Some(f)) => s.ends.iter_mut().zip(f).for_each(|(e, to)| e.to = to),
                (false, None) => s.there.to = 0.0,
            }
        }
        n += 1;
    }

    let mut shown: Vec<Shown> = Vec::new();
    for (i, s) in slots.iter_mut().enumerate() {
        if s.on {
            // the room between two neighbours belongs to both
            let mut to = whole(pieces[i].at);
            if joined(i) && pieces[i - 1].on {
                to[0] = (pieces[i - 1].at.max + to[0]) / 2.0;
            }
            if joined(i + 1) && pieces[i + 1].on {
                to[3] = (pieces[i + 1].at.min + to[3]) / 2.0;
            }
            s.ends.iter_mut().zip(to).for_each(|(e, to)| e.to = to);
            s.there.to = 1.0;
        }
        let ends = s.ends.each_mut().map(|e| e.run(ctx, motion::MOVE, NEAR));
        let there = s.there.run(ctx, motion::QUICK, 0.004);
        for at in [Rangef::new(ends[0], ends[1]), Rangef::new(ends[2], ends[3])] {
            if at.span() > 0.2 && there > 0.0 {
                shown.push(Shown { at, there });
            }
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, Kept { pass, slots }));
    shown.sort_by(|a, b| a.at.min.total_cmp(&b.at.min));
    let mut one: Vec<Shown> = Vec::with_capacity(shown.len());
    for s in shown {
        match one.last_mut().filter(|o| s.at.min <= o.at.max + 0.3 && s.there == o.there) {
            Some(o) => o.at.max = o.at.max.max(s.at.max),
            None => one.push(s),
        }
    }
    one
}

/// Buttons side by side that stay down. What's below them all is kept free until they're all known.
pub(super) struct Toggles {
    id: egui::Id,
    below: Vec<egui::layers::ShapeIdx>,
    shape: egui::layers::ShapeIdx,
    all: RefCell<Vec<Toggle>>,
}

struct Toggle {
    n: usize,
    at: Rect,
    on: bool,
    first: bool,
    last: bool,
}

impl Toggles {
    pub fn new(ui: &Ui, name: &str, most: usize) -> Toggles {
        let keep = || ui.painter().add(egui::Shape::Noop);
        Toggles { id: egui::Id::unique(("toggles", name)), below: (0..most).map(|_| keep()).collect(), shape: keep(), all: RefCell::default() }
    }

    /// The `n`th of them, the `first` or `last` of its group.
    pub fn add(&self, n: usize, at: Rect, on: bool, first: bool, last: bool) {
        self.all.borrow_mut().push(Toggle { n, at, on, first, last });
    }

    /// What's drawn of it below the shape.
    pub fn below(&self, p: &egui::Painter, n: usize, shape: impl Into<egui::Shape>) {
        if let Some(i) = self.below.get(n) {
            p.set(*i, shape);
        }
    }

    pub fn end(self, ui: &Ui) {
        let mut all = self.all.into_inner();
        all.sort_by_key(|t| t.n);
        let Some(row) = all.first().map(|t| t.at.y_range()) else { return };
        // two groups of one bar never meet
        let pieces: Vec<Piece> = all.iter().enumerate().map(|(i, t)| Piece { key: t.n as u64, at: t.at.x_range(), on: t.on, joins: i > 0 && !t.first && !all[i - 1].last }).collect();
        let shapes = fused(ui.ctx(), self.id, &pieces).into_iter().map(|s| {
            // rounder the nearer it is to the end of its group, which is round
            let round = |off: f32| (16.0 - off.clamp(0.0, 8.0)) as u8;
            let near = |ends: &mut dyn Iterator<Item = f32>, x: f32| ends.map(|e| (e - x).abs()).fold(f32::INFINITY, f32::min);
            let w = round(near(&mut all.iter().filter(|t| t.first).map(|t| t.at.left()), s.at.min));
            let e = round(near(&mut all.iter().filter(|t| t.last).map(|t| t.at.right()), s.at.max));
            egui::Shape::rect_filled(Rect::from_x_y_ranges(s.at, row), CornerRadius { nw: w, sw: w, ne: e, se: e }, SEL().gamma_multiply(s.there))
        });
        ui.painter().set(self.shape, egui::Shape::Vec(shapes.collect()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five of 10 each with 2 between them, chosen as said, for so many frames each.
    fn film(steps: &[([u8; 5], usize)]) -> Vec<Vec<Shown>> {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, crate::theme::Palette::new(true, crate::theme::ACCENTS[0].1));
        let (mut seen, mut frame) = (Vec::new(), 0);
        for (on, frames) in steps {
            for _ in 0..*frames {
                let input = egui::RawInput { time: Some(f64::from(frame) / 60.0), ..Default::default() };
                frame += 1;
                let mut out = ctx.run_ui(input, |ui| {
                    let pieces: Vec<Piece> = (0..5).map(|n| Piece { key: n as u64, at: Rangef::new(n as f32 * 12.0, n as f32 * 12.0 + 10.0), on: on[n] == 1, joins: n > 0 }).collect();
                    seen.push(fused(ui.ctx(), egui::Id::unique("film"), &pieces));
                });
                out.textures_delta.clear();
            }
        }
        seen
    }

    fn ends(s: &[Shown]) -> Vec<(f32, f32)> {
        s.iter().map(|s| (s.at.min, s.at.max)).collect()
    }

    #[test]
    fn neighbours_are_one_and_part_again() {
        let f = film(&[([1, 0, 0, 0, 0], 3), ([1, 1, 0, 0, 0], 60), ([1, 1, 1, 0, 0], 60), ([1, 0, 1, 0, 0], 60), ([0; 5], 60)]);
        assert_eq!(ends(&f[0]), [(0.0, 10.0)], "at its place from the start");
        // the second comes out of the first
        for s in &f[3..63] {
            assert!(s.len() == 1 && s[0].at.min == 0.0 && s[0].at.max >= 10.0 && s[0].at.max <= 22.0, "{s:?}");
        }
        assert!(f[6][0].at.max > 11.0 && f[6][0].at.max < 21.0, "on its way: {:?}", f[6]);
        assert_eq!(ends(&f[62]), [(0.0, 22.0)]);
        assert_eq!(ends(&f[122]), [(0.0, 34.0)]);
        // the one in the middle parts there
        let parting = &f[127];
        assert!(parting.len() == 2 && parting[0].at.max < 17.0 && parting[1].at.min > 17.0, "{parting:?}");
        assert!((parting[0].at.max + parting[1].at.min - 34.0).abs() < 0.5, "alike on both sides: {parting:?}");
        assert_eq!(ends(&f[182]), [(0.0, 10.0), (24.0, 34.0)]);
        assert!(f[185].iter().all(|s| s.there < 1.0) && f[242].is_empty(), "with none beside them they fade");
    }

    #[test]
    fn the_choice_moves_on_without_anything_moving() {
        let f = film(&[([0, 1, 0, 0, 0], 3), ([0, 0, 1, 0, 0], 60)]);
        for s in &f[3..] {
            assert!(ends(s).iter().all(|e| [(12.0, 22.0), (24.0, 34.0)].contains(e)), "{s:?}");
        }
        assert_eq!(ends(f.last().unwrap()), [(24.0, 34.0)]);
    }

    #[test]
    fn many_at_once_come_out_of_the_one_there_was() {
        let f = film(&[([0, 0, 1, 0, 0], 3), ([1, 1, 1, 1, 1], 60)]);
        assert!(f[6].len() == 1 && f[6][0].at.min > 0.0 && f[6][0].at.max < 58.0, "{:?}", f[6]);
        assert_eq!(ends(f.last().unwrap()), [(0.0, 58.0)]);
    }
}
