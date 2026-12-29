//! Linux & macOS system integration: opening files, the trash, copy/move, the
//! clipboard, picture thumbnails, terminals, folder pickers, and connecting to
//! network servers (SMB, SFTP, FTP, WebDAV, NFS): through GVFS (`gio`) on Linux
//! and the built-in network file systems on macOS.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::fscommon::KfId;
use crate::i18n::tr;

/// No COM on Linux/macOS.
pub fn init_com() {}

/// Linux/macOS have no shared "Properties" dialog to hand over to.
pub const HAS_NATIVE_PROPERTIES: bool = false;

static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

fn spawn_detached(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(crate::bg::let_go).is_ok()
}

/// A path as an argument no tool can take for one of its options: one that starts with `-` gets `./` in front. Not all
/// of the tools here know `--`.
fn not_an_option(path: &Path) -> PathBuf {
    if path.as_os_str().as_encoded_bytes().first() == Some(&b'-') { Path::new(".").join(path) } else { path.to_path_buf() }
}

fn has(tool: &str) -> bool {
    // the name as an argument of its own, never as part of the script
    Command::new("sh").args(["-c", "command -v \"$1\"", "sh", tool]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

// ---------------------------------------------------------------- images

#[derive(Clone)]
pub struct RawImg {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub premultiplied: bool,
}

#[derive(Clone)]
pub enum ImgReq {
    #[allow(dead_code)]
    Icon { key: String, path: String, by_attrs: bool, is_dir: bool, px: u32 },
    Thumb { key: String, path: PathBuf, size: i32, icon_only: bool, #[allow(dead_code)] preview_only: bool, never_larger: bool },
    #[allow(dead_code)]
    KnownFolder { key: String, id: KfId, px: u32 },
    #[allow(dead_code)]
    Own { key: String, path: String, by_app: bool, px: u32 },
    #[allow(dead_code)]
    Opener { key: String, ext: String, px: u32 },
}

impl ImgReq {
    fn key(&self) -> &str {
        match self {
            ImgReq::Icon { key, .. } | ImgReq::Thumb { key, .. } | ImgReq::KnownFolder { key, .. } | ImgReq::Own { key, .. } | ImgReq::Opener { key, .. } => key,
        }
    }
}

pub struct ImgResult {
    pub key: String,
    pub img: Option<RawImg>,
    pub type_name: Option<String>,
    /// only Windows has icons of its own, and with them types it doesn't know
    pub nobody_knows: Option<String>,
}

type Queue = Arc<(Mutex<Vec<ImgReq>>, Condvar)>;

/// Background image loader. File icons are drawn by the app itself on Linux/macOS
/// (the built-in flat set); pictures get real thumbnails decoded here.
pub struct Loader {
    queue: Queue,
    pub rx: Receiver<ImgResult>,
}

impl Loader {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let _ = CTX.set(ctx.clone());
        let (tx, rx) = channel();
        let queue: Queue = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        for i in 0..3 {
            spawn_worker(i, queue.clone(), tx.clone(), ctx.clone());
        }
        Loader { queue, rx }
    }

    pub fn request(&self, r: ImgReq) {
        let mut v = self.queue.0.lock().unwrap();
        v.push(r);
        self.queue.1.notify_one();
    }

    pub fn clear_thumbs(&self) -> Vec<String> {
        let mut v = self.queue.0.lock().unwrap();
        let (thumbs, rest): (Vec<ImgReq>, Vec<ImgReq>) = v.drain(..).partition(|r| matches!(r, ImgReq::Thumb { .. }));
        *v = rest;
        thumbs.iter().map(|r| r.key().to_string()).collect()
    }

    /// Only Windows's icon calls can hang: see the Windows loader.
    pub fn keep_going(&self) {}
}

fn spawn_worker(i: usize, q: Queue, tx: Sender<ImgResult>, ctx: eframe::egui::Context) {
    std::thread::Builder::new()
        .name(format!("img{i}"))
        .spawn(move || loop {
            let req = {
                let mut v = q.0.lock().unwrap();
                while v.is_empty() {
                    v = q.1.wait(v).unwrap();
                }
                v.pop().unwrap()
            };
            let res = match &req {
                ImgReq::Thumb { key, path, size, icon_only, never_larger, .. } => ImgResult { key: key.clone(), img: if *icon_only { None } else { thumbnail(path, *size as u32, *never_larger) }, type_name: None, nobody_knows: None },
                other => ImgResult { key: other.key().to_string(), img: None, type_name: None, nobody_knows: None },
            };
            if tx.send(res).is_err() {
                return;
            }
            ctx.request_repaint();
        })
        .ok();
}

/// A picture file at about `size` pixels, such as a person's account picture.
pub fn picture(path: &Path, size: u32) -> Option<RawImg> {
    thumbnail(path, size, false)
}

/// The first page of a document, a picture out of a film or the like, as Quick Look on macOS draws it.
#[cfg(target_os = "macos")]
pub fn document(path: &Path, side: u32) -> Option<RawImg> {
    use std::os::unix::fs::DirBuilderExt;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("daleris-page-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    // a path of its own, never an option, whatever the name starts with
    let path = std::path::absolute(path).ok()?;
    let mut c = Command::new("/usr/bin/qlmanage");
    c.args(["-t", "-s", &side.to_string(), "-o"]).arg(&dir).arg(&path);
    let ran = spawn_wait(&mut c, std::time::Duration::from_secs(10));
    let made = std::fs::read_dir(&dir).ok().and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png"))));
    let img = made.filter(|_| ran).and_then(|p| thumbnail(&p, side, false));
    let _ = std::fs::remove_dir_all(dir);
    img
}

/// Runs a tool that says nothing. False if it isn't there, fails or takes longer than `most`.
#[cfg(target_os = "macos")]
fn spawn_wait(c: &mut Command, most: std::time::Duration) -> bool {
    let Ok(mut child) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let begun = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if begun.elapsed() < most => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn thumbnail(path: &Path, size: u32, never_larger: bool) -> Option<RawImg> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if ext == "pdf" {
        return crate::pdf::first_page(path, size).map(|(w, h, rgba)| RawImg { w, h, rgba, premultiplied: true });
    }
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") {
        return None;
    }
    // nor a pipe, which would be waited for
    if std::fs::metadata(path).ok().filter(|m| m.is_file())?.len() > 80 * 1024 * 1024 {
        return None;
    }
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let size = if never_larger { size.min(img.width().max(img.height())) } else { size };
    let t = img.thumbnail(size.max(16), size.max(16)).to_rgba8();
    let (w, h) = (t.width() as usize, t.height() as usize);
    Some(RawImg { w, h, rgba: t.into_raw(), premultiplied: false })
}

// ---------------------------------------------------------------- simple verbs

/// Open with the default app (xdg-open / open).
/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    open(Path::new(url));
}

/// Windows only: there's no such place on Linux or macOS.
pub fn credential_manager() {}

/// Starts a program with these arguments in `dir`. The New menu only offers templates here, so this is rarely used.
pub fn run_program(program: &str, args: &str, dir: &Path) {
    spawn_detached(Command::new(program).args(args.split_whitespace()).current_dir(dir));
}

pub fn open(path: &Path) {
    let tool = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    spawn_detached(Command::new(tool).arg(not_an_option(path)));
}

/// macOS lets you pick the app; on Linux this opens with the default app.
pub fn open_with(path: &Path) {
    if cfg!(target_os = "macos") {
        let script = "POSIX path of (choose application as alias)"; // i18n-ignore: AppleScript
        if let Ok(out) = Command::new("osascript").arg("-e").arg(script).output() {
            let app = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !app.is_empty() {
                spawn_detached(Command::new("open").arg("-a").arg(app).arg(not_an_option(path)));
            }
        }
    } else if !(has("gio") && spawn_detached(Command::new("gio").arg("open").arg(not_an_option(path)))) {
        open(path);
    }
}

pub fn run_as_admin(path: &Path) {
    if cfg!(target_os = "macos") {
        let p = not_an_option(path).display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("do shell script quoted form of \"{p}\" with administrator privileges"); // i18n-ignore: AppleScript
        spawn_detached(Command::new("osascript").arg("-e").arg(script));
    } else {
        spawn_detached(Command::new("pkexec").arg(not_an_option(path)));
    }
}

/// No system Properties dialog on Linux/macOS, so the app's own window is used.
pub fn properties(_path: &Path) {}

pub fn default_app(_ext: &str) -> Option<String> {
    None
}

pub fn open_terminal(dir: &Path) {
    if cfg!(target_os = "macos") {
        spawn_detached(Command::new("open").arg("-a").arg("Terminal").arg(dir)); // i18n-ignore: the app's name, for `open`
        return;
    }
    if let Ok(t) = std::env::var("TERMINAL") {
        if spawn_detached(Command::new(t).current_dir(dir)) {
            return;
        }
    }
    let d = dir.display().to_string();
    let tries: [(&str, Vec<String>); 10] = [
        ("x-terminal-emulator", vec![]),
        ("gnome-terminal", vec![format!("--working-directory={d}")]),
        ("ptyxis", vec!["--new-window".into(), "--working-directory".into(), d.clone()]),
        ("konsole", vec!["--workdir".into(), d.clone()]),
        ("xfce4-terminal", vec![format!("--working-directory={d}")]),
        ("kitty", vec!["--directory".into(), d.clone()]),
        ("alacritty", vec!["--working-directory".into(), d.clone()]),
        ("wezterm", vec!["start".into(), "--cwd".into(), d.clone()]),
        ("foot", vec!["-D".into(), d.clone()]),
        ("xterm", vec![]),
    ];
    for (tool, args) in tries {
        if has(tool) && spawn_detached(Command::new(tool).args(&args).current_dir(dir)) {
            return;
        }
    }
}

/// System folder picker: zenity / kdialog on Linux, the Finder chooser on macOS.
/// Windows's window menu; the desktop's own title bar has one elsewhere.
pub fn window_menu() {}

pub fn pick_folder() -> Option<PathBuf> {
    let out = if cfg!(target_os = "macos") {
        Command::new("osascript").arg("-e").arg("POSIX path of (choose folder)").output().ok()? // i18n-ignore: AppleScript
    } else if has("zenity") {
        Command::new("zenity").args(["--file-selection", "--directory"]).output().ok()?
    } else if has("kdialog") {
        Command::new("kdialog").arg("--getexistingdirectory").arg(std::env::var("HOME").unwrap_or_default()).output().ok()?
    } else {
        return None;
    };
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then(|| PathBuf::from(s))
}

/// The same for any file. `~/.ssh` is hidden on macOS, where the script says to show it.
pub fn pick_file() -> Option<PathBuf> {
    let out = if cfg!(target_os = "macos") {
        Command::new("osascript").arg("-e").arg("POSIX path of (choose file with invisibles)").output().ok()? // i18n-ignore: AppleScript
    } else if has("zenity") {
        Command::new("zenity").arg("--file-selection").output().ok()?
    } else if has("kdialog") {
        Command::new("kdialog").arg("--getopenfilename").arg(std::env::var("HOME").unwrap_or_default()).output().ok()?
    } else {
        return None;
    };
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then(|| PathBuf::from(s))
}

/// The same for a file with this ending.
pub fn pick_file_of(ending: &str) -> Option<PathBuf> {
    let out = if cfg!(target_os = "macos") {
        Command::new("osascript").arg("-e").arg(format!("POSIX path of (choose file of type {{\"{ending}\"}})")).output().ok()? // i18n-ignore: AppleScript
    } else if has("zenity") {
        Command::new("zenity").arg("--file-selection").arg(format!("--file-filter=*.{ending}")).output().ok()?
    } else if has("kdialog") {
        Command::new("kdialog").arg("--getopenfilename").arg(std::env::var("HOME").unwrap_or_default()).arg(format!("*.{ending}")).output().ok()?
    } else {
        return None;
    };
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then(|| PathBuf::from(s))
}

/// Symbolic links point somewhere else; resolve them.
pub fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    std::fs::read_link(lnk).ok().map(|t| if t.is_relative() { lnk.parent().unwrap_or(Path::new("/")).join(t) } else { t })
}

