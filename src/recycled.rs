//! Taking things back out of the Recycle Bin or the Trash, for Ctrl+Z.

use std::path::{Path, PathBuf};

use crate::fileops::{Back, rename_no_replace, why_not_back};

/// Puts back what was at `paths`: for each, what was thrown away from there last. Never over something that's there now.
pub fn restore(paths: &[PathBuf]) -> Back<PathBuf> {
    let bin = binned(paths);
    let mut back = Back::default();
    for p in paths {
        let Some(b) = bin.iter().filter(|b| crate::fsx::same_path(&b.from, p)).max_by_key(|b| b.when) else {
            back.failed.push(trf!("{name} isn't in the Recycle Bin any more", name = name(p)));
            continue;
        };
        if let Err(e) = rename_no_replace(&b.item, p) {
            back.failed.push(trf!("Couldn't restore {name}: {error}", name = name(p), error = why_not_back(&b.item, p, &e)));
            back.left.push(p.clone());
            continue;
        }
        let _ = std::fs::remove_file(&b.note);
        back.done.push(p.clone());
    }
    #[cfg(windows)]
    crate::recycle::bin_changed();
    back
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Something in the bin: the item, the note that says where it was, and what that says.
struct Binned {
    item: PathBuf,
    note: PathBuf,
    from: PathBuf,
    /// when it was thrown away: as the note says, and for two in the same second what else tells them apart
    when: (u64, u128, usize),
}

/// Windows keeps `$R` and the item beside `$I` and the note, in a folder for each person on each drive.
#[cfg(windows)]
fn binned(paths: &[PathBuf]) -> Vec<Binned> {
    let mut roots: Vec<PathBuf> = paths.iter().filter_map(|p| p.ancestors().last().map(|r| r.join("$Recycle.Bin"))).collect(); // i18n-ignore: a folder's name
    // one of the person's folders kept on a server has its own
    roots.extend(paths.iter().filter(|p| crate::fsx::is_network_path(p)).flat_map(|p| p.ancestors().skip(1)).map(|a| a.join("$Recycle.Bin")).filter(|b| b.is_dir())); // i18n-ignore: a folder's name
    roots.sort();
    roots.dedup();
    // right in the bin on a drive that knows no owners. Other people's can't be read, which leaves only one's own.
    let folders: Vec<PathBuf> = roots.iter().filter_map(|r| std::fs::read_dir(r).ok()).flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("S-")).map(|e| e.path()).chain(roots.iter().cloned()).collect();
    let mut out = Vec::new();
    for dir in folders {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Some(rest) = e.file_name().to_str().and_then(|n| n.strip_prefix("$I").map(str::to_string)) else { continue };
            let Some((from, when)) = std::fs::read(e.path()).ok().as_deref().and_then(note) else { continue };
            out.push(Binned { item: dir.join(format!("$R{rest}")), note: e.path(), from, when: (when, 0, 0) });
        }
    }
    out
}

/// A `$I` note: its version, the size, when it was deleted, and the path, since Windows 10 with its length before it.
#[cfg_attr(not(windows), allow(dead_code))]
fn note(b: &[u8]) -> Option<(PathBuf, u64)> {
    let long = |at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
    let text = match long(0)? {
        1 => b.get(24..)?,
        2 => b.get(28..)?,
        _ => return None,
    };
    let wide: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    #[cfg(windows)]
    let path = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&wide);
    #[cfg(not(windows))]
    let path = std::ffi::OsString::from(String::from_utf16_lossy(&wide));
    Some((PathBuf::from(path), long(16)?))
}

/// The note for something thrown away now, as Windows 10 and later write it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn write_note(from: &Path, size: u64, when: u64) -> Vec<u8> {
    #[cfg(windows)]
    let mut path: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(from.as_os_str()).collect();
    #[cfg(not(windows))]
    let mut path: Vec<u16> = from.to_string_lossy().encode_utf16().collect();
    let long: Vec<u16> = r"\\?\".encode_utf16().collect();
    if path.starts_with(&long) {
        path.drain(..long.len());
    }
    path.push(0);
    let mut out = [2u64, size, when].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    out.extend((path.len() as u32).to_le_bytes());
    out.extend(path.iter().flat_map(|c| c.to_le_bytes()));
    out
}

