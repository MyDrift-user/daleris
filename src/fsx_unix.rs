//! Linux & macOS back-end for file-system access: directory listing, mounts
//! (local disks, removable media, SMB/CIFS, NFS, SSHFS, rclone and other FUSE
//! mounts, GNOME GVFS shares), well-known folders, cloud folders and change watching.

#[allow(unused_imports)] // CStr is used for macOS mount names
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub use crate::fscommon::*;
use crate::i18n::{tr, tx};

#[cfg(target_os = "macos")]
const UF_HIDDEN: u32 = 0x8000;
/// macOS File Provider / iCloud placeholder whose data isn't on this Mac.
#[cfg(target_os = "macos")]
const SF_DATALESS: u32 = 0x4000_0000;

fn sys_ft(t: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    let d = t.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(unix_secs_to_filetime(d.as_secs() as i64, d.subsec_nanos()))
}

/// Map Unix metadata onto the shared attribute bits.
fn attrs_for(parent: &Path, name: &str, md: &std::fs::Metadata, link: bool, is_dir: bool) -> u32 {
    let mut a = 0;
    if is_dir {
        a |= A_DIR;
    }
    if name.starts_with('.') {
        a |= A_HIDDEN;
    }
    if link {
        a |= A_REPARSE;
    }
    if md.permissions().readonly() {
        a |= A_READONLY;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt as Mac;
        let fl = md.st_flags();
        if fl & UF_HIDDEN != 0 {
            a |= A_HIDDEN;
        }
        if fl & SF_DATALESS != 0 {
            a |= A_RECALL_ON_DATA;
        }
    }
    // never wander into kernel/virtual trees when crawling the whole disk
    if is_dir && is_virtual_tree(parent, name) {
        a |= A_REPARSE | A_SYSTEM;
    }
    a
}

fn is_virtual_tree(parent: &Path, name: &str) -> bool {
    let p = parent.as_os_str().as_bytes();
    (p == b"/" && matches!(name, "proc" | "sys" | "dev" | "run" | "snap" | "lost+found" | "System" | "private" | "cores" | "Volumes")) // i18n-ignore: folder names on disk
        || (p == b"/System" && name == "Volumes") // i18n-ignore: a folder name on disk
}

fn entry_of(parent: &Path, os: &std::ffi::OsStr, lmd: std::fs::Metadata) -> Entry {
    let name: Arc<str> = os.to_string_lossy().into();
    // a name that isn't valid UTF-8 is shown with stand-ins, and kept as it is to be found again
    let raw = (os.to_str().is_none()).then(|| os.into());
    let link = lmd.file_type().is_symlink();
    let md = if link { std::fs::metadata(parent.join(os)).unwrap_or(lmd) } else { lmd };
    let is_dir = md.is_dir();
    let mtime = unix_secs_to_filetime(md.mtime(), md.mtime_nsec() as u32);
    Entry {
        lower: lower_of(&name),
        attrs: attrs_for(parent, &name, &md, link, is_dir),
        is_dir,
        size: if is_dir { 0 } else { md.len() },
        mtime,
        ctime: sys_ft(md.created()).unwrap_or(mtime),
        atime: unix_secs_to_filetime(md.atime(), md.atime_nsec() as u32),
        name,
        raw,
    }
}

/// Stream a directory's entries in batches so the first rows paint immediately.
/// What a system error means for someone looking at a folder.
fn classify(e: &std::io::Error) -> FolderError {
    use std::io::ErrorKind as K;
    let kind = match e.kind() {
        K::NotFound | K::NotADirectory => FailKind::NotFound,
        K::PermissionDenied => FailKind::AccessDenied,
        K::TimedOut | K::HostUnreachable | K::NetworkUnreachable | K::ConnectionRefused | K::ConnectionReset | K::NotConnected | K::StaleNetworkFileHandle => FailKind::Unreachable,
        _ => FailKind::Other,
    };
    FolderError::new(kind, e.to_string())
}

/// A look at the folder, enough to know whether it's still there.
pub fn check_folder(path: &Path) -> Result<(), FolderError> {
    if is_remote(path) {
        return crate::remote::check_folder(path);
    }
    std::fs::read_dir(path).map(|_| ()).map_err(|e| classify(&e))
}

