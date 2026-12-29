//! PDF files: their pages as pictures, and the text on them for searching and copying. The library is all Rust without
//! unsafe code, as these files come from anywhere. Each open document has a thread of its own that does what's wanted
//! most; the window says what that is in every frame, so nothing scrolled past is still worked on.

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use eframe::egui::{self, Rect, pos2};
use hayro::hayro_interpret::{self as interpret, BlendMode, ClipPath, DrawMode, DrawProps, Image, ImageDrawProps, SoftMask, font::GlyphRun, kurbo};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};

use crate::i18n::tr;

/// Bigger ones would fill the memory: the whole file is read into it.
const MOST: u64 = 1 << 30;
/// The most pixels a side of a page gets.
const MOST_SIDE: f32 = 6000.0;

/// A character and where it is on its page, in points from the top left.
#[derive(Clone, Debug)]
pub struct Letter {
    pub text: String,
    pub at: Rect,
}

pub enum Got {
    /// it's open: the size of each page in points
    Open(Vec<egui::Vec2>),
    /// it needs a password; there was one, and it's wrong
    Locked { wrong: bool },
    Broken(String),
    /// a page, for the scale it was asked with
    Page { page: usize, scale: f32, image: egui::ColorImage },
    /// the text of a page
    Text { page: usize, letters: Vec<Letter> },
    /// where the text looked for is on a page, as ranges of its letters. `find` is the number of the search
    Found { find: u64, page: usize, hits: Vec<std::ops::Range<usize>> },
}

#[derive(Default)]
struct Wanted {
    /// pages to draw, the most wanted first, each with pixels per point
    pages: Vec<(usize, f32)>,
    /// pages to read the text of
    texts: Vec<usize>,
    /// a search: its number, the text, and the page it's at
    find: Option<(u64, String, usize)>,
    closed: bool,
}

/// An open document, as the window has it.
pub struct Doc {
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    pub got: Receiver<Got>,
}

impl Drop for Doc {
    fn drop(&mut self) {
        self.set(|w| w.closed = true);
    }
}

impl Doc {
    pub fn open(path: &Path, password: Option<String>, ctx: egui::Context) -> Doc {
        let (tx, got) = channel();
        let wanted: Arc<(Mutex<Wanted>, Condvar)> = Arc::default();
        let (w, path) = (wanted.clone(), path.to_path_buf());
        let started = crate::bg::spawn("pdf", move || {
            let tell = Tell { tx, ctx };
            // a file that's broken in a way the library didn't expect must not leave the window waiting
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&path, password.as_deref(), &w, &tell)));
            if done.is_err() {
                tell.say(Got::Broken(tr("Something in it can't be read").into()));
            }
        });
        if !started {
            log::error!("no thread for a PDF");
        }
        Doc { wanted, got }
    }

    fn set(&self, f: impl FnOnce(&mut Wanted)) {
        f(&mut self.wanted.0.lock().unwrap_or_else(PoisonError::into_inner));
        self.wanted.1.notify_one();
    }

    /// What's to be drawn and read, instead of what was said before.
    pub fn want(&self, pages: Vec<(usize, f32)>, texts: Vec<usize>) {
        self.set(|w| (w.pages, w.texts) = (pages, texts));
    }

    /// Looks for a text on every page, instead of the one before.
    pub fn find(&self, number: u64, text: &str) {
        self.set(|w| w.find = (!text.trim().is_empty()).then(|| (number, text.to_string(), 0)));
    }
}

struct Tell {
    tx: Sender<Got>,
    ctx: egui::Context,
}

impl Tell {
    /// False when nobody listens any more.
    fn say(&self, g: Got) -> bool {
        let there = self.tx.send(g).is_ok();
        self.ctx.request_repaint();
        there
    }
}

