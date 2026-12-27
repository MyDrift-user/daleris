//! A search kept under a name, and how the settings file writes it: one line, `search=<id>`, then a tab before each
//! `name=value`. A name this Daleris doesn't know is passed over, and one that's missing is as it comes.

use std::path::PathBuf;

use crate::listing::{DateRange, ListFilter, SizeRange};
use crate::util::Kind;

/// The switches of the search box. While a saved search is open its own count, not the ones in Settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Switches {
    pub subfolders: bool,
    pub regex: bool,
    /// words are looked for in the text of files too
    pub inside: bool,
}

impl Default for Switches {
    fn default() -> Switches {
        Switches { subfolders: true, regex: false, inside: false }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct SavedSearch {
    /// stays the same when it's renamed: the sidebar knows it by this
    pub id: String,
    pub name: String,
    pub text: String,
    /// where it starts; None for all drives
    pub folder: Option<PathBuf>,
    pub switches: Switches,
    pub filter: ListFilter,
}

const KINDS: [(Kind, &str); 8] = [
    (Kind::Folder, "folder"),
    (Kind::Image, "image"),
    (Kind::Document, "doc"),
    (Kind::Video, "video"),
    (Kind::Audio, "audio"),
    (Kind::Archive, "archive"),
    (Kind::Code, "code"),
    (Kind::App, "app"),
];
const DATES: [(DateRange, &str); 5] = [(DateRange::Any, ""), (DateRange::Today, "today"), (DateRange::Week, "week"), (DateRange::Month, "month"), (DateRange::Custom, "custom")];
const SIZES: [(SizeRange, &str); 6] = [
    (SizeRange::Any, ""),
    (SizeRange::Under1Mb, "under_1mb"),
    (SizeRange::Mb1To100, "1mb_100mb"),
    (SizeRange::Mb100To1Gb, "100mb_1gb"),
    (SizeRange::Over1Gb, "over_1gb"),
    (SizeRange::Custom, "custom"),
];

fn word<T: PartialEq + Copy>(all: &[(T, &'static str)], of: T) -> &'static str {
    all.iter().find(|(t, _)| *t == of).map_or("", |(_, w)| w)
}

fn meant<T: Copy>(all: &[(T, &'static str)], word: &str) -> Option<T> {
    all.iter().find(|(_, w)| *w == word).map(|(t, _)| *t)
}

impl SavedSearch {
    /// What the settings file has after `search=`.
    pub fn line(&self) -> String {
        let f = &self.filter;
        let on = |b: bool| (b as u8).to_string();
        let kinds: Vec<&str> = f.kinds.iter().map(|k| word(&KINDS, *k)).collect();
        let folder = self.folder.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let fields = [
            ("name", self.name.clone()),
            ("text", self.text.clone()),
            ("in", folder),
            ("subfolders", on(self.switches.subfolders)),
            ("regex", on(self.switches.regex)),
            ("inside", on(self.switches.inside)),
            ("kinds", kinds.join(",")),
            ("types", f.exts.join(",")),
            ("date", word(&DATES, f.date).into()),
            ("date_from", f.date_from.clone()),
            ("date_to", f.date_to.clone()),
            ("size", word(&SIZES, f.size).into()),
            ("size_min", f.size_min.clone()),
            ("size_max", f.size_max.clone()),
            ("contains", f.name.clone()),
        ];
        let mut out = self.id.clone();
        for (k, v) in fields.iter().filter(|(_, v)| !v.is_empty()) {
            // a tab or a new line would end the value, or the whole line
            out += &format!("\t{k}={}", v.replace(char::is_control, " "));
        }
        out
    }

    pub fn read(line: &str) -> Option<SavedSearch> {
        let mut fields = line.split('\t');
        // the sidebar's own lines have a | between ids
        let id = fields.next().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))?;
        let mut s = SavedSearch { id: id.into(), ..Default::default() };
        let f = &mut s.filter;
        for (k, v) in fields.filter_map(|p| p.split_once('=')) {
            match k {
                "name" => s.name = v.into(),
                "text" => s.text = v.into(),
                "in" => s.folder = Some(PathBuf::from(v)).filter(|p| !p.as_os_str().is_empty()),
                "subfolders" => s.switches.subfolders = v == "1",
                "regex" => s.switches.regex = v == "1",
                "inside" => s.switches.inside = v == "1",
                "kinds" => f.kinds = v.split(',').filter_map(|w| meant(&KINDS, w)).collect(),
                "types" => {
                    for e in v.split(',') {
                        if !f.exts.iter().any(|x| x == e) {
                            f.toggle_ext(e);
                        }
                    }
                }
                "date" => f.date = meant(&DATES, v).unwrap_or_default(),
                "date_from" => f.date_from = v.into(),
                "date_to" => f.date_to = v.into(),
                "size" => f.size = meant(&SIZES, v).unwrap_or_default(),
                "size_min" => f.size_min = v.into(),
                "size_max" => f.size_max = v.into(),
                "contains" => f.name = v.into(),
                _ => {}
            }
        }
        if s.name.trim().is_empty() {
            s.name = s.text.clone();
        }
        (!s.text.trim().is_empty()).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_back_as_it_was_saved() {
        let filter = ListFilter {
            kinds: KINDS.iter().map(|k| k.0).collect(),
            exts: vec!["pdf".into(), "tar.gz".into()],
            date: DateRange::Custom,
            date_from: "2026-01-01".into(),
            date_to: "2026-12-31".into(),
            size: SizeRange::Custom,
            size_min: "1 MB".into(),
            size_max: "2 GB".into(),
            name: "a=b".into(),
            changed: false,
        };
        let s = SavedSearch { id: "search1".into(), name: "Bills = all".into(), text: r"^inv\d+=|x".into(), folder: Some(r"C:\My files".into()), switches: Switches { subfolders: false, regex: true, inside: true }, filter };
        assert_eq!(SavedSearch::read(&s.line()), Some(s.clone()));
        for (date, _) in DATES {
            for (size, _) in SIZES {
                let s = SavedSearch { folder: None, filter: ListFilter { date, size, ..Default::default() }, ..s.clone() };
                assert_eq!(SavedSearch::read(&s.line()), Some(s));
            }
        }
    }

    #[test]
    fn one_in_a_folder_on_a_server_is_read_back() {
        let at = PathBuf::from("sftp://me%40work@nas:2222/data/50% off #1");
        let s = SavedSearch { id: "a1".into(), name: "x".into(), text: "x".into(), folder: Some(at.clone()), ..Default::default() };
        let back = SavedSearch::read(&s.line()).unwrap().folder.unwrap();
        assert_eq!(back, at);
        assert_eq!(crate::remote::of(&back), crate::remote::of(&at));
    }

    #[test]
    fn odd_lines_do_no_harm() {
        let s = SavedSearch::read("a1\ttext=x\tlater=1\tnonsense\tdate=someday\tkinds=image,smell\ttypes=pdf,pdf,").expect("what it knows is read");
        assert_eq!((s.name.as_str(), s.switches, s.filter.date, s.filter.kinds, s.filter.exts), ("x", Switches::default(), DateRange::Any, vec![Kind::Image], vec!["pdf".to_string()]));
        for no in ["", "a1", "a1\tname=x", "a|b\ttext=x", "\ttext=x"] {
            assert_eq!(SavedSearch::read(no), None, "{no}");
        }
        let one = SavedSearch { id: "a1".into(), name: "x\nhidden=1\ty".into(), text: "x".into(), ..Default::default() }.line();
        assert_eq!(one.lines().count(), 1, "a name can't write other settings");
        assert_eq!(SavedSearch::read(&one).map(|s| s.name).as_deref(), Some("x hidden=1 y"));
    }
}
