//! The ring of the activity button: at most three pieces and one sign in the middle. What they are is worked out by
//! `ring`, without a window; `Drawing` brings them there and draws them.

use super::super::*;
use super::{Doing, Key, Kind, Stand};

/// One piece: one thing, or all of a kind once there are more than three.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Part {
    pub ids: Vec<Key>,
    pub kind: Kind,
    /// None while nobody knows how much there is
    pub frac: Option<f32>,
    pub stand: Stand,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Sign {
    /// nothing runs and everything was seen
    #[default]
    Rest,
    None,
    /// how many run
    Number(usize),
    Paused,
    Asks,
    Failed,
    Done,
}

/// `failed` and `done`: something was, and nobody has looked yet.
pub(super) fn ring(list: &[Doing], failed: bool, done: bool) -> (Vec<Part>, Sign) {
    let mut live: Vec<&Doing> = list.iter().filter(|d| !d.quiet).collect();
    // within a kind they stay in the order they came in
    live.sort_by_key(|d| d.kind);
    let going = live.iter().filter(|d| d.stand != Stand::Paused).count();
    let sign = if live.iter().any(|d| d.stand == Stand::Asks) {
        Sign::Asks
    } else if failed {
        Sign::Failed
    } else if live.is_empty() {
        if done { Sign::Done } else { Sign::Rest }
    } else if going == 0 {
        Sign::Paused
    } else if live.len() > 3 {
        Sign::Number(going.min(99))
    } else {
        Sign::None
    };
    let groups: Vec<&[&Doing]> = if live.len() > 3 { live.chunk_by(|a, b| a.kind == b.kind).collect() } else { live.chunks(1).collect() };
    let part = |g: &[&Doing]| Part {
        ids: g.iter().map(|d| d.key.clone()).collect(),
        kind: g[0].kind,
        frac: (g.iter().any(|d| d.frac.is_some() || d.stand != Stand::Goes)).then(|| g.iter().map(|d| d.frac.unwrap_or(0.0)).sum::<f32>() / g.len() as f32),
        stand: if g.iter().any(|d| d.stand == Stand::Asks) {
            Stand::Asks
        } else if g.iter().all(|d| d.stand == Stand::Paused) {
            Stand::Paused
        } else {
            Stand::Goes
        },
    };
    (groups.into_iter().map(part).collect(), sign)
}

/// The colour of downloads beside an accent: one far from it, by its place in `ACCENTS`. For any other accent, as
/// Windows can have, the farthest of blue, teal and purple.
pub(super) fn partner(accent: Color32, dark: bool) -> Color32 {
    const OF: [usize; 7] = [1, 2, 1, 0, 0, 2, 0];
    let shade = |i: usize| if dark { ACCENTS[i].1 } else { ACCENTS[i].2 };
    let far = |c: Color32| (0..3).map(|i| (i32::from(accent[i]) - i32::from(c[i])).pow(2)).sum::<i32>();
    match (0..ACCENTS.len()).find(|&i| shade(i) == accent) {
        Some(i) => shade(OF[i]),
        None => (0..3).map(shade).max_by_key(|c| far(*c)).unwrap_or(accent),
    }
}

pub(super) fn colour(kind: Kind, stand: Stand) -> Color32 {
    match (stand, kind) {
        (Stand::Asks, _) => CAUTION(),
        (Stand::Paused, _) => DIM(),
        (_, Kind::Files) => ACCENT(),
        (_, Kind::Downloads) => partner(ACCENT(), pal().dark),
        (_, Kind::Other) => TEXT(),
    }
}

/// The part of a ring or bar that isn't filled: `LINE` alone is hardly seen.
pub(super) fn track() -> Color32 {
    if crate::theme::is_see_through() { DIM().gamma_multiply(0.4) } else { mix(LINE(), FAINT(), 0.5) }
}

/// Whether anything may move at all, and whether things swing into place: Explorer's don't.
pub(super) fn moves(_: &egui::Context) -> bool {
    !crate::motion::still()
}

/// A value on its way. Kept apart from `motion`, as the pieces come and go
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Spring {
    pub x: f32,
    v: f32,
    pub to: f32,
}

/// How long it takes, in seconds, and how much it gives.
type Way = (f32, f32);
const MOVE: Way = (0.25, 0.0);
const PANEL: Way = (0.35, 0.0);
const SETTLE: Way = (0.35, 0.2);

impl Spring {
    fn at(x: f32) -> Spring {
        Spring { x, v: 0.0, to: x }
    }

    pub fn rests(&self) -> bool {
        self.x == self.to && self.v == 0.0
    }

