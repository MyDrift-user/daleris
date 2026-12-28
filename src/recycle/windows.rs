//! The Recycle Bin as Windows keeps it. An item in it is the item itself, renamed to `$R` and six characters, beside a small
//! `$I` note that says where it came from. Windows's own engine goes through every file of a folder first, which takes
//! seconds.
//!
//! Where it is, seen on Windows 11:
//! - NTFS and ReFS: `X:\$Recycle.Bin\<the person's SID>`. FAT and exFAT, which know no owners: `X:\$Recycle.Bin` itself.
//! - A stick or card has none, unless the policy `RecycleBinDrives` gives it one. Then it's like a disk's.
//! - A network folder has one only when it's one of the person's own folders, moved there: in that folder. Windows does
//!   those itself.
//!
//! Windows makes a drive's bin when it's first used, with its settings, so that first time is left to it.

use std::path::{Path, PathBuf};

use windows::core::{s, w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, MoveFileExW, MOVE_FILE_FLAGS};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;

use crate::fsx;
use crate::util::{from_wide, wide};

use super::Sent;

pub fn send(paths: &[PathBuf], out: &mut Sent) {
    let before = out.gone.len();
    let mut left: Vec<&PathBuf> = paths.iter().collect();
    while let Some(first) = left.first() {
        let on = letter(first);
        let (here, others): (Vec<_>, Vec<_>) = left.into_iter().partition(|p| letter(p) == on);
        left = others;
        match on.map_or(Found::Network, Bin::of) {
            Found::Bin(bin) => bin.take(&here, out),
            Found::Unsure => out.rest.extend(here.into_iter().cloned()),
            Found::None => out.no_bin.extend(here.into_iter().cloned()),
            Found::Network => {
                let own = moved_folders();
                for p in here {
                    if own.iter().any(|f| fsx::is_under(p, f) && !fsx::same_path(p, f)) { out.rest.push(p.clone()) } else { out.no_bin.push(p.clone()) }
                }
            }
        }
    }
    if out.gone.len() > before {
        tell(&out.gone[before..]);
    }
}