pub fn list_dir(path: &Path, cancel: &AtomicBool, mut emit: impl FnMut(Vec<Entry>)) -> Result<(), FolderError> {
    if let Some((file, inside)) = crate::archive::of(path) {
        emit(crate::archive::list(&file, &inside)?);
        return Ok(());
    }
    if is_remote(path) {
        emit(crate::remote::entries(path)?);
        return Ok(());
    }
    let rd = std::fs::read_dir(path).map_err(|e| classify(&e))?;
    let mut batch = Vec::with_capacity(256);
    let mut first = true;
    let mut refused = None;
    for de in rd.flatten() {
        let lmd = match de.metadata() {
            Ok(m) => m,
            Err(e) => {
                refused = Some(e).filter(|e| e.kind() == std::io::ErrorKind::PermissionDenied).or(refused);
                continue;
            }
        };
        batch.push(entry_of(path, &de.file_name(), lmd));
        if (first && batch.len() >= 256) || batch.len() >= 4096 {
            emit(std::mem::replace(&mut batch, Vec::with_capacity(4096)));
            first = false;
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
    }
    if !batch.is_empty() {
        emit(batch);
    } else if let Some(e) = refused.filter(|_| first) {
        // a folder can let its names be read and nothing else: that isn't an empty one
        return Err(classify(&e));
    }
    Ok(())
}

/// Fast directory scan for the search crawler and size counter (does not follow links).
pub fn for_each_raw(path: &Path, mut f: impl FnMut(RawEntry)) -> bool {
    if let Some((file, inside)) = crate::archive::of(path) {
        return crate::archive::each(&file, &inside, f);
    }
    if is_remote(path) {
        return crate::remote::each(path, f);
    }
    let Ok(rd) = std::fs::read_dir(path) else { return false };
    let dev = std::fs::metadata(path).map(|m| m.dev()).ok();
    for de in rd.flatten() {
        let Ok(md) = de.metadata() else { continue };
        let os = de.file_name();
        let name = os.to_string_lossy();
        let link = md.file_type().is_symlink();
        let is_dir = md.is_dir();
        let mut attrs = attrs_for(path, &name, &md, link, is_dir);
        // a share mounted inside a local folder is never crawled as part of it, as Windows never follows a folder
        // mounted in another: it would be read at a local disk's pace
        if is_dir && dev.is_some_and(|d| d != md.dev()) && is_network_path(&path.join(&os)) {
            attrs |= A_REPARSE;
        }
        f(RawEntry {
            attrs,
            size: if is_dir { 0 } else { md.len() },
            mtime: unix_secs_to_filetime(md.mtime(), md.mtime_nsec() as u32),
            name: name.to_string().into(),
            raw: os.to_str().is_none().then(|| os.clone()),
        });
    }
    true
}

pub fn stat(path: &Path) -> Option<Entry> {
    if let Some((file, inside)) = crate::archive::of(path).filter(|(_, i)| !i.is_empty()) {
        return crate::archive::stat(&file, &inside);
    }
    if is_remote(path) {
        return crate::remote::entry(path);
    }
    let lmd = std::fs::symlink_metadata(path).ok()?;
    let parent = path.parent().unwrap_or(Path::new("/"));
    let mut e = entry_of(parent, path.file_name().unwrap_or(path.as_os_str()), lmd);
    e.attrs &= !A_SYSTEM;
    Some(e)
}

/// Windows `\\server` listing; on Linux/macOS servers are reached by mounting (smb://…).
pub fn is_server_root(_p: &Path) -> Option<String> {
    None
}

// ---------------------------------------------------------------- drives & mounts

fn stand_in_id(i: usize) -> char {
    char::from_u32(0xE000 + i as u32).unwrap_or('?')
}

fn kind_for(fs: &str, mount: &str, source: &str) -> Option<DriveKind> {
    let f = fs.to_ascii_lowercase();
    const VIRTUAL: &[&str] = &[
        "proc", "sysfs", "devtmpfs", "devpts", "tmpfs", "securityfs", "cgroup", "cgroup2", "pstore", "bpf", "autofs", "mqueue", "hugetlbfs",
        "debugfs", "tracefs", "configfs", "fusectl", "binfmt_misc", "ramfs", "nsfs", "efivarfs", "squashfs", "overlay", "rpc_pipefs",
        "selinuxfs", "fuse.portal", "fuse.gvfsd-fuse", "fuse.snapfuse", "devfs", "nullfs", "fdesc", "lxcfs", "fuse.lxcfs", "fuse.doc",
    ];
    // the root is always the system's drive, even where it's an overlay, as in a container or on a live system
    if VIRTUAL.contains(&f.as_str()) && mount != "/" {
        return None;
    }
    let hidden_prefix = ["/proc", "/sys", "/dev", "/snap", "/boot", "/var/lib/docker", "/var/snap", "/System/Volumes", "/private/var"];
    if mount != "/" && hidden_prefix.iter().any(|p| mount == *p || mount.starts_with(&format!("{p}/"))) {
        return None;
    }
    if mount.starts_with("/run/") && !mount.starts_with("/run/media/") {
        return None;
    }
    let network = matches!(f.as_str(), "cifs" | "smb3" | "smbfs" | "nfs" | "nfs4" | "9p" | "afs" | "afpfs" | "webdav" | "davfs" | "ftp" | "ceph" | "glusterfs")
        || matches!(f.as_str(), "fuse.sshfs" | "fuse.rclone" | "fuse.s3fs" | "fuse.davfs" | "fuse.curlftpfs" | "fuse.gcsfuse" | "fuse.goofys" | "fuse.juicefs")
        || (f.starts_with("fuse") && (source.contains('@') || source.contains(":/") || source.ends_with(':')));
    if network {
        return Some(DriveKind::Network);
    }
    if matches!(f.as_str(), "iso9660" | "udf" | "cd9660") {
        return Some(DriveKind::Optical);
    }
    if mount.starts_with("/media/") || mount.starts_with("/run/media/") || mount.starts_with("/Volumes/") || mount.starts_with("/mnt/") {
        return Some(DriveKind::Removable);
    }
    Some(DriveKind::Fixed)
}

fn mount_label(mount: &str) -> String {
    if mount == "/" {
        // "Macintosh HD" is what Apple calls it in every language
        return if cfg!(target_os = "macos") { "Macintosh HD".into() } else { tr("File System").into() }; // i18n-ignore: Apple's name
    }
    Path::new(mount).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| mount.to_string())
}

