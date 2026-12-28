//! Space shows the selected item large, over the window: a picture, a text, what's in a folder or an archive, or the
//! system's own picture of a film or document. The arrow keys go on through the list underneath, Space or Esc closes it.

use super::*;
use crate::motion;

pub(super) struct QuickLook {
    path: PathBuf,
    name: String,
    /// "PDF File, 2 MB, 2026-12-25 20:41"
    about: String,
    is_dir: bool,
    ext: String,
    attrs: u32,
    generation: u64,
    content: Look,
    /// when it was asked for
    since: f64,
}

/// What's on the way back to its item once quick look is closed: the picture, or else the sheet, from where it was.
pub(super) struct Shown {
    picture: Option<TextureHandle>,
    at: Rect,
    id: egui::Id,
}

/// So long the window waits for what it's to show, in seconds. An empty one first would be a flash.
const WAITS: f64 = 0.25;

/// What there is to show. The one before stays until the next is there, so going through pictures doesn't flicker.
pub(super) enum Look {
    Nothing,
    Picture(TextureHandle),
    Text { lines: Vec<String>, more: bool },
    Pdf(Box<pdf_view::PdfView>),
    Media(Box<media_view::MediaView>),
    /// drawn by a program made for it, as in Explorer's preview pane
    #[cfg(windows)]
    Handler(crate::preview::Preview),
    /// in a folder or an archive: names, whether each is a folder, and sizes
    List { items: Vec<(String, bool, u64)>, more: usize },
    /// only its icon, and why if that's worth saying
    Icon(Option<String>),
}

/// The same before it's in the graphics card's memory, made away from the window.
enum Read {
    Pdf(PathBuf),
    /// with the cover, for music
    Media(PathBuf, Option<egui::ColorImage>),
    #[cfg(windows)]
    Handler(PathBuf, windows::core::GUID),
    Picture(egui::ColorImage),
    Text { lines: Vec<String>, more: bool },
    List { items: Vec<(String, bool, u64)>, more: usize },
    Icon(Option<String>),
}

const MOST_TEXT: u64 = 2 << 20;
const MOST_ITEMS: usize = 2000;

/// Reads what's shown of an item, at most `side` pixels a side for a picture.
fn read(p: &Path, e: &Entry, side: u32) -> Read {
    if e.attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) != 0 {
        return Read::Icon(Some(tr("Only online. Opening it downloads it").into()));
    }
    // off a server it's fetched first, and then it's a file like any other
    let fetched = match fsx::is_remote(p) && !e.is_dir {
        true => match crate::remote::opened::peek(p, 64 << 20) {
            Ok(c) => Some(c),
            Err(why) => return Read::Icon(Some(why.to_string())),
        },
        false => None,
    };
    let p = fetched.as_deref().unwrap_or(p);
    let in_archive = crate::archive::is_inside(p);
    if e.is_dir || (crate::archive::is_name(&e.name) && !in_archive) {
        let mut all: Vec<Entry> = Vec::new();
        if let Err(why) = fsx::list_dir(p, &AtomicBool::new(false), |b| all.extend(b)) {
            return Read::Icon(Some(why.detail));
        }
        all.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.lower, &b.lower)));
        let more = all.len().saturating_sub(MOST_ITEMS);
        return Read::List { items: all.into_iter().take(MOST_ITEMS).map(|e| (e.name.to_string(), e.is_dir, e.size)).collect(), more };
    }
    let copy = match in_archive {
        true if e.size > 256 << 20 => return Read::Icon(Some(tr("Too large to show out of an archive").into())),
        true => match crate::archive::to_temp(p) {
            Ok(c) => Some(c),
            Err(why) => return Read::Icon(Some(why.say())),
        },
        false => None,
    };
    let p = copy.as_deref().unwrap_or(p);
    // a pipe or a device, which may never end, whatever its name says
    if std::fs::metadata(p).is_ok_and(|m| !m.is_file()) {
        return Read::Icon(None);
    }
    if is_text_ext(e.ext()) || (e.ext().is_empty() && e.size < MOST_TEXT) {
        if let Some((lines, more)) = text(p) {
            return Read::Text { lines, more };
        }
    }
    if e.ext() == "pdf" {
        return Read::Pdf(p.to_path_buf());
    }
    if crate::media::is_playable(e.ext()) {
        // of a film only where its player may be missing: it takes a moment, and the film's own first picture comes soon
        let first = kind_of(e.ext(), false) == Kind::Audio || cfg!(all(unix, not(target_os = "macos")));
        return Read::Media(p.to_path_buf(), first.then(|| picture(p, side)).flatten());
    }
    #[cfg(windows)]
    if kind_of(e.ext(), false) != Kind::Image
        && let Some(with) = crate::preview::handler(e.ext())
    {
        if !crate::preview::may_have(p, &with) {
            return Read::Icon(Some(tr("From the internet, so other programs don't get to preview it. Its properties can unblock it").into()));
        }
        return Read::Handler(p.to_path_buf(), with);
    }
    picture(p, side).map_or(Read::Icon(None), Read::Picture)
}

