//! What's written inside files, for the search: text files in any encoding people still have, Word, Excel, PowerPoint
//! and OpenDocument files, and PDFs. A file is read in blocks, so a huge one takes no more memory than a small one,
//! and only as far as it takes to know. Nothing is kept or written to disk.

use std::io::{self, Read};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::bytes::Regex;

use crate::fsx::{A_DIR, A_OFFLINE, A_RECALL_ON_DATA, A_RECALL_ON_OPEN, A_REPARSE};

/// How much of a file is read at once.
const BLOCK: usize = 1 << 20;
/// How much of a block is looked at again with the next one, for words that are in both.
const TAIL: usize = 4096;
/// The most that's unpacked of an Office file: a few kilobytes can be made to unpack to more than any disk holds.
const MOST_UNPACKED: u64 = 512 << 20;
/// Bigger PDFs aren't looked into: the whole file is in memory while it's read.
const MOST_PDF: u64 = 64 << 20;

/// What to look for in a text.
#[derive(Clone, Debug)]
pub struct Find {
    re: Regex,
    /// matched against each line by itself, as a person's own expression is
    by_line: bool,
}

impl Find {
    /// These words after one another, in capitals or not, with any blanks or line ends between them.
    pub fn words(text: &str) -> Result<Find, regex::Error> {
        let pattern = text.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"\s+");
        let re = regex::bytes::RegexBuilder::new(&pattern).case_insensitive(true).size_limit(1 << 22).build()?;
        Ok(Find { re, by_line: false })
    }

    pub fn lines(re: Regex) -> Find {
        Find { re, by_line: true }
    }

    fn at(&self, text: &[u8]) -> Option<Range<usize>> {
        if !self.by_line {
            return self.re.find(text).map(|m| m.range());
        }
        let mut from = 0;
        for line in text.split(|&b| b == b'\n') {
            if let Some(m) = self.re.find(line.strip_suffix(b"\r").unwrap_or(line)) {
                return Some(from + m.start()..from + m.end());
            }
            from += line.len() + 1;
        }
        None
    }
}

/// One thing a file's text has to have, or must not have.
pub struct Want<'a> {
    pub find: &'a Find,
    pub not: bool,
    /// asked of the text alone: a file whose text can't be read doesn't fit, whichever way it's asked
    pub text_only: bool,
}

/// The line something was found in, cut short around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub line: String,
    /// where in `line` what was looked for is
    pub mark: Range<usize>,
}

impl Found {
    fn new(text: &[u8], at: Range<usize>) -> Found {
        let line = text[..at.start].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1).max(at.start.saturating_sub(120));
        let mark = at.start..at.end.min(at.start + 200);
        let end = text[mark.end..].iter().take(240).position(|&b| b == b'\n').map_or(text.len().min(mark.end + 240), |p| mark.end + p);
        // a cut can go through a character
        let say = |r: Range<usize>| String::from_utf8_lossy(&text[r]).replace(|c: char| c.is_control(), " ").replace('\u{fffd}', "");
        let mut out = say(line..mark.start).trim_start().to_string();
        let from = out.len();
        out += &say(mark.clone());
        let to = out.len();
        out += say(mark.end..end).trim_end();
        Found { line: out, mark: from..to }
    }

    /// What was looked for, as it's written there.
    pub fn marked(&self) -> &str {
        &self.line[self.mark.clone()]
    }

    /// The line from just before what was found, for where there's room for a few words only.
    pub fn short(&self) -> String {
        const BEFORE: usize = 24;
        let before = &self.line[..self.mark.start];
        match before.char_indices().rev().nth(BEFORE) {
            None => self.line.clone(),
            Some((i, _)) => {
                // from the start of a word, if there's one
                let i = before[i..].find(' ').map_or(i, |p| i + p + 1);
                format!("…{}", &self.line[i..])
            }
        }
    }
}

/// May a file with these attributes be opened? Not a folder, and not a file that's only in the cloud: reading it would
/// download it.
pub fn may_open(attrs: u32) -> bool {
    attrs & (A_DIR | A_OFFLINE | A_RECALL_ON_DATA | A_RECALL_ON_OPEN) == 0
}

