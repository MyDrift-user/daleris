//! A film or music in the quick preview, with what it takes to use it: play and pause, a place to go to, how loud.
//! `crate::media` plays it.

use super::*;
use crate::media::{Player, State, Tell};

const CONTROLS: f32 = 44.0;

pub(super) struct MediaView {
    player: Player,
    state: State,
    picture: Option<TextureHandle>,
    /// what music shows, and a film that doesn't play
    cover: Option<TextureHandle>,
    /// where the handle is while it's dragged
    dragged: Option<f64>,
}

impl MediaView {
    pub fn open(path: &Path, cover: Option<TextureHandle>, volume: f64, ctx: &egui::Context) -> MediaView {
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        MediaView { player: Player::open(path, volume, (size.x as u32, size.y as u32), ctx.clone()), state: State::default(), picture: None, cover, dragged: None }
    }

    fn toggle(&mut self) {
        self.player.tell(if self.state.playing { Tell::Pause } else { Tell::Play });
    }

    /// A key while it's in front, with Ctrl, as the plain ones are the list's. True if it's for the player.
    pub fn key(&mut self, k: Key, m: egui::Modifiers) -> bool {
        match k {
            Key::Space if m.command => self.toggle(),
            Key::ArrowLeft if m.command => self.player.tell(Tell::Seek((self.state.at - 5.0).max(0.0))),
            Key::ArrowRight if m.command => self.player.tell(Tell::Seek((self.state.at + 5.0).min(self.state.length))),
            _ => return false,
        }
        true
    }

    /// Draws it. `icon` stands in where there's no picture; `volume` is how loud, below 0 while muted.
    pub fn ui(&mut self, ui: &mut Ui, volume: &mut f64, icon: impl FnOnce(&mut Ui, Rect)) {
        let all = ui.max_rect();
        let area = Rect::from_min_max(all.min, pos2(all.right(), all.bottom() - CONTROLS));
        let px = ui.ctx().pixels_per_point();
        self.state = self.player.state(((area.width() * px) as u32, (area.height() * px) as u32));
        if let Some(i) = self.player.frame() {
            match &mut self.picture {
                Some(t) => t.set(i, egui::TextureOptions::LINEAR),
                None => self.picture = Some(ui.ctx().load_texture("film", i, egui::TextureOptions::LINEAR)),
            }
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let (Some(t), Some((w, h)), None) = (&self.picture, self.state.picture, &self.state.trouble) {
            // as large as it is, or as there's room for
            let s = (area.width() / w as f32).min(area.height() / h as f32).min(1.0 / px);
            ui.painter().image(t.id(), Rect::from_center_size(area.center(), vec2(w as f32, h as f32) * s), uv, Color32::WHITE);
        } else if self.state.ready || self.state.trouble.is_some() {
            let side = area.height().min(area.width()).min(260.0) - 40.0;
            let r = Rect::from_center_size(area.center() - vec2(0.0, 14.0), vec2(side, side));
            match &self.cover {
                Some(t) => {
                    ui.painter().image(t.id(), fit_rect(r, t.size_vec2()), uv, Color32::WHITE);
                }
                None => icon(ui, r),
            }
            if let Some(why) = &self.state.trouble {
                ui.painter().text(pos2(area.center().x, r.bottom() + 24.0), Align2::CENTER_CENTER, why, FontId::proportional(13.5), DIM());
            }
        }
        if ui.interact(area, ui.scope_id().with("film"), Sense::click()).clicked() && self.state.ready {
            self.toggle();
        }
        if self.state.trouble.is_some() {
            return;
        }
        let bar = Rect::from_min_max(pos2(all.left(), area.bottom() + 8.0), all.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (glyph, tip) = if self.state.playing { (I_PAUSE, tr("Pause (Ctrl+Space)")) } else { (I_PLAY, tr("Play (Ctrl+Space)")) };
            if icon_button(ui, glyph, tip, self.state.ready).clicked() {
                self.toggle();
            }
            let at = self.dragged.unwrap_or(self.state.at).min(self.state.length.max(0.0));
            let long = self.state.length >= 3600.0;
            let time = |ui: &mut Ui, s: f64| ui.add_sized(vec2(if long { 60.0 } else { 44.0 }, 30.0), egui::Label::new(egui::RichText::new(clock(s, long)).size(12.5).color(DIM())));
            time(ui, at);
            // what's right of the line: the length, the loudspeaker, and how loud where there's room
            let loud = if ui.available_width() > 360.0 { 90.0 + 8.0 } else { 0.0 };
            let width = ui.available_width() - (if long { 60.0 } else { 44.0 }) - 32.0 - loud - 16.0;
            let part = if self.state.length > 0.0 { at / self.state.length } else { 0.0 };
            let r = track(ui, width.max(40.0), part, self.state.ready && self.state.length > 0.0, tr("Position"));
            if let Some(to) = r.1 {
                let to = to * self.state.length;
                if self.dragged != Some(to) {
                    self.dragged = Some(to);
                    self.player.tell(Tell::Seek(to));
                }
            }
            if !r.0.is_pointer_button_down_on() {
                self.dragged = None;
            }
            time(ui, self.state.length);
            let was = *volume;
            let muted = *volume < 0.0;
            if icon_button(ui, if muted { I_MUTE } else { I_VOLUME }, if muted { tr("Sound on") } else { tr("Mute") }, true).clicked() {
                // the sign keeps how loud it was
                *volume = if muted { -*volume } else { -volume.max(0.01) };
            }
            if loud > 0.0
                && let Some(to) = track(ui, 90.0, volume.max(0.0), true, tr("Volume")).1
            {
                *volume = to;
            }
            if *volume != was {
                self.player.tell(Tell::Volume(volume.max(0.0)));
            }
        });
    }
}

/// A line with a handle: how far it is, from 0 to 1, and where it's being put.
fn track(ui: &mut Ui, width: f32, part: f64, enabled: bool, name: &str) -> (Response, Option<f64>) {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 30.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, part * 100.0, name));
    let line = Rect::from_center_size(r.center(), vec2(r.width() - 12.0, 4.0));
    let to = resp.interact_pointer_pos().filter(|_| enabled && (resp.is_pointer_button_down_on() || resp.clicked())).map(|p| f64::from(((p.x - line.left()) / line.width()).clamp(0.0, 1.0)));
    let x = line.left() + line.width() * to.unwrap_or(part).clamp(0.0, 1.0) as f32;
    let p = ui.painter();
    p.rect_filled(line, CornerRadius::same(2), TRACK());
    p.rect_filled(Rect::from_min_max(line.min, pos2(x, line.bottom())), CornerRadius::same(2), if enabled { ACCENT() } else { FAINT() });
    if enabled {
        p.circle_filled(pos2(x, r.center().y), if resp.hovered() || to.is_some() { 7.0 } else { 6.0 }, ACCENT());
    }
    (resp, to)
}

/// 3:07, or 1:03:07 where one of them has hours.
fn clock(seconds: f64, long: bool) -> String {
    let s = seconds.max(0.0) as u64;
    if long { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn time_is_written_as_on_a_player() {
        let c = super::clock;
        assert_eq!((c(187.9, false), c(187.0, true), c(3787.0, true), c(-1.0, false)), ("3:07".into(), "0:03:07".into(), "1:03:07".into(), "0:00".into()));
    }
}