    /// The exact place after `t` seconds, however long a frame took.
    fn step(&mut self, t: f32, (time, bounce): Way) {
        if self.rests() {
            return;
        }
        let (w, y) = (std::f32::consts::TAU / time, self.x - self.to);
        let a = (1.0 - bounce) * w;
        let fades = (-a * t).exp();
        let (y, v) = if bounce > 0.0 {
            let b = (w * w - a * a).sqrt();
            let k = (self.v + a * y) / b;
            let (sin, cos) = (b * t).sin_cos();
            (fades * (y * cos + k * sin), fades * ((b * k - a * y) * cos - (a * k + b * y) * sin))
        } else {
            let k = self.v + a * y;
            (fades * (y + k * t), fades * (k - a * (y + k * t)))
        };
        (self.x, self.v) = (self.to + y, v);
        if y.abs() < 0.001 && v.abs() < 0.02 {
            *self = Spring::at(self.to);
        }
    }
}

const RADIUS: f32 = 8.75;
const LINE_W: f32 = 2.5;
/// Between two pieces, 2 points clear of their round ends, as a part of the circle.
const ROOM: f32 = (2.0 + LINE_W) / (std::f32::consts::TAU * RADIUS);
/// So much is always filled, so that nothing looks dead.
const LEAST: f32 = 0.04;

struct Piece {
    ids: Vec<Key>,
    /// the whole circle at the end
    end: bool,
    /// where it begins, how long it is, how much of it is filled and where that begins, as parts of the circle or piece
    from: Spring,
    len: Spring,
    fill: Spring,
    off: Spring,
    /// nobody knows how much there is: a bit of it goes round, since so many seconds
    round: Option<f32>,
    col: Color32,
    leaves: bool,
}

#[derive(Default)]
pub(super) struct Drawing {
    pieces: Vec<Piece>,
    sign: Sign,
    /// how far the sign in the middle is there, and the thin circle
    shown: Spring,
    rest: Spring,
    /// the ring gives a little once everything is done, so long after the tick began
    give: Spring,
    gives_in: Option<f32>,
    begun: bool,
}

impl Drawing {
    /// Sets out for what `ring` says.
    fn aim(&mut self, parts: &[Part], sign: Sign) {
        let whole = matches!(sign, Sign::Done | Sign::Failed) && parts.is_empty();
        let n = if whole { 1 } else { parts.len() };
        let mut before = 0.0;
        let old = std::mem::take(&mut self.pieces);
        let had = !old.is_empty();
        let mut old: Vec<Option<Piece>> = old.into_iter().map(Some).collect();
        let mut pieces = Vec::new();
        for k in 0..n {
            let part = parts.get(k);
            let (from, len) = if n > 1 { (k as f32 / n as f32 + ROOM / 2.0, 1.0 / n as f32 - ROOM) } else { (0.0, 1.0) };
            let frac = part.map_or(Some(1.0), |p| p.frac);
            let col = part.map_or(if sign == Sign::Failed { WARN() } else { ACCENT() }, |p| colour(p.kind, p.stand));
            // pieces of one kind flow together and come apart again: a new one goes on where one with the same in it is
            let same = |p: &Piece| part.is_some_and(|w| p.ids.iter().any(|i| w.ids.contains(i)));
            let at = old.iter().position(|p| p.as_ref().is_some_and(same)).or_else(|| old.iter().rposition(|p| p.as_ref().is_some_and(|p| whole && (p.end || !p.leaves))));
            let mut p = at.and_then(|i| old[i].take()).unwrap_or_else(|| Piece {
                ids: Vec::new(),
                end: whole,
                from: Spring::at(if had { before } else { from }),
                len: Spring::at(0.0),
                fill: Spring::at(frac.unwrap_or(0.3)),
                off: Spring::default(),
                round: None,
                col,
                leaves: false,
            });
            p.ids = part.map(|w| w.ids.clone()).unwrap_or_default();
            (p.end, p.col, p.leaves, p.from.to, p.len.to) = (whole, col, false, from, len);
            match frac {
                None => {
                    p.fill.to = 0.3;
                    p.round.get_or_insert(0.0);
                }
                Some(f) => {
                    if p.round.take().is_some() && n == 1 && p.off.x > 0.5 {
                        // the shorter way back to the start
                        p.off.x -= 1.0;
                    }
                    p.off.to = 0.0;
                    // a small step is simply there, a large one runs: with less than this, anything that's over in a
                    // few seconds would keep the window drawing without a break
                    let f = f.clamp(LEAST, 1.0);
                    if (f - p.fill.x).abs() < 0.06 && p.fill.rests() {
                        p.fill = Spring::at(f);
                    }
                    p.fill.to = f;
                }
            }
            before = p.from.x + p.len.x + ROOM / 2.0;
            pieces.push(p);
        }
        for mut p in old.into_iter().flatten() {
            if !p.leaves {
                p.from.to = p.from.x + p.len.x / 2.0;
            }
            (p.leaves, p.len.to) = (true, 0.0);
            pieces.push(p);
        }
        self.pieces = pieces;
        self.rest.to = if sign == Sign::Rest { 1.0 } else { 0.0 };
        if !std::mem::replace(&mut self.begun, true) {
            (self.sign, self.shown, self.rest, self.give) = (sign, Spring::at(1.0), Spring::at(self.rest.to), Spring::at(1.0));
        }
        if sign != self.sign {
            if !matches!((sign, self.sign), (Sign::Number(_), Sign::Number(_))) {
                self.shown = Spring { x: 0.0, v: 0.0, to: 1.0 };
            }
            self.gives_in = (sign == Sign::Done).then_some(0.22);
            self.sign = sign;
        }
    }

