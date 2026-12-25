//! A PDF in the quick preview: all its pages below each other, larger or smaller, with search, and text to select and
//! copy. `crate::pdf` does the work.

use super::*;
use crate::pdf::{Doc, Got, Letter};

const GAP: f32 = 12.0;

pub(super) struct PdfView {
    path: PathBuf,
    doc: Doc,
    /// each page's size in points, and where it starts at a scale of 1, without the gaps
    sizes: Vec<egui::Vec2>,
    tops: Vec<f32>,
    /// drawn pages, each with the pixels per point it was asked with
    pages: HashMap<usize, (f32, TextureHandle)>,
    texts: HashMap<usize, Vec<Letter>>,
    /// how large, 1 being as on paper; None fits the width
    zoom: Option<f32>,
    /// the scale the pages were laid out with last, and the page on screen
    scale: f32,
    on: usize,
    /// where to go: a page, and how far down it in points
    go: Option<(usize, f32)>,
    /// by this many screens
    turn: f32,
    find: Option<Find>,
    /// where a selection of text begins and ends: a page and a letter on it
    sel: Option<[(usize, usize); 2]>,
    trouble: Option<Trouble>,
}

enum Trouble {
    Locked { text: String, wrong: bool, focus: bool },
    Broken(String),
}

#[derive(Default)]
struct Find {
    text: String,
    number: u64,
    asked: String,
    hits: Vec<(usize, std::ops::Range<usize>)>,
    at: usize,
    focus: bool,
}

impl PdfView {
    pub fn open(path: PathBuf, ctx: &egui::Context) -> PdfView {
        let doc = Doc::open(&path, crate::archive::password(&path), ctx.clone());
        PdfView { path, doc, sizes: Vec::new(), tops: Vec::new(), pages: HashMap::new(), texts: HashMap::new(), zoom: None, scale: 1.0, on: 0, go: None, turn: 0.0, find: None, sel: None, trouble: None }
    }

    fn hear(&mut self, ctx: &egui::Context) {
        while let Ok(got) = self.doc.got.try_recv() {
            match got {
                Got::Open(sizes) => {
                    self.tops = vec![0.0];
                    for s in &sizes {
                        self.tops.push(self.tops[self.tops.len() - 1] + s.y);
                    }
                    self.sizes = sizes;
                    self.trouble = None;
                }
                Got::Locked { wrong } => self.trouble = Some(Trouble::Locked { text: String::new(), wrong, focus: true }),
                Got::Broken(why) => self.trouble = Some(Trouble::Broken(why)),
                Got::Page { page, scale, image } => {
                    let t = ctx.load_texture(format!("pdf{page}"), image, egui::TextureOptions::LINEAR);
                    self.pages.insert(page, (scale, t));
                }
                Got::Text { page, letters } => {
                    self.texts.insert(page, letters);
                }
                Got::Found { find, page, hits } => {
                    if let Some(f) = self.find.as_mut().filter(|f| f.number == find) {
                        let first = f.hits.is_empty() && !hits.is_empty();
                        f.hits.extend(hits.into_iter().map(|h| (page, h)));
                        if first {
                            f.at = 0;
                            self.show_hit();
                        }
                    }
                }
            }
        }
    }

    /// Scrolls to the hit that's in front, roughly until its page's text is there to say where on it.
    fn show_hit(&mut self) {
        let Some((page, hit)) = self.find.as_ref().and_then(|f| f.hits.get(f.at)) else { return };
        let y = self.texts.get(page).and_then(|l| l.get(hit.start)).map_or(0.0, |l| l.at.top());
        self.go = Some((*page, (y - 60.0).max(0.0)));
    }

    fn next_hit(&mut self, by: isize) {
        if let Some(f) = self.find.as_mut().filter(|f| !f.hits.is_empty()) {
            f.at = (f.at as isize + by).rem_euclid(f.hits.len() as isize) as usize;
            self.show_hit();
        }
    }

    fn zoom_by(&mut self, by: f32) {
        // in steps that come out even: 50, 75, 100, 125, 150, 200 percent and so on
        const STEPS: [f32; 13] = [0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0];
        let next = if by > 0.0 { STEPS.iter().find(|s| **s > self.scale * 1.01) } else { STEPS.iter().rev().find(|s| **s < self.scale * 0.99) };
        if let Some(z) = next {
            self.go = Some((self.on, 0.0));
            self.zoom = Some(*z);
        }
    }

