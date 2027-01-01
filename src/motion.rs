//! What moves in Daleris's own look, and how: a spring that knows where it is at any moment, so that it takes the same
//! way at any number of frames a second, keeps its speed when it's sent elsewhere, and asks for no more frames once it
//! has arrived. Only pictures move: what can be clicked is at its last place from the start.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use eframe::egui::{self, emath::TSTransform, vec2, Context, Id, LayerId, Pos2, Rect};

/// About how long a move takes, in seconds: what's pressed, menus and switches,
pub const QUICK: f32 = 0.15;
/// tabs, what marks the chosen one, sections,
pub const MOVE: f32 = 0.25;
/// and whole sheets.
pub const SHEET: f32 = 0.35;

/// "Animations" in Settings, as the settings file calls them.
pub const CHOICES: [&str; 3] = ["system", "on", "off"]; // i18n-ignore: values in the settings file

/// The place in `CHOICES` of the one set.
static CHOSEN: AtomicU8 = AtomicU8::new(0);
static SYSTEM_STILL: AtomicBool = AtomicBool::new(false);

pub fn choose(wanted: &str) {
    CHOSEN.store(CHOICES.iter().position(|c| *c == wanted).unwrap_or(0) as u8, Ordering::Relaxed);
}

/// What the system was last found to want, see `system_still`.
pub fn set_system_still(still: bool) {
    SYSTEM_STILL.store(still, Ordering::Relaxed);
}

/// Nothing is to move.
pub fn still() -> bool {
    match CHOSEN.load(Ordering::Relaxed) {
        0 => SYSTEM_STILL.load(Ordering::Relaxed),
        n => n == 2,
    }
}

/// Explorer's look has no moves but those it always had.
pub fn moves() -> bool {
    !still() && crate::theme::own()
}

/// Whether the system is set to do without animations. Asks it, so not while drawing.
pub fn system_still() -> bool {
    if let Ok(v) = std::env::var("DALERIS_TEST_STILL") {
        return v == "1";
    }
    asks_for_still()
}

/// "Animation effects" in Windows's settings.
#[cfg(windows)]
fn asks_for_still() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut on = windows::core::BOOL(1);
    let asked = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    asked.is_ok() && !on.as_bool()
}

/// "Reduce motion" in the settings of macOS.
#[cfg(target_os = "macos")]
fn asks_for_still() -> bool {
    use objc2::{class, msg_send, runtime::AnyObject};
    // may be asked from any thread
    unsafe {
        let all: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        !all.is_null() && msg_send![all, accessibilityDisplayShouldReduceMotion]
    }
}

/// Reduced motion as desktops tell every program, or as GNOME has it in its own settings.
#[cfg(all(unix, not(target_os = "macos")))]
fn asks_for_still() -> bool {
    use crate::theme::{cached_query, Asked};
    static PORTAL: Asked = std::sync::Mutex::new(None);
    static REDUCED: Asked = std::sync::Mutex::new(None);
    static ENABLED: Asked = std::sync::Mutex::new(None);
    let portal = ["call", "--session", "--timeout", "2", "--dest", "org.freedesktop.portal.Desktop", "--object-path", "/org/freedesktop/portal/desktop", "--method", "org.freedesktop.portal.Settings.Read", "org.freedesktop.appearance", "reduced-motion"]; // i18n-ignore: the desktop's own names
    // the answer is a number in boxes, as in (<<uint32 1>>,)
    cached_query(&PORTAL, "gdbus", &portal).is_some_and(|v| v.contains("uint32 1"))
        || cached_query(&REDUCED, "gsettings", &["get", "org.gnome.desktop.a11y.interface", "reduced-motion"]).is_some_and(|v| v.trim_matches('\'') == "reduce") // i18n-ignore: the desktop's own names
        || cached_query(&ENABLED, "gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]).is_some_and(|v| v == "false") // i18n-ignore: the desktop's own names
}

/// Something on its way: where it is, how fast it moves, where to, when that was worked out and in which pass.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub at: f32,
    speed: f32,
    pub to: f32,
    when: f64,
    pass: u64,
}