/// `\040` style escapes in /proc/self/mountinfo.
#[cfg(target_os = "linux")]
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// GNOME/GVFS network shares (smb://, sftp://, ftp://, dav://) mounted through its FUSE bridge.
#[cfg(target_os = "linux")]
fn gvfs_drives(out: &mut Vec<Drive>) {
    let uid = unsafe { libc::getuid() };
    let dir = PathBuf::from(format!("/run/user/{uid}/gvfs"));
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    for de in rd.flatten() {
        let name = de.file_name().to_string_lossy().to_string();
        let (scheme, rest) = name.split_once(':').unwrap_or((name.as_str(), ""));
        let kv: std::collections::HashMap<&str, &str> = rest.split(',').filter_map(|p| p.split_once('=')).collect();
        let server = kv.get("server").or(kv.get("host")).copied().unwrap_or("");
        let (label, url) = match scheme {
            "smb-share" => {
                let share = kv.get("share").copied().unwrap_or("");
                (trf!("{share} on {server}", share = share, server = server), format!("smb://{server}/{share}"))
            }
            "sftp" => (format!("{server} (SFTP)"), format!("sftp://{server}")),
            "ftp" => (format!("{server} (FTP)"), format!("ftp://{server}")),
            "dav" | "davs" => (format!("{server} (WebDAV)"), format!("{scheme}://{server}")), // i18n-ignore: a protocol's name
            "nfs" => (format!("{server} (NFS)"), format!("nfs://{server}")),
            _ => (name.clone(), name.clone()),
        };
        out.push(Drive {
            letter: stand_in_id(out.len()),
            root: de.path(),
            kind: DriveKind::Network,
            label,
            remote: Some(url),
            fs: "gvfs (FUSE)".into(),
            total: 0,
            free: 0,
            ready: false,
            checked: false,
            disconnected: false,
            locked: false,
            external: false,
        });
    }
}

