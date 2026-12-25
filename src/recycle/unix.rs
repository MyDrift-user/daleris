//! The Trash on Linux, as freedesktop.org describes it, and on macOS.

use std::ffi::OsStr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::Sent;
use crate::fsx;

pub fn send(paths: &[PathBuf], out: &mut Sent) {
    for p in paths {
        let Some((dir, drive)) = p.parent().and_then(|d| Some((d, std::fs::metadata(d).ok()?.dev()))) else {
            out.rest.push(p.clone());
            continue;
        };
        let network = fsx::is_network_path(p);
        let done = match trash_for(dir, drive, network) {
            Some(t) => t.take(p),
            // never a folder that would have to be made on a share, where others would find it
            None if network || cfg!(target_os = "macos") => {
                out.no_bin.push(p.clone());
                continue;
            }
            None => false,
        };
        if done { out.gone.push(p.clone()) } else { out.rest.push(p.clone()) }
    }
}

/// The top of the share something is on: where it's mounted.
pub fn share_top(p: &Path) -> Option<PathBuf> {
    if !fsx::is_network_path(p) {
        return None;
    }
    let dir = p.parent()?;
    Some(top_of(dir, std::fs::metadata(dir).ok()?.dev()))
}

/// The topmost folder above `dir` that's still on the same drive.
fn top_of(dir: &Path, drive: u64) -> PathBuf {
    dir.ancestors().take_while(|a| std::fs::metadata(a).is_ok_and(|m| m.dev() == drive)).last().unwrap_or(dir).to_path_buf()
}

struct Trash {
    dir: PathBuf,
    /// the top of its drive, which its notes count from; none for the one in the home folder
    top: Option<PathBuf>,
}

fn make_private(dir: &Path) -> bool {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).is_ok()
}

/// A folder that's really one, and no link to somewhere else.
fn real_dir(p: &Path) -> Option<std::fs::Metadata> {
    std::fs::symlink_metadata(p).ok().filter(|m| m.is_dir())
}

fn trash_for(dir: &Path, drive: u64, network: bool) -> Option<Trash> {
    let me = unsafe { libc::getuid() };
    let on_drive = |p: &Path| p.ancestors().find_map(|a| std::fs::metadata(a).ok()).is_some_and(|m| m.dev() == drive);
    let home = home_trash();
    if on_drive(&home) {
        return make_private(&home).then_some(Trash { dir: home, top: None });
    }
    let top = top_of(dir, drive);
    if cfg!(target_os = "macos") {
        // the system makes `.Trashes`; without it the drive has no Trash
        let all = top.join(".Trashes");
        let mine = all.join(me.to_string());
        return (!network && real_dir(&all).is_some() && make_private(&mine) && real_dir(&mine).is_some_and(|m| m.uid() == me)).then_some(Trash { dir: mine, top: Some(top) });
    }
    // One an administrator made for everybody, if it's safe: sticky, so nobody can take away what's another's.
    let all = top.join(".Trash");
    if real_dir(&all).is_some_and(|m| m.permissions().mode() & 0o1000 != 0) {
        let mine = all.join(me.to_string());
        if make_private(&mine) && real_dir(&mine).is_some_and(|m| m.uid() == me) {
            return Some(Trash { dir: mine, top: Some(top) });
        }
    }
    let mine = top.join(format!(".Trash-{me}"));
    if (!network || mine.is_dir()) && make_private(&mine) && real_dir(&mine).is_some_and(|m| m.uid() == me || network) {
        return Some(Trash { dir: mine, top: Some(top) });
    }
    None
}

fn home_trash() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        return home.join(".Trash");
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home.join(".local/share")).join("Trash") // i18n-ignore: a folder's name
}