impl Spring {
    /// One that rests there.
    pub fn new(at: f32) -> Spring {
        Spring { at, speed: 0.0, to: at, when: 0.0, pass: 0 }
    }

    /// The place it counts from is another one.
    pub fn shift(&mut self, by: f32) {
        (self.at, self.to) = (self.at + by, self.to + by);
    }

    /// Where it is in this frame. Asks for the next one while it's on its way.
    pub fn run(&mut self, ctx: &Context, takes: f32, near: f32) -> f32 {
        if !moves() {
            (self.at, self.speed) = (self.to, 0.0);
        }
        self.go_on(ctx, takes, near)
    }

    /// The same in Explorer's look too, whose icons move as in Windows.
    pub fn go_on(&mut self, ctx: &Context, takes: f32, near: f32) -> f32 {
        let (now, frame) = ctx.input(|i| (i.time, f64::from(i.predicted_dt)));
        if still() {
            (self.at, self.speed) = (self.to, 0.0);
        } else if !self.rests() {
            // the time it lay still doesn't count, and a frame that took long doesn't throw it
            let t = if self.speed == 0.0 { frame } else { now - self.when }.clamp(0.0, 0.05) as f32;
            self.go(t, takes, near);
            if !self.rests() {
                ctx.request_repaint();
            }
        }
        (self.when, self.pass) = (now, ctx.cumulative_pass_nr());
        self.at
    }

    /// `t` seconds further. `near` is how close is there.
    fn go(&mut self, t: f32, takes: f32, near: f32) {
        let (w, x, v) = (std::f32::consts::TAU / takes, self.at - self.to, self.speed);
        let (c, e) = (v + w * x, (-w * t).exp());
        let (x, v) = ((x + c * t) * e, (v - w * c * t) * e);
        (self.at, self.speed) = if x.abs() < near && v.abs() < near * w { (self.to, 0.0) } else { (self.to + x, v) };
    }

    fn rests(&self) -> bool {
        self.at == self.to && self.speed == 0.0
    }
}

/// Where what goes by `id` is on its way to `to`. The first time, and when it wasn't there in the pass before, it's there
/// at once.
pub fn spring(ctx: &Context, id: Id, to: f32, takes: f32, near: f32) -> f32 {
    spring_from(ctx, id, to, to, takes, near)
}

/// The same, coming from `start` the first time.
pub fn spring_from(ctx: &Context, id: Id, start: f32, to: f32, takes: f32, near: f32) -> f32 {
    if !moves() {
        return to;
    }
    let pass = ctx.cumulative_pass_nr();
    let mut s = ctx.data(|d| d.get_temp::<Spring>(id)).filter(|s| pass - s.pass <= 1).unwrap_or(Spring::new(start));
    s.to = to;
    s.run(ctx, takes, near);
    ctx.data_mut(|d| d.insert_temp(id, s));
    s.at
}

/// From 0 to 1 and back: whether something is on.
pub fn part(ctx: &Context, id: Id, on: bool, takes: f32) -> f32 {
    spring(ctx, id, f32::from(u8::from(on)), takes, 0.004)
}

/// Puts what goes by `id` at a place, from where it goes on.
pub fn put(ctx: &Context, id: Id, at: f32) {
    let (when, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    ctx.data_mut(|d| d.insert_temp(id, Spring { at, speed: 0.0, to: at, when, pass }));
}

/// Whether it was there in the pass before.
pub fn known(ctx: &Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<Spring>(id)).is_some_and(|s| ctx.cumulative_pass_nr() - s.pass <= 1)
}

/// Where it was last, or 0.
pub fn seen(ctx: &Context, id: Id) -> f32 {
    ctx.data(|d| d.get_temp::<Spring>(id)).map_or(0.0, |s| s.at)
}