fn work(path: &Path, password: Option<&str>, wanted: &(Mutex<Wanted>, Condvar), tell: &Tell) {
    let read = std::fs::metadata(path).and_then(|m| if m.len() > MOST { Err(std::io::ErrorKind::FileTooLarge.into()) } else { std::fs::read(path) });
    let bytes = match read {
        Ok(b) => b,
        Err(e) => {
            tell.say(Got::Broken(e.to_string()));
            return;
        }
    };
    let pdf = match Pdf::new_with_password(bytes, password.unwrap_or_default()) {
        Ok(p) => p,
        Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => {
            tell.say(Got::Locked { wrong: password.is_some() });
            return;
        }
        Err(_) => {
            tell.say(Got::Broken(tr("It isn't a PDF, or it's damaged").into()));
            return;
        }
    };
    let pages = pdf.pages();
    if !tell.say(Got::Open(pages.iter().map(|p| p.render_dimensions().into()).collect())) {
        return;
    }
    let cache = hayro::RenderCache::new();
    let settings = interpret::InterpreterSettings::default();
    enum Do {
        Draw(usize, f32),
        Read(usize),
        Find(u64, String, usize),
    }
    loop {
        let next = {
            let mut w = wanted.0.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if w.closed {
                    return;
                }
                if !w.pages.is_empty() {
                    let (n, scale) = w.pages.remove(0);
                    break Do::Draw(n, scale);
                }
                if let Some(n) = w.texts.pop() {
                    break Do::Read(n);
                }
                if let Some((number, text, at)) = w.find.take() {
                    if at < pages.len() {
                        w.find = Some((number, text.clone(), at + 1));
                        break Do::Find(number, text, at);
                    }
                }
                w = wanted.1.wait(w).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let got = match next {
            Do::Draw(n, scale) => {
                let Some(page) = pages.get(n) else { continue };
                let (w, h) = page.render_dimensions();
                let to = scale.min(MOST_SIDE / w.max(h).max(1.0)).max(0.01);
                let look = hayro::PixmapSettings { x_scale: to, y_scale: to, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
                let p = hayro::render(page, &cache, &settings, &hayro::RenderSettings::default(), &look);
                let size = [usize::from(p.width()), usize::from(p.height())];
                Got::Page { page: n, scale, image: egui::ColorImage::from_rgba_premultiplied(size, p.data_as_u8_slice()) }
            }
            Do::Read(n) => match pages.get(n) {
                Some(p) => Got::Text { page: n, letters: letters(p, &settings) },
                None => continue,
            },
            Do::Find(find, text, n) => Got::Found { find, page: n, hits: search(&letters(&pages[n], &settings), &text) },
        };
        if !tell.say(got) {
            return;
        }
    }
}

/// The first page as a picture, its longer side `side` pixels long: how wide and high it is, and its pixels. None when
/// there's none, when it needs a password, and when it takes too long, as nobody waits for a preview.
#[cfg(not(windows))]
pub fn first_page(path: &Path, side: u32) -> Option<(usize, usize, Vec<u8>)> {
    const MOST_READ: u64 = 100 << 20;
    if std::fs::metadata(path).ok().filter(|m| m.is_file())?.len() > MOST_READ {
        return None;
    }
    let (tx, rx) = channel();
    let path = path.to_path_buf();
    // a thread of its own, so that one that never ends holds up no other picture
    crate::bg::spawn("pdf-page", move || {
        let draw = || {
            let pdf = Pdf::new_with_password(std::fs::read(&path).ok()?, "").ok()?;
            let page = pdf.pages().first()?;
            let (w, h) = page.render_dimensions();
            let to = (side as f32).min(MOST_SIDE) / w.max(h).max(1.0);
            let look = hayro::PixmapSettings { x_scale: to, y_scale: to, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
            let p = hayro::render(page, &hayro::RenderCache::new(), &interpret::InterpreterSettings::default(), &hayro::RenderSettings::default(), &look);
            Some((usize::from(p.width()), usize::from(p.height()), p.data_as_u8_slice().to_vec()))
        };
        let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).ok().flatten());
    });
    rx.recv_timeout(std::time::Duration::from_secs(10)).ok().flatten()
}

/// The text of one page after the other, for the search inside files, until `each` has had enough. False when the file
/// can't be read, or needs a password.
pub fn texts(bytes: Vec<u8>, mut each: impl FnMut(&str) -> bool) -> bool {
    let Ok(pdf) = Pdf::new_with_password(bytes, "") else { return false };
    let settings = interpret::InterpreterSettings::default();
    pdf.pages().iter().all(|p| each(&letters(p, &settings).into_iter().map(|l| l.text).collect::<String>()));
    true
}

/// The text of a page in the order it's written there, with the spaces and line ends it only shows by its gaps.
fn letters<'a>(page: &'a hayro::hayro_syntax::page::Page<'a>, settings: &interpret::InterpreterSettings) -> Vec<Letter> {
    let (w, h) = page.render_dimensions();
    let cache = interpret::InterpreterCache::new();
    let at = interpret::TransformExt::to_kurbo(&page.initial_transform(true));
    let mut ctx = interpret::Context::new(at, kurbo::Rect::new(0.0, 0.0, w.into(), h.into()), &cache, page.xref(), settings.clone());
    let mut d = TextDevice { out: Vec::new(), last: None };
    interpret::interpret_page(page, &mut ctx, &mut d);
    d.out
}