/// The freedesktop.org Trash: the one in the home folder, and the one at the top of the drive the item was on.
#[cfg(all(unix, not(target_os = "macos")))]
fn binned(paths: &[PathBuf]) -> Vec<Binned> {
    use std::os::unix::ffi::OsStringExt;
    let me = unsafe { libc::getuid() };
    let home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    let mut trashes = vec![(home.join("Trash"), PathBuf::from("/"))]; // i18n-ignore: a folder's name
    for top in paths.iter().flat_map(|p| p.ancestors().skip(1)) {
        for t in [top.join(format!(".Trash-{me}")), top.join(format!(".Trash/{me}"))] {
            if !trashes.iter().any(|k| k.0 == t) && t.is_dir() {
                trashes.push((t, top.to_path_buf()));
            }
        }
    }
    let mut out = Vec::new();
    for (trash, top) in trashes {
        for e in std::fs::read_dir(trash.join("info")).into_iter().flatten().flatten() {
            let (Some(stem), Ok(text)) = (e.path().file_stem().map(|s| s.to_os_string()), std::fs::read_to_string(e.path())) else { continue };
            let line = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
            let Some(path) = line("Path=") else { continue }; // i18n-ignore: the trash's file format
            // "2026-12-24T17:30:05", so its digits are in order
            let when = line("DeletionDate=").map(|d| d.chars().filter(char::is_ascii_digit).collect::<String>()).and_then(|d| d.parse().ok()).unwrap_or(0);
            let from = top.join(PathBuf::from(std::ffi::OsString::from_vec(unescape(path))));
            // it says whole seconds only. The note was written then, and a later one of the same name has a number added.
            let written = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            out.push(Binned { item: trash.join("files").join(&stem), note: e.path(), from, when: (when, written, stem.len()) });
        }
    }
    out
}

/// `%20` and the like, as in a URL.
#[cfg(all(unix, not(target_os = "macos")))]
fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).filter(|_| b[i] == b'%') {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

/// macOS keeps to itself where things in the Trash came from.
#[cfg(target_os = "macos")]
fn binned(_paths: &[PathBuf]) -> Vec<Binned> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_where_something_in_the_bin_came_from() {
        let path: Vec<u8> = "C:\\Bücher\\a.txt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let head = |v: u64| [v.to_le_bytes(), 5u64.to_le_bytes(), 99u64.to_le_bytes()].concat();
        let new = [head(2), 16u32.to_le_bytes().to_vec(), path.clone()].concat();
        let old = [head(1), path].concat();
        assert_eq!(note(&new), Some((PathBuf::from("C:\\Bücher\\a.txt"), 99)));
        assert_eq!(note(&old), Some((PathBuf::from("C:\\Bücher\\a.txt"), 99)));
        assert_eq!(note(&new[..20]), None);
        assert_eq!(write_note(Path::new("C:\\Bücher\\a.txt"), 5, 99), new, "written as Windows does");
        assert_eq!(write_note(Path::new(r"\\?\C:\Bücher\a.txt"), 5, 99), new);
        assert_eq!(note(&head(7)), None, "a version nobody knows yet is left alone");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn puts_back_what_was_thrown_away_last_and_never_over_another() {
        let d = std::env::temp_dir().join(format!("daleris-trash-{}", std::process::id()));
        let trash = d.join(format!(".Trash-{}", unsafe { libc::getuid() }));
        std::fs::create_dir_all(trash.join("info")).unwrap();
        std::fs::create_dir_all(trash.join("files")).unwrap();
        for (n, day) in [("a b.txt", "24"), ("a b.2.txt", "25")] {
            std::fs::write(trash.join("files").join(n), day).unwrap();
            std::fs::write(trash.join("info").join(format!("{n}.trashinfo")), format!("[Trash Info]\nPath=a%20b.txt\nDeletionDate=2026-12-{day}T10:00:00\n")).unwrap();
        }
        let p = d.join("a b.txt");
        restore(std::slice::from_ref(&p)).result().unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "25");
        assert!(restore(std::slice::from_ref(&p)).result().is_err(), "it's there again");
        assert_eq!((std::fs::read_to_string(&p).unwrap().as_str(), trash.join("files/a b.txt").exists()), ("25", true));
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn one_that_cannot_go_back_does_not_hold_up_the_rest() {
        let d = std::env::temp_dir().join(format!("daleris-trash-rest-{}", std::process::id()));
        let trash = d.join(format!(".Trash-{}", unsafe { libc::getuid() }));
        std::fs::create_dir_all(trash.join("info")).unwrap();
        std::fs::create_dir_all(trash.join("files")).unwrap();
        for n in ["a", "b", "d"] {
            std::fs::write(trash.join("files").join(n), n).unwrap();
            std::fs::write(trash.join("info").join(format!("{n}.trashinfo")), format!("[Trash Info]\nPath={n}\nDeletionDate=2026-12-24T10:00:00\n")).unwrap();
        }
        std::fs::write(d.join("b"), "another").unwrap();
        // "b" is in use again, and "c" was never in there
        let all = ["a", "b", "c", "d"].map(|n| d.join(n));
        let back = restore(&all);
        assert_eq!((&back.done, &back.left), (&vec![d.join("a"), d.join("d")], &vec![d.join("b")]));
        let said = back.result().unwrap_err();
        assert!(said.starts_with("2 items") && said.contains("Couldn't restore b"), "{said}");
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "another");
        // once the name is free, what was left goes back
        std::fs::remove_file(d.join("b")).unwrap();
        restore(&back.left).result().unwrap();
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "b");
        let _ = std::fs::remove_dir_all(d);
    }
}