fn picture(p: &Path, side: u32) -> Option<egui::ColorImage> {
    let shown = shell::picture(p, side);
    #[cfg(target_os = "macos")]
    let shown = shown.or_else(|| shell::document(p, side));
    let i = shown.filter(|i| i.w > 0 && i.h > 0)?;
    let size = [i.w, i.h];
    Some(if i.premultiplied { egui::ColorImage::from_rgba_premultiplied(size, &i.rgba) } else { egui::ColorImage::from_rgba_unmultiplied(size, &i.rgba) })
}

/// The lines of a text file, and whether there's more of it. None when it isn't text.
fn text(p: &Path) -> Option<(Vec<String>, bool)> {
    use std::io::Read;
    let mut buf = Vec::new();
    crate::util::open_plain(p).ok()?.take(MOST_TEXT + 1).read_to_end(&mut buf).ok()?;
    let more = buf.len() as u64 > MOST_TEXT;
    buf.truncate(MOST_TEXT as usize);
    let text = match buf.as_slice() {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        b if b.iter().take(8192).any(|&c| c == 0) => return None,
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        b => String::from_utf8_lossy(b).into_owned(),
    };
    // a line without an end, as in packed web files, would take the window long to lay out
    let short = |l: &str| l.char_indices().nth(4000).map_or(l, |(i, _)| &l[..i]).replace('\t', "    ");
    Some((text.lines().map(short).collect(), more))
}

impl App {
    /// Space: shows what's selected, or puts it away again.
    pub(super) fn toggle_quick_look(&mut self, t: &Tab) {
        if self.quick_look.take().is_none() {
            self.follow_quick_look(t, true);
        }
    }