struct TextDevice {
    out: Vec<Letter>,
    /// where the last character ended, on its base line, and how tall it was
    last: Option<(kurbo::Point, f64)>,
}

impl<'a> interpret::Device<'a> for TextDevice {
    fn draw_path(&mut self, _: &kurbo::BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            let Some(text) = g.as_unicode().map(|t| match t {
                interpret::hayro_cmap::BfString::Char(c) => c.to_string(),
                interpret::hayro_cmap::BfString::String(s) => s,
            }) else {
                continue;
            };
            let wide = match &**g {
                interpret::font::Glyph::Outline(o) => o.advance_width(),
                interpret::font::Glyph::Type3(t) => t.advance_width(),
            };
            let to = props.transform * g.transform();
            // a thousand units to the height of a line, of which about a fifth is below the base line
            let end = to * kurbo::Point::new(f64::from(wide.unwrap_or(500.0)), 0.0);
            let corners = [(0.0, -220.0), (0.0, 800.0), (f64::from(wide.unwrap_or(500.0)), -220.0), (f64::from(wide.unwrap_or(500.0)), 800.0)].map(|(x, y)| to * kurbo::Point::new(x, y));
            let at = corners.iter().fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(pos2(p.x as f32, p.y as f32), pos2(p.x as f32, p.y as f32))));
            let start = to * kurbo::Point::ORIGIN;
            let tall = (corners[1] - corners[0]).hypot();
            if let Some((was, was_tall)) = self.last {
                let gap = start - was;
                let line = was_tall.max(tall);
                let blank = |t: &str| Letter { text: t.into(), at: Rect::from_min_max(pos2(was.x as f32, at.top()), pos2(was.x as f32, at.bottom())) };
                let had_space = self.out.last().is_some_and(|l| l.text.ends_with(char::is_whitespace));
                if gap.y.abs() > line * 0.5 || gap.x < -line * 2.0 {
                    self.out.push(blank("\n"));
                } else if gap.x > line * 0.15 && !had_space && !text.starts_with(' ') {
                    self.out.push(blank(" "));
                }
            }
            self.last = Some((end, tall));
            self.out.push(Letter { text, at });
        }
    }
}