    /// The marked text; None when nothing is.
    pub fn selected(&self) -> Option<String> {
        let [a, b] = self.sel?;
        let (a, b) = (a.min(b), a.max(b));
        let mut out = String::new();
        for page in a.0..=b.0 {
            let Some(l) = self.texts.get(&page) else { continue };
            let from = if page == a.0 { a.1 } else { 0 };
            let to = if page == b.0 { b.1 + 1 } else { l.len() }.min(l.len());
            if page > a.0 {
                out.push('\n');
            }
            l.get(from..to).unwrap_or_default().iter().for_each(|l| out.push_str(&l.text));
        }
        (!out.is_empty()).then_some(out)
    }

    /// A key while it's in front. True if it's for the document.
    pub fn key(&mut self, k: Key, m: egui::Modifiers) -> bool {
        match k {
            // the question for the password has it, and the search its next hit
            Key::Enter | Key::Space => return self.trouble.as_ref().is_some_and(|t| matches!(t, Trouble::Locked { .. })) || self.find.is_some(),
            Key::F if m.command => self.find.get_or_insert_default().focus = true,
            Key::F3 => self.next_hit(if m.shift { -1 } else { 1 }),
            Key::Escape if self.find.is_some() => self.find = None,
            Key::Plus | Key::Equals if m.command => self.zoom_by(1.0),
            Key::Minus if m.command => self.zoom_by(-1.0),
            Key::Num0 if m.command => self.zoom = None,
            Key::PageDown => self.turn = 0.9,
            Key::PageUp => self.turn = -0.9,
            Key::Home => self.go = Some((0, 0.0)),
            Key::End => self.go = Some((self.sizes.len().saturating_sub(1), f32::MAX)),
            _ => return false,
        }
        true
    }

