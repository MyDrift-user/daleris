//! The addresses gone to and the searches made lately, for the lists under the address bar and the search box. A line
//! each in a file on this PC, newest first, and only while the person wants them remembered.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::util::{esc, unesc};

/// As many of each are kept.
pub const MOST: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Place,
    Search,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Recent {
    pub places: Vec<String>,
    pub searches: Vec<String>,
}

impl Recent {
    fn list(&mut self, what: What) -> &mut Vec<String> {
        match what {
            What::Place => &mut self.places,
            What::Search => &mut self.searches,
        }
    }

    /// Puts `text` at the front of its list, or with `keep` off takes it out.
    pub fn put(&mut self, what: What, text: &str, keep: bool) {
        let text = match what {
            What::Place if keep => without_password(text),
            _ => Some(text.trim().to_string()),
        };
        let Some(text) = text.filter(|t| !t.is_empty()) else { return };
        let list = self.list(what);
        list.retain(|t| match what {
            What::Place => !crate::fsx::same_path(Path::new(t), Path::new(&text)),
            What::Search => t.to_lowercase() != text.to_lowercase(),
        });
        if keep {
            list.insert(0, text);
            list.truncate(MOST);
        }
    }

    fn from_text(text: &str) -> Recent {
        let mut r = Recent::default();
        for line in text.lines() {
            // a line of a kind this Daleris doesn't know is left out
            let Some((kind, t)) = line.split_once('\t') else { continue };
            let list = match kind {
                "place" => &mut r.places,
                "search" => &mut r.searches,
                _ => continue,
            };
            let t = unesc(t).to_string_lossy().into_owned();
            if list.len() < MOST && !t.is_empty() {
                list.push(t);
            }
        }
        r
    }

    fn text(&self) -> String {
        let lines = |kind: &str, list: &[String]| list.iter().map(|t| format!("{kind}\t{}\n", esc(Path::new(t)))).collect::<String>();
        lines("place", &self.places) + &lines("search", &self.searches)
    }
}

/// An address as it may be written down: with the name in it, but not the password. None when it can't be told apart.
pub fn without_password(address: &str) -> Option<String> {
    let Some((how, rest)) = address.split_once("://") else { return Some(address.to_string()) };
    let host = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    match rest[..host].rfind('@') {
        Some(at) => {
            let name = rest[..at].split(':').next().unwrap_or_default();
            Some(format!("{how}://{name}{}{}", if name.is_empty() { "" } else { "@" }, &rest[at + 1..]))
        }
        // a password with a slash in it looks like a port and a folder
        None if rest[..host].contains(':') && rest[host..].contains('@') => None,
        None => Some(address.to_string()),
    }
}

/// The folder in which what's `typed` could go on, ending in a separator, and the start of the name typed so far.
/// None for what isn't a whole path on a disk or a share.
pub fn completes(typed: &str, windows: bool) -> Option<(String, String)> {
    if typed.contains("://") {
        return None;
    }
    let typed = if windows { typed.replace('/', "\\") } else { typed.to_string() };
    let sep = if windows { '\\' } else { '/' };
    let (dir, name) = typed.split_at(typed.rfind(sep)? + 1);
    let whole = if !windows {
        dir.starts_with('/')
    } else if let Some(share) = dir.strip_prefix(r"\\") {
        // below a share: a server isn't asked what shares it has. And not \\?\ and \\.\, which can lead anywhere
        let mut parts = share.split('\\');
        let known = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p != "?" && p != ".");
        known(parts.next()) && known(parts.next())
    } else {
        let b = dir.as_bytes();
        b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
    };
    whole.then(|| (dir.to_string(), name.to_string()))
}

/// One change at a time in this process; another one's in the same moment can win, and costs a line.
static FILE: Mutex<()> = Mutex::new(());

fn file() -> Option<PathBuf> {
    Some(crate::util::log_dir()?.join("recent.txt"))
}

pub fn read() -> Recent {
    let _one = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    file().map(|f| read_from(&f)).unwrap_or_default()
}

fn read_from(file: &Path) -> Recent {
    std::fs::read_to_string(file).map(|t| Recent::from_text(&t)).unwrap_or_default()
}

