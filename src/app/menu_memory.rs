//! What Windows added to the right-click menu last time, for each kind of thing. Apps from the store have a process
//! of their own for their part of the menu, which Windows ends after a few seconds, so asking takes from a tenth of a
//! second to more than one. A menu opens at once with what's remembered here, and what Windows says now takes its
//! place, which is nearly always the same.

use std::path::{Path, PathBuf};

use crate::shell::{RawImg, ShellEntry};
use crate::util::{esc, unesc};

/// So many kinds are kept, the ones used last.
const MOST: usize = 60;
/// A picture larger than this isn't an icon.
const MOST_PIXELS: usize = 64 * 64;

#[derive(Default)]
pub(super) struct MenuMemory {
    /// the one used last at the end
    kinds: Vec<(String, Vec<ShellEntry>)>,
}

/// What things have the same menu: everything with the same ending, all folders, all drives.
pub(super) fn kind_of_menu(items: &[PathBuf], dirs: bool, extended: bool) -> String {
    let what = match items {
        [] => "background".to_string(),
        [p] if dirs => if p.parent().is_none() { "drive" } else { "folder" }.to_string(),
        [p] => format!("file {}", ending(p)),
        many => {
            let mut all: Vec<String> = many.iter().take(500).map(|p| ending(p)).collect();
            all.sort();
            all.dedup();
            all.truncate(8);
            format!("{} {}", if dirs { "folders" } else { "files" }, all.join(" "))
        }
    };
    if extended { format!("shift {what}") } else { what }
}

fn ending(p: &Path) -> String {
    crate::util::ext_of(&p.file_name().unwrap_or_default().to_string_lossy(), false)
}

/// Whether two menus look the same: the numbers of their commands and their icons don't count.
pub(super) fn same(a: &[ShellEntry], b: &[ShellEntry]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.key == b.key && a.label == b.label && a.separator == b.separator && a.disabled == b.disabled && same(&a.children, &b.children))
}

/// The entry with this key, also in a submenu.
pub(super) fn find<'a>(all: &'a [ShellEntry], fits: &impl Fn(&ShellEntry) -> bool) -> Option<&'a ShellEntry> {
    all.iter().find_map(|e| if !e.separator && fits(e) { Some(e) } else { find(&e.children, fits) })
}

/// What's in the submenu "New" of a folder's own menu: the one that makes folders.
pub(super) fn new_menu(all: &[ShellEntry]) -> &[ShellEntry] {
    all.iter().map(|e| e.children.as_slice()).find(|c| c.iter().any(|e| e.key == "v:newfolder")).unwrap_or_default()
}

/// Icons Windows is still drawing are taken from the last time, so none blinks.
pub(super) fn keep_icons(new: &mut [ShellEntry], old: &[ShellEntry]) {
    for e in new.iter_mut().filter(|e| !e.separator) {
        if let Some(o) = old.iter().find(|o| o.key == e.key) {
            if e.icon.is_none() {
                e.icon = o.icon.clone();
            }
            keep_icons(&mut e.children, &o.children);
        }
    }
}

impl MenuMemory {
    pub fn get(&self, kind: &str) -> Option<&[ShellEntry]> {
        self.kinds.iter().find(|k| k.0 == kind).map(|k| k.1.as_slice())
    }

    pub fn set(&mut self, kind: &str, entries: Vec<ShellEntry>) {
        self.kinds.retain(|k| k.0 != kind);
        self.kinds.push((kind.to_string(), entries));
        if self.kinds.len() > MOST {
            self.kinds.remove(0);
        }
    }

    pub fn set_icon(&mut self, kind: &str, key: &str, img: &RawImg) {
        fn walk(all: &mut [ShellEntry], key: &str, img: &RawImg) {
            for e in all {
                if e.key == key {
                    e.icon = Some(img.clone());
                }
                walk(&mut e.children, key, img);
            }
        }
        if let Some(k) = self.kinds.iter_mut().find(|k| k.0 == kind) {
            walk(&mut k.1, key, img);
        }
    }

    pub fn text(&self) -> String {
        fn walk(all: &[ShellEntry], depth: usize, out: &mut String) {
            for e in all {
                let icon = e.icon.as_ref().filter(|i| i.w * i.h <= MOST_PIXELS).map_or(String::new(), |i| format!("{}x{} {}", i.w, i.h, i.rgba.iter().map(|b| format!("{b:02x}")).collect::<String>()));
                *out += &format!("{depth}\t{}{}{}\t{}\t{}\t{icon}\n", u8::from(e.separator), u8::from(e.disabled), u8::from(e.default), esc(Path::new(&e.key)), esc(Path::new(&e.label)));
                walk(&e.children, depth + 1, out);
            }
        }
        let mut out = String::new();
        for (kind, entries) in &self.kinds {
            out += &format!("#{}\n", esc(Path::new(kind)));
            walk(entries, 0, &mut out);
        }
        out
    }

