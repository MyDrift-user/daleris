//! To the Recycle Bin or the Trash in one step for each item, however much is in it: the bin is a folder on the same drive,
//! so an item goes there by getting another name. Each drive has its own, if it has one:
//!
//! - Windows gives one to the PC's drives and to USB disks, to sticks only where a policy says so, and to a network folder
//!   only when it's one of the person's own, moved there (see `windows.rs`).
//! - Linux has the Trash in the home folder and one at the top of each other drive, macOS likewise (see `unix.rs`).
//! - A file server may keep what's deleted on it by itself: Samba, and with it most NAS boxes, moves it to a folder at
//!   the top of the share. Nothing has to be done for that but deleting; `Server` finds it, to say so and for Ctrl+Z.

use std::path::{Path, PathBuf};

use crate::fileops::{Back, rename_no_replace, why_not_back};

#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(not(windows))]
#[path = "unix.rs"]
mod system;

#[cfg(windows)]
pub use system::bin_changed;

/// What became of the items.
#[derive(Default)]
pub struct Sent {
    /// in the bin
    pub gone: Vec<PathBuf>,
    /// The drive has no bin, it's switched off, or the item is larger than it: these can only be deleted for good.
    pub no_bin: Vec<PathBuf>,
    /// left to the system: something about its bin that it had better see to itself
    pub rest: Vec<PathBuf>,
}

/// Sends what it can. Reads the drives and what's in the folders, so not for the window's thread.
pub fn send(paths: &[PathBuf]) -> Sent {
    let mut out = Sent::default();
    // a server Daleris speaks to itself has no bin it could know of
    let (far, here): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| crate::remote::is_remote(p));
    if !here.is_empty() {
        system::send(&here, &mut out);
    }
    out.no_bin.extend(far);
    out
}

/// The folders servers keep deleted files in, by default: Synology's, QNAP's, and Samba's own, which TrueNAS, Unraid and
/// others use.
const SERVER_BINS: [&str; 3] = ["#recycle", "@Recycle", ".recycle"];

/// Is this folder one that deleted files are kept in, of this PC, another one's or a server's?
pub fn is_bin(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name == "$recycle.bin" || name.starts_with(".trash") || SERVER_BINS.iter().any(|b| b.eq_ignore_ascii_case(&name)) || (name == "trash" && p.join("info").is_dir() && p.join("files").is_dir())
}

/// A share whose server keeps what's deleted.
#[derive(Clone, Debug)]
pub struct Server {
    /// the top of the share, as it's reached from here
    top: PathBuf,
    /// the name of the folder there
    pub bin: String,
}

impl Server {
    /// For something on a share. Asks the server, so not for the window's thread.
    pub fn of(p: &Path) -> Option<Server> {
        if crate::remote::is_remote(p) {
            return None;
        }
        Server::at(&system::share_top(p)?)
    }

    fn at(top: &Path) -> Option<Server> {
        let bin = SERVER_BINS.into_iter().find(|b| top.join(b).is_dir())?;
        Some(Server { top: top.to_path_buf(), bin: bin.into() })
    }

    /// Where `p` can be in there: in the same folders as before, in those in a folder of the person's own, or by its name
    /// alone.
    fn places(&self, p: &Path) -> Vec<PathBuf> {
        let bin = self.top.join(&self.bin);
        let mut out = Vec::new();
        if let Ok(below) = p.strip_prefix(&self.top) {
            out.push(bin.join(below));
            if let Some(user) = std::env::var_os(if cfg!(windows) { "USERNAME" } else { "USER" }) {
                out.push(bin.join(user).join(below));
            }
        }
        out.extend(p.file_name().map(|n| bin.join(n)));
        out
    }

    /// Is there nothing of the same name yet? Otherwise what's in there afterwards is a mix of both, or an older one.
    pub fn is_free(&self, p: &Path) -> bool {
        !self.places(p).iter().any(|b| std::fs::symlink_metadata(b).is_ok())
    }

    /// Puts back what the server kept.
    pub fn restore(&self, paths: &[PathBuf]) -> Back<PathBuf> {
        let mut back = Back::default();
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let Some(kept) = self.places(p).into_iter().find(|b| std::fs::symlink_metadata(b).is_ok()) else {
                back.failed.push(trf!("The server didn't keep {name}", name = name));
                continue;
            };
            if let Err(e) = rename_no_replace(&kept, p) {
                back.failed.push(trf!("Couldn't restore {name}: {error}", name = name, error = why_not_back(&kept, p, &e)));
                back.left.push(p.clone());
                continue;
            }
            back.done.push(p.clone());
        }
        back
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_server_kept_is_found_and_put_back() {
        let top = std::env::temp_dir().join(format!("daleris-share-{}", std::process::id()));
        std::fs::create_dir_all(top.join("work/plans")).unwrap();
        assert!(Server::at(&top).is_none(), "a share without one");
        std::fs::create_dir_all(top.join("#recycle/work")).unwrap();
        let s = Server::at(&top).expect("one with a bin");
        assert_eq!(s.bin, "#recycle");
        let (folder, file) = (top.join("work/plans"), top.join("work/a.txt"));
        std::fs::write(folder.join("x"), "1").unwrap();
        std::fs::write(&file, "2").unwrap();
        assert!(s.is_free(&folder) && s.is_free(&file));
        // as the server does it: the folders as they were, and by the name alone
        std::fs::rename(&folder, top.join("#recycle/work/plans")).unwrap();
        std::fs::rename(&file, top.join("#recycle/a.txt")).unwrap();
        assert!(!s.is_free(&folder) && !s.is_free(&file));
        // the folder's name is in use again, which doesn't keep the file from coming back
        std::fs::create_dir(&folder).unwrap();
        let back = s.restore(&[folder.clone(), file.clone()]);
        assert_eq!((&back.done, &back.left, back.failed.len()), (&vec![file.clone()], &vec![folder.clone()], 1));
        std::fs::remove_dir(&folder).unwrap();
        s.restore(&back.left).result().unwrap();
        assert_eq!((std::fs::read_to_string(folder.join("x")).unwrap().as_str(), std::fs::read_to_string(&file).unwrap().as_str()), ("1", "2"));
        let back = s.restore(&[file]);
        assert!(back.result().is_err() && back.left.is_empty(), "not kept a second time");
        let _ = std::fs::remove_dir_all(top);
    }
}