/// Does the text of this file fit? None if it doesn't, or if `stop` was set meanwhile; otherwise the line where the
/// first of the things looked for was found, when there is one.
pub fn look(path: &Path, wants: &[Want], stop: &AtomicBool) -> Option<Option<Found>> {
    // one on a server would have to be fetched for it
    if crate::remote::is_remote(path) {
        return None;
    }
    let mut hits = vec![false; wants.len()];
    let mut first = None;
    let read = read(path, stop, &mut |text| {
        for (w, hit) in wants.iter().zip(hits.iter_mut()).filter(|(_, hit)| !**hit) {
            if let Some(at) = w.find.at(text) {
                *hit = true;
                if w.not {
                    return false;
                }
                if first.is_none() {
                    first = Some(Found::new(text, at));
                }
            }
        }
        !hits.iter().all(|h| *h)
    });
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    let fits = wants.iter().zip(&hits).all(|(w, hit)| if *hit { !w.not } else { w.not && (read.is_some() || !w.text_only) });
    fits.then_some(first)
}

/// Hands the text of a file over in pieces, as UTF-8, until `each` says it's enough. None when it can't be read, or
/// isn't text.
fn read(path: &Path, stop: &AtomicBool, each: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
    let mut file = open(path)?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "xltx" | "pptx" | "pptm" | "ppsx" | "potx" | "odt" | "ods" | "odp" | "ott" | "ots" | "otp" => office(file, stop, each),
        "pdf" => {
            let mut bytes = Vec::new();
            (&mut file).take(MOST_PDF + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= MOST_PDF && crate::pdf::texts(bytes, |t| !stop.load(Ordering::Relaxed) && each(t.as_bytes()))).then_some(())
        }
        _ => plain(file, stop, each),
    }
}

/// Opens a file to read it, and nothing else: no link, which could lead to any of the rest, no pipe, no device, and no
/// file that would have to be downloaded first. Asked anew, as the search may have seen it a while ago.
fn open(path: &Path) -> Option<std::fs::File> {
    let attrs = crate::fsx::stat(path)?.attrs;
    if !may_open(attrs) || ((cfg!(unix) || attrs & A_REPARSE != 0) && !std::fs::symlink_metadata(path).ok()?.is_file()) {
        return None;
    }
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    // should it have become something else since
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NONBLOCK | libc::O_NOFOLLOW);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut how, 0x0010_0000 /* FILE_FLAG_OPEN_NO_RECALL */);
    let file = how.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// Reads until `buf` is full or there's no more.
fn fill(from: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match from.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

#[derive(Clone, Copy)]
enum Written {
    Utf16 { little: bool },
    /// UTF-8, and where it isn't that, Windows-1252
    Bytes,
}

fn plain(mut from: impl Read, stop: &AtomicBool, each: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
    let mut raw = vec![0; BLOCK];
    // what's left of the block before: part of a character
    let mut kept = 0;
    let mut text: Vec<u8> = Vec::new();
    let mut written = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let n = fill(&mut from, &mut raw[kept..]).ok()?;
        let last = kept + n < raw.len();
        let mut got = &raw[..kept + n];
        let how = match written {
            Some(w) => w,
            None => {
                let (w, mark) = match got {
                    [0xFF, 0xFE, ..] => (Written::Utf16 { little: true }, 2),
                    [0xFE, 0xFF, ..] => (Written::Utf16 { little: false }, 2),
                    b if b.iter().take(8192).any(|&c| c == 0) => return None,
                    [0xEF, 0xBB, 0xBF, ..] => (Written::Bytes, 3),
                    _ => (Written::Bytes, 0),
                };
                got = &got[mark..];
                *written.insert(w)
            }
        };
        let left = decode(got, how, last, &mut text);
        let whole = raw.len().min(kept + n);
        raw.copy_within(whole - left..whole, 0);
        kept = left;
        // up to the last line end, unless what's after it is most of the block: a file can be one endless line
        let cut = match text.iter().rposition(|&b| b == b'\n') {
            Some(p) if !last && (p + 1) * 2 >= text.len() => p + 1,
            _ => text.len(),
        };
        if !each(&text[..cut]) || last {
            return Some(());
        }
        let back = cut.saturating_sub(TAIL);
        let from = text[back..cut].iter().position(|&b| b == b'\n').map_or(back, |p| back + p + 1);
        text.drain(..from);
    }
}