/// Whether a mount is one a person would call a drive, as GIO and udisks decide what file managers show: the root,
/// /home when it's a drive of its own, what's under /media, /run/media and /mnt, what the person mounted in their
/// home folder, and network shares wherever they are. Everything else (/etc, /var, /opt, a container's or snap's own
/// mounts) is part of the system.
#[cfg(target_os = "linux")]
fn user_visible(mount: &str, kind: DriveKind, home: &str) -> bool {
    let under = |p: &str| mount.starts_with(&format!("{}/", p.trim_end_matches('/')));
    mount == "/"
        || mount == "/home"
        || under("/media")
        || under("/run/media")
        || under("/mnt")
        || (home.len() > 1 && under(home))
        || (kind == DriveKind::Network && !["/etc", "/usr", "/var", "/opt", "/srv"].iter().any(|p| mount == *p))
}

#[cfg(all(test, target_os = "linux"))]
mod visible_tests {
    use super::*;

    #[test]
    fn only_mounts_a_person_would_call_drives_are_shown() {
        let home = "/home/me";
        for m in ["/", "/home", "/media/me/STICK", "/run/media/me/DISK", "/mnt/data", "/home/me/remote"] {
            assert!(user_visible(m, DriveKind::Fixed, home), "{m}");
        }
        // what a container, snap or flatpak setup mounts
        for m in ["/etc/hosts", "/etc/resolv.conf", "/out", "/target", "/opt/app", "/var/lib/x", "/usr/share/fonts", "/srv"] {
            assert!(!user_visible(m, DriveKind::Fixed, home), "{m}");
        }
        assert!(user_visible("/srv/nfs/projects", DriveKind::Network, home), "a share is shown wherever it's mounted");
    }

    #[test]
    fn a_share_is_listed_without_a_look_at_it() {
        // none of these is there. A look at a share whose server is gone would never come back, so nobody may take one
        let line = |name: &str, what: &str| format!("40 1 0:50 / /mnt/daleris-none/{name} rw - {what} rw\n"); // i18n-ignore: as the kernel writes it
        let text = line("nfs", "nfs4 nas:/x") + &line("ssh", "fuse.sshfs me@nas:/") + &line("disk", "ext4 /dev/sda1"); // i18n-ignore: a line of the system
        let roots: Vec<PathBuf> = mounted(&text).into_iter().map(|d| d.root).collect();
        assert_eq!(roots, [Path::new("/mnt/daleris-none/nfs"), Path::new("/mnt/daleris-none/ssh")]);
    }

    #[test]
    fn a_folder_that_shows_only_names_is_not_called_empty() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("daleris-names-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let list = |p: &Path| list_dir(p, &AtomicBool::new(false), |_| {}).map_err(|e| e.kind);
        assert_eq!(list(&d), Ok(()));
        std::fs::write(d.join("a"), "a").unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o444)).unwrap();
        let seen = std::thread::scope(|s| {
            s.spawn(|| {
                // root may look at everything: this thread alone is somebody else
                unsafe { libc::syscall(libc::SYS_setresuid, -1, 65534, -1) };
                list(&d)
            })
            .join()
            .unwrap()
        });
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(seen, Err(FailKind::AccessDenied));
    }
}

/// Changes when something is mounted or unmounted. Cheap enough to ask every second: the list is read without
/// asking any of the drives.
pub fn drive_signature() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for d in drives_quick() {
        d.root.hash(&mut h);
    }
    h.finish()
}

/// Mounted file systems, quickly (no capacity queries, as those can hang on dead network mounts).
#[cfg(target_os = "linux")]
pub fn drives_quick() -> Vec<Drive> {
    let mut out = mounted(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default());
    gvfs_drives(&mut out);
    out
}