    pub fn read(text: &str) -> MenuMemory {
        let plain = |s: &str| unesc(s).to_string_lossy().into_owned();
        let mut m = MenuMemory::default();
        // numbers of their own until Windows gives new ones, each once, as the icons are kept under them
        let mut id = 0;
        for l in text.lines() {
            if let Some(kind) = l.strip_prefix('#') {
                m.kinds.push((plain(kind), Vec::new()));
                continue;
            }
            let f: Vec<&str> = l.split('\t').collect();
            let ([depth, flags, key, label, icon], Some((_, all))) = (&f[..], m.kinds.last_mut()) else { continue };
            let mut into = all;
            for _ in 0..depth.parse().unwrap_or(0) {
                if into.is_empty() {
                    break;
                }
                into = &mut into.last_mut().expect("not empty").children;
            }
            id += 1;
            let on = |n: usize| flags.as_bytes().get(n) == Some(&b'1');
            into.push(ShellEntry { id, label: plain(label), key: plain(key), icon: icon_of(icon), children: Vec::new(), separator: on(0), disabled: on(1), default: on(2) });
        }
        m.kinds.truncate(MOST);
        m
    }
}

fn icon_of(s: &str) -> Option<RawImg> {
    let (size, hex) = s.split_once(' ')?;
    let (w, h) = size.split_once('x')?;
    let (w, h): (usize, usize) = (w.parse().ok()?, h.parse().ok()?);
    if w.checked_mul(h)? > MOST_PIXELS || hex.len() != w * h * 8 {
        return None;
    }
    let rgba = hex.as_bytes().chunks_exact(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect::<Option<Vec<u8>>>()?;
    Some(RawImg { w, h, rgba, premultiplied: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: u32, key: &str, children: Vec<ShellEntry>) -> ShellEntry {
        ShellEntry { id, label: format!("L\t{key}"), key: key.into(), icon: (id % 2 == 0).then(|| RawImg { w: 2, h: 1, rgba: vec![1, 2, 3, 4, 250, 0, 9, 255], premultiplied: true }), children, separator: key.is_empty(), disabled: id == 3, default: false }
    }

    #[test]
    fn the_new_menu_is_the_one_that_makes_folders() {
        let menu = [e(1, "v:open", vec![]), e(2, "l:neu", vec![e(3, "v:newfolder", vec![]), e(4, "v:.docx", vec![])]), e(5, "l:send to", vec![e(6, "l:x", vec![])])];
        assert_eq!(new_menu(&menu).iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["v:newfolder", "v:.docx"]);
        assert!(new_menu(&menu[2..]).is_empty());
    }

    #[test]
    fn a_menu_is_read_back_as_it_was() {
        let menu = || vec![e(1, "v:open", vec![]), e(0, "", vec![]), e(4, "l:send to", vec![e(3, "l:a|b", vec![e(6, "l:deep", vec![])]), e(2, "l:c", vec![])]), e(5, "v:print", vec![])];
        let mut m = MenuMemory::default();
        m.set("file png", menu());
        m.set("folder", vec![]);
        let back = MenuMemory::read(&m.text());
        assert!(same(back.get("file png").unwrap(), &menu()));
        assert_eq!(back.get("folder").unwrap().len(), 0);
        assert!(back.get("file txt").is_none());
        let deep = find(back.get("file png").unwrap(), &|x| x.key == "l:deep").unwrap();
        assert_eq!(deep.icon.as_ref().unwrap().rgba, [1, 2, 3, 4, 250, 0, 9, 255]);
        assert!(back.get("file png").unwrap()[0].icon.is_none());
        assert_eq!(back.text(), m.text());
        for bad in ["", "rubbish", "0\t000\ta\tb\t", "#a\n9\t000\ta\tb\t9999999999x9 00\n0\t1", "#a\n0\t000\ta\tb\t1x1 zzzzzzzz"] {
            MenuMemory::read(bad);
        }
    }

    #[test]
    fn a_changed_menu_is_noticed_and_keeps_its_icons() {
        let old = vec![e(2, "a", vec![]), e(4, "b", vec![e(6, "c", vec![])])];
        let mut new = vec![e(11, "a", vec![]), e(13, "b", vec![e(15, "c", vec![])])];
        assert!(same(&old, &new));
        keep_icons(&mut new, &old);
        assert!(new[0].icon.is_some() && new[1].children[0].icon.is_some());
        new.push(e(17, "d", vec![]));
        assert!(!same(&old, &new));
    }

    #[test]
    fn things_of_a_kind_share_a_menu() {
        let k = |p: &[&str], dirs| kind_of_menu(&p.iter().map(PathBuf::from).collect::<Vec<_>>(), dirs, false);
        assert_eq!(k(&["/a/b.PNG"], false), k(&["/c/d.png"], false));
        assert_ne!(k(&["/a/b.png"], false), k(&["/a/b.png", "/a/c.png"], false));
        assert_ne!(k(&["/a/b"], true), k(&["/"], true));
        assert_eq!(k(&["/a/b.png", "/a/c.txt"], false), k(&["/x.txt", "/a/c.png", "/y.png"], false));
        assert_ne!(kind_of_menu(&[], false, true), kind_of_menu(&[], false, false));
    }
}