/// Adds `raw` to `text` as UTF-8. How many bytes at its end are only part of a character, which are left for the next
/// block unless this is the last.
fn decode(raw: &[u8], how: Written, last: bool, text: &mut Vec<u8>) -> usize {
    /// Windows-1252 where it isn't Latin-1: 0x80 to 0x9F
    const HIGH: [char; 32] = [
        '€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '\u{2039}', 'Œ', ' ', 'Ž', ' ', ' ', '‘', '’', '“', '”', '\u{2022}', '\u{2013}', '\u{2014}', '˜', '™', 'š', '\u{203A}', 'œ', ' ', 'ž', 'Ÿ',
    ];
    let mut push = |c: char| text.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    match how {
        Written::Utf16 { little } => {
            let unit = |c: &[u8]| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) };
            let mut left = raw.len() % 2;
            // the first half of a pair
            if raw.len() >= 2 && (0xD800..0xDC00).contains(&unit(&raw[raw.len() - left - 2..])) {
                left += 2;
            }
            let left = if last { 0 } else { left };
            char::decode_utf16(raw[..raw.len() - left].chunks_exact(2).map(unit)).for_each(|c| push(c.unwrap_or(' ')));
            left
        }
        Written::Bytes => {
            let whole = match std::str::from_utf8(raw) {
                Ok(_) => raw.len(),
                Err(e) if e.error_len().is_none() && !last => e.valid_up_to(),
                Err(_) => {
                    let mut left = 0;
                    let mut done = 0;
                    for c in raw.utf8_chunks() {
                        c.valid().chars().for_each(&mut push);
                        done += c.valid().len() + c.invalid().len();
                        if !last && done == raw.len() && std::str::from_utf8(c.invalid()).is_err_and(|e| e.error_len().is_none()) {
                            left = c.invalid().len();
                            break;
                        }
                        c.invalid().iter().for_each(|&b| push(if (0x80..0xA0).contains(&b) { HIGH[usize::from(b - 0x80)] } else { b.into() }));
                    }
                    return left;
                }
            };
            text.extend_from_slice(&raw[..whole]);
            raw.len() - whole
        }
    }
}

// ---------------------------------------------------------------- Office files

/// The parts of a Word, Excel, PowerPoint or OpenDocument file that people wrote.
fn is_written(part: &str) -> bool {
    part == "content.xml"
        || part == "xl/sharedStrings.xml"
        || part.ends_with(".xml")
            && ["word/document", "word/header", "word/footer", "word/footnotes", "word/endnotes", "word/comments", "xl/worksheets/sheet", "xl/comments", "ppt/slides/slide", "ppt/notesSlides/notesSlide"]
                .iter()
                .any(|p| part.starts_with(p))
}

fn office(file: std::fs::File, stop: &AtomicBool, each: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
    let mut zip = zip::ZipArchive::new(io::BufReader::new(file)).ok()?;
    let parts: Vec<String> = zip.file_names().flatten().filter(|n| is_written(n)).map(String::from).collect();
    let mut room = MOST_UNPACKED;
    let mut more = true;
    let mut any = false;
    for name in parts {
        let Ok(part) = zip.by_name(&name) else { continue };
        let mut part = part.take(room);
        let read = plain(XmlText::new(&mut part, name == "content.xml"), stop, &mut |t| {
            more = each(t);
            more
        });
        any |= read.is_some();
        room = part.limit();
        if !more || room == 0 || stop.load(Ordering::Relaxed) {
            break;
        }
    }
    any.then_some(())
}

/// The text in one part of an Office file, read as it's unpacked: what's between the tags that hold text, with a line
/// for each paragraph, row and entry.
struct XmlText<R> {
    from: R,
    /// OpenDocument, where everything in the body is text
    open: bool,
    /// unpacked, and not looked at yet
    xml: Vec<u8>,
    out: Vec<u8>,
    /// how much of `out` has been handed on
    at: usize,
    done: bool,
    /// in something that holds text
    take: bool,
    /// in a cell that only has the number of its text, which is in a part of its own
    by_number: bool,
}

