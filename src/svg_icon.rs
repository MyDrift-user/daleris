//! Icons people bring along, as the text of an SVG: from a file, the clipboard, the settings file or a policy. None of
//! it is trusted. `clean` writes the SVG anew from the few things an icon needs, so nothing else gets to the library
//! that draws it, and refuses what would take for ever; `draw` makes the picture.

use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

use eframe::egui::{Color32, ColorImage};
use resvg::usvg::{self, roxmltree};
use roxmltree::{Node, NodeId};

use crate::i18n::tr;

/// The longest an icon can be once it's cleaned, in bytes. It's kept in the settings file and in policies.
pub const LARGEST: usize = 16 * 1024;
/// And before that: with comments, and what drawing programs add for themselves.
pub const LARGEST_FILE: usize = 1024 * 1024;
/// How much there can be to draw, in bytes, with what's used several times counted each time.
const MOST: u64 = 100_000;
/// How deep things can lie in each other.
const DEEPEST: u32 = 50;

/// Why an SVG isn't taken.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    NotSvg,
    Broken,
    TooLarge(usize),
    /// it holds something of this name that an icon can't have
    Has(String),
    Outside,
    Loop,
    TooMuch,
    Empty,
    Slow,
    /// the file, with what the system says about it
    Unread(String),
}

impl Refused {
    /// The reason in a word, for the log, where nothing of the SVG itself goes.
    pub fn word(&self) -> &'static str {
        match self {
            Refused::NotSvg => "not-svg",
            Refused::Broken => "broken",
            Refused::TooLarge(_) => "too-large",
            Refused::Has(_) => "not-allowed",
            Refused::Outside => "outside",
            Refused::Loop => "loop",
            Refused::TooMuch => "too-much",
            Refused::Empty => "empty",
            Refused::Slow => "slow",
            Refused::Unread(_) => "unread",
        }
    }

    pub fn text(&self) -> String {
        match self {
            Refused::NotSvg => tr("There's no SVG in this").into(),
            Refused::Broken => tr("This SVG has a mistake in it and can't be read").into(),
            Refused::TooLarge(n) => trf!("This SVG has {size} KB, and an icon can have {most} KB at most", size = n.div_ceil(1024), most = LARGEST / 1024),
            Refused::Has(what) => trf!("This SVG has \"{part}\" in it, which an icon can't have", part = what),
            Refused::Outside => tr("This SVG needs another file, and an icon can't").into(),
            Refused::Loop => tr("A part of this SVG contains itself").into(),
            Refused::TooMuch => tr("This SVG is too complicated for an icon").into(),
            Refused::Empty => tr("This SVG shows nothing").into(),
            Refused::Slow => tr("Drawing this SVG takes too long").into(),
            Refused::Unread(e) => trf!("The file can't be read: {error}", error = e),
        }
    }
}

/// What an icon can be made of.
const KEPT: [&str; 18] = [
    "svg", "g", "defs", "symbol", "use", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "linearGradient", "radialGradient", "stop", "clipPath", "mask", "style",
];
/// What's left out without a word: it isn't seen, or moves, and an icon doesn't.
const LEFT_OUT: [&str; 8] = ["metadata", "title", "desc", "script", "animate", "animateTransform", "animateMotion", "set"];