    /// True while anything is on its way.
    fn step(&mut self, t: f32, swings: bool) -> bool {
        let alone = self.pieces.iter().filter(|p| !p.leaves).count() == 1;
        for p in &mut self.pieces {
            if let Some(r) = &mut p.round {
                *r += t;
                p.off = Spring::at(if alone { *r / 1.4 % 1.0 } else { 0.35 - 0.35 * (*r * 2.6).cos() });
            }
        }
        if let Some(left) = &mut self.gives_in {
            *left -= t;
            if *left <= 0.0 {
                self.gives_in = None;
                self.give.v = 3.2;
            }
        }
        if !swings {
            self.gives_in = None;
        }
        let springs = self.pieces.iter_mut().flat_map(|p| [(&mut p.from, MOVE), (&mut p.len, MOVE), (&mut p.fill, PANEL), (&mut p.off, MOVE)]);
        let mut on = self.gives_in.is_some();
        for (s, way) in springs.chain([(&mut self.shown, MOVE), (&mut self.rest, MOVE), (&mut self.give, SETTLE)]) {
            if swings { s.step(t, way) } else { *s = Spring::at(s.to) }
            on |= !s.rests();
        }
        self.pieces.retain(|p| !p.leaves || p.len.x > 0.003);
        on
    }

    pub fn show(&mut self, ui: &Ui, at: egui::Pos2, parts: &[Part], sign: Sign) {
        self.aim(parts, sign);
        let ctx = ui.ctx();
        let moves = moves(ctx);
        // one that was away for a while goes on from where it was
        let on = self.step(ctx.input(|i| i.stable_dt).min(0.05), moves && !pal().explorer);
        if on {
            ctx.request_repaint();
        } else if moves && self.pieces.iter().any(|p| p.round.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        self.draw(ui.painter(), at, moves);
    }

    fn draw(&self, p: &egui::Painter, c: egui::Pos2, moves: bool) {
        let size = if self.give.x == 0.0 { 1.0 } else { self.give.x };
        let arc = |from: f32, len: f32, col: Color32| {
            let r = RADIUS * size;
            let place = |a: f32| c + r * vec2((a * std::f32::consts::TAU).sin(), -(a * std::f32::consts::TAU).cos());
            let n = (len * 64.0).ceil().max(1.0) as usize;
            // not `circle_stroke`, which lays its line outside the radius
            if len >= 0.999 {
                p.add(egui::Shape::closed_line((0..64).map(|k| place(k as f32 / 64.0)).collect(), Stroke::new(LINE_W, col)));
                return;
            }
            p.add(egui::Shape::line((0..=n).map(|k| place(from + len * k as f32 / n as f32)).collect(), Stroke::new(LINE_W, col)));
            for end in [from, from + len] {
                p.circle_filled(place(end), LINE_W / 2.0, col);
            }
        };
        if self.rest.x > 0.0 {
            p.circle_stroke(c, 8.5, Stroke::new(1.3_f32, DIM().gamma_multiply(self.rest.x.min(1.0))));
        }
        for x in &self.pieces {
            arc(x.from.x, x.len.x.clamp(0.0, 1.0), track().gamma_multiply((x.len.x / LEAST).clamp(0.0, 1.0)));
        }
        for x in &self.pieces {
            // standing still, three quarters are neither nothing nor done
            let (off, fill) = if x.round.is_some() && !moves { (0.0, 0.75) } else { (x.off.x, x.fill.x.clamp(LEAST, 1.0)) };
            arc(x.from.x + x.len.x * off, x.len.x.clamp(0.0, 1.0) * fill, x.col.gamma_multiply((x.len.x / LEAST).clamp(0.0, 1.0)));
        }
        let shown = self.shown.x.clamp(0.0, 1.0);
        // under the pointer and with a click only the sign moves: the ring says how far things are
        let sign = size * (1.0 + 0.16 * live::pose(p.ctx(), "activity", false).map_or(0.0, |p| p.out())); // i18n-ignore: told apart by it
        let at = |x: f32, y: f32| c + sign * vec2(x - 10.0, y - 10.0);
        let line = |pts: Vec<egui::Pos2>, w: f32, col: Color32| {
            for end in [pts.first(), pts.last()].into_iter().flatten() {
                p.circle_filled(*end, w / 2.0, col);
            }
            p.add(egui::Shape::line(pts, Stroke::new(w, col)));
        };
        let tick = |w: f32, col: Color32| {
            // drawn as with a pen: the short part is about a third of the way
            let (a, b, z) = (at(6.6, 10.3), at(9.0, 12.6), at(13.5, 7.7));
            let short = (shown / 0.33).min(1.0);
            let mut pts = vec![a, a + (b - a) * short];
            if shown > 0.33 {
                pts.push(b + (z - b) * ((shown - 0.33) / 0.67));
            }
            if shown > 0.0 {
                line(pts, w, col);
            }
        };
        match self.sign {
            Sign::None => {}
            Sign::Rest => tick(1.3, DIM()),
            Sign::Done => tick(1.8, ACCENT()),
            Sign::Failed => {
                let col = WARN().gamma_multiply(shown);
                line(vec![at(10.0, 6.0), at(10.0, 10.6)], 2.0, col);
                p.circle_filled(at(10.0, 13.7), 1.2, col);
            }
            Sign::Paused => {
                for x in [8.0, 12.0] {
                    line(vec![at(x, 7.5), at(x, 12.5)], 1.8, DIM().gamma_multiply(shown));
                }
            }
            Sign::Asks => {
                let col = CAUTION().gamma_multiply(shown);
                // round from the left over the top, and down to the middle
                let mut pts: Vec<egui::Pos2> = (0..=12).map(|k| std::f32::consts::PI * (1.0 + 1.33 * k as f32 / 12.0)).map(|a| at(10.0 + 2.1 * a.cos(), 8.2 + 2.1 * a.sin())).collect();
                pts.push(at(10.15, 10.5));
                pts.push(at(10.0, 11.3));
                line(pts, 1.7, col);
                p.circle_filled(at(10.0, 13.9), 1.1, col);
            }
            Sign::Number(n) => {
                p.text(c, Align2::CENTER_CENTER, n.to_string(), FontId::proportional(if n > 9 { 8.5 } else { 9.5 }), TEXT().gamma_multiply(shown));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_gets_there_and_rests_whatever_the_frames_are() {
        for way in [MOVE, PANEL, SETTLE] {
            let (mut fine, mut coarse) = (Spring { x: 0.0, v: 0.0, to: 1.0 }, Spring { x: 0.0, v: 0.0, to: 1.0 });
            for _ in 0..100 {
                fine.step(0.001, way);
            }
            coarse.step(0.1, way);
            assert!((fine.x - coarse.x).abs() < 0.001, "{fine:?} {coarse:?}");
            for _ in 0..30 {
                coarse.step(0.05, way);
            }
            assert!(coarse.rests() && coarse.x == 1.0, "an idle window draws nothing");
        }
    }

    #[test]
    fn the_drawing_comes_to_rest() {
        let part = |n: u64, frac| Part { ids: vec![Key::Own(n)], kind: Kind::Files, frac, stand: Stand::Goes };
        let mut d = Drawing::default();
        let mut settle = |parts: &[Part], sign| {
            for _ in 0..60 {
                d.aim(parts, sign);
                if !d.step(0.033, true) {
                    return d.pieces.iter().map(|p| (p.len.x * 100.0).round() as i32).collect::<Vec<_>>();
                }
            }
            panic!("it never rests");
        };
        assert!(settle(&[], Sign::Rest).is_empty());
        assert_eq!(settle(&[part(1, Some(0.5))], Sign::None), [100]);
        assert_eq!(settle(&[part(1, Some(0.5)), part(2, Some(0.1))], Sign::None), [42, 42]);
        // four of a kind are one piece, which goes on from one of the two
        let all = Part { ids: (1..=4).map(Key::Own).collect(), ..part(1, Some(0.3)) };
        assert_eq!(settle(&[all], Sign::Number(4)), [100]);
        assert_eq!(settle(&[], Sign::Done), [100]);
        assert!(settle(&[], Sign::Rest).is_empty());
    }
}