    /// Shows the item the cursor is on now, when that's another one.
    fn follow_quick_look(&mut self, t: &Tab, open: bool) {
        let row = if t.loc == Loc::Duplicates { self.duplicates.row() } else { t.cursor.and_then(|c| self.rows(t, c..c + 1).pop()).filter(|r| t.sel.contains(&r.key)) };
        let Some(row) = row else {
            self.quick_look = None;
            return;
        };
        if self.quick_look.as_ref().map_or(!open, |q| q.path == row.path) {
            return;
        }
        let mut about = vec![self.type_name(&row.ext, row.is_dir)];
        if !row.is_dir {
            about.push(fmt_size(row.size));
        }
        if row.mtime > 0 {
            about.push(fmt_filetime(row.mtime));
        }
        let (generation, content) = self.quick_look.take().map_or((0, Look::Nothing), |q| (q.generation + 1, q.content));
        self.quick_look_wanted.store(generation, Ordering::Relaxed);
        self.quick_look = Some(QuickLook { path: row.path.clone(), name: row.name.clone(), about: about.join(", "), is_dir: row.is_dir, ext: row.ext.clone(), attrs: row.attrs, generation, content, since: self.ctx.input(|i| i.time) });
        let entry = Entry { lower: fsx::lower_of(&row.name.as_str().into()), name: row.name.as_str().into(), is_dir: row.is_dir, size: row.size, mtime: row.mtime, ctime: row.ctime, atime: 0, attrs: row.attrs, raw: None };
        let screen = self.ctx.content_rect().size() * self.ctx.pixels_per_point();
        let side = (screen.x.max(screen.y).ceil() as u32).clamp(256, 2048);
        let (p, wanted) = (row.path.clone(), self.quick_look_wanted.clone());
        // passed over by the time it's its turn, as when an arrow key is held down
        let job = move || (wanted.load(Ordering::Relaxed) == generation).then(|| read(&p, &entry, side));
        self.away(&row.path, "quick-look", job, move |app, got| {
            let Some(got) = got else { return };
            let ctx = app.ctx.clone();
            let volume = app.volume.max(0.0);
            #[cfg(windows)]
            let window = app.hwnd;
            if let Some(q) = app.quick_look.as_mut().filter(|q| q.generation == generation) {
                q.content = match got {
                    Read::Picture(i) => Look::Picture(ctx.load_texture("quick-look", i, egui::TextureOptions::LINEAR)),
                    Read::Text { lines, more } => Look::Text { lines, more },
                    Read::List { items, more } => Look::List { items, more },
                    Read::Pdf(p) => Look::Pdf(Box::new(pdf_view::PdfView::open(p, &ctx))),
                    Read::Media(p, cover) => Look::Media(Box::new(media_view::MediaView::open(&p, cover.map(|i| ctx.load_texture("cover", i, egui::TextureOptions::LINEAR)), volume, &ctx))),
                    #[cfg(windows)]
                    Read::Handler(p, with) => Look::Handler(crate::preview::Preview::open(p, with, window, [BG(), TEXT()], ctx)),
                    Read::Icon(why) => Look::Icon(why),
                };
            }
        });
    }

    /// Where the item the cursor is on shows its picture now, `of` this size, or a point in the middle of the window.
    fn picture_place(&self, ctx: &egui::Context, of: egui::Vec2) -> Rect {
        let seen = self.cursor_pic.filter(|(pass, r)| ctx.cumulative_pass_nr() == *pass && self.list_area.contains(r.center())).map(|(_, r)| r);
        seen.map_or(Rect::from_center_size(ctx.content_rect().center(), of * 0.5), |r| Rect::from_center_size(r.center(), of * (r.width() / of.x).min(r.height() / of.y)))
    }