// ---------------------------------------------------------------- network servers

/// Mount a server address (smb://server/share, sftp://host/path, ftp://, dav(s)://, nfs://)
/// and report where it appeared on disk. Runs on a worker thread.
pub fn connect_server(url: String, user: String, pass: String, done: impl FnOnce(Result<PathBuf, String>) + Send + 'static) {
    crate::bg::spawn("mount", move || done(mount_url(&url, &user, &pass)));
}

/// The folder of an address in what `gio info` says about it.
#[cfg(target_os = "linux")]
fn local_path(info: &str) -> Option<PathBuf> {
    info.lines().find_map(|l| l.strip_prefix("local path: ")).map(PathBuf::from) // i18n-ignore: what gio says, matched
}

/// Whether the folder GVFS calls `name`, such as `smb-share:server=nas,share=docs`, is what's at `url`: the whole name of
/// the server, and of the share where there is one.
#[cfg(target_os = "linux")]
fn is_mount_of(name: &str, url: &str) -> bool {
    let plain = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_lowercase();
    let rest = url.split_once("://").map_or(url, |u| u.1);
    let (front, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = front.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
    let field = |key: &str| name.split_once(':')?.1.split(',').find_map(|f| f.strip_prefix(key)).map(plain);
    field("server=").or_else(|| field("host=")) == Some(plain(host)) && field("share=").is_none_or(|s| s == plain(path.split('/').next().unwrap_or_default()))
}

#[cfg(target_os = "linux")]
fn mount_url(url: &str, user: &str, pass: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    if !has("gio") {
        return Err(tr("Connecting to servers needs GVFS (the `gio` tool), which GNOME, Cinnamon, MATE and Xfce include").into());
    }
    let uid = unsafe { libc::getuid() };
    let gvfs = PathBuf::from(format!("/run/user/{uid}/gvfs"));
    let before: Vec<PathBuf> = std::fs::read_dir(&gvfs).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let mut child = Command::new("gio").arg("mount").arg(url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        // answers to gio's prompts: user, domain (default), password
        let _ = writeln!(stdin, "{user}\n\n{pass}");
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    // where it is, whether it was mounted just now or before. Older versions don't say
    let info = Command::new("gio").arg("info").arg(url).env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE").stdin(Stdio::null()).output();
    if let Some(p) = info.ok().filter(|o| o.status.success()).and_then(|o| local_path(&String::from_utf8_lossy(&o.stdout))) {
        return Ok(p);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() && !err.contains("already mounted") { // i18n-ignore: what gio says, matched
        return Err(err.lines().last().unwrap_or(tr("Couldn't connect")).trim().to_string());
    }
    let after: Vec<PathBuf> = std::fs::read_dir(&gvfs).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    after
        .iter()
        .find(|p| !before.contains(p))
        .or_else(|| after.iter().find(|p| p.file_name().is_some_and(|n| is_mount_of(&n.to_string_lossy(), url))))
        .cloned()
        .ok_or_else(|| tr("Connected, but the share's folder wasn't found").into())
}

#[cfg(target_os = "macos")]
fn mount_url(url: &str, user: &str, pass: &str) -> Result<PathBuf, String> {
    let before: Vec<PathBuf> = std::fs::read_dir("/Volumes").map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut script = format!("mount volume \"{}\"", q(url)); // i18n-ignore: AppleScript
    if !user.is_empty() {
        script += &format!(" as user name \"{}\" with password \"{}\"", q(user), q(pass)); // i18n-ignore: AppleScript
    }
    // The script holds the password, so it goes in through stdin: a command line is there for anyone on the Mac to see.
    let mut child = Command::new("osascript").arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(script.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let after: Vec<PathBuf> = std::fs::read_dir("/Volumes").map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let share = url.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_lowercase();
    after
        .iter()
        .find(|p| !before.contains(p))
        .or_else(|| after.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == share)))
        .cloned()
        .ok_or_else(|| tr("Connected, but the share's folder wasn't found").into())
}

/// Disconnect / unmount (network shares, FUSE mounts, removable media).
pub fn unmount(root: &Path) -> Result<(), String> {
    let tries: Vec<(&str, Vec<&std::ffi::OsStr>)> = if cfg!(target_os = "macos") {
        vec![("diskutil", vec!["unmount".as_ref(), root.as_os_str()]), ("umount", vec![root.as_os_str()])]
    } else {
        vec![
            ("gio", vec!["mount".as_ref(), "-u".as_ref(), root.as_os_str()]),
            ("fusermount3", vec!["-u".as_ref(), root.as_os_str()]),
            ("fusermount", vec!["-u".as_ref(), root.as_os_str()]),
            ("umount", vec![root.as_os_str()]),
        ]
    };
    for (tool, args) in tries {
        if Command::new(tool).args(&args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    Err(trf!("Couldn't disconnect {name}", name = root.display()))
}

// ---------------------------------------------------------------- file operations

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    Recycle,
}

/// "name (2).ext" when the name is taken.
fn free_name(dest: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dest.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|k| dest.join(format!("{stem} ({k}){ext}"))).find(|c| std::fs::symlink_metadata(c).is_err()).unwrap()
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(src)?.is_dir() {
        return crate::fileops::copy_one(src, dst);
    }
    crate::fileops::private_as(src).create(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        copy_tree(&e.path(), &dst.join(e.file_name()))?;
    }
    Ok(())
}

fn remove_tree(p: &Path) -> std::io::Result<()> {
    let md = std::fs::symlink_metadata(p)?;
    if md.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// Whether `p` and all that's in it can be taken away from where it is: as far as rights say it, and nothing is mounted
/// there. Without that a folder would be emptied and then stay.
fn can_go(p: &Path) -> std::io::Result<()> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let no = |code| Err(std::io::Error::from_raw_os_error(code));
    let Some(dir) = p.parent() else { return no(libc::EBUSY) };
    let (md, up) = (std::fs::symlink_metadata(p)?, std::fs::metadata(dir)?);
    if md.is_dir() && md.dev() != up.dev() {
        return no(libc::EBUSY);
    }
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    if unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // from a sticky folder such as /tmp everyone takes only what's their own
    let me = unsafe { libc::getuid() };
    if up.mode() & 0o1000 != 0 && ![md.uid(), up.uid(), 0].contains(&me) {
        return no(libc::EPERM);
    }
    if md.is_dir() {
        for e in std::fs::read_dir(p)? {
            can_go(&e?.path())?;
        }
    }
    Ok(())
}

/// Moves `p` to `to`. On another drive that's a copy, and then the original goes.
fn move_to(p: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(p, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        done => return done,
    }
    can_go(p)?;
    // half a copy goes again, but not what something else put there meanwhile
    copy_tree(p, to).inspect_err(|e| if e.kind() != std::io::ErrorKind::AlreadyExists { _ = remove_tree(to) })?;
    // one that turns out to stay all the same is still whole when it's a file, and its copy isn't needed
    let file = std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir());
    remove_tree(p).inspect_err(|_| if file { _ = remove_tree(to) })
}

fn trash(paths: &[PathBuf]) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        // ~/.Trash, like Finder's "Move to Bin"
        let bin = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".Trash");
        for p in paths {
            let name = p.file_name().ok_or(tr("bad path"))?;
            let to = free_name(&bin, name);
            move_to(p, &to).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    // Linux: GVFS knows every trash location (also for other drives); else the freedesktop.org layout
    if has("gio") && Command::new("gio").arg("trash").args(paths.iter().map(|p| not_an_option(p))).status().is_ok_and(|s| s.success()) {
        return Ok(());
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share"));
    let (files, info) = (data.join("Trash/files"), data.join("Trash/info")); // i18n-ignore: paths
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&info).map_err(|e| e.to_string())?;
    let st = crate::util::filetime_local(crate::util::now_filetime());
    for p in paths {
        let name = p.file_name().ok_or(tr("bad path"))?;
        let to = free_name(&files, name);
        let base = to.file_name().unwrap().to_string_lossy().to_string();
        let stamp = format!("{:04}-{:02}-{:02}T{:02}:{:02}:00", st.year, st.month, st.day, st.hour, st.minute);
        let abs = std::fs::canonicalize(p).unwrap_or(p.clone());
        let note = info.join(format!("{base}.trashinfo"));
        std::fs::write(&note, format!("[Trash Info]\nPath={}\nDeletionDate={stamp}\n", trash_path(&abs))).map_err(|e| e.to_string())?; // i18n-ignore: the trash's file format
        if let Err(e) = move_to(p, &to) {
            if std::fs::symlink_metadata(&to).is_err() {
                let _ = std::fs::remove_file(note);
            }
            return Err(e.to_string());
        }
    }
    Ok(())
}