/// The drives in the kernel's list of mounts.
#[cfg(target_os = "linux")]
fn mounted(text: &str) -> Vec<Drive> {
    let mut out: Vec<Drive> = Vec::new();
    for line in text.lines() {
        // id parent major:minor root mountpoint options [optional…], then a lone "-" separator field, then fstype source superoptions
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let l: Vec<&str> = left.split(' ').collect();
        let r: Vec<&str> = right.split(' ').collect();
        if l.len() < 5 || r.len() < 2 {
            continue;
        }
        let mount = unescape_mount(l[4]);
        let (fs, source) = (r[0].to_string(), unescape_mount(r[1]));
        let Some(kind) = kind_for(&fs, &mount, &source) else { continue };
        // one that's on a server isn't looked at: that never comes back when the server is gone
        let far = kind == DriveKind::Network || fs.starts_with("fuse");
        if !user_visible(&mount, kind, &home().to_string_lossy()) || (!far && !Path::new(&mount).is_dir()) {
            continue; // a system part, or a file bind-mounted over another, as containers do with /etc/hosts
        }
        if out.iter().any(|d| d.root == Path::new(&mount)) {
            continue; // bind mounts / stacked mounts
        }
        let remote = far.then(|| source.clone());
        out.push(Drive {
            letter: stand_in_id(out.len()),
            root: PathBuf::from(&mount),
            kind,
            label: mount_label(&mount),
            remote,
            fs,
            total: 0,
            free: 0,
            ready: false,
            checked: false,
            disconnected: false,
            locked: false,
            external: false,
        });
    }
    out
}

#[cfg(target_os = "macos")]
pub fn drives_quick() -> Vec<Drive> {
    const MNT_NOWAIT: libc::c_int = 2;
    const MNT_DONTBROWSE: u32 = 0x0010_0000;
    let mut out: Vec<Drive> = Vec::new();
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    let n = unsafe { libc::getmntinfo(&mut buf, MNT_NOWAIT) };
    if n <= 0 || buf.is_null() {
        return out;
    }
    let mounts = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    for m in mounts {
        let cs = |a: &[libc::c_char]| unsafe { CStr::from_ptr(a.as_ptr()) }.to_string_lossy().to_string();
        let (mount, fs, source) = (cs(&m.f_mntonname), cs(&m.f_fstypename), cs(&m.f_mntfromname));
        if mount != "/" && m.f_flags & MNT_DONTBROWSE != 0 {
            continue;
        }
        let Some(kind) = kind_for(&fs, &mount, &source) else { continue };
        let remote = (kind == DriveKind::Network || fs.contains("fuse")).then(|| source.clone());
        let bs = m.f_bsize as u64;
        out.push(Drive {
            letter: stand_in_id(out.len()),
            root: PathBuf::from(&mount),
            kind,
            label: mount_label(&mount),
            remote,
            fs,
            total: m.f_blocks * bs,
            free: m.f_bavail * bs,
            ready: m.f_blocks > 0,
            checked: true,
            disconnected: false,
            locked: false,
            external: false,
        });
    }
    out
}

/// Capacity for one mount. Looked at either way, so one whose size can't be read says so instead of waiting forever.
pub fn drive_details(d: &mut Drive) {
    d.checked = true;
    if let Some((free, total)) = room(&d.root) {
        (d.free, d.total, d.ready) = (free, total, true);
    }
}

/// The bytes free for this person where a folder is, and all there are. None where that isn't said.
pub fn room(folder: &Path) -> Option<(u64, u64)> {
    let c = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let unit = if s.f_frsize > 0 { s.f_frsize as u64 } else { s.f_bsize as u64 };
    (s.f_blocks > 0).then(|| (s.f_bavail as u64 * unit, s.f_blocks as u64 * unit))
}

// ---------------------------------------------------------------- well-known folders

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Folder names from ~/.config/user-dirs.dirs (localised on many Linux desktops).
#[cfg(target_os = "linux")]
fn xdg_user_dir(key: &str, default: &str) -> PathBuf {
    let h = home();
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| h.join(".config"));
    if let Ok(text) = std::fs::read_to_string(cfg.join("user-dirs.dirs")) {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix(&format!("XDG_{key}_DIR=")) {
                let v = v.trim().trim_matches('"').replace("$HOME", &h.to_string_lossy());
                return PathBuf::from(v);
            }
        }
    }
    h.join(default)
}