/// The SVG in a text, which can be what an AI answered with words around it, as one line and with only what an icon needs.
pub fn clean(text: &str) -> Result<String, Refused> {
    if text.len() > LARGEST_FILE {
        return Err(Refused::TooLarge(text.len()));
    }
    // a heading, a document type and the marks around code are outside of this
    let from = text.find("<svg").ok_or(Refused::NotSvg)?;
    let to = text.rfind("</svg>").filter(|to| *to > from).ok_or(Refused::NotSvg)? + "</svg>".len();
    let text = &text[from..to];
    let mut out = String::new();
    match parse(text) {
        Ok(doc) => write(doc.root_element(), &mut out, 0)?,
        // often forgotten: what the prefix of xlink:href means
        Err(roxmltree::Error::UnknownNamespace(prefix, _)) if prefix == "xlink" => {
            let text = text.replace("xlink:href", "href");
            let doc = parse(&text).map_err(|_| Refused::Broken)?;
            write(doc.root_element(), &mut out, 0)?;
        }
        Err(roxmltree::Error::NodesLimitReached) => return Err(Refused::TooMuch),
        Err(_) => return Err(Refused::Broken),
    }
    if out.len() > LARGEST {
        return Err(Refused::TooLarge(out.len()));
    }
    let doc = parse(&out).map_err(|_| Refused::Broken)?;
    let ids = doc.descendants().filter_map(|n| Some((n.attribute("id")?, n))).collect();
    let sheet: String = doc.descendants().filter(|n| n.has_tag_name("style")).filter_map(|n| n.text()).collect();
    let rules = sheet.split('}').filter_map(|r| r.split_once('{')).map(|(of, what)| (of.to_string(), references(what))).filter(|(_, r)| !r.is_empty()).collect();
    Weigh { ids, rules, done: HashMap::new(), open: HashSet::new() }.weigh(doc.root_element(), 0)?;
    Ok(out)
}

fn parse(text: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    // without a document type there are no entities of its own, which can stand for each other without end
    roxmltree::Document::parse_with_options(text, roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 20_000, ..Default::default() })
}