    /// Back to the item, which may be another one by now.
    fn quick_look_leaves(&mut self, ctx: &egui::Context) {
        let Some(s) = &self.look_leaves else { return };
        let p = motion::spring_from(ctx, s.id, 0.0, 1.0, motion::MOVE, 0.004);
        if p >= 1.0 {
            self.look_leaves = None;
            return;
        }
        let r = s.at.lerp_towards(&self.picture_place(ctx, s.at.size()), p);
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("quick-look-leaves")));
        painter.rect_filled(ctx.content_rect(), CornerRadius::ZERO, Color32::from_black_alpha((100.0 * (1.0 - p).powi(2)) as u8));
        match &s.picture {
            Some(tex) => {
                let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.add(egui::epaint::RectShape::filled(r, CornerRadius::same(8), Color32::WHITE.gamma_multiply(((1.0 - p) * 5.0).min(1.0))).with_texture(tex.id(), all).with_round_to_pixels(false));
            }
            None => _ = painter.rect_filled(r, CornerRadius::same(R_SHEET()), RAISED().gamma_multiply((1.0 - p).powi(2))),
        }
    }

    pub(super) fn quick_look_ui(&mut self, ctx: &egui::Context, t: &Tab) {
        if self.quick_look.is_none() {
            if let Some(s) = self.look_shown.take().filter(|_| motion::moves()) {
                self.look_leaves = Some(s);
            }
            self.quick_look_leaves(ctx);
            return;
        }
        self.look_leaves = None;
        self.follow_quick_look(t, false);
        let waited = self.quick_look.as_ref().filter(|q| matches!(q.content, Look::Nothing)).map(|q| ctx.input(|i| i.time) - q.since);
        if let Some(w) = waited.filter(|w| *w < WAITS) {
            ctx.request_repaint_after(Duration::from_secs_f64(WAITS - w + 0.01));
            return;
        }
        let Some(mut q) = self.quick_look.take() else { return };
        let mut keep = true;
        let room = ctx.content_rect().size() - vec2(96.0, 72.0);
        let size = vec2(room.x.clamp(320.0, 1500.0), room.y.clamp(240.0, 1100.0));
        // in Daleris's own look a picture has no more around it than it needs
        let picture = match &q.content {
            Look::Picture(tex) if own() => Some(tex.clone()),
            _ => None,
        };
        let size = picture.as_ref().map_or(size, |tex| {
            let most = vec2(room.x.min(1000.0), room.y.min(712.0)) - vec2(16.0, 56.0);
            let pic = fit_rect(Rect::from_min_size(egui::Pos2::ZERO, most), tex.size_vec2() / ctx.pixels_per_point()).size();
            (pic + vec2(16.0, 56.0)).max(vec2(360.0, 160.0)).round()
        });
        let frame = egui::Frame::window(&ctx.global_style()).fill(RAISED()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(R_SHEET()).inner_margin(0);
        let modal = egui::Modal::new(egui::Id::unique("quick_look")).frame(frame).show(ctx, |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);
            let all = Rect::from_min_size(ui.min_rect().min, size);
            let bar = Rect::from_min_size(all.min, vec2(size.x, 48.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(16.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if icon_button(ui, I_CLOSE, &self.keys.tip(tr("Close"), "quicklook"), true).clicked() {
                    keep = false;
                }
                if icon_button(ui, I_FWD, &self.keys.tip(tr("Open"), "open"), true).clicked() {
                    self.acts.push(if q.is_dir { Act::Navigate(Loc::Dir(q.path.clone())) } else { Act::Open(q.path.clone()) });
                    keep = false;
                }
                if let Look::Pdf(p) = &mut q.content {
                    ui.add_space(8.0);
                    p.bar(ui);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let about = ui.fonts_mut(|f| f.layout_no_wrap(q.about.clone(), FontId::proportional(12.5), DIM()));
                    // the name before what's about it, where there isn't room for both
                    let wide = ui.available_width() > about.size().x + 160.0;
                    let name = truncated(ui, &q.name, FontId::proportional(15.0), TEXT(), ui.available_width() - if wide { about.size().x + 24.0 } else { 8.0 });
                    let y = bar.center().y;
                    let x = ui.cursor().left();
                    ui.painter().galley(pos2(x, y - name.size().y / 2.0), name.clone(), TEXT());
                    if wide {
                        ui.painter().galley(pos2(x + name.size().x + 12.0, y - about.size().y / 2.0), about, DIM());
                    }
                });
            });
            let body = Rect::from_min_max(pos2(all.left(), bar.bottom() + 1.0), all.max);
            if own() {
                if picture.is_none() {
                    ui.painter().rect_filled(Rect::from_min_max(body.min + vec2(8.0, -1.0), body.max - vec2(8.0, 8.0)), CornerRadius::same(8), BG());
                }
            } else {
                ui.painter().hline(all.x_range(), bar.bottom(), Stroke::new(1.0_f32, LINE()));
                let corners = CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 };
                ui.painter().rect_filled(body.shrink2(vec2(1.0, 0.0)), corners, BG());
            }
            let inside = if picture.is_some() { Rect::from_min_max(body.min + vec2(8.0, -1.0), body.max - vec2(8.0, 8.0)) } else { body.shrink(12.0) };
            ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| self.quick_look_body(ui, &mut q));
            #[cfg(windows)]
            if let Look::Handler(h) = &q.content {
                keep &= !h.escaped();
            }
        });
        if own() {
            // it grows out of the item's picture: everything after the shade behind it, scaled so that the picture, or the
            // whole sheet where there's none, begins as large as that
            let sheet = Rect::from_center_size(ctx.content_rect().center(), size);
            let at = picture.as_ref().map_or(sheet, |tex| fit_rect(Rect::from_min_max(sheet.min + vec2(8.0, 48.0), sheet.max - vec2(8.0, 8.0)), tex.size_vec2() / ctx.pixels_per_point()));
            let p = motion::spring_from(ctx, egui::Id::unique("quick-look-comes"), 0.0, 1.0, motion::SHEET, 0.002);
            if p < 1.0 {
                let now = self.picture_place(ctx, at.size()).lerp_towards(&at, p);
                let scale = now.width() / at.width();
                let to = egui::emath::TSTransform::new(now.min.to_vec2() - at.min.to_vec2() * scale, scale);
                ctx.graphics_mut(|g| {
                    let list = g.entry(modal.response.layer_id);
                    let end = list.next_idx();
                    list.transform_after_rounding_range(egui::layers::ShapeIdx(1.min(end.0)), end, to);
                });
            }
            self.look_shown = Some(Shown { picture, at, id: egui::Id::unique(("quick-look-goes", ctx.cumulative_pass_nr())) });
        }
        if keep && !modal.backdrop_response.clicked() {
            self.quick_look = Some(q);
        }
    }

    /// Keys the document in front has use for, instead of the list behind it.
    pub(super) fn quick_look_takes(&mut self, ev: &egui::Event, typing: bool) -> bool {
        let p = match self.quick_look.as_mut().map(|q| &mut q.content) {
            Some(Look::Pdf(p)) => p,
            Some(Look::Media(m)) => return matches!(ev, egui::Event::Key { key, pressed: true, modifiers, .. } if !typing && m.key(*key, *modifiers)),
            _ => return false,
        };
        match ev {
            egui::Event::Copy if !typing => p.selected().is_some_and(|t| {
                shell::clipboard_set_text(&t);
                true
            }),
            egui::Event::Key { key, pressed: true, modifiers, .. } if !typing || modifiers.command || matches!(key, Key::Escape | Key::F3) => p.key(*key, *modifiers),
            _ => false,
        }
    }

    fn quick_look_body(&mut self, ui: &mut Ui, q: &mut QuickLook) {
        let area = ui.max_rect();
        let more_below = |ui: &mut Ui, text: String| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(text).color(DIM()));
        };
        match &mut q.content {
            Look::Nothing => {
                let side = area.height().min(area.width()).min(220.0);
                self.draw_icon(ui, Rect::from_center_size(area.center(), vec2(side, side)), &q.path, &q.ext, q.is_dir, q.attrs);
            }
            Look::Pdf(p) => p.ui(ui),
            Look::Media(m) => {
                let mut volume = self.volume;
                m.ui(ui, &mut volume, |ui, r| self.draw_icon(ui, r, &q.path, &q.ext, false, q.attrs));
                self.volume = volume;
            }
            #[cfg(windows)]
            Look::Handler(h) => {
                let px = ui.ctx().pixels_per_point();
                let to = |v: f32| (v * px).round() as i32;
                if h.place(to(area.left()), to(area.top()), to(area.right()), to(area.bottom())) != crate::preview::State::Shown {
                    let side = area.height().min(area.width()).min(220.0);
                    self.draw_icon(ui, Rect::from_center_size(area.center(), vec2(side, side)), &q.path, &q.ext, false, q.attrs);
                }
            }
            Look::Picture(tex) => {
                let size = tex.size_vec2() / ui.ctx().pixels_per_point();
                let r = fit_rect(area, size);
                if own() {
                    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().add(egui::epaint::RectShape::filled(r, CornerRadius::same(8), Color32::WHITE).with_texture(tex.id(), all));
                    return;
                }
                ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                // the edge of a white page
                ui.painter().rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, LINE()), StrokeKind::Outside);
            }
            Look::Text { lines, more } => {
                let row = ui.text_style_height(&egui::TextStyle::Monospace) + 2.0;
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::both().id_salt(("ql-text", q.generation)).auto_shrink(false).show_rows(ui, row, lines.len() + usize::from(*more), |ui, rows| {
                    for i in rows {
                        match lines.get(i) {
                            Some(l) => {
                                let line = |ui: &mut Ui| ui.add(egui::Label::new(egui::RichText::new(l).monospace().size(13.0).color(TEXT())).extend());
                                ui.allocate_ui_with_layout(vec2(ui.available_width(), row), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.set_height(row);
                                    line(ui);
                                });
                            }
                            None => {
                                ui.label(egui::RichText::new(tr("Only the beginning is shown")).color(DIM()));
                            }
                        }
                    }
                });
            }
            Look::List { items, more } => {
                if items.is_empty() {
                    ui.painter().text(area.center(), Align2::CENTER_CENTER, tr("This folder is empty."), FontId::proportional(14.0), DIM());
                    return;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().id_salt(("ql-list", q.generation)).auto_shrink(false).show_rows(ui, 28.0, items.len() + usize::from(*more > 0), |ui, rows| {
                    for i in rows {
                        let Some((name, is_dir, size)) = items.get(i) else {
                            more_below(ui, trn!(*more, "and {n} more", "and {n} more"));
                            continue;
                        };
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                        let icon = Rect::from_center_size(r.left_center() + vec2(14.0, 0.0), vec2(18.0, 18.0));
                        self.draw_icon(ui, icon, &q.path.join(name), &ext_of(name, *is_dir), *is_dir, 0);
                        let g = truncated(ui, name, FontId::proportional(13.5), TEXT(), r.width() - 130.0);
                        ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, TEXT());
                        if !is_dir {
                            ui.painter().text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, fmt_size(*size), FontId::proportional(12.5), DIM());
                        }
                    }
                });
            }
            Look::Icon(why) => {
                let side = area.height().min(area.width()).min(220.0);
                let r = Rect::from_center_size(area.center() - vec2(0.0, if why.is_some() { 20.0 } else { 0.0 }), vec2(side, side));
                self.draw_icon(ui, r, &q.path, &q.ext, q.is_dir, q.attrs);
                if let Some(w) = why {
                    ui.painter().text(pos2(area.center().x, r.bottom() + 24.0), Align2::CENTER_CENTER, w, FontId::proportional(13.5), DIM());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_never_waited_for() {
        let d = std::env::temp_dir().join(format!("daleris-look-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for name in ["p", "events.log", "a.pdf", "a.png", "a.mp3", "a.zip"] {
            let p = d.join(name);
            crate::util::tests::pipe(&p);
            let e = fsx::stat(&p).unwrap();
            assert!(matches!(read(&p, &e, 64), super::Read::Icon(_)), "{name}");
            assert!(matches!(actions::load_preview(&p, &e), PvContent::Binary), "{name}");
            // the list's small pictures
            assert!(shell::picture(&p, 64).is_none(), "{name}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn reads_text_in_what_editors_write() {
        let p = std::env::temp_dir().join(format!("daleris-look-{}", std::process::id()));
        let utf16 = |s: &str, le: bool| s.encode_utf16().flat_map(|c| if le { c.to_le_bytes() } else { c.to_be_bytes() }).collect::<Vec<u8>>();
        let want = (vec!["ä".to_string(), "    b".to_string()], false);
        for bytes in ["ä\r\n\tb".as_bytes().to_vec(), [b"\xEF\xBB\xBF", "ä\n\tb".as_bytes()].concat(), [b"\xFF\xFE".to_vec(), utf16("ä\r\n\tb", true)].concat(), [b"\xFE\xFF".to_vec(), utf16("ä\n\tb", false)].concat()] {
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(text(&p), Some(want.clone()));
        }
        std::fs::write(&p, b"MZ\0\0").unwrap();
        assert_eq!(text(&p), None);
        std::fs::write(&p, "ü".repeat(9000)).unwrap();
        assert_eq!(text(&p).unwrap().0[0].chars().count(), 4000);
        std::fs::write(&p, "x\n".repeat(MOST_TEXT as usize)).unwrap();
        assert!(text(&p).is_some_and(|(l, more)| more && l.len() == MOST_TEXT as usize / 2));
        let _ = std::fs::remove_file(p);
    }
}