impl<R: Read> XmlText<R> {
    fn new(from: R, open: bool) -> XmlText<R> {
        XmlText { from, open, xml: Vec::new(), out: Vec::new(), at: 0, done: false, take: false, by_number: false }
    }

    /// Goes through whole tags with the text after each.
    fn go(&mut self, upto: usize) {
        for piece in self.xml[..upto].split(|&b| b == b'<').skip(1) {
            let Some(end) = piece.iter().position(|&b| b == b'>') else { continue };
            let (tag, text) = (&piece[..end], &piece[end + 1..]);
            let (closes, tag) = tag.strip_prefix(b"/").map_or((false, tag), |t| (true, t));
            let empty = tag.ends_with(b"/");
            let name = tag.split(|b| b.is_ascii_whitespace() || *b == b'/').next().unwrap_or_default();
            let name = name.rsplit(|&b| b == b':').next().unwrap_or_default();
            match (name, closes) {
                (b"body", false) => self.take = self.open,
                (b"body", true) => self.take = false,
                (b"c", false) => self.by_number = tag.windows(6).any(|w| w == b" t=\"s\""),
                (b"t", false) if !self.open => self.take = !empty,
                (b"v", false) if !self.open => self.take = !empty && !self.by_number,
                (b"t" | b"v", true) if !self.open => self.take = false,
                _ => {}
            }
            match (name, closes || empty) {
                (b"p" | b"h" | b"si" | b"row" | b"table-row" | b"br" | b"line-break", true) => self.out.push(b'\n'),
                (b"c" | b"tc" | b"table-cell" | b"tab", true) => self.out.push(b' '),
                (b"s", true) if self.open => self.out.push(b' '),
                _ => {}
            }
            if self.take {
                unescape(text, &mut self.out);
            }
        }
    }
}