/// A path as the trash's info file has it: escaped as in a URL, as the freedesktop.org spec says. Written as it is, a
/// name with a line break in it would add lines of its own, and one with `%` in it would come back as another name.
pub fn trash_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().iter().map(|&b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Copy / move / trash / delete on a worker thread. Names that are taken get " (2)".
pub fn file_op(op: Op, src: Vec<PathBuf>, dest: Option<PathBuf>, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    crate::bg::spawn("shell-op", move || {
        let r = (|| -> Result<(), String> {
            match op {
                Op::Recycle => trash(&src),
                Op::Copy | Op::Move => {
                    let dest = dest.ok_or(tr("no destination"))?;
                    for p in &src {
                        let name = p.file_name().ok_or(tr("bad path"))?;
                        let to = free_name(&dest, name);
                        let res = if op == Op::Copy {
                            copy_tree(p, &to)
                        } else {
                            move_to(p, &to)
                        };
                        res.map_err(|e| format!("{}: {e}", p.display()))?;
                    }
                    Ok(())
                }
            }
        })();
        done(r);
    });
}

// ---------------------------------------------------------------- clipboard

/// Files copied/cut in this app, and the text we last put on the system clipboard.
static CLIP: Mutex<(Vec<PathBuf>, bool, String)> = Mutex::new((Vec::new(), false, String::new()));
/// Text that arrived with the last Ctrl/Cmd+V (may hold paths from another file manager).
static OFFERED: Mutex<Option<String>> = Mutex::new(None);

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    // also as plain text, so pasting into a terminal or editor gives the paths
    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
    *CLIP.lock().unwrap() = (paths.to_vec(), cut, text.clone());
    clipboard_set_text(&text);
    true
}