/// Where `find` is among the letters, as ranges of them. Case and how lines are broken don't matter.
pub fn search(letters: &[Letter], find: &str) -> Vec<std::ops::Range<usize>> {
    let find: Vec<char> = find.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    if find.is_empty() {
        return Vec::new();
    }
    // one space for any blank between, and which letter each character is of
    let mut text: Vec<(char, usize)> = Vec::new();
    for (i, l) in letters.iter().enumerate() {
        for c in l.text.chars().flat_map(char::to_lowercase) {
            match (c.is_whitespace(), text.last()) {
                (true, None | Some((' ', _))) => {}
                (true, _) => text.push((' ', i)),
                _ => text.push((c, i)),
            }
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + find.len() <= text.len() {
        if text[at..at + find.len()].iter().map(|t| t.0).eq(find.iter().copied()) {
            out.push(text[at].1..text[at + find.len() - 1].1 + 1);
            at += find.len();
        } else {
            at += 1;
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A PDF whose pages say these texts, each on a line of its own, in Helvetica.
    pub fn with_text(pages: &[&[&str]]) -> Vec<u8> {
        let mut parts: Vec<String> = vec!["<</Type/Catalog/Pages 2 0 R>>".into(), String::new(), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".into()]; // i18n-ignore: a PDF's inside
        let mut kids = String::new();
        for lines in pages {
            let mut text = String::from("BT /F 20 Tf 24 TL 20 160 Td "); // i18n-ignore: a PDF's inside
            lines.iter().for_each(|l| text += &format!("({l}) Tj T* ")); // i18n-ignore: a PDF's inside
            text += "ET";
            let n = parts.len() + 1;
            kids += &format!("{n} 0 R ");
            parts.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Resources<</Font<</F 3 0 R>>>>/Contents {} 0 R>>", n + 1)); // i18n-ignore: a PDF's inside
            parts.push(format!("<</Length {}>>stream\n{text}\nendstream", text.len())); // i18n-ignore: a PDF's inside
        }
        parts[1] = format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len()); // i18n-ignore: a PDF's inside
        let mut out = String::from("%PDF-1.4\n");
        let mut at = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{p}\nendobj\n", i + 1);
        }
        let table = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", parts.len() + 1);
        at.iter().for_each(|a| out += &format!("{a:010} 00000 n \n"));
        (out + &format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n", parts.len() + 1)).into_bytes() // i18n-ignore: a PDF's inside
    }

    fn next(d: &Doc) -> Got {
        d.got.recv_timeout(std::time::Duration::from_secs(30)).expect("an answer")
    }

    #[cfg(not(windows))]
    #[test]
    fn the_first_page_is_a_picture_and_what_is_broken_none() {
        let p = std::env::temp_dir().join(format!("daleris-page-{}.pdf", std::process::id()));
        std::fs::write(&p, with_text(&[&["Hello"], &["no"]])).unwrap(); // i18n-ignore: a test's text
        let (w, h, px) = first_page(&p, 600).unwrap();
        assert!((w, h) == (600, 400) && px.len() == w * h * 4 && px[..4] == [255; 4] && px.chunks(4).any(|c| c[0] < 60));
        std::fs::write(&p, "%PDF-1.7 and nothing more").unwrap(); // i18n-ignore: a test's text
        assert!(first_page(&p, 600).is_none());
        std::fs::remove_file(&p).unwrap();
        assert!(first_page(&p, 600).is_none());
    }

    #[test]
    fn draws_pages_and_finds_text() {
        let p = std::env::temp_dir().join(format!("daleris-pdf-{}.pdf", std::process::id()));
        std::fs::write(&p, with_text(&[&["Hello big World", "second_line"], &["world_again"]])).unwrap(); // i18n-ignore: a test's text
        let d = Doc::open(&p, None, egui::Context::default());
        assert!(matches!(next(&d), Got::Open(s) if s == [egui::vec2(300.0, 200.0); 2]));
        d.want(vec![(1, 2.0), (0, 1.0)], vec![0]);
        let Got::Page { page: 1, image, .. } = next(&d) else { panic!("the most wanted first") };
        assert_eq!(image.size, [600, 400]);
        assert!(image.pixels.iter().any(|c| c.r() < 60) && image.pixels[0].r() == 255, "black on white");
        assert!(matches!(next(&d), Got::Page { page: 0, .. }));
        let Got::Text { page: 0, letters } = next(&d) else { panic!() };
        assert_eq!(letters.iter().map(|l| l.text.as_str()).collect::<String>(), "Hello big World\nsecond_line");
        // 20 points of text whose base line is 40 below the top
        let w = &letters[10];
        assert!(w.text == "W" && w.at.top() > 20.0 && w.at.top() < 28.0 && w.at.bottom() > 40.0 && w.at.bottom() < 46.0 && w.at.left() > 90.0 && w.at.width() > 14.0, "{w:?}");
        assert_eq!(search(&letters, "BIG  world second"), [6..22]);
        assert_eq!((search(&letters, "o").len(), search(&letters, "none").len(), search(&letters, " ").len()), (3, 0, 0));
        d.find(7, "world");
        assert!(matches!(next(&d), Got::Found { find: 7, page: 0, hits } if hits.len() == 1));
        assert!(matches!(next(&d), Got::Found { find: 7, page: 1, hits } if hits == [0..5]));
        std::fs::write(&p, "%PDF-1.4 nothing").unwrap();
        assert!(matches!(next(&Doc::open(&p, None, egui::Context::default())), Got::Broken(_)));
        let _ = std::fs::remove_file(p);
    }
}