/// Where downloads go, also before there's such a folder: `known_folders` only has it from then on.
pub fn downloads_folder() -> PathBuf {
    let h = home();
    #[cfg(target_os = "linux")]
    let d = xdg_user_dir("DOWNLOAD", "Downloads"); // i18n-ignore: a folder name on disk
    #[cfg(not(target_os = "linux"))]
    let d = h.join("Downloads"); // i18n-ignore: a folder name on disk
    // the desktop says the home folder once somebody has deleted the real one
    if d == h { h.join("Downloads") } else { d } // i18n-ignore: a folder name on disk
}

pub fn known_folders() -> Vec<Place> {
    let h = home();
    // the names stay English inside the program, which finds places by them; they're translated where drawn. The
    // second name on a line is the folder's name on disk.
    #[cfg(target_os = "linux")]
    let list: Vec<(&str, PathBuf)> = vec![
        (tx("Home"), h.clone()),
        (tx("Desktop"), xdg_user_dir("DESKTOP", "Desktop")), // i18n-ignore: a folder name on disk
        (tx("Downloads"), xdg_user_dir("DOWNLOAD", "Downloads")), // i18n-ignore: a folder name on disk
        (tx("Documents"), xdg_user_dir("DOCUMENTS", "Documents")), // i18n-ignore: a folder name on disk
        (tx("Pictures"), xdg_user_dir("PICTURES", "Pictures")), // i18n-ignore: a folder name on disk
        (tx("Music"), xdg_user_dir("MUSIC", "Music")), // i18n-ignore: a folder name on disk
        (tx("Videos"), xdg_user_dir("VIDEOS", "Videos")), // i18n-ignore: a folder name on disk
    ];
    #[cfg(not(target_os = "linux"))]
    let list: Vec<(&str, PathBuf)> = vec![
        (tx("Home"), h.clone()),
        (tx("Desktop"), h.join("Desktop")), // i18n-ignore: a folder name on disk
        (tx("Downloads"), h.join("Downloads")), // i18n-ignore: a folder name on disk
        (tx("Documents"), h.join("Documents")), // i18n-ignore: a folder name on disk
        (tx("Pictures"), h.join("Pictures")), // i18n-ignore: a folder name on disk
        (tx("Music"), h.join("Music")), // i18n-ignore: a folder name on disk
        (tx("Videos"), h.join("Movies")), // i18n-ignore: a folder name on disk
    ];
    list.into_iter()
        .filter(|(n, p)| p.is_dir() && (*n == "Home" || p != &h)) // i18n-ignore: the place's key
        .map(|(n, p)| Place { name: n.into(), path: p, kf: () })
        .collect()
}

// ---------------------------------------------------------------- cloud folders

/// Cloud folders: macOS File Provider (~/Library/CloudStorage) and iCloud Drive;
/// on Linux the usual sync-client folders.
pub fn cloud_roots() -> Vec<CloudRoot> {
    let h = home();
    let mut out: Vec<CloudRoot> = Vec::new();
    if cfg!(target_os = "macos") {
        if let Ok(rd) = std::fs::read_dir(h.join("Library/CloudStorage")) {
            for de in rd.flatten().filter(|d| d.path().is_dir()) {
                let n = de.file_name().to_string_lossy().to_string();
                let (provider, account) = n.split_once('-').unwrap_or((n.as_str(), ""));
                let name = if account.is_empty() { provider.to_string() } else { format!("{provider} ({account})") };
                out.push(CloudRoot { name, provider: provider.into(), path: de.path() });
            }
        }
        let icloud = h.join("Library/Mobile Documents/com~apple~CloudDocs"); // i18n-ignore: a path
        if icloud.is_dir() {
            out.push(CloudRoot { name: "iCloud Drive".into(), provider: "iCloud".into(), path: icloud }); // i18n-ignore: Apple's product name
        }
    }
    // product names, and the folders their apps make
    for (prov, sub) in [
        ("Dropbox", "Dropbox"), // i18n-ignore: product and folder names
        ("OneDrive", "OneDrive"),
        ("GoogleDrive", "Google Drive"), // i18n-ignore: product and folder names
        ("GoogleDrive", "GoogleDrive"),
        ("Nextcloud", "Nextcloud"), // i18n-ignore: product and folder names
        ("ownCloud", "ownCloud"),
        ("pCloud", "pCloudDrive"),
        ("MEGA", "MEGA"),
        ("Insync", "Insync"), // i18n-ignore: product and folder names
    ] {
        let p = h.join(sub);
        if p.is_dir() && !out.iter().any(|r| same_path(&r.path, &p)) {
            out.push(CloudRoot { name: sub.into(), provider: prov.into(), path: p });
        }
    }
    for r in &mut out {
        r.name = undash_name(&r.name); // account names are shown in brackets: "OneDrive (Personal)"
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// "Always keep on this device" / "Free up space" (macOS iCloud and File Provider clouds).
pub fn set_pin(path: &Path, keep_local: bool) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err(tr("Keeping files offline is managed by your sync app on Linux").into());
    }
    let icloud = path.to_string_lossy().contains("/Library/Mobile Documents/"); // i18n-ignore: a path
    let (tool, verb) = if icloud { ("brctl", if keep_local { "download" } else { "evict" }) } else { ("fileproviderctl", if keep_local { "materialize" } else { "evict" }) };
    let st = std::process::Command::new(tool).arg(verb).arg(path).status().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(trf!("{tool} {verb} failed", tool = tool, verb = verb))
    }
}