pub fn clipboard_set_text(text: &str) {
    if let Some(ctx) = CTX.get() {
        ctx.copy_text(text.to_string());
    }
}

/// Text on the clipboard. Only Ctrl+V reaches it here, as a paste event, so a text field's menu offers no Paste.
pub fn clipboard_get_text() -> Option<String> {
    None
}

/// Remember the text of a paste event (see `clipboard_get_files`).
pub fn clipboard_offer_text(text: &str) {
    *OFFERED.lock().unwrap() = Some(text.to_string());
}

/// Paths in clipboard text: GNOME's "copy\nfile:///…" lists, file:// URIs, or plain paths.
fn paths_from_text(text: &str) -> Option<(Vec<PathBuf>, bool)> {
    let mut cut = false;
    let mut out = Vec::new();
    for (i, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        if i == 0 && (line == "copy" || line == "cut") {
            cut = line == "cut";
            continue;
        }
        let p = match line.strip_prefix("file://") {
            Some(rest) => PathBuf::from(percent_decode(rest)),
            None => PathBuf::from(line),
        };
        // copied in another window of Daleris: only that writes a server's address like this
        if crate::remote::of(&p).is_some() && crate::remote::is_remote(&p) {
            out.push(p);
            continue;
        }
        if !p.is_absolute() || std::fs::symlink_metadata(&p).is_err() {
            return None;
        }
        out.push(p);
    }
    (!out.is_empty()).then_some((out, cut))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            // by bytes: text from the clipboard can have a multi-byte character right after the %
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn clipboard_get_files() -> Option<(Vec<PathBuf>, bool)> {
    let offered = OFFERED.lock().unwrap().take();
    let mut clip = CLIP.lock().unwrap();
    if let Some(text) = offered {
        if text != clip.2 {
            if let Some(found) = paths_from_text(&text) {
                return Some(found);
            }
        }
    }
    if clip.0.is_empty() {
        return None;
    }
    let r = (clip.0.clone(), clip.1);
    if clip.1 {
        *clip = (Vec::new(), false, String::new()); // a cut is pasted once
    }
    Some(r)
}

pub fn clipboard_has_files() -> bool {
    !CLIP.lock().unwrap().0.is_empty()
}

// ---------------------------------------------------------------- context menu

/// There is no shared, extensible right-click menu on Linux/macOS: the app's own items are used.
pub enum MenuOutcome {
    Nothing,
    #[allow(dead_code)]
    Invoked,
    #[allow(dead_code)]
    Rename,
    #[allow(dead_code)]
    Cut,
    #[allow(dead_code)]
    Copy,
    #[allow(dead_code)]
    Paste,
    #[allow(dead_code)]
    Delete(bool),
}

pub fn native_menu(_items: &[PathBuf], _dir: &Path, _at: Option<(i32, i32)>) -> MenuOutcome {
    MenuOutcome::Nothing
}

#[derive(Clone)]
pub struct ShellEntry {
    pub id: u32,
    pub label: String,
    pub key: String,
    pub icon: Option<RawImg>,
    pub children: Vec<ShellEntry>,
    pub separator: bool,
    pub disabled: bool,
    pub default: bool,
}

pub struct ShellMenu {
    pub items: Vec<PathBuf>,
    pub entries: Vec<ShellEntry>,
    pub built: std::time::Instant,
}

impl ShellMenu {
    pub fn build(_items: Vec<PathBuf>, _dir: PathBuf, _extended: bool, done: impl FnOnce(Option<ShellMenu>)) {
        done(None);
    }
    pub fn remembered(items: Vec<PathBuf>, entries: Vec<ShellEntry>) -> ShellMenu {
        ShellMenu { items, entries, built: std::time::Instant::now() }
    }
    pub fn is_live(&self) -> bool {
        false
    }
    pub fn late_icons(&self) -> Vec<(u32, RawImg)> {
        Vec::new()
    }
    pub fn invoke(&self, _id: u32, done: impl FnOnce(MenuOutcome)) {
        done(MenuOutcome::Nothing);
    }
}

pub fn menu_key(verb: &str, label: &str) -> String {
    if !verb.is_empty() {
        return format!("v:{}", verb.to_lowercase());
    }
    format!("l:{}", clean_label(label).to_lowercase().trim_end_matches("...").trim_end_matches('…').trim())
}

pub fn clean_label(s: &str) -> String {
    let s = s.split('\t').next().unwrap_or("").replace("&&", "\u{1}").replace('&', "").replace('\u{1}', "&").trim().to_string();
    crate::fscommon::undash_text(&s)
}

/// Whether the system can blur what's behind the window: macOS, and KDE on Wayland. Other desktops have settings of
/// their own for that, or none.
pub fn can_frost() -> bool {
    let says = |name: &str, what: &str| std::env::var(name).is_ok_and(|v| v.contains(what));
    cfg!(target_os = "macos") || (says("XDG_CURRENT_DESKTOP", "KDE") && says("WAYLAND_DISPLAY", ""))
}

/// Mica is a Windows 11 material.
pub fn has_mica() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trash_gets_one_line_per_path_whatever_the_name() {
        assert_eq!(trash_path(Path::new("/home/a/notes.txt")), "/home/a/notes.txt");
        assert_eq!(trash_path(Path::new("/home/a/b c%\nPath=/etc")), "/home/a/b%20c%25%0APath%3D/etc");
        assert_eq!(trash_path(Path::new("/ä")), "/%C3%A4");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_that_may_not_go_is_never_emptied_into_the_trash() {
        use std::os::unix::fs::PermissionsExt;
        crate::fileops::as_anybody(|| {
            let Some(trash) = crate::fileops::other_drive("trash") else { return };
            let d = std::env::temp_dir().join(format!("daleris-cant-go-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            let set = |p: &str, mode| std::fs::set_permissions(d.join(p), std::fs::Permissions::from_mode(mode)).unwrap();
            std::fs::create_dir_all(d.join("mine/sub")).unwrap();
            std::fs::write(d.join("mine/sub/a.txt"), "a").unwrap();
            set("mine", 0o700);
            // the folder it's in, and one inside it
            for closed in ["", "mine/sub"] {
                set(closed, 0o555);
                assert_eq!(move_to(&d.join("mine"), &trash.join("mine")).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
                assert!(d.join("mine/sub/a.txt").exists() && !trash.join("mine").exists(), "{closed}");
                set(closed, 0o755);
            }
            // what can't be copied leaves no half behind, and isn't waited for
            let pipe = std::ffi::CString::new(d.join("mine/pipe").to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
            assert!(move_to(&d.join("mine"), &trash.join("mine")).is_err());
            assert!(d.join("mine/sub/a.txt").exists() && !trash.join("mine").exists());
            std::fs::remove_file(d.join("mine/pipe")).unwrap();
            move_to(&d.join("mine"), &trash.join("mine")).unwrap();
            assert!(!d.join("mine").exists() && trash.join("mine/sub/a.txt").exists());
            assert_eq!(std::fs::metadata(trash.join("mine")).unwrap().permissions().mode() & 0o777, 0o700);
            let _ = std::fs::remove_dir_all(d);
            let _ = std::fs::remove_dir_all(trash);
        });
    }

    #[test]
    fn a_path_is_never_taken_for_an_option() {
        assert_eq!(not_an_option(Path::new("-h")), Path::new("./-h"));
        assert_eq!(not_an_option(Path::new("--version.txt")), Path::new("./--version.txt"));
        assert_eq!(not_an_option(Path::new("/home/a/-h")), Path::new("/home/a/-h"));
        assert_eq!(not_an_option(Path::new("a-b")), Path::new("a-b"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_share_is_opened_where_it_is_and_not_beside_it() {
        let info = "display name: docs\nuri: smb://nas/docs\nlocal path: /run/user/1000/gvfs/smb-share:server=nas,share=my docs\nattributes:\n  a: b\n";
        assert_eq!(local_path(info), Some("/run/user/1000/gvfs/smb-share:server=nas,share=my docs".into()));
        assert_eq!(local_path("uri: smb://nas/docs\n"), None);
        let fits = |url: &str| ["smb-share:server=nas2,share=docs", "smb-share:server=nas,share=photos", "smb-share:server=nas,share=docs,user=me", "nfs:host=box,prefix=%2Fexport"].map(|n| is_mount_of(n, url));
        assert_eq!(fits("smb://nas/docs"), [false, false, true, false]);
        assert_eq!(fits("smb://me@NAS:445/Docs/letters"), [false, false, true, false]);
        assert_eq!(fits("smb://nas/music"), [false; 4]);
        assert_eq!(fits("nfs://box/export"), [false, false, false, true]);
        assert_eq!(fits("nfs://box"), [false, false, false, true]);
    }

    #[test]
    fn a_tool_name_is_never_run_as_a_script() {
        assert!(has("sh"));
        assert!(!has("sh; exit 0"));
    }
}