impl<R: Read> Read for XmlText<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        const STEP: u64 = 256 << 10;
        while self.at == self.out.len() {
            if self.done {
                return Ok(0);
            }
            self.out.clear();
            self.at = 0;
            self.done = (&mut self.from).take(STEP).read_to_end(&mut self.xml)? == 0;
            // everything before the last tag is whole
            let upto = if self.done { self.xml.len() } else { self.xml.iter().rposition(|&b| b == b'<').unwrap_or(0) };
            if upto == 0 && self.xml.len() > 16 * STEP as usize {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.go(upto);
            self.xml.drain(..upto);
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// XML's stand-ins for characters, such as `&amp;` and `&#228;`, as the characters.
fn unescape(text: &[u8], out: &mut Vec<u8>) {
    let mut rest = text;
    while let Some(p) = rest.iter().position(|&b| b == b'&') {
        out.extend_from_slice(&rest[..p]);
        rest = &rest[p + 1..];
        let known = rest.iter().take(10).position(|&b| b == b';').and_then(|end| {
            let name = std::str::from_utf8(&rest[..end]).ok()?;
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let n = name.strip_prefix('#')?;
                    char::from_u32(n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?)?
                }
            };
            Some((c, end + 1))
        });
        match known {
            Some((c, n)) => {
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                rest = &rest[n..];
            }
            None => out.push(b'&'),
        }
    }
    out.extend_from_slice(rest);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("daleris-inside-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn find(p: &Path, f: &Find) -> Option<Found> {
        look(p, &[Want { find: f, not: false, text_only: true }], &AtomicBool::new(false)).flatten()
    }

    fn line(p: &Path, words: &str) -> Option<String> {
        find(p, &Find::words(words).unwrap()).map(|f| f.line)
    }

    #[test]
    fn every_encoding_is_read_and_case_doesnt_matter() {
        let d = Dir::new("encodings");
        let text = "eins\r\nGrüsse aus ZÜRICH, 5 €\r\ndrei";
        let utf16 = |little: bool| -> Vec<u8> {
            let mark = if little { [0xFF, 0xFE] } else { [0xFE, 0xFF] };
            mark.into_iter().chain(text.encode_utf16().flat_map(|u| if little { u.to_le_bytes() } else { u.to_be_bytes() })).collect()
        };
        let old: Vec<u8> = text.chars().map(|c| if c == '€' { 0x80 } else { c as u32 as u8 }).collect();
        let marked = [&[0xEF, 0xBB, 0xBF], text.as_bytes()].concat();
        for (name, bytes) in [("a.txt", text.as_bytes().to_vec()), ("b", marked), ("c.csv", utf16(true)), ("d.reg", utf16(false)), ("e.ini", old)] {
            let p = d.file(name, &bytes);
            assert_eq!(line(&p, "GRÜSSE  aus zürich").as_deref(), Some("Grüsse aus ZÜRICH, 5 €"), "{name}");
            assert_eq!(line(&p, "zurich"), None, "{name}");
        }
        let f = find(&d.0.join("a.txt"), &Find::words("zürich").unwrap()).unwrap();
        assert_eq!(f.marked(), "ZÜRICH");
        assert_eq!(line(&d.file("x.bin", b"MZ\0\0 zurich"), "zurich"), None, "not a text");
        assert_eq!(line(&d.0.join("a.txt"), "eins grüsse").as_deref(), Some("eins  Grüsse aus ZÜRICH, 5 €"), "over a line's end");
    }

    #[test]
    fn an_expression_is_for_one_line() {
        let d = Dir::new("lines");
        let p = d.file("a.log", b"one two\r\nthree\r\n");
        let re = |s: &str| Find::lines(regex::bytes::RegexBuilder::new(s).case_insensitive(true).build().unwrap());
        assert_eq!(find(&p, &re("^THREE$")).unwrap().line, "three");
        assert_eq!(find(&p, &re(r"two\s+three")), None);
        assert!(find(&p, &re("^$")).is_some_and(|f| f.marked().is_empty()));
    }

    #[test]
    fn blocks_hide_nothing() {
        let d = Dir::new("blocks");
        // over the end of a block, in lines and in one endless line, with the umlaut cut in two
        for fill in [&b"some line\n"[..], b"x"] {
            for off in 0..14 {
                let mut b: Vec<u8> = fill.iter().copied().cycle().take(BLOCK - 7 + off - fill.len()).collect();
                b.push(b'\n');
                b.extend("find über there".as_bytes());
                b.extend(fill.iter().cycle().take(BLOCK * 2));
                let p = d.file("big.txt", &b);
                assert!(line(&p, "über there").is_some_and(|l| l.starts_with("find über there")), "{off}");
            }
        }
        let mut wide: Vec<u8> = vec![0xFF, 0xFE];
        wide.extend("a".repeat(BLOCK / 2 - 2).encode_utf16().chain("😀 ende".encode_utf16()).flat_map(u16::to_le_bytes));
        assert!(line(&d.file("wide.txt", &wide), "😀 ende").is_some());
    }

    #[test]
    fn what_a_file_must_not_have() {
        let d = Dir::new("not");
        let p = d.file("a.txt", b"final report");
        let (draft, report) = (Find::words("draft").unwrap(), Find::words("report").unwrap());
        let ask = |p: &Path, find, not, text_only| look(p, &[Want { find, not, text_only }], &AtomicBool::new(false)).is_some();
        assert!(ask(&p, &draft, true, true) && !ask(&p, &report, true, true));
        let binary = d.file("a.bin", &[0; 9]);
        assert!(!ask(&binary, &draft, true, true), "nobody knows what's in it");
        assert!(ask(&binary, &draft, true, false), "but its name was fine");
        assert!(look(&p, &[], &AtomicBool::new(true)).is_none(), "stopped");
    }

    fn zipped(p: &Path, parts: &[(&str, &str)]) {
        crate::archive::tests::zip_of(p, parts, None);
    }

    #[test]
    fn office_files_and_pdfs() {
        let d = Dir::new("office");
        let p = d.0.join("a.docx");
        zipped(&p, &[("word/document.xml", r#"<?xml version="1.0"?><w:document><w:body><w:p a="hidden"><w:r><w:t>Mei</w:t></w:r><w:r><w:t xml:space="preserve">er &amp; S&#246;hne</w:t></w:r></w:p><w:p><w:t>zwei</w:t></w:p></w:body></w:document>"#), ("word/styles.xml", "<w:t>style</w:t>")]);
        assert_eq!(line(&p, "meier & söhne").as_deref(), Some("Meier & Söhne"));
        assert_eq!((line(&p, "hidden"), line(&p, "style")), (None, None));
        let p = d.0.join("a.xlsx");
        zipped(&p, &[("xl/sharedStrings.xml", "<sst><si><t>Umsatz</t></si><si><t>Kosten</t></si></sst>"), ("xl/worksheets/sheet1.xml", r#"<row><c r="A1" t="s"><v>77</v></c><c r="B1"><f>SUM(9)</f><v>1234.5</v></c></row>"#)]);
        assert_eq!((line(&p, "kosten").as_deref(), line(&p, "1234.5").as_deref()), (Some("Kosten"), Some("1234.5")));
        assert_eq!((line(&p, "77"), line(&p, "SUM")), (None, None), "the number of a text isn't in the sheet");
        let p = d.0.join("a.pptx");
        zipped(&p, &[("ppt/slides/slide1.xml", "<a:p><a:r><a:t>Willkommen</a:t></a:r></a:p>")]);
        assert!(line(&p, "willkommen").is_some());
        let p = d.0.join("a.odt");
        zipped(&p, &[("content.xml", "<office:document-content><number:text>CHF</number:text><office:body><text:p>Guten<text:s/>Tag <text:span>Welt</text:span></text:p></office:body></office:document-content>")]);
        assert_eq!((line(&p, "guten tag welt").as_deref(), line(&p, "chf")), (Some("Guten Tag Welt"), None));
        assert!(line(&d.file("broken.docx", b"PK nothing"), "nothing").is_none());
        let p = d.file("a.pdf", &crate::pdf::tests::with_text(&[&["one"], &["Hello big World"]])); // i18n-ignore: a test's text
        assert_eq!(line(&p, "BIG world").as_deref(), Some("Hello big World"));
    }

    #[test]
    fn a_part_in_steps_is_the_same_text() {
        let xml = format!("<office:body>{}</office:body>", "<text:p>line &lt;of&gt; it</text:p>".repeat(20_000));
        let mut out = String::new();
        XmlText::new(xml.as_bytes(), true).read_to_string(&mut out).unwrap();
        assert_eq!(out, "line <of> it\n".repeat(20_000));
        // no tag's end in sight: given up, not gathered in memory
        assert!(io::copy(&mut XmlText::new(io::repeat(b'x').take(1 << 30), false), &mut io::sink()).is_err());
    }

    #[test]
    fn a_file_on_a_server_is_never_asked_for() {
        // whoever listens there would hear of it
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let p = PathBuf::from(format!("sftp://me@{}/a.txt", l.local_addr().unwrap()));
        let word = Find::words("x").unwrap();
        for not in [false, true] {
            assert!(look(&p, &[Want { find: &word, not, text_only: false }], &AtomicBool::new(false)).is_none());
        }
        assert!(l.accept().is_err());
    }

    #[test]
    fn only_files_that_are_here_are_opened() {
        assert!(may_open(0x20) && !may_open(A_DIR) && !may_open(A_OFFLINE) && !may_open(A_RECALL_ON_DATA) && !may_open(A_RECALL_ON_OPEN));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let d = Dir::new("pipe");
            let pipe = d.0.join("pipe");
            let name = std::ffi::CString::new(pipe.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            // opening it would wait here for somebody to write to it
            assert!(open(&pipe).is_none());
            std::os::unix::fs::symlink(d.file("a.txt", b"x"), d.0.join("link")).unwrap();
            assert!(open(&d.0.join("link")).is_none() && open(&d.0.join("a.txt")).is_some());
            assert!(open(Path::new("/dev/zero")).is_none());
        }
    }

    #[test]
    fn a_long_line_is_cut_around_what_was_found() {
        let text = format!("first\n{}äöü needle {}\nlast", "wort ".repeat(100), "ü".repeat(500));
        let at = text.find("needle").unwrap();
        let f = Found::new(text.as_bytes(), at..at + 6);
        assert_eq!(f.marked(), "needle");
        assert!(f.line.len() < 400 && !f.line.contains("last"));
        assert!(f.short().starts_with("…wort wort") && f.short().contains("äöü needle üü"), "{}", f.short());
        assert_eq!(Found::new(b"  a\tb", 4..5), Found { line: "a b".into(), mark: 2..3 });
    }
}