impl Trash {
    fn take(&self, p: &Path) -> bool {
        // what's in the Trash already, or what the Trash is in, isn't thrown away
        let Some(name) = p.file_name().filter(|_| !fsx::is_under(p, &self.dir) && !fsx::is_under(&self.dir, p)) else { return false };
        if cfg!(target_os = "macos") {
            return numbered(name).take(10_000).any(|n| crate::fileops::rename_no_replace(p, &self.dir.join(n)).is_ok());
        }
        let (files, info) = (self.dir.join("files"), self.dir.join("info"));
        if !make_private(&files) || !make_private(&info) {
            return false;
        }
        let from = match &self.top {
            Some(top) => p.strip_prefix(top).unwrap_or(p),
            None => p,
        };
        let note = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", crate::shell::trash_path(from), now()); // i18n-ignore: the trash's file format
        for n in numbered(name).take(10_000) {
            let mut note_name = n.clone();
            note_name.push(".trashinfo");
            let note_file = info.join(note_name);
            // the note first, which also takes the name
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&note_file) {
                Ok(mut f) => {
                    use std::io::Write;
                    if f.write_all(note.as_bytes()).is_ok() && crate::fileops::rename_no_replace(p, &files.join(&n)).is_ok() {
                        return true;
                    }
                    let _ = std::fs::remove_file(&note_file);
                    // a file left there without its note keeps its name
                    if std::fs::symlink_metadata(files.join(&n)).is_err() {
                        return false;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return false,
            }
        }
        false
    }
}

/// "a.txt", "a.2.txt", "a.3.txt", ...
fn numbered(name: &OsStr) -> impl Iterator<Item = std::ffi::OsString> + '_ {
    let p = Path::new(name);
    std::iter::once(name.to_os_string()).chain((2..).map(move |k: u32| {
        let mut n = p.file_stem().unwrap_or(name).to_os_string();
        n.push(format!(".{k}"));
        if let Some(e) = p.extension() {
            n.push(".");
            n.push(e);
        }
        n
    }))
}

/// "2026-12-24T17:30:05", in local time.
fn now() -> String {
    let ft = crate::util::now_filetime();
    let t = crate::util::filetime_local(ft);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, ft / 10_000_000 % 60)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn goes_to_the_trash_with_a_note_and_comes_back() {
        let d = std::env::temp_dir().join(format!("daleris-totrash-{}", std::process::id()));
        std::fs::create_dir_all(d.join("1 2/deep")).unwrap();
        std::fs::write(d.join("1 2/deep/x"), "1").unwrap();
        std::fs::write(d.join("100% ü.txt"), "2").unwrap();
        let t = Trash { dir: d.join(format!(".Trash-{}", unsafe { libc::getuid() })), top: Some(d.clone()) };
        assert!(make_private(&t.dir));
        let (folder, file) = (d.join("1 2"), d.join("100% ü.txt"));
        assert!(t.take(&folder) && t.take(&file) && !folder.exists() && !file.exists());
        let note = std::fs::read_to_string(t.dir.join("info/1 2.trashinfo")).unwrap();
        assert!(note.starts_with("[Trash Info]\nPath=1%202\nDeletionDate=20"), "{note}");
        // a second one of the same name doesn't replace the first, and is the one that comes back
        std::fs::write(&file, "3").unwrap();
        assert!(t.take(&file) && t.dir.join("files/100% ü.2.txt").exists());
        std::fs::write(t.dir.join("info/100% ü.trashinfo"), "[Trash Info]\nPath=100%25%20%C3%BC.txt\nDeletionDate=2001-01-01T00:00:00\n").unwrap(); // i18n-ignore: the trash's file format
        crate::recycled::restore(&[folder.clone(), file.clone()]).unwrap();
        assert_eq!((std::fs::read_to_string(folder.join("deep/x")).unwrap().as_str(), std::fs::read_to_string(&file).unwrap().as_str()), ("1", "3"));
        assert!(!t.take(&t.dir) && !t.take(&d), "nor the Trash itself or what it's in");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_shared_trash_is_only_used_when_its_sticky() {
        let d = std::env::temp_dir().join(format!("daleris-sticky-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".Trash")).unwrap();
        let top_only = |mode: u32| {
            std::fs::set_permissions(d.join(".Trash"), std::fs::Permissions::from_mode(mode)).unwrap();
            real_dir(&d.join(".Trash")).is_some_and(|m| m.permissions().mode() & 0o1000 != 0)
        };
        assert!(!top_only(0o777) && top_only(0o1777));
        std::os::unix::fs::symlink(d.join(".Trash"), d.join("link")).unwrap();
        assert!(real_dir(&d.join("link")).is_none(), "a link isn't one");
        let _ = std::fs::remove_dir_all(d);
    }
}