/// Read-only via permissions; "hidden" via the macOS hidden flag (Linux hides dot-names).
pub fn set_attrs(path: &Path, readonly: Option<bool>, hidden: Option<bool>) -> Result<(), String> {
    if let Some(r) = readonly {
        let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
        let mut perm = md.permissions();
        use std::os::unix::fs::PermissionsExt;
        let mode = perm.mode();
        perm.set_mode(if r { mode & !0o222 } else { mode | 0o200 });
        std::fs::set_permissions(path, perm).map_err(|e| e.to_string())?;
    }
    if let Some(h) = hidden {
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::MetadataExt as Mac;
            let md = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            let flags = if h { md.st_flags() | UF_HIDDEN } else { md.st_flags() & !UF_HIDDEN };
            let c = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
            if unsafe { libc::chflags(c.as_ptr(), flags as _) } != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let is_dot = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if h != is_dot {
                return Err(tr("On Linux a file is hidden when its name starts with a dot. Rename it to change that").into());
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- change watching

/// Calls `on_change` whenever something in `path` (non-recursive) changes.
#[cfg(target_os = "linux")]
pub fn watch(path: &Path, on_change: impl Fn() + Send + 'static) -> Watcher {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let cpath = CString::new(path.as_os_str().as_bytes()).ok();
    std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || unsafe {
            let Some(cpath) = cpath else { return };
            let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
            if fd < 0 {
                return;
            }
            let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_MODIFY | libc::IN_ATTRIB | libc::IN_CLOSE_WRITE | libc::IN_MOVE_SELF;
            if libc::inotify_add_watch(fd, cpath.as_ptr(), mask) < 0 {
                libc::close(fd);
                return;
            }
            let mut buf = [0u8; 4096];
            while !s2.load(Ordering::Relaxed) {
                let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                if libc::poll(&mut pfd, 1, 250) > 0 {
                    while libc::read(fd, buf.as_mut_ptr() as *mut _, buf.len()) > 0 {}
                    if !s2.load(Ordering::Relaxed) {
                        on_change();
                        // told once for what comes one after the other, as while a file is written
                        std::thread::sleep(WATCH_REST);
                    }
                }
            }
            libc::close(fd);
        })
        .ok();
    Watcher { stop }
}

#[cfg(all(test, target_os = "linux"))]
mod watch_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    #[test]
    fn a_watcher_tells_now_and_then_and_of_the_folder_moving_away() {
        let base = std::env::temp_dir().join(format!("daleris-watch-{}", std::process::id()));
        let (here, there) = (base.join("here"), base.join("there"));
        std::fs::create_dir_all(&here).unwrap();
        let told = Arc::new(AtomicUsize::new(0));
        let n = told.clone();
        let w = watch(&here, move || {
            n.fetch_add(1, Ordering::Relaxed);
        });
        std::thread::sleep(Duration::from_millis(200));
        for i in 0..100 {
            std::fs::write(here.join("busy.log"), vec![b'x'; i]).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(300));
        let busy = told.load(Ordering::Relaxed);
        assert!((2..=30).contains(&busy), "while a file is written: {busy}");
        std::fs::rename(&here, &there).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(told.load(Ordering::Relaxed) > busy, "the folder itself went elsewhere");
        drop(w);
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// macOS: compare the folder's modification time (changes when entries are added, removed or renamed).
#[cfg(not(target_os = "linux"))]
pub fn watch(path: &Path, on_change: impl Fn() + Send + 'static) -> Watcher {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let path = path.to_path_buf();
    std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || {
            let stamp = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.mtime(), m.mtime_nsec(), m.nlink()));
            let mut last = stamp(&path);
            while !s2.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let now = stamp(&path);
                if now != last {
                    last = now;
                    on_change();
                }
            }
        })
        .ok();
    Watcher { stop }
}