    /// Its part of the bar, from the right.
    pub fn bar(&mut self, ui: &mut Ui) {
        if self.sizes.is_empty() {
            return;
        }
        if let Some(f) = &mut self.find {
            let count = if f.hits.is_empty() { "0".to_string() } else { format!("{} / {}", f.at + 1, fmt_count(f.hits.len())) };
            let (mut by, any) = (0, !f.hits.is_empty());
            if icon_button(ui, I_CHEV_D, tr("Next (Enter)"), any).clicked() {
                by = 1;
            }
            if icon_button(ui, I_CHEV_U, tr("Previous (Shift+Enter)"), any).clicked() {
                by = -1;
            }
            ui.add_sized(vec2(64.0, 30.0), egui::Label::new(egui::RichText::new(count).size(12.5).color(DIM())));
            let r = ui.add(egui::TextEdit::singleline(&mut f.text).desired_width(150.0).min_size(vec2(0.0, 28.0)).align(egui::Align2::LEFT_CENTER));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Find")));
            if std::mem::take(&mut f.focus) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                by = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 };
                r.request_focus();
            }
            if f.text != f.asked {
                (f.asked, f.number) = (f.text.clone(), f.number + 1);
                f.hits.clear();
                self.doc.find(f.number, &f.text);
            }
            if by != 0 {
                self.next_hit(by);
            }
        }
        if icon_button(ui, I_SEARCH, tr("Find (Ctrl+F)"), true).clicked() {
            self.find = if self.find.is_some() { None } else { Some(Find { focus: true, ..Default::default() }) };
        }
        if icon_button(ui, I_ADD, tr("Larger (Ctrl++)"), true).clicked() {
            self.zoom_by(1.0);
        }
        let percent = egui::Label::new(egui::RichText::new(format!("{:.0} %", self.scale * 100.0)).size(12.5).color(DIM())).sense(Sense::click());
        if ui.add_sized(vec2(48.0, 30.0), percent).on_hover_text(tr("Fit the width (Ctrl+0)")).clicked() {
            self.zoom = None;
        }
        if icon_button(ui, I_MINUS, tr("Smaller (Ctrl+-)"), true).clicked() {
            self.zoom_by(-1.0);
        }
        ui.add_sized(vec2(72.0, 30.0), egui::Label::new(egui::RichText::new(format!("{} / {}", self.on + 1, fmt_count(self.sizes.len()))).size(12.5).color(DIM())));
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.hear(&ctx);
        if let Some(t) = &mut self.trouble {
            if let Some(word) = trouble_ui(ui, t, &self.path) {
                crate::archive::set_password(&self.path, &word);
                self.doc = Doc::open(&self.path, Some(word), ctx);
                self.trouble = None;
            }
            return;
        }
        let Some(widest) = self.sizes.iter().map(|s| s.x).reduce(f32::max) else { return };
        let area = ui.available_size();
        // a page across a wide screen is larger than anyone reads
        let scale = self.zoom.unwrap_or_else(|| ((area.x - 28.0) / widest.max(1.0)).clamp(0.05, 1.6));
        let moved = scale / std::mem::replace(&mut self.scale, scale);
        let top_of = |tops: &[f32], n: usize| tops[n] * scale + GAP * n as f32;
        let total = vec2((widest * scale).max(area.x - 14.0), top_of(&self.tops, self.sizes.len()));
        let mut scroll = egui::ScrollArea::both().id_salt("pdf").auto_shrink(false);
        if let Some((n, y)) = self.go.take() {
            let n = n.min(self.sizes.len() - 1);
            let y = if y == f32::MAX { total.y } else { top_of(&self.tops, n) + y * scale };
            scroll = scroll.vertical_scroll_offset(y.min((total.y - area.y).max(0.0)));
        }
        let turn = std::mem::take(&mut self.turn) * area.y;
        let px = ctx.pixels_per_point();
        let mut want = Vec::new();
        let mut read = Vec::new();
        scroll.show_viewport(ui, |ui, view| {
            if turn != 0.0 {
                ui.scroll_with_delta(vec2(0.0, -turn));
            }
            let (all, resp) = ui.allocate_exact_size(total, Sense::click_and_drag());
            let place = |n: usize| {
                let size = self.sizes[n] * scale;
                Rect::from_min_size(all.min + vec2((total.x - size.x) / 2.0, top_of(&self.tops, n)), size)
            };
            let count = self.sizes.len();
            let seen: Vec<usize> = (0..count).skip_while(|&n| top_of(&self.tops, n) + self.sizes[n].y * scale < view.top()).take_while(|&n| top_of(&self.tops, n) < view.bottom()).collect();
            let (first, last) = (seen.first().copied().unwrap_or(0), seen.last().copied().unwrap_or(0));
            self.on = seen.iter().copied().find(|&n| top_of(&self.tops, n) + self.sizes[n].y * scale > view.top() + area.y * 0.4).unwrap_or(first);
            // what's on screen, then what comes next either way
            for n in seen.iter().copied().chain([last + 1, first.wrapping_sub(1)]).filter(|n| *n < count) {
                if self.pages.get(&n).is_none_or(|(s, _)| (s / (scale * px) - 1.0).abs() > 0.01) {
                    want.push((n, scale * px));
                }
            }
            read.extend(seen.iter().copied().filter(|n| !self.texts.contains_key(n)));
            self.pages.retain(|n, _| *n + 3 >= first && *n <= last + 3);
            let kept = self.sel.map(|[a, b]| a.0.min(b.0)..=a.0.max(b.0));
            self.texts.retain(|n, _| (*n + 3 >= first && *n <= last + 3) || kept.as_ref().is_some_and(|k| k.contains(n)));
            let hit = self.find.as_ref().and_then(|f| f.hits.get(f.at));
            for &n in &seen {
                let r = place(n);
                let p = ui.painter();
                p.rect_filled(r, CornerRadius::ZERO, Color32::WHITE);
                if let Some((_, t)) = self.pages.get(&n) {
                    p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, LINE()), StrokeKind::Outside);
                let Some(letters) = self.texts.get(&n) else { continue };
                let mark = |range: std::ops::Range<usize>, c: Color32| {
                    for l in letters.get(range).unwrap_or_default().iter().filter(|l| l.at.width() > 0.0) {
                        p.rect_filled(Rect::from_min_max(r.min + l.at.min.to_vec2() * scale, r.min + l.at.max.to_vec2() * scale), CornerRadius::ZERO, c);
                    }
                };
                for (_, h) in self.find.iter().flat_map(|f| &f.hits).filter(|(page, _)| *page == n) {
                    let front = hit.is_some_and(|(p, x)| *p == n && x == h);
                    mark(h.clone(), if front { Color32::from_rgba_unmultiplied(255, 140, 0, 120) } else { Color32::from_rgba_unmultiplied(255, 220, 0, 90) });
                }
                if let Some([a, b]) = self.sel.map(|[a, b]| [a.min(b), a.max(b)]).filter(|[a, b]| (a.0..=b.0).contains(&n)) {
                    let from = if a.0 == n { a.1 } else { 0 };
                    let to = if b.0 == n { b.1 + 1 } else { letters.len() };
                    mark(from..to.min(letters.len()), ACCENT().gamma_multiply(0.35));
                }
            }
            // text is marked by dragging over it, and by a double click a word
            let under = |pos: egui::Pos2| {
                let n = seen.iter().copied().min_by(|a, b| place(*a).distance_to_pos(pos).total_cmp(&place(*b).distance_to_pos(pos)))?;
                let at = ((pos - place(n).min) / scale).to_pos2();
                Some((n, nearest(self.texts.get(&n)?, at)?))
            };
            if let Some(pos) = resp.interact_pointer_pos() {
                if resp.drag_started() {
                    let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                    self.sel = under(from).map(|a| [a, a]);
                } else if resp.dragged() {
                    if let (Some(to), Some(s)) = (under(pos), &mut self.sel) {
                        s[1] = to;
                    }
                } else if resp.double_clicked() || resp.triple_clicked() {
                    self.sel = under(pos).and_then(|(n, i)| {
                        let l = self.texts.get(&n)?;
                        let part = |i: &usize| l[*i].text.chars().all(char::is_alphanumeric);
                        let from = (0..=i).rev().take_while(part).last().unwrap_or(i);
                        Some([(n, from), (n, (i..l.len()).take_while(part).last().unwrap_or(i))])
                    });
                } else if resp.clicked() {
                    self.sel = None;
                }
            }
            if resp.hover_pos().and_then(under).is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
        });
        if (moved - 1.0).abs() > 0.001 && self.zoom.is_none() {
            // the window's size changed: stay at the page
            self.go = Some((self.on, 0.0));
        }
        self.doc.want(want, read);
    }
}