/// `Recent::put` in the file, which another window may have changed meanwhile.
pub fn save(what: What, text: &str, keep: bool) {
    let _one = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(f) = file() else { return };
    let mut r = read_from(&f);
    r.put(what, text, keep);
    if let Err(e) = crate::history::rewrite(&f, &r.text()) {
        log::warn!("the recent addresses and searches can't be written: {e}");
    }
}

pub fn clear() {
    let _one = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_one_is_first_and_there_once() {
        let mut r = Recent::default();
        for i in 0..60 {
            r.put(What::Place, &format!("/srv/{i}"), true);
        }
        r.put(What::Place, "/srv/20/", true);
        r.put(What::Search, " Invoice ", true);
        r.put(What::Search, "invoice", true);
        r.put(What::Search, "  ", true);
        assert_eq!((r.places.len(), r.places[0].as_str(), r.places[1].as_str()), (MOST, "/srv/20/", "/srv/59"));
        assert_eq!(r.searches, ["invoice"]);
        r.put(What::Place, "/srv/59", false);
        assert_eq!((r.places.len(), r.places[1].as_str()), (MOST - 1, "/srv/58"));
    }

    #[test]
    fn the_file_is_read_back_and_what_it_doesnt_know_is_harmless() {
        let d = std::env::temp_dir().join(format!("daleris-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let r = Recent { places: vec!["/a\tb/\u{fc} %7C".into(), r"C:\x".into()], searches: vec!["\"a | b\" ext:pdf".into()] };
        let f = d.join("recent.txt");
        crate::history::rewrite(&f, &format!("command\tls\nrubbish\n{}", r.text())).unwrap();
        assert_eq!(read_from(&f), r);
        assert_eq!(read_from(&d.join("none.txt")), Recent::default());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_password_is_never_remembered() {
        let is = |a: &str, b: &str| assert_eq!(without_password(a).as_deref(), Some(b), "{a}");
        is("sftp://me:secret@host/srv", "sftp://me@host/srv");
        is("sftp://me:se@cret:x@host:22/srv", "sftp://me@host:22/srv");
        is("sftp://:secret@host", "sftp://host");
        is("smb://host/a@b", "smb://host/a@b");
        is(r"C:\a@b:c", r"C:\a@b:c");
        assert_eq!(without_password("sftp://me:se/cret@host/srv"), None);
        let mut r = Recent::default();
        r.put(What::Place, "sftp://me:se/cret@host/srv", true);
        r.put(What::Place, "ftp://me:secret@host", true);
        assert_eq!(r.places, ["ftp://me@host"]);
    }

    #[test]
    fn a_server_is_remembered_as_it_can_be_typed() {
        let p = crate::remote::find("sftp://me:secret@Recent.example:2222/a b/50%").unwrap();
        let mut r = Recent::default();
        r.put(What::Place, &crate::remote::shown(&p), true);
        r.put(What::Place, &crate::remote::shown(&p.join("")), true);
        assert_eq!(r.places, ["sftp://me@recent.example:2222/a b/50%"], "once, and without the password");
        assert_eq!(crate::remote::find(&r.places[0]), Some(p));
        // upper and lower case are two places there
        r.put(What::Place, "sftp://me@recent.example:2222/A b/50%", true);
        assert_eq!(r.places.len(), 2);
        for windows in [false, true] {
            assert_eq!(completes(&r.places[0], windows), None, "no server is asked by itself");
        }
    }

    #[test]
    fn only_whole_paths_are_completed_and_no_server_is_asked_for_its_shares() {
        let is = |typed: &str, windows, dir: &str, name: &str| assert_eq!(completes(typed, windows), Some((dir.into(), name.into())), "{typed}");
        is(r"C:\Us", true, r"C:\", "Us");
        is("c:/Users/me/", true, r"c:\Users\me\", "");
        is(r"\\server\share\a", true, r"\\server\share\", "a");
        is("/home/m", false, "/home/", "m");
        for no in ["C:", "Us", r"\\server\sh", r"\\server\", r"\\?\C:\", r"\\.\pipe\x\", r"\\\x\y", "sftp://host/a", r"a\b"] {
            assert_eq!(completes(no, true), None, "{no}");
        }
        assert_eq!(completes("home/m", false), None);
    }
}