fn write(n: Node, out: &mut String, depth: u32) -> Result<(), Refused> {
    if depth > DEEPEST {
        return Err(Refused::TooMuch);
    }
    let name = n.tag_name().name();
    // what drawing programs add for themselves is in a namespace of theirs
    if n.tag_name().namespace().is_some_and(|ns| ns != "http://www.w3.org/2000/svg") || LEFT_OUT.contains(&name) {
        return Ok(());
    }
    if !KEPT.contains(&name) {
        return Err(Refused::Has(name.chars().filter(char::is_ascii_alphanumeric).take(30).collect()));
    }
    out.push('<');
    out.push_str(name);
    if depth == 0 {
        out.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
    }
    for a in n.attributes() {
        let (key, value) = (a.name(), a.value());
        let foreign = a.namespace().is_some_and(|ns| !(ns == "http://www.w3.org/1999/xlink" && key == "href"));
        if foreign || key.starts_with("on") || key.starts_with("data-") || key.starts_with("aria-") || key == "role" {
            continue;
        }
        allowed(key, value)?;
        if key == "style" {
            styles(value)?;
        }
        out.push_str(&format!(" {key}=\""));
        escape(value, out);
        out.push('"');
    }
    if name != "style" && !n.has_children() {
        out.push_str("/>");
        return Ok(());
    }
    out.push('>');
    if name == "style" {
        let text: String = n.children().filter_map(|c| c.text()).collect();
        styles(&text)?;
        escape(&text, out);
    }
    for c in n.children().filter(Node::is_element) {
        write(c, out, depth + 1)?;
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
    Ok(())
}

/// On one line, whatever it was before.
fn escape(text: &str, out: &mut String) {
    let mut gap = false;
    for c in text.trim().chars() {
        if c.is_whitespace() || c.is_control() {
            gap = true;
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// Whether something can be set to this.
fn allowed(key: &str, value: &str) -> Result<(), Refused> {
    let none = matches!(value.trim(), "" | "none" | "0");
    match key {
        "filter" | "stroke-dasharray" if !none => return Err(Refused::Has(key.into())),
        "href" if !value.trim().starts_with('#') => return Err(Refused::Outside),
        _ => {}
    }
    let outside = value.to_ascii_lowercase().split("url(").skip(1).any(|r| !r.trim_start_matches([' ', '"', '\'']).starts_with('#'));
    if outside { Err(Refused::Outside) } else { Ok(()) }
}

/// The same for a style, or a sheet of them.
fn styles(text: &str) -> Result<(), Refused> {
    if text.contains('@') {
        return Err(Refused::Outside);
    }
    // letters can be written as numbers after one
    if text.contains('\\') {
        return Err(Refused::Broken);
    }
    // a comment could hide the start of a name
    if text.contains("/*") {
        return Err(Refused::Has("/* */".into()));
    }
    for set in text.split([';', '{', '}']) {
        if let Some((key, value)) = set.split_once(':') {
            allowed(&key.trim().to_ascii_lowercase(), value.trim().trim_end_matches("!important"))?;
        }
    }
    Ok(())
}

/// What `url(#...)` in a text refers to.
fn references(text: &str) -> Vec<String> {
    let start = |r: &str| r.trim_start_matches([' ', '"', '\'', '#']).chars().take_while(|c| !matches!(c, ')' | '"' | '\'')).collect::<String>();
    text.match_indices(['u', 'U']).filter_map(|(i, _)| text.get(i..i + 4).filter(|u| u.eq_ignore_ascii_case("url(")).map(|_| start(&text[i + 4..]).trim().to_string())).collect()
}

/// Counts what there is to draw. A few lines that use each other in turn, ten times each, are millions of parts, and a
/// part that's in itself never ends.
struct Weigh<'a, 'i> {
    ids: HashMap<&'a str, Node<'a, 'i>>,
    /// what a style sheet refers to, with whom that's for
    rules: Vec<(String, Vec<String>)>,
    done: HashMap<NodeId, u64>,
    open: HashSet<NodeId>,
}

impl<'a, 'i> Weigh<'a, 'i> {
    fn weigh(&mut self, n: Node<'a, 'i>, depth: u32) -> Result<u64, Refused> {
        if let Some(w) = self.done.get(&n.id()) {
            return Ok(*w);
        }
        if depth > 2 * DEEPEST {
            return Err(Refused::TooMuch);
        }
        if !self.open.insert(n.id()) {
            return Err(Refused::Loop);
        }
        let mut sum = 8 + n.attributes().map(|a| a.value().len() as u64).sum::<u64>();
        let mut to: Vec<String> = n.attributes().flat_map(|a| if a.name() == "href" { vec![a.value().trim().trim_start_matches('#').to_string()] } else { references(a.value()) }).collect();
        for (of, what) in &self.rules {
            // a tag, an id or a class of this name anywhere in it
            let own = |name: &str| n.tag_name().name() == name || n.attribute("id") == Some(name) || n.attribute("class").is_some_and(|c| c.split(' ').any(|c| c == name));
            let meant = of.contains(['*', '[', ':']) || of.split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_'))).any(|name| !name.is_empty() && own(name));
            if meant && !matches!(n.tag_name().name(), "linearGradient" | "radialGradient" | "stop" | "style") {
                to.extend(what.iter().cloned());
            }
        }
        let parts: Vec<Node> = n.children().filter(Node::is_element).chain(to.iter().filter_map(|id| self.ids.get(id.as_str()).copied())).collect();
        for part in parts {
            sum = sum.saturating_add(self.weigh(part, depth + 1)?);
            if sum > MOST {
                return Err(Refused::TooMuch);
            }
        }
        self.open.remove(&n.id());
        self.done.insert(n.id(), sum);
        Ok(sum)
    }
}

/// An icon, drawn.
#[derive(Clone)]
pub enum Picture<T> {
    /// in the colours of the theme: its lines, the part in the accent colour, and what's on that, each white and as
    /// strong as it's to be
    Parts([Option<T>; 3]),
    /// in colours of its own
    Whole(T),
}

impl<T> Picture<T> {
    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> Picture<U> {
        match self {
            Picture::Parts(p) => Picture::Parts(p.map(|p| p.map(&mut f))),
            Picture::Whole(w) => Picture::Whole(f(w)),
        }
    }
}

/// Draws an SVG that `clean` gave, `side` pixels square.
fn draw(svg: &str, side: u32) -> Result<Picture<ColorImage>, Refused> {
    let tree = usvg::Tree::from_str(svg, &crate::theme::svg_options()).map_err(|_| Refused::Broken)?;
    let image = crate::theme::render_tree(&tree, side).ok_or(Refused::Broken)?;
    if image.pixels.iter().all(|p| p.a() == 0) {
        return Err(Refused::Empty);
    }
    Ok(if only_marks(tree.root()) { Picture::Parts(split(&image)) } else { Picture::Whole(image) })
}

/// Is everything in it black, blue or green, which stand for the theme's colours?
fn only_marks(g: &usvg::Group) -> bool {
    let mark = |p: &usvg::Paint| match p {
        usvg::Paint::Color(c) => [[0, 0, 0], [0, 0, 255], [0, 255, 0]].iter().any(|m| m.iter().zip([c.red, c.green, c.blue]).all(|(a, b)| b.abs_diff(*a) <= 16)),
        _ => false,
    };
    g.children().iter().all(|n| match n {
        usvg::Node::Group(g) => only_marks(g),
        usvg::Node::Path(p) => p.fill().is_none_or(|f| mark(f.paint())) && p.stroke().is_none_or(|s| mark(s.paint())),
        _ => false,
    })
}

/// The three parts of a picture in black, blue and green. Where they meet, a pixel has a share of each.
fn split(image: &ColorImage) -> [Option<ColorImage>; 3] {
    let shares: Vec<[u8; 3]> = image
        .pixels
        .iter()
        .map(|p| {
            // premultiplied, so the colours are shares already, and black is what's left
            let blue = p.b().min(p.a());
            let green = p.g().min(p.a() - blue);
            [p.a() - blue - green, blue, green]
        })
        .collect();
    std::array::from_fn(|n| {
        shares.iter().any(|s| s[n] > 0).then(|| {
            let mut part = image.clone();
            part.pixels = shares.iter().map(|s| Color32::from_rgba_premultiplied(s[n], s[n], s[n], s[n])).collect();
            part
        })
    })
}

/// The cleaned text of an SVG and its picture, or why not. It can take a moment, so not where the window is drawn.
pub fn make(text: &str, side: u32) -> Result<(String, Picture<ColorImage>), Refused> {
    // a mistake in the library that draws is no reason to lose the icon's place
    catch_unwind(AssertUnwindSafe(|| {
        let svg = clean(text)?;
        let picture = draw(&svg, side)?;
        Ok((svg, picture))
    }))
    .unwrap_or(Err(Refused::Broken))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn svg(inside: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 16 16">{inside}</svg>"#)
    }

    fn refused(inside: &str) -> Refused {
        make(&svg(inside), 16).map(|(s, _)| s).expect_err(inside)
    }

    const DOT: &str = r##"<path fill="#000" d="M2 2h12v12H2z"/>"##;

    #[test]
    fn an_svg_is_found_in_what_somebody_pastes_and_becomes_one_line() {
        let text = format!("Here you are:\n```svg\n<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/x.dtd\">\n{}\n```\nTell me if it should be bolder.", svg(&format!("<!-- made by hand -->\n\t<title>x</title><metadata>who</metadata>\n{DOT}\n<script>alert(1)</script>")));
        let (s, _) = make(&text, 16).unwrap();
        assert_eq!(s, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="#000" d="M2 2h12v12H2z"/></svg>"##);
        assert_eq!(clean(&s).as_ref(), Ok(&s), "and stays as it is");
        // what drawing programs write for themselves, and an xlink nobody said the meaning of
        let odd = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:i="http://x/y" i:version="1" viewBox="0 0 16 16" onload="x()"><i:view/><g data-name="a" style="fill:#000;stroke-dasharray:none"><path id="p" d="M1 1h5v5z"/></g></svg>"##;
        assert!(make(odd, 16).is_ok_and(|(s, _)| !s.contains("i:") && !s.contains("onload") && !s.contains("data-")));
        assert!(make(&r##"<svg viewBox="0 0 16 16"><defs><path id="p" d="M1 1h5v5z"/></defs><use xlink:href="#p"/></svg>"##.replace("  ", " "), 16).is_ok());
    }

    #[test]
    fn what_is_no_icon_is_refused_with_the_reason() {
        for text in ["", "hello", "<html><body>x</body></html>", "<svg", "</svg><svg"] {
            assert_eq!(clean(text), Err(Refused::NotSvg), "{text}");
        }
        assert_eq!(clean("<svg><path></svg>"), Err(Refused::Broken));
        assert_eq!(refused(""), Refused::Empty);
        assert_eq!(refused("<text>Hi</text>"), Refused::Has("text".into()));
        assert_eq!(refused("<foreignObject/>"), Refused::Has("foreignObject".into()));
        assert_eq!(refused(r#"<g filter="url(#f)"/>"#), Refused::Has("filter".into()));
        assert_eq!(refused("<filter/>"), Refused::Has("filter".into()));
        assert_eq!(refused(r#"<path style="stroke:#000;stroke-dasharray:0.0001" d="M0 0h99999"/>"#), Refused::Has("stroke-dasharray".into()));
        assert_eq!(refused("<style>.a{Filter: url(#f)}</style>"), Refused::Has("filter".into()));
        let long = svg(&DOT.repeat(LARGEST / DOT.len() + 1));
        assert!(matches!(clean(&long), Err(Refused::TooLarge(n)) if n > LARGEST));
        assert!(clean(&svg(&format!("<!--{}-->{DOT}", "x".repeat(LARGEST * 2)))).is_ok(), "comments don't count");
        assert!(matches!(clean(&"x".repeat(LARGEST_FILE + 1)), Err(Refused::TooLarge(_))));
        for r in [Refused::NotSvg, Refused::Broken, Refused::TooLarge(20_000), Refused::Has("text".into()), Refused::Outside, Refused::Loop, Refused::TooMuch, Refused::Empty, Refused::Slow] {
            assert!(!r.text().is_empty());
        }
    }

    #[test]
    fn no_other_file_is_ever_read() {
        for inside in [
            r#"<image href="/etc/hostname" width="16" height="16"/>"#,
            r#"<image xlink:href="data:image/svg+xml;base64,PHN2Zy8+" width="16" height="16"/>"#,
        ] {
            assert_eq!(refused(inside), Refused::Has("image".into()));
        }
        for inside in [
            r#"<use href="other.svg#a"/>"#,
            r#"<use xlink:href="file:///etc/x.svg#a"/>"#,
            r#"<path fill="url(http://example.org/x#a)" d="M0 0h9v9z"/>"#,
            r#"<path style="fill:URL( 'x.svg#a')" d="M0 0h9v9z"/>"#,
            "<style>@import 'x.css';</style>",
        ] {
            assert_eq!(refused(inside), Refused::Outside, "{inside}");
        }
        assert_eq!(refused(r"<style>.a{f\69lter:url(#f)}</style>"), Refused::Broken);
        // nor by the library, for any SVG that Daleris draws
        let file = std::env::temp_dir().join(format!("daleris-svg-{}.svg", std::process::id()));
        std::fs::write(&file, svg(DOT)).unwrap();
        for href in [file.to_string_lossy().into_owned(), "data:image/svg+xml;utf8,".to_string() + &svg(DOT).replace('"', "'").replace('<', "&lt;").replace('#', "%23")] {
            let i = crate::theme::render_svg(&svg(&format!(r#"<image href="{href}" width="16" height="16"/>"#)), 16).unwrap();
            assert!(i.pixels.iter().all(|p| p.a() == 0), "{href}");
        }
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn nothing_keeps_it_busy_for_long() {
        let start = Instant::now();
        let ten = |id: &str, of: &str, tag: &str| format!(r##"<{tag} id="{id}">{}</{tag}>"##, format!(r##"<use href="#{of}"/>"##).repeat(10));
        let laughs: String = (1..12).map(|n| ten(&format!("a{n}"), &format!("a{}", n - 1), "g")).collect();
        assert_eq!(refused(&format!(r##"<path id="a0" d="M0 0h9v9z"/>{laughs}<use href="#a11"/>"##)), Refused::TooMuch);
        let masks: String = (1..14).map(|n| format!(r##"<mask id="m{n}">{}</mask>"##, format!(r##"<path mask="url(#m{})" d="M0 0h16v16z"/>"##, n - 1).repeat(4))).collect();
        assert_eq!(refused(&format!(r##"<mask id="m0"><path d="M0 0h9v9z"/></mask>{masks}<path mask="url(#m13)" d="M0 0h9v9z"/>"##)), Refused::TooMuch);
        // the same by way of a style sheet
        let clips: String = (1..14).map(|n| format!(r##"<clipPath id="m{n}">{}</clipPath>"##, format!(r##"<path class="c{}" d="M0 0h16v16z"/>"##, n - 1).repeat(4))).collect();
        let sheet: String = (0..14).map(|n| format!(".c{n}{{clip-path:url(#m{n})}}")).collect();
        assert_eq!(refused(&format!(r##"<style>{sheet}</style><clipPath id="m0"><path d="M0 0h9v9z"/></clipPath>{clips}<path class="c13" d="M0 0h9v9z"/>"##)), Refused::TooMuch);
        assert_eq!(refused(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##), Refused::Loop);
        assert_eq!(refused(r##"<mask id="a"><path mask="url('#a')" d="M0 0h9v9z"/></mask>"##), Refused::Loop);
        assert_eq!(refused(&format!("{}{}", "<g>".repeat(5000), "</g>".repeat(5000))), Refused::TooMuch);
        assert!(matches!(clean(r#"<!DOCTYPE svg [<!ENTITY a "xxxx"><!ENTITY b "&a;&a;">]><svg><g id="&b;"/></svg>"#), Err(Refused::Broken)));
        // huge sizes and numbers cost nothing: it's drawn at the size it's seen at
        for (w, h) in [("1e9", "1e9"), ("4000000000", "1"), ("0", "0"), ("NaN", "-5")] {
            let _ = make(&format!(r##"<svg width="{w}" height="{h}">{DOT}<path stroke="#000" stroke-width="1e30" d="M-1e30 0L1e30 1e30"/></svg>"##), 32);
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    }

    fn shares(p: Picture<ColorImage>, at: usize) -> [u8; 3] {
        let Picture::Parts(parts) = p else { panic!("in its own colours") };
        parts.map(|p| p.map_or(0, |p| p.pixels[at].a()))
    }

    #[test]
    fn black_blue_and_green_are_told_apart_however_they_are_written() {
        let at = |inside: &str| shares(make(&svg(inside), 16).unwrap().1, 8 * 16 + 8);
        assert_eq!(at(r#"<rect width="16" height="16"/>"#), [255, 0, 0], "black without saying so");
        for blue in [r#"fill="blue""#, r##"fill="#0000FF""##, r#"style="fill:rgb(0,0,255)""#, r##"fill="#00f""##] {
            assert_eq!(at(&format!(r#"<rect {blue} width="16" height="16"/>"#)), [0, 255, 0], "{blue}");
        }
        assert_eq!(at(r##"<style>.a{fill:#0f0}</style><rect fill="#00f" width="16" height="16"/><rect class="a" width="16" height="16"/>"##), [0, 0, 255], "what's on top");
        let [ink, blue, green] = at(r##"<rect fill="#00f" fill-opacity="0.4" width="16" height="16"/>"##);
        assert!((100..=104).contains(&blue) && ink == 0 && green == 0);
        // half a pixel of one beside half a pixel of the other
        let [ink, blue, _] = at(r##"<rect width="8.5" height="16"/><rect x="8.5" fill="#00f" width="8" height="16"/>"##);
        assert!(ink.abs_diff(64) < 8 && blue.abs_diff(128) < 8, "{ink} {blue}");
    }

    #[test]
    fn other_colours_stay_as_they_are() {
        for inside in [r#"<rect fill="red" width="16" height="16"/>"#, r#"<rect fill="teal" width="16" height="16"/>"#, r##"<rect width="16" height="16"/><path fill="#fff" d="M4 4h8v8z"/>"##] {
            assert!(matches!(make(&svg(inside), 16), Ok((_, Picture::Whole(_)))), "{inside}");
        }
        let Ok((_, Picture::Whole(i))) = make(&svg(r##"<linearGradient id="g"><stop stop-color="#f00"/><stop offset="1" stop-color="#ff0"/></linearGradient><rect fill="url(#g)" width="16" height="16"/>"##), 16) else { panic!("a gradient") };
        assert!(i.pixels[0].r() > 200 && i.pixels[15].g() > i.pixels[0].g());
    }
}