/// A layer that was just drawn at its place, such as a menu, grows while it's new, out of the point of it nearest to
/// where the pointer was then.
pub fn grow(ctx: &Context, layer: LayerId, at: Rect) {
    grow_from(ctx, layer, at, None);
}

/// The same, out of `root` where that's said.
pub fn grow_from(ctx: &Context, layer: LayerId, at: Rect, root: Option<Pos2>) {
    let (id, start) = (layer.id.with("grows"), layer.id.with("grows-from"));
    let new = !known(ctx, id);
    let p = spring_from(ctx, id, 0.0, 1.0, QUICK, 0.004);
    if new {
        let pointer = root.or(ctx.pointer_latest_pos()).unwrap_or(at.min);
        ctx.data_mut(|d| d.insert_temp(start, pointer));
    }
    if p < 1.0 {
        let from = at.clamp(ctx.data(|d| d.get_temp::<Pos2>(start)).unwrap_or(at.min));
        let scale = 0.94 + 0.06 * p;
        ctx.transform_layer_shapes_after_rounding(layer, TSTransform::new(from.to_vec2() * (1.0 - scale), scale));
    }
}

/// Everything drawn on the layer since `start` is shown `by` lower, and nothing of it below `end`. Where it may be drawn at
/// all stays as it is.
pub fn lower(ctx: &Context, layer: LayerId, start: egui::layers::ShapeIdx, by: f32, end: Option<f32>) {
    if by == 0.0 && end.is_none() {
        return;
    }
    let to = TSTransform::from_translation(vec2(0.0, by));
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for i in start.0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                s.transform_after_tessellation = to * s.transform_after_tessellation;
                s.clip_rect.max.y = end.map_or(s.clip_rect.max.y, |e| s.clip_rect.max.y.min(e));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_rest(at: f32) -> Spring {
        Spring::new(at)
    }

    #[test]
    fn the_way_is_the_same_at_any_number_of_frames() {
        let way = |rate: usize| {
            let mut s = Spring { to: 200.0, ..at_rest(0.0) };
            for n in 0..rate / 2 {
                // sent back on the way, with the speed it has
                if n == rate / 10 {
                    s.to = -50.0;
                }
                s.go(1.0 / rate as f32, MOVE, 0.0);
            }
            (s.at, s.speed)
        };
        let (slow, fast) = (way(60), way(240));
        assert!((slow.0 - fast.0).abs() < 0.05 && (slow.1 - fast.1).abs() < 0.5, "{slow:?} {fast:?}");
    }

    #[test]
    fn it_never_goes_past_and_comes_to_rest() {
        let mut s = Spring { to: 200.0, ..at_rest(0.0) };
        let mut frames = 0;
        while !s.rests() {
            let before = s.at;
            s.go(1.0 / 60.0, MOVE, 0.1);
            frames += 1;
            assert!(s.at >= before && s.at <= 200.0 && frames < 60, "{s:?} after {frames}");
        }
        assert!(frames < 30, "{frames}");
    }

    #[test]
    fn a_window_where_everything_arrived_is_left_alone() {
        let ctx = Context::default();
        crate::theme::apply(&ctx, crate::theme::Palette::new(true, crate::theme::ACCENTS[0].1));
        let (id, mut seen, mut asks) = (Id::unique("spring-test"), Vec::new(), Vec::new());
        for n in 0..80 {
            let input = egui::RawInput { time: Some(f64::from(n) / 60.0), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| seen.push(spring(ui.ctx(), id, if n < 5 { 0.0 } else { 100.0 }, MOVE, 0.1)));
            out.textures_delta.clear();
            asks.push(out.viewport_output.values().any(|v| v.repaint_delay < std::time::Duration::from_secs(1)));
        }
        assert!(seen[4] == 0.0 && seen[8] > 0.0 && seen[8] < 100.0, "{seen:?}");
        assert!(asks[10] && !asks[60..].contains(&true), "{asks:?}");
        assert_eq!(seen.last(), Some(&100.0));
    }
}