/// The letter closest to a point: on its line first, as beside a line means its end.
fn nearest(letters: &[Letter], at: egui::Pos2) -> Option<usize> {
    let far = |r: &Rect| {
        let down = (r.top() - at.y).max(at.y - r.bottom()).max(0.0);
        let across = (r.left() - at.x).max(at.x - r.right()).max(0.0);
        down * 1000.0 + across
    };
    letters.iter().enumerate().filter(|(_, l)| l.at.width() > 0.0).min_by(|a, b| far(&a.1.at).total_cmp(&far(&b.1.at))).map(|(i, _)| i)
}

/// Why it can't be shown, or the question for its password, which comes back once it's given.
fn trouble_ui(ui: &mut Ui, t: &mut Trouble, path: &Path) -> Option<String> {
    let area = ui.max_rect();
    match t {
        Trouble::Broken(why) => {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, why, FontId::proportional(14.0), DIM());
            None
        }
        Trouble::Locked { text, wrong, focus } => {
            let mut go = false;
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(area.center(), vec2(300.0, 120.0))), |ui| {
                ui.label(egui::RichText::new(trf!("Password for {name}", name = ops::file_name(path))).strong());
                ui.add_space(8.0);
                let r = archives::password_field(ui, text, *wrong, 300.0);
                if std::mem::take(focus) {
                    r.request_focus();
                }
                ui.add_space(10.0);
                let ready = !text.is_empty();
                go = ui.add_enabled(ready, primary_button(tr("Open"), ready)).clicked() || (ready && ui.input(|i| i.key_pressed(Key::Enter)));
            });
            go.then(|| text.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_taken_by_the_line_and_across_pages() {
        let l = |t: &str, x: f32, y: f32| Letter { text: t.into(), at: Rect::from_min_size(pos2(x, y), vec2(if t == "\n" { 0.0 } else { 10.0 }, 10.0)) };
        let page = vec![l("a", 0.0, 0.0), l("b", 10.0, 0.0), l("\n", 20.0, 0.0), l("c", 0.0, 20.0)];
        assert_eq!((nearest(&page, pos2(500.0, 5.0)), nearest(&page, pos2(3.0, 24.0)), nearest(&page, pos2(3.0, 400.0)), nearest(&[], pos2(0.0, 0.0))), (Some(1), Some(3), Some(3), None));
        let mut v = PdfView::open(PathBuf::from("none"), &egui::Context::default());
        v.texts = HashMap::from([(0, page.clone()), (1, page)]);
        v.sel = Some([(1, 1), (0, 1)]);
        assert_eq!(v.selected().as_deref(), Some("b\nc\nab"), "also when it was marked upwards");
        v.sel = None;
        assert_eq!(v.selected(), None);
    }
}