/// The person's own folders that have a bin where they are, such as Documents kept on a server.
fn moved_folders() -> Vec<PathBuf> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\KnownFolder";
    let mut out = Vec::new();
    let mut key = HKEY::default();
    let path = wide(KEY);
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            let id = from_wide(&name);
            let Ok(guid) = windows::Win32::System::Com::CLSIDFromString(PCWSTR(name.as_ptr())) else { continue };
            if number(HKEY_CURRENT_USER, &format!(r"{KEY}\{id}"), "NukeOnDelete") == Some(1) {
                continue;
            }
            if let Ok(p) = SHGetKnownFolderPath(&guid, KF_FLAG_DONT_VERIFY, None) {
                out.extend(p.to_string().ok().map(PathBuf::from));
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// The top of the share something is on.
pub fn share_top(p: &Path) -> Option<PathBuf> {
    let s = p.to_string_lossy();
    if let Some(l) = letter(p) {
        let root = wide(format!(r"{l}:\"));
        const REMOTE: u32 = 4;
        if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != REMOTE {
            return None;
        }
        // a letter can also stand for a folder further down, where there's no bin to be found
        return Some(PathBuf::from(format!(r"{l}:\")));
    }
    let rest = s.strip_prefix(r"\\?\UNC\").or_else(|| s.strip_prefix(r"\\"))?;
    let mut parts = rest.split('\\').filter(|x| !x.is_empty());
    Some(PathBuf::from(format!(r"\\{}\{}\", parts.next()?, parts.next()?)))
}

fn letter(p: &Path) -> Option<char> {
    let s = p.to_string_lossy();
    let mut c = s.strip_prefix(r"\\?\").unwrap_or(&s).chars();
    match (c.next(), c.next(), c.next()) {
        (Some(l), Some(':'), Some('\\' | '/')) if l.is_ascii_alphabetic() => Some(l.to_ascii_uppercase()),
        _ => None,
    }
}

enum Found {
    Bin(Bin),
    /// certainly none
    None,
    Network,
    /// a bin Windows had better see to itself
    Unsure,
}

struct Bin {
    dir: PathBuf,
    root: Vec<u16>,
    /// what it may hold, in bytes
    most: u64,
}

impl Bin {
    fn of(letter: char) -> Found {
        let root = wide(format!(r"{letter}:\"));
        let Some(sid) = fsx::user_sid() else { return Found::Unsure };
        let top = PathBuf::from(format!(r"{letter}:\$Recycle.Bin")); // i18n-ignore: a folder's name
        const REMOVABLE: u32 = 2;
        const FIXED: u32 = 3;
        const REMOTE: u32 = 4;
        const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
        if [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|k| number(k, POLICY, "NoRecycleFiles") == Some(1)) {
            return Found::None;
        }
        // a bit for each letter
        let allowed = || [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().filter_map(|k| number(k, POLICY, "RecycleBinDrives")).any(|m| m >> (letter as u32 - 'A' as u32) & 1 == 1);
        match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
            FIXED => {}
            REMOVABLE if allowed() => {}
            REMOTE => return Found::Network,
            _ => return Found::None,
        }
        let mut name = [0u16; 64];
        if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name) }.is_err() {
            return Found::Unsure;
        }
        let name = from_wide(&name);
        let Some(id) = name.find('{').and_then(|a| name.find('}').map(|b| &name[a..=b])) else { return Found::Unsure };
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}");
        if number(HKEY_CURRENT_USER, &key, "NukeOnDelete") == Some(1) {
            return Found::None;
        }
        // not there until Windows has used it once
        let Some(most) = number(HKEY_CURRENT_USER, &key, "MaxCapacity") else { return Found::Unsure };
        let mut flags = 0;
        if unsafe { GetVolumeInformationW(PCWSTR(root.as_ptr()), None, None, None, Some(&mut flags), None) }.is_err() {
            return Found::Unsure;
        }
        const HAS_OWNERS: u32 = 0x8; // FILE_PERSISTENT_ACLS
        // Anyone may make a folder at the top of a drive. Only one that's this person's or the system's, and no link to
        // somewhere else, gets their files.
        let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && std::os::windows::fs::MetadataExt::file_attributes(&m) & fsx::A_REPARSE == 0);
        const SYSTEM: &str = "S-1-5-18";
        const ADMINISTRATORS: &str = "S-1-5-32-544";
        let (dir, safe) = if flags & HAS_OWNERS == 0 {
            (top.clone(), real(&top))
        } else {
            let dir = top.join(&sid);
            let safe = real(&top) && real(&dir) && owner(&dir).is_some_and(|o| o == sid || o == SYSTEM || o == ADMINISTRATORS);
            (dir, safe)
        };
        if safe { Found::Bin(Bin { dir, root, most: most as u64 * 1024 * 1024 }) } else { Found::Unsure }
    }

    fn take(&self, paths: &[&PathBuf], out: &mut Sent) {
        let places = fsx::known_folders();
        let mut held = self.holds();
        let now = crate::util::now_filetime();
        // Desktop, Documents and the like are more than folders to Windows, and what's in the bin stays there
        let special = |p: &Path| p.file_name().is_none() || fsx::is_under(p, &self.dir) || fsx::is_under(&self.dir, p) || places.iter().any(|k| fsx::is_under(&k.path, p));
        let (left, paths): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(|p| special(p));
        out.rest.extend(left.into_iter().cloned());
        for (p, size) in paths.iter().zip(sizes(&paths)) {
            match size {
                Some(s) if s > self.most => out.no_bin.push(p.to_path_buf()),
                // Windows makes room by throwing out what's been there longest
                Some(s) if held.is_some_and(|h| h + s <= self.most) && self.take_one(p, s, now) => {
                    held = held.map(|h| h + s);
                    out.gone.push(p.to_path_buf());
                }
                _ => out.rest.push(p.to_path_buf()),
            }
        }
    }

    fn holds(&self) -> Option<u64> {
        let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        unsafe { SHQueryRecycleBinW(PCWSTR(self.root.as_ptr()), &mut q) }.ok()?;
        u64::try_from(q.i64Size).ok()
    }

    /// The note first, so there's never something in the bin nobody knows the origin of.
    fn take_one(&self, p: &Path, size: u64, when: u64) -> bool {
        use std::io::Write;
        let ending = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        for _ in 0..16 {
            let six = six();
            let (item, note) = (self.dir.join(format!("$R{six}{ending}")), self.dir.join(format!("$I{six}{ending}")));
            let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(&note) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return false,
            };
            let written = f.write_all(&crate::recycled::write_note(p, size, when)).is_ok();
            drop(f);
            let (from, to) = (fsx::long_path(p), fsx::long_path(&item));
            // no flags: only within the drive, and never over something
            let done = written && unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.is_ok();
            if !done {
                let _ = std::fs::remove_file(&note);
            }
            return done;
        }
        false
    }
}

/// Six characters as Windows uses them. `create_new` sees to it that they're free.
fn six() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut n = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let mut next = || {
        let c = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[(n % 36) as usize] as char;
        n /= 36;
        c
    };
    (0..6).map(|_| next()).collect()
}

/// The bytes in each file or folder, counted by as many threads as there's work and room for. None when some of one is
/// only in the cloud: moved out of there, it would be downloaded first, which Windows knows to avoid. Or when a folder
/// in it can't be read.
fn sizes(paths: &[&PathBuf]) -> Vec<Option<u64>> {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    const CLOUD: u32 = fsx::A_OFFLINE | fsx::A_RECALL_ON_OPEN | fsx::A_RECALL_ON_DATA;
    let found: Vec<(AtomicU64, AtomicBool)> = paths.iter().map(|_| Default::default()).collect();
    let mut dirs: Vec<(usize, PathBuf)> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        match std::fs::symlink_metadata(p).map(|md| (std::os::windows::fs::MetadataExt::file_attributes(&md), md.len())) {
            Ok((a, _)) if a & CLOUD == 0 && a & fsx::A_DIR != 0 && a & fsx::A_REPARSE == 0 => dirs.push((i, p.to_path_buf())),
            Ok((a, len)) if a & CLOUD == 0 => found[i].0.store(len, Ordering::Relaxed),
            _ => found[i].1.store(true, Ordering::Relaxed),
        }
    }
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    // folders not looked through yet, those someone is at included
    let open = AtomicUsize::new(dirs.len());
    let dirs = std::sync::Mutex::new(dirs);
    let next = || dirs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop();
    let work = || {
        while open.load(Ordering::Acquire) > 0 {
            let Some((i, d)) = next() else {
                std::thread::yield_now();
                continue;
            };
            let (total, stop) = &found[i];
            let mut below = Vec::new();
            if !stop.load(Ordering::Relaxed) {
                let mut sum = 0;
                let read = fsx::for_each_raw(&d, |e| {
                    if e.attrs & CLOUD != 0 {
                        stop.store(true, Ordering::Relaxed);
                    }
                    sum += e.size;
                    if e.attrs & fsx::A_DIR != 0 && e.attrs & fsx::A_REPARSE == 0 {
                        below.push((i, match &e.raw {
                            Some(raw) => d.join(&**raw),
                            None => d.join(&*e.name),
                        }));
                    }
                });
                if !read {
                    stop.store(true, Ordering::Relaxed);
                }
                total.fetch_add(sum, Ordering::Relaxed);
            }
            open.fetch_add(below.len(), Ordering::AcqRel);
            dirs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).append(&mut below);
            open.fetch_sub(1, Ordering::AcqRel);
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads.min(open.load(Ordering::Relaxed).max(1) * 4) {
            s.spawn(work);
        }
        work();
    });
    found.into_iter().map(|(total, stop)| (!stop.into_inner()).then(|| total.into_inner())).collect()
}

fn owner(p: &Path) -> Option<String> {
    let path = wide(p.as_os_str());
    let (mut sid, mut all) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    unsafe {
        if GetNamedSecurityInfoW(PCWSTR(path.as_ptr()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut sid), None, None, None, &mut all) != ERROR_SUCCESS {
            return None;
        }
        let mut text = PWSTR::null();
        let said = ConvertSidToStringSidW(sid, &mut text).ok().and_then(|_| text.to_string().ok());
        let _ = LocalFree(Some(HLOCAL(text.0 as _)));
        let _ = LocalFree(Some(HLOCAL(all.0)));
        said
    }
}

fn number(hive: HKEY, key: &str, value: &str) -> Option<u32> {
    let (key, value) = (wide(key), wide(value));
    let (mut n, mut len) = (0u32, 4u32);
    let rc = unsafe { RegGetValueW(hive, PCWSTR(key.as_ptr()), PCWSTR(value.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut n as *mut _ as *mut _), Some(&mut len)) };
    (rc == ERROR_SUCCESS).then_some(n)
}

/// Lets other windows, the desktop and the bin's icon know.
fn tell(gone: &[PathBuf]) {
    // with very many, one look at the folder is less work for everyone
    let folders: Vec<&Path> = gone.iter().filter_map(|p| p.parent()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    for p in folders {
        let w = wide(p.as_os_str());
        unsafe { SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(w.as_ptr() as *const _), None) };
    }
    bin_changed();
}

/// The bin has more or less in it than before: its icon shows whether it's empty.
pub fn bin_changed() {
    unsafe {
        // exported by name, and known to every Windows since Vista, but in no header
        if let Some(update) = LoadLibraryW(w!("shell32.dll")).ok().and_then(|m| GetProcAddress(m, s!("SHUpdateRecycleBinIcon"))) { // i18n-ignore: Windows's names
            let update: unsafe extern "system" fn() = std::mem::transmute(update);
            update();
        }
        if let Ok(bin) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None) {
            SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_IDLIST, Some(bin as *const _), None);
            windows::Win32::System::Com::CoTaskMemFree(Some(bin as *const _));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_names() {
        assert_eq!((letter(Path::new(r"c:\a")), letter(Path::new(r"\\?\D:\a")), letter(Path::new(r"\\server\share\a"))), (Some('C'), Some('D'), None));
        let s = six();
        assert!(s.len() == 6 && s != six() && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()), "{s}");
    }

    /// Goes through the real bin, and takes everything back out.
    #[test]
    fn a_folder_goes_to_the_bin_and_comes_back() {
        crate::shell::init_com();
        let d = std::env::temp_dir().join(format!("daleris-bin-{}", std::process::id()));
        let (folder, file) = (d.join("a folder.d"), d.join("Bücher.txt"));
        std::fs::create_dir_all(folder.join("deep")).unwrap();
        std::fs::write(folder.join("deep/x"), "12345").unwrap();
        std::fs::write(&file, "one").unwrap();
        assert_eq!(sizes(&[&folder, &folder.join("missing")]), [Some(5), None]);
        let sent = super::super::send(&[folder.clone(), file.clone()]);
        if sent.gone.len() == 2 {
            assert!(!folder.exists() && !file.exists());
            crate::recycled::restore(&[folder.clone(), file.clone()]).result().unwrap();
            assert_eq!(std::fs::read_to_string(folder.join("deep/x")).unwrap(), "12345");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
        } else {
            // a bin Windows hasn't made yet, as on a new PC: nothing was touched
            eprintln!("skipped: this PC's bin isn't one to use directly");
            assert!(folder.exists() && file.exists());
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_top_of_a_share() {
        for (p, top) in [(r"\\nas\data\a\b.txt", r"\\nas\data\"), (r"\\?\UNC\nas\data\a", r"\\nas\data\")] {
            assert_eq!(share_top(Path::new(p)), Some(PathBuf::from(top)));
        }
        assert_eq!((share_top(Path::new(r"C:\Windows")), share_top(Path::new(r"\\nas"))), (None, None));
        assert!(Path::new(r"\\nas\data\a\b.txt").strip_prefix(r"\\nas\data\").is_ok());
    }

    #[test]
    fn a_folder_windows_needs_is_left_to_it() {
        let docs = fsx::known_folders().into_iter().find(|p| p.name == "Home").map(|p| p.path).expect("a home folder"); // i18n-ignore: a place name the code compares
        if let Found::Bin(bin) = Bin::of(letter(&docs).unwrap()) {
            let mut out = Sent::default();
            bin.take(&[&docs, &bin.dir], &mut out);
            assert_eq!((out.gone.len(), out.rest.len()), (0, 2));
        }
    }
}