/// Only Windows has mapped drives to connect again.
pub fn reconnect_for(_path: &Path, _owner: isize, _ask: bool) -> Result<(), FolderError> {
    Err(FolderError::new(FailKind::Other, tr("This isn't a mapped drive")))
}

/// Whether files can be added to `dir`. Can take as long as a server takes to not answer, so not on the window's thread.
pub fn can_add_to(dir: &Path) -> Result<(), NoWrite> {
    // a server says itself, when something is copied there, whether it takes it
    if is_remote(dir) {
        return Ok(());
    }
    let Ok(c) = CString::new(dir.as_os_str().as_bytes()) else { return Err(NoWrite::Unreachable) };
    if unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } == 0 {
        return Ok(());
    }
    Err(match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::EROFS) => NoWrite::ReadOnly,
        Some(libc::EACCES) | Some(libc::EPERM) => NoWrite::NoAccess,
        _ => NoWrite::Unreachable,
    })
}

/// BitLocker is Windows's: never locked here.
pub fn bitlocker_locked(_root: &Path) -> bool {
    false
}

pub fn unlock_bitlocker(_root: &Path) {}

/// Lowers this thread's priority for the disk, so whatever else reads the disk goes first.
pub fn background_io() {
    // Linux: the idle I/O class for this thread (ioprio_set, IOPRIO_WHO_PROCESS with 0 is the calling thread)
    #[cfg(target_os = "linux")]
    unsafe {
        libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
    }
    // macOS: throttled disk access for this thread
    #[cfg(target_os = "macos")]
    {
        // in libSystem, but not in the libc crate: IOPOL_TYPE_DISK 0, IOPOL_SCOPE_THREAD 1, IOPOL_THROTTLE 3
        unsafe extern "C" {
            fn setiopolicy_np(iotype: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int;
        }
        unsafe {
            setiopolicy_np(0, 1, 3);
        }
    }
}

/// What the kernel says about the disk `p` is on; None for what isn't one disk, such as a share or a Btrfs volume.
#[cfg(target_os = "linux")]
fn disk_says(p: &Path, what: &str) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(p).ok()?.dev();
    let at = PathBuf::from(format!("/sys/dev/block/{}:{}", libc::major(dev), libc::minor(dev)));
    // a partition has it on the disk it's part of
    let said = std::fs::read_to_string(at.join(what)).or_else(|_| std::fs::read_to_string(std::fs::canonicalize(&at)?.join("..").join(what))).ok()?;
    Some(said.trim() == "1")
}

/// Is the drive `p` is on a hard disk, which slows down when read in many places at once? None when nobody can tell.
#[cfg(target_os = "linux")]
pub fn seek_penalty(p: &Path) -> Option<bool> {
    disk_says(p, "queue/rotational")
}

/// Is `p` on a USB stick or a memory card?
#[cfg(target_os = "linux")]
pub fn is_stick(p: &Path) -> bool {
    disk_says(p, "removable") == Some(true)
}

#[cfg(not(target_os = "linux"))]
pub fn seek_penalty(_p: &Path) -> Option<bool> {
    None
}

#[cfg(not(target_os = "linux"))]
pub fn is_stick(_p: &Path) -> bool {
    false
}
